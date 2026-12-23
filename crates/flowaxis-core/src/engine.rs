//! Discrete-event engine: event calendar, entity arena and node behaviour.
//!
//! The engine only stores the present: live entities sit in a slab whose slots
//! are recycled as soon as an entity leaves, and statistics are accumulated as
//! time integrals. Memory therefore depends on the work in progress and never
//! on the number of simulated events.

use crate::compile::*;
use crate::model::{CompareOp, Discipline, RoutingRule, HOUR, SLOTS};
use crate::rng::{entity_key, Draw, Lane, Stream};
use crate::stats::Sketch;
use ordered_float::OrderedFloat;
use slab::Slab;
use smallvec::SmallVec;
use std::cmp::Reverse;
use std::collections::{BTreeSet, BinaryHeap, VecDeque};
use std::sync::Arc;

mod audit;
mod deadlock;

/// Entities alive at which a run is declared unstable and stopped.
pub const MAX_ALIVE: usize = 2_000_000;
/// Consecutive events at one instant that reveal an endless loop.
const MAX_STALL: u32 = 20_000_000;

type Time = OrderedFloat<f64>;

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Ev {
    Arrival { node: u32 },
    /// End of the setup or service running in a channel.
    Done { node: u32, ch: u32, gen: u32 },
    Shift { node: u32 },
    Fail { node: u32, ch: u32 },
    Repair { node: u32, ch: u32 },
    Renege { ent: u32, stamp: u32 },
    WarmupEnd,
}

/// Entry of the future event list. `(time, seq)` is a strict total order, which
/// makes every run reproducible bit by bit.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
struct ScheduledEvent {
    time: Time,
    seq: u64,
    ev: Ev,
}

#[derive(Debug, Clone)]
struct Entity {
    id: u32,
    /// Identity for random draws, shared by every scenario.
    key: u64,
    created_at: f64,
    value_added_time: f64,
    wait_time: f64,
    /// Start of the current waiting period.
    mark: f64,
    /// Service time drawn on queue entry (SPT) and the station it belongs to.
    presampled: (u32, f64),
    queue_key: QueueKey,
    priority: i32,
    category: u16,
    /// Changes on every queue visit; invalidates old impatience events.
    stamp: u32,
    /// Last routing decision already taken, or NONE.
    route_pos: u32,
    /// Previous physical node, only used to trace movements.
    last_node: u32,
    /// Visits to the nodes that belong to a cycle.
    visits: SmallVec<[(u32, u32); 1]>,
    attrs: SmallVec<[(u16, AttrVal); 2]>,
}

type QueueKey = (Time, u64);

/// Pending resource request: station priority, entity priority, order, station
/// and channel.
type Request = (Reverse<i32>, Reverse<i32>, u64, u32, u32);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Phase {
    Idle,
    WaitResource,
    Setup,
    Service,
    Blocked,
}

/// One parallel server of a station.
#[derive(Debug, Clone)]
struct Channel {
    ent: u32,
    phase: Phase,
    /// Phase to continue with once resources are granted.
    resume: Phase,
    on: bool,
    down: bool,
    running: bool,
    holds: bool,
    gen: u32,
    class: u8,
    last_category: u32,
    remaining: f64,
    ends_at: f64,
    service_total: f64,
    /// Node whose room a blocked channel is waiting for.
    waits_for: u32,
    chaos: Stream,
}

/// Counters integrated over time for every node.
#[derive(Debug, Clone, Copy)]
#[repr(usize)]
pub enum C {
    /// Entities waiting (queue), held outside (source) or requests (pool).
    Waiting = 0,
    /// Channels in service, or resource units in use.
    Busy = 1,
    Setup = 2,
    /// Channels that finished but cannot release the entity.
    Blocked = 3,
    WaitResource = 4,
    Down = 5,
    /// Open channels or available units, c(t) and R(t).
    Open = 6,
    /// Upstream holders blocked waiting for room in this node.
    BlockedOnMe = 7,
    /// Entities physically in the node.
    Wip = 8,
}
const COUNTERS: usize = 9;
const NO_CLASS: u8 = u8::MAX;

/// Accumulated statistics of one node since the end of the warm-up.
#[derive(Debug, Clone, Default)]
pub struct NodeAcc {
    last: f64,
    pub count: [u32; COUNTERS],
    pub integral: [f64; COUNTERS],
    /// Integral of t * waiting(t), for the growth slope.
    pub t_waiting: f64,
    pub max_waiting: u32,
    pub arrivals: u64,
    pub served: u64,
    pub wait_sum: f64,
    pub wait_count: u64,
    pub balked: u64,
    pub reneged: u64,
    /// Entities that left the system from this node without being completed.
    pub lost: u64,
    pub sla_late: u64,
    pub completed: u64,
}

impl NodeAcc {
    #[inline]
    fn touch(&mut self, now: f64, origin: f64) {
        let dt = now - self.last;
        if dt > 0.0 {
            for i in 0..COUNTERS {
                self.integral[i] += dt * f64::from(self.count[i]);
            }
            let w = f64::from(self.count[C::Waiting as usize]);
            self.t_waiting += w * dt * (0.5 * (now + self.last) - origin);
            self.last = now;
        }
    }
    fn reset(&mut self, now: f64) {
        let count = self.count;
        *self = NodeAcc { last: now, count, max_waiting: count[C::Waiting as usize], ..Default::default() };
    }
    pub fn get(&self, c: C) -> u32 {
        self.count[c as usize]
    }
    pub fn area(&self, c: C) -> f64 {
        self.integral[c as usize]
    }
}

/// Someone upstream holding an entity that this node cannot accept yet.
#[derive(Debug, Clone, Copy)]
struct Waiter {
    node: u32,
    /// Channel of the blocked station, or NONE for a source.
    ch: u32,
    ent: u32,
    /// The destination depends on the state: any alternative with room will do.
    flexible: bool,
}

struct NodeRt {
    main: Stream,
    aux: Stream,
    queue: BTreeSet<(QueueKey, u32)>,
    waiters: VecDeque<Waiter>,
    channels: Vec<Channel>,
    open: u32,
    target_open: u32,
    /// Units in use (pools), entities generated (sources), turn (round robin).
    tally: u32,
}

enum Work {
    ReleaseQueue(u32),
    Room(u32),
    Grant,
}

/// System-wide accumulators since the end of the warm-up.
#[derive(Debug, Clone, Default)]
pub struct Totals {
    pub arrivals: u64,
    pub completed: u64,
    pub other_exits: u64,
    pub abandoned: u64,
    pub sla_ok: u64,
    pub sla_measured: u64,
    pub lead_sum: f64,
    pub wait_sum: f64,
    pub value_sum: f64,
    wip_last: f64,
    pub wip_area: f64,
    pub waiting_area: f64,
    pub lead: Sketch,
    pub wait: Sketch,
}

/// Time-bucketed evolution of one replica.
#[derive(Debug, Clone)]
pub struct SeriesAcc {
    width: f64,
    last: f64,
    pub wip: Vec<f32>,
    pub waiting: Vec<f32>,
    pub done: Vec<u32>,
    pub wait_sum: Vec<f32>,
}

impl SeriesAcc {
    fn new(total: f64, buckets: usize) -> Self {
        Self {
            width: total / buckets as f64,
            last: 0.0,
            wip: vec![0.0; buckets],
            waiting: vec![0.0; buckets],
            done: vec![0; buckets],
            wait_sum: vec![0.0; buckets],
        }
    }
    fn bucket(&self, t: f64) -> usize {
        ((t / self.width) as usize).min(self.wip.len() - 1)
    }
    fn advance(&mut self, now: f64, wip: u32, waiting: u32) {
        while self.last < now {
            let b = self.bucket(self.last);
            let end = if b + 1 == self.wip.len() { now } else { ((b + 1) as f64 * self.width).min(now) };
            let end = if end <= self.last { now.min(self.last + self.width) } else { end };
            let f = ((end - self.last) / self.width) as f32;
            self.wip[b] += f * wip as f32;
            self.waiting[b] += f * waiting as f32;
            self.last = end;
        }
    }
}

/// Movement between two physical nodes, used to animate the live view.
#[derive(Debug, Clone, Copy)]
pub struct Move {
    pub entity: u32,
    pub from: u32,
    pub to: u32,
    pub category: u16,
    pub priority: i32,
}

pub struct EngineOptions {
    pub seed: u64,
    pub replica: u32,
    pub warmup_sec: f64,
    /// Total simulated time and number of buckets for the evolution series.
    pub series: Option<(f64, usize)>,
    /// Maximum movements recorded between two calls to `take_moves`.
    pub trace_moves: usize,
}

/// Circular wait: nothing in `nodes` can ever move again.
#[derive(Debug, Clone, PartialEq)]
pub struct Deadlock {
    pub time: f64,
    pub nodes: Vec<u32>,
}

/// Entities still inside when a run ends.
#[derive(Debug, Clone, Copy, Default)]
pub struct Unfinished {
    pub count: u32,
    pub age_mean: f64,
    pub age_max: f64,
}

pub struct Engine {
    m: Arc<CompiledModel>,
    now: f64,
    seq: u64,
    next_id: u32,
    fel: BinaryHeap<Reverse<ScheduledEvent>>,
    ents: Slab<Entity>,
    nodes: Vec<NodeRt>,
    pub acc: Vec<NodeAcc>,
    pub totals: Totals,
    pub series: Option<SeriesAcc>,
    work: VecDeque<Work>,
    requests: BTreeSet<Request>,
    waiting_total: u32,
    /// Simulation time at which statistics started.
    origin: f64,
    pub warm: bool,
    pub events: u64,
    pub unstable: bool,
    pub deadlock: Option<Deadlock>,
    /// A holder started to wait since the last check for circular waits.
    suspect: bool,
    /// Events processed without advancing the clock.
    stall: u32,
    master: (u64, u32),
    /// Routers crossed by a decision that is not final yet, and its entity.
    probe: (u32, SmallVec<[u32; 2]>),
    /// The latest routing decision may change with the state of the network.
    flexible: bool,
    moves: Vec<Move>,
    move_cap: usize,
}

impl Engine {
    pub fn new(m: Arc<CompiledModel>, o: &EngineOptions) -> Self {
        let nodes: Vec<NodeRt> = m
            .nodes
            .iter()
            .map(|n| {
                let s = |l| Stream::new(o.seed, o.replica, n.key, l);
                let channels = if matches!(n.kind, CKind::Server(_)) { n.capacity.peak() } else { 0 };
                // Every channel fails on its own: adding one leaves the rest as they were.
                let chaos = |ch: u32| Stream::new(o.seed, o.replica, n.key.wrapping_add(u64::from(ch).wrapping_mul(0x9E37_79B9)), Lane::Chaos);
                NodeRt {
                    main: s(Lane::Main),
                    aux: s(Lane::Aux),
                    queue: BTreeSet::new(),
                    waiters: VecDeque::new(),
                    channels: (0..channels).map(|ch| Channel::closed(chaos(ch))).collect(),
                    open: 0,
                    target_open: 0,
                    tally: 0,
                }
            })
            .collect();
        let count = nodes.len();
        let mut e = Engine {
            m,
            now: 0.0,
            seq: 0,
            next_id: 0,
            fel: BinaryHeap::with_capacity(256),
            ents: Slab::with_capacity(256),
            nodes,
            acc: vec![NodeAcc::default(); count],
            totals: Totals::default(),
            series: o.series.map(|(total, n)| SeriesAcc::new(total, n)),
            work: VecDeque::new(),
            requests: BTreeSet::new(),
            waiting_total: 0,
            origin: 0.0,
            warm: o.warmup_sec <= 0.0,
            events: 0,
            unstable: false,
            deadlock: None,
            suspect: false,
            stall: 0,
            master: (o.seed, o.replica),
            probe: (NONE, SmallVec::new()),
            flexible: false,
            moves: Vec::new(),
            move_cap: o.trace_moves,
        };
        e.start(o.warmup_sec);
        e
    }

    fn start(&mut self, warmup: f64) {
        let m = self.m.clone();
        if warmup > 0.0 {
            self.schedule(warmup, Ev::WarmupEnd);
        }
        for i in 0..m.nodes.len() as u32 {
            let node = &m.nodes[i as usize];
            match &node.kind {
                CKind::Source(_) => self.schedule_arrival(i),
                CKind::Server(s) => {
                    self.apply_capacity(i, node.capacity.at(m.week_offset));
                    self.schedule_shift(i);
                    if let Some((mtbf, _)) = &s.failures {
                        for ch in 0..self.nodes[i as usize].channels.len() as u32 {
                            let t = mtbf.sample(&mut self.nodes[i as usize].channels[ch as usize].chaos);
                            self.schedule(t, Ev::Fail { node: i, ch });
                        }
                    }
                }
                CKind::Pool => {
                    self.apply_capacity(i, node.capacity.at(m.week_offset));
                    self.schedule_shift(i);
                }
                _ => {}
            }
        }
        self.drain();
    }

    // ----------------------------------------------------------- public state

    pub fn now(&self) -> f64 {
        self.now
    }
    pub fn model(&self) -> &Arc<CompiledModel> {
        &self.m
    }
    /// Entities currently in the system.
    pub fn wip(&self) -> u32 {
        self.ents.len() as u32
    }
    pub fn take_moves(&mut self) -> Vec<Move> {
        std::mem::take(&mut self.moves)
    }
    /// Measured time since the end of the warm-up.
    pub fn measured(&self) -> f64 {
        self.now - self.origin
    }
    /// Approximate heap used by the engine, in bytes.
    pub fn memory_bytes(&self) -> usize {
        use std::mem::size_of;
        size_of::<Self>()
            + self.ents.capacity() * (size_of::<Entity>() + 8)
            + self.fel.capacity() * size_of::<ScheduledEvent>()
            + self.nodes.iter().map(|n| size_of::<NodeRt>() + n.channels.capacity() * size_of::<Channel>() + n.queue.len() * 48).sum::<usize>()
            + self.acc.capacity() * size_of::<NodeAcc>()
            + 2 * 1500 * 4
    }
    /// Categories of the first entities held by a node, for drawing tokens.
    pub fn tokens(&self, node: u32, max: usize) -> Vec<u16> {
        let rt = &self.nodes[node as usize];
        let cat = |e: u32| self.ents[e as usize].category;
        if rt.channels.is_empty() {
            rt.queue.iter().take(max).map(|q| cat(q.1)).collect()
        } else {
            rt.channels.iter().filter(|c| c.ent != NONE).take(max).map(|c| cat(c.ent)).collect()
        }
    }

    /// Closes every time integral at the current instant.
    pub fn sync(&mut self) {
        for a in &mut self.acc {
            a.touch(self.now, self.origin);
        }
    }

    // --------------------------------------------------------------- main loop

    /// Processes one event if it happens no later than `limit`.
    pub fn step(&mut self, limit: f64) -> bool {
        match self.fel.peek() {
            Some(Reverse(e)) if e.time.0 <= limit => {}
            _ => return false,
        }
        let Some(Reverse(e)) = self.fel.pop() else { return false };
        // Zero-length services in a loop would keep the clock still forever.
        self.stall = if e.time.0 > self.now { 0 } else { self.stall + 1 };
        self.advance(e.time.0);
        self.events += 1;
        self.handle(e.ev);
        self.drain();
        if self.ents.len() > MAX_ALIVE || self.stall > MAX_STALL {
            self.unstable = true;
        }
        if std::mem::take(&mut self.suspect) && self.m.deadlock_risk {
            self.deadlock = self.find_deadlock();
        }
        true
    }

    /// The run cannot continue: it is unstable or deadlocked.
    pub fn stopped(&self) -> bool {
        self.unstable || self.deadlock.is_some()
    }
    /// Entities still in the system, with their time since arrival.
    pub fn unfinished(&self) -> Unfinished {
        let (mut sum, mut max) = (0.0, 0.0f64);
        for (_, e) in &self.ents {
            let age = self.now - e.created_at;
            sum += age;
            max = max.max(age);
        }
        let n = self.ents.len();
        Unfinished { count: n as u32, age_mean: if n > 0 { sum / n as f64 } else { 0.0 }, age_max: max }
    }

    /// Runs until `t` (inclusive) or until the run has to stop. A deadlocked
    /// run keeps the instant at which it happened.
    pub fn run_until(&mut self, t: f64) {
        while !self.stopped() && self.step(t) {}
        if self.now < t && self.deadlock.is_none() {
            self.advance(t);
        }
    }

    /// Moves the clock, integrating the state that was in force until `t`.
    fn advance(&mut self, t: f64) {
        let wip = self.ents.len() as u32;
        let dt = t - self.totals.wip_last;
        if dt > 0.0 {
            self.totals.wip_area += dt * f64::from(wip);
            self.totals.waiting_area += dt * f64::from(self.waiting_total);
            self.totals.wip_last = t;
        }
        if let Some(s) = &mut self.series {
            s.advance(t, wip, self.waiting_total);
        }
        self.now = t;
    }

    /// Extends the evolution of a frozen network up to `t`: nothing moves.
    pub fn freeze_series(&mut self, t: f64) {
        let wip = self.ents.len() as u32;
        if let Some(s) = &mut self.series {
            s.advance(t, wip, self.waiting_total);
        }
    }

    fn schedule(&mut self, delay: f64, ev: Ev) {
        self.seq += 1;
        self.fel.push(Reverse(ScheduledEvent { time: OrderedFloat(self.now + delay), seq: self.seq, ev }));
    }

    fn handle(&mut self, ev: Ev) {
        match ev {
            Ev::Arrival { node } => self.on_arrival(node),
            Ev::Done { node, ch, gen } => {
                let c = &self.nodes[node as usize].channels[ch as usize];
                if c.gen == gen && c.running {
                    self.on_done(node, ch);
                }
            }
            Ev::Shift { node } => {
                let m = self.m.clone();
                let cap = m.nodes[node as usize].capacity.at(m.week_offset + self.now);
                self.apply_capacity(node, cap);
                self.schedule_shift(node);
            }
            Ev::Fail { node, ch } => self.on_fail(node, ch),
            Ev::Repair { node, ch } => self.on_repair(node, ch),
            Ev::Renege { ent, stamp } => {
                let valid = self.ents.get(ent as usize).is_some_and(|e| e.stamp == stamp && stamp != 0);
                if valid {
                    self.on_renege(ent);
                }
            }
            Ev::WarmupEnd => self.reset_statistics(),
        }
    }

    /// Discards everything measured so far and starts collecting.
    fn reset_statistics(&mut self) {
        self.origin = self.now;
        self.warm = true;
        for a in &mut self.acc {
            a.reset(self.now);
        }
        self.totals = Totals { wip_last: self.now, ..Default::default() };
    }

    fn drain(&mut self) {
        while let Some(w) = self.work.pop_front() {
            match w {
                Work::ReleaseQueue(q) => self.release_queue(q),
                Work::Room(n) => self.fill_room(n),
                Work::Grant => self.grant_resources(),
            }
        }
    }

    #[inline]
    fn add(&mut self, node: u32, c: C, delta: i32) {
        let a = &mut self.acc[node as usize];
        a.touch(self.now, self.origin);
        let v = &mut a.count[c as usize];
        *v = v.wrapping_add_signed(delta);
        if matches!(c, C::Waiting) {
            a.max_waiting = a.max_waiting.max(a.count[C::Waiting as usize]);
        }
    }

    // ---------------------------------------------------------------- arrivals

    fn schedule_arrival(&mut self, node: u32) {
        let m = self.m.clone();
        let CKind::Source(s) = &m.nodes[node as usize].kind else { return };
        let rt = &mut self.nodes[node as usize];
        if rt.tally >= s.limit {
            return;
        }
        let delay = match &s.arrival {
            CArrival::Renewal(d) => d.sample(&mut rt.main),
            CArrival::Nhpp { rates, max } => {
                if *max <= 0.0 {
                    return;
                }
                // Lewis-Shedler thinning: candidates at the maximum rate are
                // accepted with probability rate(t) / max.
                let mut t = self.now;
                loop {
                    t += rt.main.exp(1.0 / max);
                    if rt.main.u01() * max <= rates[slot(m.week_offset + t)] {
                        break t - self.now;
                    }
                }
            }
        };
        self.schedule(delay, Ev::Arrival { node });
    }

    fn on_arrival(&mut self, node: u32) {
        let m = self.m.clone();
        let CKind::Source(s) = &m.nodes[node as usize].kind else { return };
        for _ in 0..s.batch {
            if self.nodes[node as usize].tally >= s.limit {
                break;
            }
            let rt = &mut self.nodes[node as usize];
            rt.tally += 1;
            let u = rt.aux.u01();
            let class = s.classes.iter().find(|c| u <= c.cum_weight).unwrap_or(&s.classes[s.classes.len() - 1]);
            let attrs = class
                .attrs
                .iter()
                .map(|(k, v)| {
                    let v = match v {
                        CAttr::Const(c) => *c,
                        CAttr::Sampled(d) => AttrVal::Num(d.sample(&mut rt.aux)),
                    };
                    (*k, v)
                })
                .collect();
            let arrival = rt.tally;
            self.next_id = self.next_id.wrapping_add(1);
            let ent = self.ents.insert(Entity {
                id: self.next_id,
                key: entity_key(self.master.0, self.master.1, m.nodes[node as usize].key, arrival),
                created_at: self.now,
                value_added_time: 0.0,
                wait_time: 0.0,
                mark: self.now,
                presampled: (NONE, 0.0),
                queue_key: (OrderedFloat(0.0), 0),
                priority: class.priority,
                category: class.category,
                stamp: 0,
                route_pos: NONE,
                last_node: node,
                visits: SmallVec::new(),
                attrs,
            }) as u32;
            self.totals.arrivals += 1;
            self.acc[node as usize].arrivals += 1;
            self.send_from_source(node, ent);
            self.drain();
        }
        self.schedule_arrival(node);
    }

    fn send_from_source(&mut self, node: u32, ent: u32) {
        let t = self.route(ent, node);
        if t == NONE {
            self.abandon(ent, node);
        } else if self.can_accept(t) {
            self.deliver(ent, t);
        } else if matches!(self.m.nodes[t as usize].kind, CKind::Server(_)) {
            // A station without buffer rejects arrivals when full (loss system).
            self.acc[t as usize].balked += 1;
            self.abandon(ent, t);
        } else {
            self.ents[ent as usize].mark = self.now;
            self.add(node, C::Waiting, 1);
            self.add(node, C::Wip, 1);
            self.waiting_total += 1;
            self.add(t, C::BlockedOnMe, 1);
            self.nodes[t as usize].waiters.push_back(Waiter { node, ch: NONE, ent, flexible: self.flexible });
        }
    }

    // ----------------------------------------------------------------- routing

    /// Decides the next physical node of an entity leaving `from`.
    ///
    /// Random and rule-based decisions are taken once and remembered while the
    /// entity is blocked; decisions that depend on the state of the network are
    /// evaluated again on every attempt.
    fn route(&mut self, ent: u32, from: u32) -> u32 {
        let m = self.m.clone();
        let mut pos = self.ents[ent as usize].route_pos;
        let mut fixed = true;
        if pos == NONE {
            let out = m.out(from);
            pos = match out.len() {
                0 => return NONE,
                1 => m.edges[out[0] as usize].to,
                _ if matches!(m.nodes[from as usize].kind, CKind::Queue(_)) => {
                    // A queue with several outputs feeds the first free one.
                    fixed = false;
                    for e in out {
                        let t = self.route_through(ent, m.edges[*e as usize].to, false);
                        if t != NONE && self.can_accept(t) {
                            return t;
                        }
                    }
                    m.edges[out[0] as usize].to
                }
                _ => m.edges[self.pick_weighted(ent, from) as usize].to,
            };
        }
        self.route_through(ent, pos, fixed)
    }

    fn route_through(&mut self, ent: u32, mut pos: u32, mut fixed: bool) -> u32 {
        let m = self.m.clone();
        self.probe = (ent, SmallVec::new());
        // Bounded: validation rejects loops made only of routers.
        loop {
            self.flexible = !fixed;
            if fixed {
                self.ents[ent as usize].route_pos = pos;
            }
            let CKind::Router { rule, threshold } = &m.nodes[pos as usize].kind else { return pos };
            let out = m.out(pos);
            if out.is_empty() {
                return NONE;
            }
            let edge = match rule {
                RoutingRule::Probabilistic => self.pick_weighted(ent, pos),
                RoutingRule::RoundRobin => out[self.nodes[pos as usize].tally as usize % out.len()],
                RoutingRule::Conditional => {
                    let e = &self.ents[ent as usize];
                    let hit = out.iter().find(|i| {
                        let c = &m.edges[**i as usize];
                        !c.clauses.is_empty() && matches(c, e)
                    });
                    let default = || out.iter().find(|i| m.edges[**i as usize].clauses.is_empty());
                    *hit.or_else(default).unwrap_or(&out[out.len() - 1])
                }
                RoutingRule::JoinShortestQueue => {
                    fixed = false;
                    let mut best = (i64::MAX, out[0]);
                    for e in out {
                        let load = self.load(m.edges[*e as usize].to);
                        if load < best.0 {
                            best = (load, *e);
                        }
                    }
                    best.1
                }
                RoutingRule::Overflow => {
                    fixed = false;
                    let limit = i64::from(*threshold);
                    *out.iter()
                        .find(|e| {
                            let t = m.edges[**e as usize].to;
                            self.has_room(t) && (*threshold == NONE || self.waiting_at(t) < limit)
                        })
                        .unwrap_or(&out[out.len() - 1])
                }
            };
            // A tentative path only counts if the entity finally takes it.
            if fixed {
                self.crossed(ent, pos);
            } else {
                self.probe.1.push(pos);
            }
            pos = m.edges[edge as usize].to;
        }
    }

    /// Records that an entity went through a router.
    fn crossed(&mut self, ent: u32, router: u32) {
        let m = &self.m;
        if matches!(m.nodes[router as usize].kind, CKind::Router { rule: RoutingRule::RoundRobin, .. }) {
            let turns = m.out(router).len() as u32;
            let rt = &mut self.nodes[router as usize];
            rt.tally = (rt.tally + 1) % turns;
        }
        self.visit(ent, router);
    }

    /// Counts a visit to a node that the entity may see again.
    #[inline]
    fn visit(&mut self, ent: u32, node: u32) {
        if self.m.nodes[node as usize].cyclic {
            let v = &mut self.ents[ent as usize].visits;
            match v.iter_mut().find(|x| x.0 == node) {
                Some(x) => x.1 += 1,
                None => v.push((node, 1)),
            }
        }
    }
    #[inline]
    fn visits(&self, ent: u32, node: u32) -> u32 {
        self.ents[ent as usize].visits.iter().find(|x| x.0 == node).map_or(0, |x| x.1)
    }
    /// Random generator of an entity at a node, `ahead` visits from now.
    #[inline]
    fn draw(&self, ent: u32, node: u32, ahead: u32, what: Draw) -> Stream {
        Stream::draw(self.ents[ent as usize].key, self.m.nodes[node as usize].key, self.visits(ent, node) + ahead, what)
    }

    fn pick_weighted(&mut self, ent: u32, node: u32) -> u32 {
        let m = &self.m;
        let out = m.out(node);
        if out.len() == 1 {
            return out[0];
        }
        let total: f64 = out.iter().map(|e| m.edges[*e as usize].weight).sum();
        let mut u = self.draw(ent, node, 0, Draw::Route).u01() * total;
        for e in out {
            u -= m.edges[*e as usize].weight;
            if u <= 0.0 {
                return *e;
            }
        }
        out[out.len() - 1]
    }

    /// Entities ahead of a newcomer minus the open channels that will serve
    /// them. Closed destinations are the last choice.
    fn load(&self, t: u32) -> i64 {
        const CLOSED: i64 = 1 << 40;
        let station = |s: u32| {
            let a = &self.acc[s as usize];
            (i64::from(a.get(C::Wip)), i64::from(self.nodes[s as usize].target_open))
        };
        match &self.m.nodes[t as usize].kind {
            CKind::Queue(_) => {
                let (mut busy, mut open, mut servers) = (0, 0, 0);
                for e in self.m.out(t) {
                    let s = self.m.edges[*e as usize].to;
                    if matches!(self.m.nodes[s as usize].kind, CKind::Server(_)) {
                        let (b, o) = station(s);
                        busy += b;
                        open += o;
                        servers += 1;
                    }
                }
                let waiting = self.waiting_at(t) + self.nodes[t as usize].waiters.len() as i64;
                let closed = if servers > 0 && open == 0 { CLOSED } else { 0 };
                let full = if self.has_room(t) { 0 } else { CLOSED / 2 };
                waiting + busy - open + closed + full
            }
            CKind::Server(_) => {
                let (b, o) = station(t);
                b - o + self.nodes[t as usize].waiters.len() as i64 + if o == 0 { CLOSED } else { 0 }
            }
            CKind::Router { .. } => {
                self.m.out(t).iter().map(|e| self.load(self.m.edges[*e as usize].to)).min().unwrap_or(CLOSED)
            }
            _ => 0,
        }
    }

    fn waiting_at(&self, t: u32) -> i64 {
        i64::from(self.acc[t as usize].get(C::Waiting))
    }

    /// Physical room for one more entity.
    fn has_room(&self, t: u32) -> bool {
        match &self.m.nodes[t as usize].kind {
            CKind::Queue(q) => (self.nodes[t as usize].queue.len() as u32) < q.capacity,
            CKind::Server(_) => self.nodes[t as usize].channels.iter().any(Channel::free),
            CKind::Router { .. } => self.m.out(t).iter().any(|e| self.has_room(self.m.edges[*e as usize].to)),
            _ => true,
        }
    }

    /// Whether an entity can be handed over now. A full balking queue accepts
    /// the hand-over and rejects the entity itself.
    fn can_accept(&self, t: u32) -> bool {
        matches!(&self.m.nodes[t as usize].kind, CKind::Queue(q) if !q.blocking) || self.has_room(t)
    }

    // ---------------------------------------------------------------- delivery

    /// Records the arrival of an entity at a node.
    fn arrive(&mut self, ent: u32, t: u32) {
        if self.probe.0 == ent {
            for r in std::mem::take(&mut self.probe.1) {
                self.crossed(ent, r);
            }
        }
        self.visit(ent, t);
        {
            let e = &mut self.ents[ent as usize];
            e.route_pos = NONE;
            let from = std::mem::replace(&mut e.last_node, t);
            if self.moves.len() < self.move_cap {
                self.moves.push(Move { entity: e.id, from, to: t, category: e.category, priority: e.priority });
            }
        }
        self.acc[t as usize].arrivals += 1;
    }

    fn deliver(&mut self, ent: u32, t: u32) {
        let m = self.m.clone();
        self.arrive(ent, t);
        match &m.nodes[t as usize].kind {
            CKind::Queue(q) => {
                if self.has_room(t) {
                    self.enqueue(ent, t, q);
                } else {
                    self.acc[t as usize].balked += 1;
                    self.divert(ent, t, q.divert);
                }
            }
            CKind::Server(_) => self.occupy(ent, t),
            CKind::Sink { sla, completes } => self.complete(ent, t, *sla, *completes),
            _ => {}
        }
    }

    /// Sends a rejected entity to its alternative, if that one has room.
    fn divert(&mut self, ent: u32, from: u32, to: u32) {
        if to != NONE {
            self.ents[ent as usize].route_pos = to;
            let t = self.route(ent, from);
            if t != NONE && t != from && self.has_room(t) {
                self.deliver(ent, t);
                return;
            }
        }
        self.abandon(ent, from);
    }

    fn abandon(&mut self, ent: u32, node: u32) {
        self.totals.abandoned += 1;
        self.acc[node as usize].lost += 1;
        self.ents.remove(ent as usize);
    }

    fn complete(&mut self, ent: u32, t: u32, sla: f64, completes: bool) {
        self.acc[t as usize].served += 1;
        if completes {
            let e = &self.ents[ent as usize];
            let lead = self.now - e.created_at;
            let (wait, value) = (e.wait_time, e.value_added_time);
            let tot = &mut self.totals;
            tot.completed += 1;
            tot.lead_sum += lead;
            tot.wait_sum += wait;
            tot.value_sum += value;
            tot.lead.push(lead);
            tot.wait.push(wait);
            let a = &mut self.acc[t as usize];
            a.completed += 1;
            if sla.is_finite() {
                tot.sla_measured += 1;
                if lead <= sla {
                    tot.sla_ok += 1;
                } else {
                    a.sla_late += 1;
                }
            }
            let now = self.now;
            if let Some(s) = &mut self.series {
                let b = s.bucket(now);
                s.done[b] += 1;
                s.wait_sum[b] += wait as f32;
            }
        } else {
            self.totals.other_exits += 1;
        }
        self.ents.remove(ent as usize);
    }

    // ------------------------------------------------------------------ queues

    fn enqueue(&mut self, ent: u32, t: u32, q: &CQueue) {
        let m = self.m.clone();
        self.seq += 1;
        let order = self.seq;
        let key = match q.discipline {
            Discipline::Fifo => (OrderedFloat(0.0), order),
            Discipline::Lifo => (OrderedFloat(0.0), u64::MAX - order),
            Discipline::Priority => (OrderedFloat(-f64::from(self.ents[ent as usize].priority)), order),
            Discipline::Spt => {
                let time = if let CKind::Server(s) = m.nodes.get(q.spt_server as usize).map_or(&CKind::Pool, |n| &n.kind) {
                    let cat = self.ents[ent as usize].category;
                    let v = s.service_for(cat).sample(&mut self.draw(ent, q.spt_server, u32::from(m.nodes[q.spt_server as usize].cyclic), Draw::Service));
                    self.ents[ent as usize].presampled = (q.spt_server, v);
                    v
                } else {
                    0.0
                };
                (OrderedFloat(time), order)
            }
        };
        let e = &mut self.ents[ent as usize];
        e.mark = self.now;
        e.queue_key = key;
        // Identifies this visit; zero means "not waiting".
        e.stamp = (order as u32).max(1);
        let stamp = e.stamp;
        self.nodes[t as usize].queue.insert((key, ent));
        self.add(t, C::Waiting, 1);
        self.add(t, C::Wip, 1);
        self.waiting_total += 1;
        self.release_queue(t);
        // Only entities that really wait need an impatience timer.
        if let Some(p) = &q.patience {
            if self.ents.get(ent as usize).is_some_and(|e| e.stamp == stamp) {
                let limit = p.sample(&mut self.draw(ent, t, 0, Draw::Patience));
                self.schedule(limit, Ev::Renege { ent, stamp });
            }
        }
    }

    /// Takes an entity out of its queue and settles its waiting time.
    fn dequeue(&mut self, ent: u32, q: u32) {
        let now = self.now;
        let e = &mut self.ents[ent as usize];
        e.stamp = 0;
        e.wait_time += now - e.mark;
        let key = e.queue_key;
        self.nodes[q as usize].queue.remove(&(key, ent));
        self.add(q, C::Waiting, -1);
        self.add(q, C::Wip, -1);
        self.waiting_total -= 1;
        self.work.push_back(Work::Room(q));
    }

    /// Releases entities from the head of a queue while they can move on.
    fn release_queue(&mut self, q: u32) {
        while self.release_one(q) {}
    }

    fn release_one(&mut self, q: u32) -> bool {
        let Some(&(_, ent)) = self.nodes[q as usize].queue.first() else { return false };
        let t = self.route(ent, q);
        if t == NONE || t == q || !self.can_accept(t) {
            return false;
        }
        let waited = self.now - self.ents[ent as usize].mark;
        let a = &mut self.acc[q as usize];
        a.wait_sum += waited;
        a.wait_count += 1;
        a.served += 1;
        self.dequeue(ent, q);
        self.deliver(ent, t);
        true
    }

    fn on_renege(&mut self, ent: u32) {
        let q = self.ents[ent as usize].last_node;
        let CKind::Queue(c) = &self.m.nodes[q as usize].kind else { return };
        let to = c.renege_to;
        self.dequeue(ent, q);
        self.work.push_back(Work::ReleaseQueue(q));
        self.acc[q as usize].reneged += 1;
        self.ents[ent as usize].route_pos = NONE;
        self.divert(ent, q, to);
    }

    /// Room appeared in a node: admit blocked holders first, then the queues
    /// that feed it, choosing the most urgent head among them.
    fn fill_room(&mut self, node: u32) {
        while self.has_room(node) {
            let Some(w) = self.nodes[node as usize].waiters.pop_front() else { break };
            // A decision that depends on the state is taken again.
            let now = if w.flexible { self.route(w.ent, w.node) } else { node };
            self.admit(w, node, if now != NONE && self.has_room(now) { now } else { node });
        }
        let m = self.m.clone();
        // Holders blocked by an alternative of this node can come here instead.
        for s in m.siblings(node) {
            let mut i = 0;
            while self.has_room(node) && i < self.nodes[*s as usize].waiters.len() {
                let w = self.nodes[*s as usize].waiters[i];
                if w.flexible && self.route(w.ent, w.node) == node {
                    self.nodes[*s as usize].waiters.remove(i);
                    self.admit(w, *s, node);
                } else {
                    i += 1;
                }
            }
        }
        let feeders = m.feeders(node);
        if feeders.is_empty() {
            return;
        }
        let mut skip: SmallVec<[u32; 4]> = SmallVec::new();
        while self.has_room(node) {
            let best = feeders
                .iter()
                .filter(|q| !skip.contains(q))
                .filter_map(|q| {
                    let head = self.nodes[*q as usize].queue.first()?.1;
                    let e = &self.ents[head as usize];
                    Some((Reverse(e.priority), OrderedFloat(e.mark), *q))
                })
                .min();
            let Some((_, _, q)) = best else { break };
            if self.release_one(q) {
                // The next head may be bound for another free destination.
                self.work.push_back(Work::ReleaseQueue(q));
            } else {
                skip.push(q);
            }
        }
    }

    /// Moves an entity held outside `asked` into `node`.
    fn admit(&mut self, w: Waiter, asked: u32, node: u32) {
        self.add(asked, C::BlockedOnMe, -1);
        let now = self.now;
        let e = &mut self.ents[w.ent as usize];
        e.wait_time += now - e.mark;
        if w.ch == NONE {
            self.add(w.node, C::Waiting, -1);
            self.add(w.node, C::Wip, -1);
            self.waiting_total -= 1;
        } else {
            self.vacate(w.node, w.ch);
        }
        self.deliver(w.ent, node);
    }

    // ---------------------------------------------------------------- stations

    fn occupy(&mut self, ent: u32, s: u32) {
        let m = self.m.clone();
        let CKind::Server(cfg) = &m.nodes[s as usize].kind else { return };
        let Some(ch) = self.nodes[s as usize].channels.iter().position(Channel::free) else { return };
        self.ents[ent as usize].mark = self.now;
        self.add(s, C::Wip, 1);
        let c = &mut self.nodes[s as usize].channels[ch];
        c.ent = ent;
        self.seat(s, ch as u32, cfg);
    }

    /// Prepares the service of the entity that a channel already has.
    fn seat(&mut self, s: u32, ch: u32, cfg: &CServer) {
        if cfg.needs.is_empty() {
            self.begin(s, ch);
        } else {
            let c = &mut self.nodes[s as usize].channels[ch as usize];
            c.phase = Phase::WaitResource;
            c.resume = Phase::Idle;
            self.request(s, ch);
        }
    }

    fn request(&mut self, s: u32, ch: u32) {
        let m = self.m.clone();
        let CKind::Server(cfg) = &m.nodes[s as usize].kind else { return };
        self.seq += 1;
        let c = &self.nodes[s as usize].channels[ch as usize];
        let prio = self.ents[c.ent as usize].priority;
        self.requests.insert((Reverse(cfg.resource_priority), Reverse(prio), self.seq, s, ch));
        for (p, _) in &cfg.needs {
            self.add(*p, C::Waiting, 1);
            self.acc[*p as usize].arrivals += 1;
        }
        self.reclass(s, ch);
        self.work.push_back(Work::Grant);
    }

    /// Serves pending requests by priority. A request takes all its units at
    /// once (no deadlocks) and reserves the pools it is missing, so that large
    /// requests are not starved by small ones behind them.
    fn grant_resources(&mut self) {
        if self.requests.is_empty() {
            return;
        }
        let m = self.m.clone();
        let mut short: SmallVec<[u32; 4]> = SmallVec::new();
        let mut granted: SmallVec<[Request; 4]> = SmallVec::new();
        for r in &self.requests {
            let CKind::Server(cfg) = &m.nodes[r.3 as usize].kind else { continue };
            let mut ok = true;
            for (p, units) in &cfg.needs {
                let rt = &self.nodes[*p as usize];
                if rt.tally + units > rt.target_open || short.contains(p) {
                    ok = false;
                    // Nothing is reserved for what the current shift cannot meet.
                    if *units <= rt.target_open {
                        short.push(*p);
                    }
                }
            }
            if ok {
                for (p, units) in &cfg.needs {
                    self.nodes[*p as usize].tally += units;
                }
                // Units come from the open ones: the counter does not change.
                granted.push(*r);
            }
        }
        for r in granted {
            self.requests.remove(&r);
            let (s, ch) = (r.3, r.4);
            let CKind::Server(cfg) = &m.nodes[s as usize].kind else { continue };
            let ent = self.nodes[s as usize].channels[ch as usize].ent;
            let waited = self.now - self.ents[ent as usize].mark;
            self.ents[ent as usize].wait_time += waited;
            for (p, units) in &cfg.needs {
                self.add(*p, C::Waiting, -1);
                self.add(*p, C::Busy, *units as i32);
                let a = &mut self.acc[*p as usize];
                a.wait_sum += waited;
                a.wait_count += 1;
                a.served += 1;
            }
            let c = &mut self.nodes[s as usize].channels[ch as usize];
            c.holds = true;
            if c.resume == Phase::Idle {
                self.begin(s, ch);
            } else {
                c.phase = c.resume;
                self.resume(s, ch);
            }
        }
    }

    fn release_resources(&mut self, s: u32, ch: u32) {
        if !std::mem::replace(&mut self.nodes[s as usize].channels[ch as usize].holds, false) {
            return;
        }
        let m = self.m.clone();
        if let CKind::Server(cfg) = &m.nodes[s as usize].kind {
            for (p, units) in &cfg.needs {
                self.nodes[*p as usize].tally -= units;
                self.add(*p, C::Busy, -(*units as i32));
                self.sync_pool(*p);
            }
            self.work.push_back(Work::Grant);
        }
    }

    /// Starts setup or service for the entity seated in a channel.
    fn begin(&mut self, s: u32, ch: u32) {
        let m = self.m.clone();
        let CKind::Server(cfg) = &m.nodes[s as usize].kind else { return };
        let ent = self.nodes[s as usize].channels[ch as usize].ent;
        let mut draw = self.draw(ent, s, 0, Draw::Setup);
        let c = &mut self.nodes[s as usize].channels[ch as usize];
        let cat = u32::from(self.ents[ent as usize].category);
        if let Some(d) = &cfg.setup {
            if c.last_category != NONE && c.last_category != cat {
                c.phase = Phase::Setup;
                c.last_category = cat;
                c.remaining = d.sample(&mut draw);
                self.resume(s, ch);
                return;
            }
        }
        c.last_category = cat;
        self.begin_service(s, ch, cfg);
    }

    fn begin_service(&mut self, s: u32, ch: u32, cfg: &CServer) {
        let ent = self.nodes[s as usize].channels[ch as usize].ent;
        let mut draw = self.draw(ent, s, 0, Draw::Service);
        let c = &mut self.nodes[s as usize].channels[ch as usize];
        let e = &mut self.ents[ent as usize];
        let time = if e.presampled.0 == s { e.presampled.1 } else { cfg.service_for(e.category).sample(&mut draw) };
        e.presampled = (NONE, 0.0);
        c.phase = Phase::Service;
        c.remaining = time;
        c.service_total = time;
        self.resume(s, ch);
    }

    /// Runs the current phase if the channel is open and working.
    fn resume(&mut self, s: u32, ch: u32) {
        let now = self.now;
        let c = &mut self.nodes[s as usize].channels[ch as usize];
        if c.on && !c.down && !c.running && matches!(c.phase, Phase::Setup | Phase::Service) {
            c.running = true;
            c.gen = c.gen.wrapping_add(1);
            c.ends_at = now + c.remaining;
            let (gen, delay) = (c.gen, c.remaining);
            self.schedule(delay, Ev::Done { node: s, ch, gen });
        }
        self.reclass(s, ch);
    }

    fn pause(&mut self, s: u32, ch: u32) {
        let now = self.now;
        let c = &mut self.nodes[s as usize].channels[ch as usize];
        if c.running {
            c.running = false;
            c.gen = c.gen.wrapping_add(1);
            c.remaining = (c.ends_at - now).max(0.0);
        }
        self.reclass(s, ch);
    }

    fn on_done(&mut self, s: u32, ch: u32) {
        let m = self.m.clone();
        let CKind::Server(cfg) = &m.nodes[s as usize].kind else { return };
        let c = &mut self.nodes[s as usize].channels[ch as usize];
        c.running = false;
        if c.phase == Phase::Setup {
            self.begin_service(s, ch, cfg);
            return;
        }
        let ent = c.ent;
        self.ents[ent as usize].value_added_time += c.service_total;
        self.acc[s as usize].served += 1;
        self.release_resources(s, ch);
        let t = self.route(ent, s);
        if t == NONE {
            self.vacate(s, ch);
            self.abandon(ent, s);
        } else if t == s && !self.has_room(s) {
            // An entity that repeats at the same station keeps its channel.
            self.arrive(ent, s);
            self.ents[ent as usize].mark = self.now;
            self.seat(s, ch, cfg);
        } else if self.can_accept(t) {
            self.vacate(s, ch);
            self.deliver(ent, t);
        } else {
            // Blocking after service: the channel keeps the finished entity.
            self.ents[ent as usize].mark = self.now;
            let c = &mut self.nodes[s as usize].channels[ch as usize];
            c.phase = Phase::Blocked;
            c.waits_for = t;
            self.reclass(s, ch);
            self.add(t, C::BlockedOnMe, 1);
            self.nodes[t as usize].waiters.push_back(Waiter { node: s, ch, ent, flexible: self.flexible });
            self.suspect = true;
        }
    }

    /// Empties a channel and offers it to whoever is waiting.
    fn vacate(&mut self, s: u32, ch: u32) {
        self.add(s, C::Wip, -1);
        let c = &mut self.nodes[s as usize].channels[ch as usize];
        c.ent = NONE;
        c.phase = Phase::Idle;
        self.reclass(s, ch);
        self.settle_idle(s, ch);
    }

    /// An idle channel closes if the shift asks for it, or looks for work.
    fn settle_idle(&mut self, s: u32, ch: u32) {
        let rt = &mut self.nodes[s as usize];
        let c = &mut rt.channels[ch as usize];
        if c.on && rt.open > rt.target_open {
            c.on = false;
            rt.open -= 1;
            self.add(s, C::Open, -1);
            self.reclass(s, ch);
        } else if c.free() {
            self.work.push_back(Work::Room(s));
        }
    }

    /// Keeps the time-integrated channel counters in step with its state.
    fn reclass(&mut self, s: u32, ch: u32) {
        let c = &mut self.nodes[s as usize].channels[ch as usize];
        let class = if !c.on {
            NO_CLASS
        } else if c.down && c.phase != Phase::Blocked {
            C::Down as u8
        } else {
            match c.phase {
                Phase::Idle => NO_CLASS,
                Phase::WaitResource => C::WaitResource as u8,
                Phase::Setup => C::Setup as u8,
                Phase::Service => C::Busy as u8,
                Phase::Blocked => C::Blocked as u8,
            }
        };
        let old = std::mem::replace(&mut c.class, class);
        if old != class {
            let a = &mut self.acc[s as usize];
            a.touch(self.now, self.origin);
            if old != NO_CLASS {
                a.count[old as usize] -= 1;
            }
            if class != NO_CLASS {
                a.count[class as usize] += 1;
            }
        }
    }

    // ------------------------------------------------------ shifts and failures

    fn schedule_shift(&mut self, node: u32) {
        let m = self.m.clone();
        let Capacity::Weekly(v) = &m.nodes[node as usize].capacity else { return };
        let week_time = m.week_offset + self.now;
        let first = slot(week_time);
        if let Some(k) = (1..=SLOTS).find(|k| v[(first + k) % SLOTS] != v[first]) {
            let hour = ((week_time + 1e-6) / HOUR).floor();
            let at = (hour + k as f64) * HOUR - m.week_offset;
            self.schedule((at - self.now).max(0.0), Ev::Shift { node });
        }
    }

    fn apply_capacity(&mut self, node: u32, cap: u32) {
        let m = self.m.clone();
        self.nodes[node as usize].target_open = cap;
        let CKind::Server(cfg) = &m.nodes[node as usize].kind else {
            self.sync_pool(node);
            self.work.push_back(Work::Grant);
            return;
        };
        let n = self.nodes[node as usize].channels.len();
        if self.nodes[node as usize].open < cap {
            // Channels with a suspended service reopen first.
            for suspended in [true, false] {
                for ch in 0..n {
                    let rt = &mut self.nodes[node as usize];
                    if rt.open >= cap {
                        break;
                    }
                    let c = &mut rt.channels[ch];
                    if !c.on && (c.ent != NONE) == suspended {
                        c.on = true;
                        rt.open += 1;
                        self.add(node, C::Open, 1);
                        self.reopen(node, ch as u32, cfg);
                    }
                }
            }
        } else {
            for ch in (0..n).rev() {
                if self.nodes[node as usize].channels[ch].ent == NONE {
                    self.close_if_needed(node, ch as u32);
                }
            }
            if cfg.preempt {
                for ch in (0..n).rev() {
                    self.close_if_needed(node, ch as u32);
                }
            }
        }
    }

    /// Units in use when a shift ends stay open until they are returned.
    fn sync_pool(&mut self, p: u32) {
        let rt = &self.nodes[p as usize];
        let open = rt.target_open.max(rt.tally);
        let old = self.acc[p as usize].get(C::Open);
        if open != old {
            self.add(p, C::Open, open as i32 - old as i32);
        }
    }

    fn close_if_needed(&mut self, s: u32, ch: u32) {
        let rt = &mut self.nodes[s as usize];
        let c = &mut rt.channels[ch as usize];
        if !c.on || rt.open <= rt.target_open {
            return;
        }
        c.on = false;
        rt.open -= 1;
        self.add(s, C::Open, -1);
        let c = &mut self.nodes[s as usize].channels[ch as usize];
        if c.phase == Phase::WaitResource {
            self.cancel_request(s, ch);
        } else if c.holds {
            c.resume = c.phase;
            self.pause(s, ch);
            self.release_resources(s, ch);
        }
        self.pause(s, ch);
        let ent = self.nodes[s as usize].channels[ch as usize].ent;
        if ent != NONE && self.nodes[s as usize].channels[ch as usize].phase != Phase::Blocked {
            self.ents[ent as usize].mark = self.now;
        }
    }

    fn cancel_request(&mut self, s: u32, ch: u32) {
        let m = self.m.clone();
        let CKind::Server(cfg) = &m.nodes[s as usize].kind else { return };
        let found = self.requests.iter().find(|r| r.3 == s && r.4 == ch).copied();
        if let Some(r) = found {
            self.requests.remove(&r);
            for (p, _) in &cfg.needs {
                self.add(*p, C::Waiting, -1);
            }
            let ent = self.nodes[s as usize].channels[ch as usize].ent;
            let now = self.now;
            let e = &mut self.ents[ent as usize];
            e.wait_time += now - e.mark;
            e.mark = now;
            self.work.push_back(Work::Grant);
        }
    }

    /// Continues what a channel was doing before its shift ended.
    fn reopen(&mut self, s: u32, ch: u32, cfg: &CServer) {
        let c = &mut self.nodes[s as usize].channels[ch as usize];
        if c.ent == NONE {
            self.settle_idle(s, ch);
            return;
        }
        if c.phase == Phase::Blocked {
            self.reclass(s, ch);
            return;
        }
        // The time spent outside the shift counts as waiting.
        let now = self.now;
        let e = &mut self.ents[c.ent as usize];
        e.wait_time += now - e.mark;
        e.mark = now;
        if c.phase == Phase::WaitResource {
            self.request(s, ch);
        } else if !cfg.needs.is_empty() {
            c.resume = c.phase;
            c.phase = Phase::WaitResource;
            self.request(s, ch);
        } else {
            self.resume(s, ch);
        }
    }

    fn on_fail(&mut self, s: u32, ch: u32) {
        let m = self.m.clone();
        let CKind::Server(CServer { failures: Some((mtbf, mttr)), .. }) = &m.nodes[s as usize].kind else { return };
        let c = &mut self.nodes[s as usize].channels[ch as usize];
        if !c.on {
            // Closed channels do not wear out: try again later.
            let t = mtbf.sample(&mut c.chaos);
            self.schedule(t, Ev::Fail { node: s, ch });
            return;
        }
        c.down = true;
        let t = mttr.sample(&mut c.chaos);
        self.pause(s, ch);
        self.schedule(t, Ev::Repair { node: s, ch });
    }

    fn on_repair(&mut self, s: u32, ch: u32) {
        let m = self.m.clone();
        let CKind::Server(CServer { failures: Some((mtbf, _)), .. }) = &m.nodes[s as usize].kind else { return };
        let c = &mut self.nodes[s as usize].channels[ch as usize];
        c.down = false;
        let idle = c.ent == NONE;
        let t = mtbf.sample(&mut c.chaos);
        self.schedule(t, Ev::Fail { node: s, ch });
        self.resume(s, ch);
        if idle {
            self.settle_idle(s, ch);
        }
    }
}

impl Channel {
    fn closed(chaos: Stream) -> Self {
        Channel {
            ent: NONE,
            phase: Phase::Idle,
            resume: Phase::Idle,
            on: false,
            down: false,
            running: false,
            holds: false,
            gen: 0,
            class: NO_CLASS,
            last_category: NONE,
            remaining: 0.0,
            ends_at: 0.0,
            service_total: 0.0,
            waits_for: NONE,
            chaos,
        }
    }
    #[inline]
    fn free(&self) -> bool {
        self.on && !self.down && self.ent == NONE
    }
}

fn matches(edge: &CEdge, e: &Entity) -> bool {
    let test = |c: &CClause| {
        let actual = match c.field {
            CField::Category => Some(AttrVal::Sym(u32::from(e.category))),
            CField::Priority => Some(AttrVal::Num(f64::from(e.priority))),
            CField::Attr(k) => e.attrs.iter().find(|a| a.0 == k).map(|a| a.1),
        };
        match (actual, c.value) {
            (Some(AttrVal::Num(a)), AttrVal::Num(b)) => c.op.test(a.partial_cmp(&b)),
            (Some(AttrVal::Sym(a)), AttrVal::Sym(b)) => match c.op {
                CompareOp::Eq => a == b,
                CompareOp::Ne => a != b,
                _ => false,
            },
            // A missing attribute, or one of another type, is only "different".
            _ => c.op == CompareOp::Ne,
        }
    };
    if edge.any {
        edge.clauses.iter().any(test)
    } else {
        edge.clauses.iter().all(test)
    }
}
