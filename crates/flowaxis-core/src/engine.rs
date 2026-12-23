//! Discrete-event engine: event calendar, entity arena and node behaviour.
//!
//! The engine only stores the present: live entities sit in a slab whose slots
//! are recycled as soon as an entity leaves, and statistics are accumulated as
//! time integrals. Memory therefore depends on the work in progress and never
//! on the number of simulated events.

use crate::compile::*;
use crate::model::{CompareOp, Discipline, RoutingRule, HOUR, SLOTS};
use crate::rng::{entity_key, Draw, Lane, Stream};
use crate::special::norm_ppf;
use crate::stats::Sketch;
use ordered_float::OrderedFloat;
use slab::Slab;
use smallvec::SmallVec;
use std::cmp::{Ordering, Reverse};
use std::collections::{BTreeSet, BinaryHeap, VecDeque};
use std::sync::Arc;

mod audit;
mod blocks;
mod follow;
pub use follow::{Doing, Followed, Trail};
mod deadlock;

/// Entities alive at which a run is declared unstable and stopped.
pub const MAX_ALIVE: usize = 2_000_000;
/// Time without arrivals after which a source is given up: the calendar repeats
/// after 28 years.
const ENDLESS: f64 = 28.0 * 366.0 * 24.0 * HOUR;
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
    /// End of the patience in a queue, or of the time to complete a group.
    Renege { ent: u32, stamp: u32 },
    WarmupEnd,
    /// End of a delay.
    Due { node: u32, ent: u32 },
    /// Time to prepare the appointments of one more hour.
    Plan { node: u32 },
}

/// Entry of the future event list. `(time, seq)` is a strict total order, which
/// makes every run reproducible bit by bit.
#[derive(Debug, Clone, Copy)]
struct ScheduledEvent {
    time: f64,
    seq: u64,
    ev: Ev,
}

impl ScheduledEvent {
    /// Instants are never negative, so that their bits keep their order.
    #[inline]
    fn key(&self) -> u128 {
        u128::from(self.time.to_bits()) << 64 | u128::from(self.seq)
    }
}
impl PartialEq for ScheduledEvent {
    fn eq(&self, other: &Self) -> bool {
        self.key() == other.key()
    }
}
impl Eq for ScheduledEvent {}
impl PartialOrd for ScheduledEvent {
    #[inline]
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}
impl Ord for ScheduledEvent {
    #[inline]
    fn cmp(&self, other: &Self) -> Ordering {
        self.key().cmp(&other.key())
    }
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
    visits: SmallVec<[(u32, u32); 4]>,
    attrs: SmallVec<[(u16, AttrVal); 2]>,
    /// Order of its arrival at the current queue.
    entered: u64,
    /// Only present in the entities that need it.
    extra: Option<Box<Extra>>,
}

/// Units taken from each pool.
type Units = SmallVec<[(u32, u32); 2]>;

/// Less common state of an entity.
#[derive(Debug, Clone, Default)]
struct Extra {
    /// Resources kept until they are released.
    held: Units,
    /// Entities grouped inside this one.
    members: Vec<u32>,
    /// Identity of the entity that this one is a copy of.
    origin: Option<u64>,
    /// Interrupted work: phase, time left and total time.
    paused: Option<(Phase, f64, f64)>,
}

impl Entity {
    fn origin(&self) -> u64 {
        self.extra.as_ref().and_then(|x| x.origin).unwrap_or(self.key)
    }
}

type QueueKey = (Time, u64);

/// Pending resource request: block priority, entity priority, order, block and
/// channel (stations) or entity (`seize`).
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
    /// Resources in use.
    holds: Units,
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
    /// Recorded arrivals used, or hours of the agenda already prepared.
    cursor: u32,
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
    /// Entities added as copies and joined to others.
    pub copies: u64,
    pub merged: u64,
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

/// Everything accumulated since the beginning, warm-up included. The change
/// between two instants gives the averages of that interval.
#[derive(Debug, Clone, Default)]
pub struct Tally {
    pub wip: f64,
    pub waiting: f64,
    pub completed: u64,
    pub wait_sum: f64,
    /// Areas of `Busy`, `Open` and `Waiting` of every node.
    pub nodes: Vec<[f64; 3]>,
}

/// Waits of completed entities by the hour of the week in which they arrived.
#[derive(Debug, Clone)]
pub struct WaitMap {
    pub sum: Box<[f64]>,
    pub count: Box<[u32]>,
}

impl Default for WaitMap {
    fn default() -> Self {
        Self { sum: vec![0.0; SLOTS].into(), count: vec![0; SLOTS].into() }
    }
}

/// Counts how many waits at some nodes stay within a limit, by the hour of the
/// week in which they started.
#[derive(Debug, Clone)]
pub struct Watch {
    pub nodes: Vec<u32>,
    pub limit: f64,
    pub within: Box<[u32]>,
    pub total: Box<[u32]>,
    pub wait_sum: Box<[f64]>,
}

impl Watch {
    pub fn new(nodes: Vec<u32>, limit: f64) -> Self {
        Self { nodes, limit, within: vec![0; SLOTS].into(), total: vec![0; SLOTS].into(), wait_sum: vec![0.0; SLOTS].into() }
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

#[derive(Debug, Clone, Default)]
pub struct EngineOptions {
    pub seed: u64,
    pub replica: u32,
    pub warmup_sec: f64,
    /// Collects the waits by hour of the week.
    pub wait_map: bool,
    pub watch: Option<Watch>,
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
    /// What was accumulated before the statistics were cleared.
    before: Tally,
    pub wait_map: Option<Box<WaitMap>>,
    pub watch: Option<Box<Watch>>,
    work: VecDeque<Work>,
    /// Requests of the stations. Those of a `seize` are in its own list.
    requests: BTreeSet<Request>,
    waiting_total: u32,
    /// Groups, which are not counted as entities.
    carriers: u32,
    /// Last connection crossed by the latest routing decision.
    via: u32,
    /// Simulation time at which statistics started.
    origin: f64,
    pub warm: bool,
    pub events: u64,
    pub unstable: bool,
    pub deadlock: Option<Deadlock>,
    /// A holder started to wait since the last check for circular waits.
    suspect: bool,
    /// Events processed when the next check is due.
    next_check: u64,
    /// Events processed without advancing the clock.
    stall: u32,
    master: (u64, u32),
    /// Routers crossed by a decision that is not final yet, and its entity.
    probe: (u32, SmallVec<[u32; 2]>),
    /// The latest routing decision may change with the state of the network.
    flexible: bool,
    moves: Vec<Move>,
    move_cap: usize,
    /// Entity followed by the live view.
    trail: Option<Box<Trail>>,
}

impl Engine {
    pub fn new(m: Arc<CompiledModel>, o: &EngineOptions) -> Self {
        let nodes: Vec<NodeRt> = m
            .nodes
            .iter()
            .zip(&m.peak)
            .map(|(n, peak)| {
                let s = |l| Stream::new(o.seed, o.replica, n.key, l);
                let channels = if matches!(n.kind, CKind::Server(_)) { *peak } else { 0 };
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
                    cursor: 0,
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
            before: Tally { nodes: vec![[0.0; 3]; count], ..Default::default() },
            wait_map: o.wait_map.then(Box::default),
            watch: o.watch.clone().map(Box::new),
            work: VecDeque::new(),
            requests: BTreeSet::new(),
            waiting_total: 0,
            carriers: 0,
            via: NONE,
            origin: 0.0,
            warm: o.warmup_sec <= 0.0,
            events: 0,
            unstable: false,
            deadlock: None,
            suspect: false,
            next_check: 0,
            stall: 0,
            master: (o.seed, o.replica),
            probe: (NONE, SmallVec::new()),
            flexible: false,
            moves: Vec::new(),
            move_cap: o.trace_moves,
            trail: None,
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
                CKind::Source(CSource { arrival: CArrival::Agenda { .. }, .. }) => self.plan(&m, i),
                CKind::Source(_) => self.schedule_arrival(&m, i),
                CKind::Server(s) => {
                    self.apply_capacity(&m, i, node.capacity.at(&m.clock, 0.0));
                    self.schedule_shift(&m, i);
                    if let Some((mtbf, _)) = &s.failures {
                        for ch in 0..self.nodes[i as usize].channels.len() as u32 {
                            let t = mtbf.sample(&mut self.nodes[i as usize].channels[ch as usize].chaos);
                            self.schedule(t, Ev::Fail { node: i, ch });
                        }
                    }
                }
                CKind::Pool | CKind::Queue(CQueue { gated: true, .. }) => {
                    self.apply_capacity(&m, i, node.capacity.at(&m.clock, 0.0));
                    self.schedule_shift(&m, i);
                }
                _ => {}
            }
        }
        self.drain(&m);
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
        self.ents.len() as u32 - self.carriers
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
    /// Category and identifier of the first entities held by a node, for
    /// drawing tokens.
    pub fn tokens(&self, node: u32, max: usize) -> Vec<(u16, u32)> {
        let rt = &self.nodes[node as usize];
        let token = |e: u32| (self.ents[e as usize].category, self.ents[e as usize].id);
        if rt.channels.is_empty() {
            return rt.queue.iter().take(max).map(|q| token(q.1)).collect();
        }
        // The same order in which the channels are drawn.
        let rank = |c: &Channel| match c.phase {
            _ if c.down => 0,
            Phase::Blocked => 1,
            Phase::WaitResource => 2,
            _ => 3,
        };
        let mut list: Vec<&Channel> = rt.channels.iter().filter(|c| c.ent != NONE).collect();
        list.sort_by_key(|c| rank(c));
        list.into_iter().take(max).map(|c| token(c.ent)).collect()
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
        let m = self.m.clone();
        self.next_event(&m, limit)
    }

    fn next_event(&mut self, m: &CompiledModel, limit: f64) -> bool {
        match self.fel.peek() {
            Some(Reverse(e)) if e.time <= limit => {}
            _ => return false,
        }
        let Some(Reverse(e)) = self.fel.pop() else { return false };
        // Zero-length services in a loop would keep the clock still forever.
        self.stall = if e.time > self.now { 0 } else { self.stall + 1 };
        self.advance(e.time);
        self.events += 1;
        self.handle(m, e.ev);
        self.drain(m);
        if self.ents.len() > MAX_ALIVE || self.stall > MAX_STALL {
            self.unstable = true;
        }
        if self.suspect && self.events >= self.next_check {
            self.check_waits();
        }
        true
    }

    /// Looks for circular waits. The effort grows with the entities inside, so
    /// with many of them it is not made at every event.
    fn check_waits(&mut self) {
        self.suspect = false;
        if self.m.deadlock_risk {
            self.next_check = self.events + self.ents.len() as u64 / 16;
            self.deadlock = self.find_deadlock();
        }
    }

    /// The run cannot continue: it is unstable or deadlocked.
    pub fn stopped(&self) -> bool {
        self.unstable || self.deadlock.is_some()
    }
    /// Entities still in the system, with their time since arrival.
    pub fn unfinished(&self) -> Unfinished {
        let (mut sum, mut max) = (0.0, 0.0f64);
        let inside = |e: &Entity| e.extra.as_ref().is_none_or(|x| x.members.is_empty());
        for (_, e) in self.ents.iter().filter(|(_, e)| inside(e)) {
            let age = self.now - e.created_at;
            sum += age;
            max = max.max(age);
        }
        let n = self.wip();
        Unfinished { count: n, age_mean: if n > 0 { sum / f64::from(n) } else { 0.0 }, age_max: max }
    }

    /// Runs until `t` (inclusive) or until the run has to stop. A deadlocked
    /// run keeps the instant at which it happened.
    pub fn run_until(&mut self, t: f64) {
        // Shared once for the whole run: the counter of owners is slow to touch,
        // more so with several threads.
        let m = self.m.clone();
        while !self.stopped() && self.next_event(&m, t) {}
        if self.suspect && !self.stopped() {
            self.check_waits();
        }
        if self.now < t && self.deadlock.is_none() {
            self.advance(t);
        }
    }

    /// Moves the clock, integrating the state that was in force until `t`.
    fn advance(&mut self, t: f64) {
        let wip = self.wip();
        let dt = t - self.totals.wip_last;
        if dt > 0.0 {
            self.totals.wip_area += dt * f64::from(wip);
            self.totals.waiting_area += dt * f64::from(self.waiting_total);
            self.totals.wip_last = t;
        }
        self.now = t;
    }

    /// Accumulated state at `t`, which must not be earlier than the clock. A
    /// run that stopped before keeps its last state until then.
    pub fn tally(&self, t: f64) -> Tally {
        const KEPT: [C; 3] = [C::Busy, C::Open, C::Waiting];
        let (tot, was) = (&self.totals, &self.before);
        let dt = t - tot.wip_last;
        Tally {
            wip: was.wip + tot.wip_area + dt * f64::from(self.wip()),
            waiting: was.waiting + tot.waiting_area + dt * f64::from(self.waiting_total),
            completed: was.completed + tot.completed,
            wait_sum: was.wait_sum + tot.wait_sum,
            nodes: self.acc.iter().zip(&was.nodes).map(|(a, w)| std::array::from_fn(|k| w[k] + a.area(KEPT[k]) + (t - a.last) * f64::from(a.get(KEPT[k])))).collect(),
        }
    }

    fn schedule(&mut self, delay: f64, ev: Ev) {
        self.seq += 1;
        self.fel.push(Reverse(ScheduledEvent { time: self.now + delay.max(0.0), seq: self.seq, ev }));
    }

    fn handle(&mut self, m: &CompiledModel, ev: Ev) {
        match ev {
            Ev::Arrival { node } => self.on_arrival(m, node),
            Ev::Done { node, ch, gen } => {
                let c = &self.nodes[node as usize].channels[ch as usize];
                if c.gen == gen && c.running {
                    self.on_done(m, node, ch);
                }
            }
            Ev::Shift { node } => {
                        let cap = m.nodes[node as usize].capacity.at(&m.clock, self.now);
                self.apply_capacity(m, node, cap);
                self.schedule_shift(m, node);
            }
            Ev::Fail { node, ch } => self.on_fail(m, node, ch),
            Ev::Repair { node, ch } => self.on_repair(m, node, ch),
            Ev::Renege { ent, stamp } => {
                let valid = self.ents.get(ent as usize).is_some_and(|e| e.stamp == stamp && stamp != 0);
                if valid {
                    self.on_renege(m, ent);
                }
            }
            Ev::WarmupEnd => self.reset_statistics(),
            Ev::Due { node, ent } => self.on_due(m, node, ent),
            Ev::Plan { node } => self.plan(m, node),
        }
    }

    /// Discards everything measured so far and starts collecting.
    fn reset_statistics(&mut self) {
        self.before = self.tally(self.now);
        self.origin = self.now;
        self.warm = true;
        for a in &mut self.acc {
            a.reset(self.now);
        }
        self.totals = Totals { wip_last: self.now, ..Default::default() };
        if let Some(w) = &mut self.wait_map {
            **w = WaitMap::default();
        }
        if let Some(w) = &mut self.watch {
            **w = Watch::new(std::mem::take(&mut w.nodes), w.limit);
        }
    }

    /// Records the end of a wait at a node, which may be zero.
    #[inline]
    fn waited(&mut self, node: u32, waited: f64) {
        let a = &mut self.acc[node as usize];
        a.wait_sum += waited;
        a.wait_count += 1;
        if self.watch.is_some() {
            self.observe(node, waited, true);
        }
    }

    /// Counts a wait at a watched node. Whoever gave up within the limit says
    /// nothing about it; who gave up later, or was rejected, was not served.
    #[cold]
    fn observe(&mut self, node: u32, waited: f64, served: bool) {
        let known = waited.is_finite();
        let slot = self.m.clock.slot(if known { (self.now - waited).max(0.0) } else { self.now });
        let Some(w) = self.watch.as_mut().filter(|w| w.nodes.contains(&node)) else { return };
        let within = waited <= w.limit + 1e-9;
        if served || !within {
            w.total[slot] += 1;
            w.wait_sum[slot] += if known { waited } else { 0.0 };
            w.within[slot] += u32::from(served && within);
        }
    }

    fn drain(&mut self, m: &CompiledModel) {
        while let Some(w) = self.work.pop_front() {
            match w {
                Work::ReleaseQueue(q) => self.release_queue(m, q),
                Work::Room(n) => self.fill_room(m, n),
                Work::Grant => self.grant_resources(m),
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

    fn schedule_arrival(&mut self, m: &CompiledModel, node: u32) {
        let CKind::Source(s) = &m.nodes[node as usize].kind else { return };
        let rt = &mut self.nodes[node as usize];
        if rt.tally >= s.limit {
            return;
        }
        let delay = match &s.arrival {
            CArrival::Agenda { .. } => return,
            CArrival::Trace { times, every, .. } => {
                let (n, k) = (times.len() as u32, rt.cursor);
                if n == 0 || (k >= n && every.is_infinite()) {
                    return;
                }
                rt.cursor += 1;
                let round = if k >= n { f64::from(k / n) * every } else { 0.0 };
                (times[(k % n) as usize] + round - self.now).max(0.0)
            }
            CArrival::Renewal(d) if m.clock.varies() => {
                // The time between arrivals passes faster on busy days.
                let (mut left, mut t) = (d.sample(&mut rt.main), self.now);
                loop {
                    let (demand, end) = (m.clock.demand(t), m.clock.next_day(t));
                    if left <= (end - t) * demand {
                        break t + if demand > 0.0 { left / demand } else { 0.0 } - self.now;
                    }
                    left -= (end - t) * demand;
                    t = end;
                    if t - self.now > ENDLESS {
                        return;
                    }
                }
            }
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
                    if rt.main.u01() * max <= rates[m.clock.slot(t)] * m.clock.demand(t) {
                        break t - self.now;
                    }
                    if t - self.now > ENDLESS {
                        return;
                    }
                }
            }
        };
        self.schedule(delay, Ev::Arrival { node });
    }

    /// Prepares the appointments that may arrive from now on, hour by hour.
    fn plan(&mut self, m: &CompiledModel, node: u32) {
        let CKind::Source(CSource { arrival: CArrival::Agenda { counts, mean, sd, no_show, lead }, .. }) = &m.nodes[node as usize].kind else {
            return;
        };
        let ahead = f64::from(*lead) * HOUR;
        loop {
            // The hour in course may have started before the simulation.
            let hour = m.clock.next_hour(0.0, self.nodes[node as usize].cursor as usize);
            if hour - ahead > self.now {
                self.schedule(hour - ahead - self.now, Ev::Plan { node });
                return;
            }
            let rt = &mut self.nodes[node as usize];
            rt.cursor += 1;
            let n = (counts[m.clock.slot(hour)] * m.clock.demand(hour)).round() as u32;
            for i in 0..n {
                let at = hour + HOUR * f64::from(i) / f64::from(n);
                let rt = &mut self.nodes[node as usize];
                let (show, late) = (rt.main.u01() >= *no_show, norm_ppf(rt.main.u01()).clamp(-5.0, 5.0));
                if show && at >= 0.0 {
                    self.schedule((at + mean + sd * late - self.now).max(0.0), Ev::Arrival { node });
                }
            }
        }
    }

    fn on_arrival(&mut self, m: &CompiledModel, node: u32) {
        let CKind::Source(s) = &m.nodes[node as usize].kind else { return };
        for _ in 0..s.batch {
            if self.nodes[node as usize].tally >= s.limit {
                break;
            }
            let rt = &mut self.nodes[node as usize];
            rt.tally += 1;
            let u = rt.aux.u01();
            let class = match &s.arrival {
                CArrival::Trace { classes, .. } if !classes.is_empty() => &s.classes[classes[(rt.cursor as usize - 1) % classes.len()] as usize],
                _ => s.classes.iter().find(|c| u <= c.cum_weight).unwrap_or(&s.classes[s.classes.len() - 1]),
            };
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
                entered: 0,
                extra: None,
            }) as u32;
            self.totals.arrivals += 1;
            self.acc[node as usize].arrivals += 1;
            self.forward(m, ent, node);
            self.drain(m);
        }
        self.schedule_arrival(m, node);
    }

    /// Sends an entity to the next node or, without room there, keeps it
    /// waiting in this one.
    fn forward(&mut self, m: &CompiledModel, ent: u32, node: u32) {
        let t = self.route(m, ent, node);
        if t == NONE {
            self.abandon(m, ent, node);
        } else if self.accepts(ent, node, t) {
            self.deliver(m, ent, t);
        } else if let Some(s) = self.turned_away(node, t) {
            self.turn_away(s);
            self.abandon(m, ent, s);
        } else {
            self.add(node, C::Waiting, 1);
            self.add(node, C::Wip, 1);
            self.waiting_total += 1;
            self.block(m, ent, node, NONE, t);
        }
    }

    /// A station without buffer rejects arrivals when full (loss system).
    fn turned_away(&self, from: u32, t: u32) -> Option<u32> {
        let station = |t: u32| matches!(self.m.nodes[t as usize].kind, CKind::Server(_));
        if !matches!(self.m.nodes[from as usize].kind, CKind::Source(_)) {
            None
        } else if station(t) {
            Some(t)
        } else if self.m.passes_through(t) {
            let next = self.m.reachable_targets(t);
            next.first().copied().filter(|_| next.iter().all(|t| station(*t)))
        } else {
            None
        }
    }

    /// Counts an entity that found no room.
    fn turn_away(&mut self, t: u32) {
        self.acc[t as usize].balked += 1;
        if self.watch.is_some() {
            self.observe(t, f64::INFINITY, false);
        }
    }

    /// Registers an entity that waits for room in `t` where it is.
    fn block(&mut self, m: &CompiledModel, ent: u32, node: u32, ch: u32, t: u32) {
        self.ents[ent as usize].mark = self.now;
        self.add(t, C::BlockedOnMe, 1);
        self.nodes[t as usize].waiters.push_back(Waiter { node, ch, ent, flexible: self.flexible });
        self.release_early(m, ent, t);
        self.suspect |= ch != NONE || self.holds(ent);
    }

    // ----------------------------------------------------------------- routing

    /// Decides the next physical node of an entity leaving `from`.
    ///
    /// Random and rule-based decisions are taken once and remembered while the
    /// entity is blocked; decisions that depend on the state of the network are
    /// evaluated again on every attempt.
    fn route(&mut self, m: &CompiledModel, ent: u32, from: u32) -> u32 {
        let mut pos = self.ents[ent as usize].route_pos;
        let mut fixed = true;
        if pos == NONE {
            let out = m.out(from);
            pos = match out.len() {
                0 => return NONE,
                1 => self.cross(out[0]),
                _ if matches!(m.nodes[from as usize].kind, CKind::Queue(_)) => {
                    // A queue with several outputs feeds the first free one.
                    fixed = false;
                    for e in out {
                        let first = self.cross(*e);
                        let t = self.route_through(m, ent, first, false);
                        if t != NONE && self.accepts(ent, from, t) {
                            return t;
                        }
                    }
                    self.cross(out[0])
                }
                _ => {
                    let e = self.pick_weighted(ent, from);
                    self.cross(e)
                }
            };
        }
        self.route_through(m, ent, pos, fixed)
    }

    fn route_through(&mut self, m: &CompiledModel, ent: u32, mut pos: u32, mut fixed: bool) -> u32 {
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
            pos = self.cross(edge);
        }
    }

    /// Follows a connection.
    #[inline]
    fn cross(&mut self, edge: u32) -> u32 {
        self.via = edge;
        self.m.edges[edge as usize].to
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
            _ if self.m.passes_through(t) => {
                let next = self.m.out(t).iter().map(|e| self.load(self.m.edges[*e as usize].to)).min().unwrap_or(CLOSED);
                next.saturating_add(self.nodes[t as usize].waiters.len() as i64 + self.waiting_at(t))
            }
            CKind::Seize => {
                // Requests ahead minus those that the free units can meet.
                let needs = &self.m.nodes[t as usize].needs;
                let free = |p: u32| i64::from(self.nodes[p as usize].target_open) - i64::from(self.nodes[p as usize].tally);
                let lots = needs.iter().map(|n| n.options.iter().map(|p| free(*p).max(0) / i64::from(n.units.max(1))).sum()).min();
                self.waiting_at(t) - lots.unwrap_or(0)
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
            CKind::Seize => self.available(t),
            _ => self.can_accept(t),
        }
    }

    /// Whether an entity can be handed over now. A full balking queue accepts
    /// the hand-over and rejects the entity itself.
    fn can_accept(&self, t: u32) -> bool {
        let next = || self.m.out(t).iter().any(|e| self.can_accept(self.m.edges[*e as usize].to));
        match &self.m.nodes[t as usize].kind {
            CKind::Queue(q) => !q.blocking || self.has_room(t),
            CKind::Server(_) => self.has_room(t),
            CKind::Router { .. } => next(),
            // They keep at most what could not go on after passing.
            _ if self.m.passes_through(t) => self.waiting_at(t) == 0 && next(),
            _ => true,
        }
    }

    /// Whether `t` takes this entity now: the urgent ones may displace others,
    /// and nobody leaves a queue for a block without free resources.
    fn accepts(&self, ent: u32, from: u32, t: u32) -> bool {
        match (&self.m.nodes[from as usize].kind, &self.m.nodes[t as usize].kind) {
            (CKind::Queue(_), CKind::Seize) => self.available(t),
            _ => self.can_accept(t) || self.victim(ent, t).is_some(),
        }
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
        if self.trail.is_some() {
            self.trace_step(ent, t);
        }
        self.acc[t as usize].arrivals += 1;
    }

    fn deliver(&mut self, m: &CompiledModel, ent: u32, t: u32) {
        self.arrive(ent, t);
        match &m.nodes[t as usize].kind {
            CKind::Queue(q) => {
                if self.has_room(t) {
                    self.enqueue(m, ent, t, q);
                } else {
                    self.turn_away(t);
                    self.divert(m, ent, t, q.divert);
                }
            }
            CKind::Server(_) => self.occupy(m, ent, t),
            CKind::Sink { sla, completes } => self.complete(m, ent, t, *sla, *completes),
            CKind::Delay { .. } => self.start_delay(m, ent, t),
            CKind::Seize => self.ask(m, ent, t),
            CKind::Release(pools) => {
                self.release(m, ent, pools);
                self.acc[t as usize].served += 1;
                self.forward(m, ent, t);
            }
            CKind::Assign(ops) => {
                self.assign(ent, t, ops);
                self.acc[t as usize].served += 1;
                self.forward(m, ent, t);
            }
            CKind::Batch(b) => self.join_batch(m, ent, t, b),
            CKind::Separate { copies: 0 } => self.split(m, ent, t),
            CKind::Separate { copies } => self.duplicate(m, ent, t, *copies),
            CKind::Assembly(a) => self.join_assembly(m, ent, t, a),
            CKind::Source(_) | CKind::Router { .. } | CKind::Pool => {}
        }
    }

    /// Sends a rejected entity to its alternative, if that one has room.
    fn divert(&mut self, m: &CompiledModel, ent: u32, from: u32, to: u32) {
        if to != NONE {
            self.ents[ent as usize].route_pos = to;
            let t = self.route(m, ent, from);
            if t != NONE && t != from && (self.has_room(t) || matches!(self.m.nodes[t as usize].kind, CKind::Seize)) {
                self.deliver(m, ent, t);
                return;
            }
        }
        self.abandon(m, ent, from);
    }

    fn abandon(&mut self, m: &CompiledModel, ent: u32, node: u32) {
        let n = self.take_out(m, ent).len() as u64;
        self.totals.abandoned += n;
        self.acc[node as usize].lost += n;
    }

    fn complete(&mut self, m: &CompiledModel, ent: u32, t: u32, sla: f64, completes: bool) {
        for e in self.take_out(m, ent) {
            self.finish(&e, t, sla, completes);
        }
    }

    fn finish(&mut self, e: &Entity, t: u32, sla: f64, completes: bool) {
        self.acc[t as usize].served += 1;
        if completes {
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
            if let Some(w) = &mut self.wait_map {
                let slot = self.m.clock.slot(e.created_at);
                w.sum[slot] += wait;
                w.count[slot] += 1;
            }
        } else {
            self.totals.other_exits += 1;
        }
    }

    // ------------------------------------------------------------------ queues

    fn enqueue(&mut self, m: &CompiledModel, ent: u32, t: u32, q: &CQueue) {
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
        e.entered = order;
        // Identifies this visit; zero means "not waiting".
        e.stamp = (order as u32).max(1);
        let stamp = e.stamp;
        self.nodes[t as usize].queue.insert((key, ent));
        self.add(t, C::Waiting, 1);
        self.add(t, C::Wip, 1);
        self.waiting_total += 1;
        self.suspect |= self.holds(ent);
        self.release_queue(m, t);
        if q.to_seize {
            self.work.push_back(Work::Grant);
        }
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
        if matches!(&self.m.nodes[q as usize].kind, CKind::Queue(c) if c.to_seize) {
            self.work.push_back(Work::Grant);
        }
    }

    /// Takes an entity out of its queue because it goes on.
    fn leave_queue(&mut self, ent: u32, q: u32) {
        let waited = self.now - self.ents[ent as usize].mark;
        self.waited(q, waited);
        self.acc[q as usize].served += 1;
        self.dequeue(ent, q);
    }

    /// Releases entities from the head of a queue while they can move on.
    fn release_queue(&mut self, m: &CompiledModel, q: u32) {
        while self.release_one(m, q) {}
    }

    fn release_one(&mut self, m: &CompiledModel, q: u32) -> bool {
        let rt = &self.nodes[q as usize];
        let Some(&(_, ent)) = rt.queue.first() else { return false };
        if rt.target_open == 0 && matches!(self.m.nodes[q as usize].kind, CKind::Queue(CQueue { gated: true, .. })) {
            return false;
        }
        let t = self.route(m, ent, q);
        // Resources are granted by priority among all the blocks that want them.
        if t == NONE || t == q || matches!(self.m.nodes[t as usize].kind, CKind::Seize) || !self.accepts(ent, q, t) {
            return false;
        }
        // Whoever was already waiting outside for that room goes first.
        if !self.nodes[t as usize].waiters.is_empty() && self.can_accept(t) {
            return false;
        }
        self.leave_queue(ent, q);
        self.deliver(m, ent, t);
        true
    }

    fn on_renege(&mut self, m: &CompiledModel, ent: u32) {
        let q = self.ents[ent as usize].last_node;
        if let CKind::Batch(_) = &self.m.nodes[q as usize].kind {
            let group = self.ents[ent as usize].queue_key.0;
            return self.close_batch(m, q, group);
        }
        let CKind::Queue(c) = &self.m.nodes[q as usize].kind else { return };
        let to = c.renege_to;
        if self.watch.is_some() {
            self.observe(q, self.now - self.ents[ent as usize].mark, false);
        }
        self.dequeue(ent, q);
        self.work.push_back(Work::ReleaseQueue(q));
        self.acc[q as usize].reneged += 1;
        self.ents[ent as usize].route_pos = NONE;
        self.divert(m, ent, q, to);
    }

    /// Room appeared in a node: admit blocked holders first, then the queues
    /// that feed it, choosing the most urgent head among them.
    fn fill_room(&mut self, m: &CompiledModel, node: u32) {
        let urgent = matches!(&m.nodes[node as usize].kind, CKind::Server(c) if c.urgent_first);
        if urgent {
            self.fill_urgent(m, node);
        }
        while !self.nodes[node as usize].waiters.is_empty() && self.has_room(node) {
            let Some(w) = self.nodes[node as usize].waiters.pop_front() else { break };
            // A decision that depends on the state is taken again.
            let now = if w.flexible { self.route(m, w.ent, w.node) } else { node };
            self.admit(m, w, node, if now != NONE && self.has_room(now) { now } else { node });
        }
        // Holders blocked by an alternative of this node can come here instead.
        for s in m.siblings(node) {
            let mut i = 0;
            while i < self.nodes[*s as usize].waiters.len() && self.has_room(node) {
                let w = self.nodes[*s as usize].waiters[i];
                if w.flexible && self.route(m, w.ent, w.node) == node {
                    self.nodes[*s as usize].waiters.remove(i);
                    self.admit(m, w, *s, node);
                } else {
                    i += 1;
                }
            }
        }
        if !urgent && !m.feeders(node).is_empty() && !matches!(m.nodes[node as usize].kind, CKind::Seize) {
            self.fill_from_queues(m, node);
        }
        // Blocks that only pass entities on have room when the next one does.
        for p in m.through(node) {
            self.fill_room(m, *p);
        }
    }

    /// Queue whose head is the most urgent, or has waited longest.
    fn best_feeder(&self, node: u32, skip: &[u32]) -> Option<(i64, u32)> {
        self.m
            .feeders(node)
            .iter()
            .filter(|q| !skip.contains(q))
            .filter_map(|q| {
                let head = self.nodes[*q as usize].queue.first()?.1;
                let e = &self.ents[head as usize];
                Some((Reverse(e.priority), OrderedFloat(e.mark), *q))
            })
            .min()
            .map(|b| (i64::from(b.0 .0), b.2))
    }

    fn fill_from_queues(&mut self, m: &CompiledModel, node: u32) {
        let mut skip: SmallVec<[u32; 4]> = SmallVec::new();
        while self.has_room(node) {
            let Some((_, q)) = self.best_feeder(node, &skip) else { break };
            if self.release_one(m, q) {
                // The next head may be bound for another free destination.
                self.work.push_back(Work::ReleaseQueue(q));
            } else {
                skip.push(q);
            }
        }
    }

    /// Moves an entity held outside `asked` into `node`.
    fn admit(&mut self, m: &CompiledModel, w: Waiter, asked: u32, node: u32) {
        self.add(asked, C::BlockedOnMe, -1);
        let now = self.now;
        let e = &mut self.ents[w.ent as usize];
        e.wait_time += now - e.mark;
        if w.ch == NONE {
            self.add(w.node, C::Waiting, -1);
            self.add(w.node, C::Wip, -1);
            self.waiting_total -= 1;
            if self.m.passes_through(w.node) {
                self.work.push_back(Work::Room(w.node));
            }
        } else {
            self.vacate(w.node, w.ch);
        }
        self.deliver(m, w.ent, node);
    }

    // ---------------------------------------------------------------- stations

    fn occupy(&mut self, m: &CompiledModel, ent: u32, s: u32) {
        let free = |e: &Self| e.nodes[s as usize].channels.iter().position(Channel::free);
        if let (None, Some(v)) = (free(self), self.victim(ent, s)) {
            self.interrupt(m, s, v);
        }
        let Some(ch) = free(self) else { return };
        self.ents[ent as usize].mark = self.now;
        self.add(s, C::Wip, 1);
        let c = &mut self.nodes[s as usize].channels[ch];
        c.ent = ent;
        self.seat(m, s, ch as u32);
    }

    /// Prepares the service of the entity that a channel already has.
    fn seat(&mut self, m: &CompiledModel, s: u32, ch: u32) {
        if self.m.nodes[s as usize].needs.is_empty() {
            self.begin(m, s, ch);
        } else {
            let c = &mut self.nodes[s as usize].channels[ch as usize];
            c.phase = Phase::WaitResource;
            c.resume = Phase::Idle;
            self.request(m, s, ch);
        }
    }

    /// Goes on with a suspended phase, asking for the resources again.
    fn proceed(&mut self, m: &CompiledModel, s: u32, ch: u32, phase: Phase) {
        let free = self.m.nodes[s as usize].needs.is_empty();
        let c = &mut self.nodes[s as usize].channels[ch as usize];
        if free {
            c.phase = phase;
            self.resume(s, ch);
        } else {
            c.resume = phase;
            c.phase = Phase::WaitResource;
            self.request(m, s, ch);
        }
    }

    /// Counts a request in the pools that it prefers.
    fn count_request(&mut self, m: &CompiledModel, node: u32, delta: i32) {
        for n in &m.nodes[node as usize].needs {
            self.add(n.options[0], C::Waiting, delta);
            self.acc[n.options[0] as usize].arrivals += u64::from(delta > 0);
        }
    }

    fn request(&mut self, m: &CompiledModel, s: u32, ch: u32) {
        self.seq += 1;
        let c = &self.nodes[s as usize].channels[ch as usize];
        let prio = self.ents[c.ent as usize].priority;
        let ent = c.ent;
        self.requests.insert((Reverse(self.m.nodes[s as usize].need_priority), Reverse(prio), self.seq, s, ch));
        self.count_request(m, s, 1);
        self.suspect |= self.holds(ent);
        self.reclass(s, ch);
        self.work.push_back(Work::Grant);
    }

    /// Serves pending requests by priority. A request takes all its units at
    /// once (no deadlocks) and reserves the pools it is missing, so that large
    /// requests are not starved by small ones behind them.
    fn grant_resources(&mut self, m: &CompiledModel) {
        let mut heads = self.heads(m);
        if self.requests.is_empty() && heads.is_empty() {
            return;
        }
        heads.sort_unstable();
        let mut heads = heads.into_iter().peekable();
        let mut short: SmallVec<[u32; 4]> = SmallVec::new();
        let mut granted: SmallVec<[(Request, Units); 4]> = SmallVec::new();
        let mut pending = std::mem::take(&mut self.requests);
        let mut listed = pending.iter().copied().peekable();
        while let Some(r) = match (listed.peek(), heads.peek()) {
            (Some(a), Some(b)) if b < a => heads.next(),
            (None, _) => heads.next(),
            _ => listed.next(),
        } {
            let needs = &m.nodes[r.3 as usize].needs;
            let mut units = Units::new();
            let served = match &needs[..] {
                // The usual case, without looking for combinations.
                [CNeed { options, units: n }] if options.len() == 1 => {
                    let (p, rt) = (options[0], &self.nodes[options[0] as usize]);
                    let free = rt.tally + n <= rt.target_open && !short.contains(&p);
                    if free {
                        units.push((p, *n));
                    }
                    free
                }
                _ => self.choose(needs, &short, &mut units),
            };
            if served {
                // Units come from the open ones: the counter does not change.
                for (p, n) in &units {
                    self.nodes[*p as usize].tally += n;
                }
                granted.push((r, units));
                if matches!(m.nodes[r.3 as usize].kind, CKind::Seize) {
                    // The entity goes on at once, which may change the rest.
                    self.work.push_back(Work::Grant);
                    break;
                }
                continue;
            }
            for n in needs {
                let lacks = |p: &u32| {
                    let rt = &self.nodes[*p as usize];
                    rt.tally + n.units > rt.target_open || short.contains(p)
                };
                if n.options.iter().all(lacks) {
                    // Nothing is reserved for what the current shift cannot meet.
                    let kept = n.options.iter().copied().find(|p| n.units <= self.nodes[*p as usize].target_open);
                    short.extend(kept.filter(|p| !short.contains(p)));
                }
            }
            // Every pool is reserved: nobody else can be served.
            if short.len() == m.pools {
                break;
            }
        }
        drop(listed);
        for (r, _) in &granted {
            pending.remove(r);
        }
        self.requests = pending;
        for (r, units) in granted {
            let (s, ch) = (r.3, r.4);
            if matches!(m.nodes[s as usize].kind, CKind::Seize) {
                self.seize(m, s, ch, units);
                continue;
            }
            let ent = self.nodes[s as usize].channels[ch as usize].ent;
            let waited = self.now - self.ents[ent as usize].mark;
            self.ents[ent as usize].wait_time += waited;
            self.count_request(m, s, -1);
            for (p, n) in &units {
                self.add(*p, C::Busy, *n as i32);
                self.waited(*p, waited);
                self.acc[*p as usize].served += 1;
            }
            let c = &mut self.nodes[s as usize].channels[ch as usize];
            c.holds = units;
            if c.resume == Phase::Idle {
                self.begin(m, s, ch);
            } else {
                c.phase = c.resume;
                self.resume(s, ch);
            }
        }
    }

    fn release_resources(&mut self, m: &CompiledModel, s: u32, ch: u32) {
        let units = std::mem::take(&mut self.nodes[s as usize].channels[ch as usize].holds);
        self.give_back(m, &units);
    }

    /// Starts setup or service for the entity seated in a channel.
    fn begin(&mut self, m: &CompiledModel, s: u32, ch: u32) {
        let CKind::Server(cfg) = &m.nodes[s as usize].kind else { return };
        let ent = self.nodes[s as usize].channels[ch as usize].ent;
        let cat = u32::from(self.ents[ent as usize].category);
        let c = &mut self.nodes[s as usize].channels[ch as usize];
        if let Some(d) = &cfg.setup {
            if c.last_category != NONE && c.last_category != cat {
                let time = d.sample(&mut self.draw(ent, s, 0, Draw::Setup));
                let c = &mut self.nodes[s as usize].channels[ch as usize];
                c.phase = Phase::Setup;
                c.last_category = cat;
                c.remaining = time;
                self.resume(s, ch);
                return;
            }
        }
        c.last_category = cat;
        self.begin_service(s, ch, cfg);
    }

    fn begin_service(&mut self, s: u32, ch: u32, cfg: &CServer) {
        let ent = self.nodes[s as usize].channels[ch as usize].ent;
        let e = &self.ents[ent as usize];
        let time = if e.presampled.0 == s { e.presampled.1 } else { cfg.service_for(e.category).sample(&mut self.draw(ent, s, 0, Draw::Service)) };
        self.ents[ent as usize].presampled = (NONE, 0.0);
        let c = &mut self.nodes[s as usize].channels[ch as usize];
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

    fn on_done(&mut self, m: &CompiledModel, s: u32, ch: u32) {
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
        self.release_resources(m, s, ch);
        let t = self.route(m, ent, s);
        if t == NONE {
            self.vacate(s, ch);
            self.abandon(m, ent, s);
        } else if t == s && !self.has_room(s) {
            // An entity that repeats at the same station keeps its channel.
            self.arrive(ent, s);
            self.ents[ent as usize].mark = self.now;
            self.seat(m, s, ch);
        } else if self.accepts(ent, s, t) || self.back_to_itself(s, ch, t) {
            self.vacate(s, ch);
            self.deliver(m, ent, t);
        } else {
            // Blocking after service: the channel keeps the finished entity.
            let c = &mut self.nodes[s as usize].channels[ch as usize];
            c.phase = Phase::Blocked;
            c.waits_for = t;
            self.reclass(s, ch);
            self.block(m, ent, s, ch, t);
        }
    }

    /// Whether an entity only waits for the channel that it is leaving.
    fn back_to_itself(&mut self, s: u32, ch: u32, t: u32) -> bool {
        if !self.m.passes_through(t) {
            return false;
        }
        let ent = std::mem::replace(&mut self.nodes[s as usize].channels[ch as usize].ent, NONE);
        let free = self.can_accept(t);
        self.nodes[s as usize].channels[ch as usize].ent = ent;
        free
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

    fn schedule_shift(&mut self, m: &CompiledModel, node: u32) {
        let Capacity::Weekly(v) = &m.nodes[node as usize].capacity else { return };
        let units = |k: usize| m.clock.units(v, m.clock.next_hour(self.now, k));
        let first = units(0);
        // Special days may change a constant profile: look again in a week.
        let next = (1..=SLOTS).find(|k| units(*k) != first).or(m.clock.varies().then_some(SLOTS));
        if let Some(k) = next {
            self.schedule((m.clock.next_hour(self.now, k) - self.now).max(0.0), Ev::Shift { node });
        }
    }

    fn apply_capacity(&mut self, m: &CompiledModel, node: u32, cap: u32) {
        self.nodes[node as usize].target_open = cap;
        let CKind::Server(cfg) = &m.nodes[node as usize].kind else {
            self.sync_pool(node);
            if let CKind::Queue(_) = m.nodes[node as usize].kind {
                self.work.push_back(Work::ReleaseQueue(node));
            }
            self.offer_units(m);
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
                        self.reopen(m, node, ch as u32);
                    }
                }
            }
        } else {
            for ch in (0..n).rev() {
                if self.nodes[node as usize].channels[ch].ent == NONE {
                    self.close_if_needed(m, node, ch as u32);
                }
            }
            if cfg.preempt {
                for ch in (0..n).rev() {
                    self.close_if_needed(m, node, ch as u32);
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

    fn close_if_needed(&mut self, m: &CompiledModel, s: u32, ch: u32) {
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
            self.cancel_request(m, s, ch);
        } else if !c.holds.is_empty() {
            c.resume = c.phase;
            self.pause(s, ch);
            self.release_resources(m, s, ch);
        }
        self.pause(s, ch);
        let ent = self.nodes[s as usize].channels[ch as usize].ent;
        if ent != NONE && self.nodes[s as usize].channels[ch as usize].phase != Phase::Blocked {
            self.ents[ent as usize].mark = self.now;
        }
    }

    fn cancel_request(&mut self, m: &CompiledModel, s: u32, ch: u32) {
        let found = self.requests.iter().find(|r| r.3 == s && r.4 == ch).copied();
        if let Some(r) = found {
            self.requests.remove(&r);
            self.count_request(m, s, -1);
            let ent = self.nodes[s as usize].channels[ch as usize].ent;
            let now = self.now;
            let e = &mut self.ents[ent as usize];
            e.wait_time += now - e.mark;
            e.mark = now;
            self.work.push_back(Work::Grant);
        }
    }

    /// Continues what a channel was doing before its shift ended.
    fn reopen(&mut self, m: &CompiledModel, s: u32, ch: u32) {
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
            self.request(m, s, ch);
        } else {
            let phase = c.phase;
            self.proceed(m, s, ch, phase);
        }
    }

    fn on_fail(&mut self, m: &CompiledModel, s: u32, ch: u32) {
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

    fn on_repair(&mut self, m: &CompiledModel, s: u32, ch: u32) {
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
            holds: SmallVec::new(),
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
