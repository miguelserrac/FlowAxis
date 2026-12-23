//! Translation of the editable graph into contiguous, `u32`-indexed arrays.
//!
//! The event loop never touches strings or hash maps: names, categories and
//! attribute keys are interned here, and adjacency is stored in CSR form.

use crate::calendar::Clock;
use crate::dist::Dist;
use crate::model::*;
use crate::rng::hash_id;
use crate::validate::{validate, Severity};
use std::sync::Arc;

pub const NONE: u32 = u32::MAX;

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum AttrVal {
    Num(f64),
    Sym(u32),
}

#[derive(Debug, Clone)]
pub enum CAttr {
    Const(AttrVal),
    Sampled(Dist),
}

#[derive(Debug, Clone)]
pub struct CClass {
    pub category: u16,
    pub cum_weight: f64,
    pub priority: i32,
    pub attrs: Vec<(u16, CAttr)>,
}

#[derive(Debug, Clone)]
pub enum CArrival {
    Renewal(Dist),
    /// Hourly rates in entities per second and their maximum, special days
    /// included.
    Nhpp { rates: Box<[f64]>, max: f64 },
    /// Appointments in each hour. Each hour is planned `lead` hours before, so
    /// that nobody comes earlier than that.
    Agenda { counts: Box<[f64]>, mean: f64, sd: f64, no_show: f64, lead: u32 },
    /// Recorded instants, the class of each one and the repetition period.
    Trace { times: Arc<[f64]>, classes: Arc<[u32]>, every: f64 },
}

#[derive(Debug, Clone)]
pub struct CSource {
    pub arrival: CArrival,
    pub batch: u32,
    pub limit: u32,
    pub classes: Vec<CClass>,
}

#[derive(Debug, Clone)]
pub struct CQueue {
    pub capacity: u32,
    pub discipline: Discipline,
    pub blocking: bool,
    pub divert: u32,
    pub patience: Option<Dist>,
    pub renege_to: u32,
    /// Station whose service time is sampled in advance for SPT queues.
    pub spt_server: u32,
    /// Only lets entities out while its schedule is open.
    pub gated: bool,
    /// Its head may be bound for a block that takes resources.
    pub to_seize: bool,
}

/// Units of a shared resource, from the first pool that has them.
#[derive(Debug, Clone)]
pub struct CNeed {
    pub options: Vec<u32>,
    pub units: u32,
}

#[derive(Debug, Clone)]
pub struct CAssign {
    pub target: CField,
    pub op: AssignOp,
    pub value: CAttr,
}

#[derive(Debug, Clone)]
pub struct CBatch {
    pub size: u32,
    pub max_wait: f64,
    pub by_category: bool,
    /// Category of the group, or NONE.
    pub category: u32,
}

#[derive(Debug, Clone)]
pub struct CAssembly {
    /// Units needed from each input.
    pub inputs: Vec<u32>,
    pub main: u32,
    pub same_origin: bool,
}

#[derive(Debug, Clone)]
pub struct CServer {
    pub preempt: bool,
    pub service: Dist,
    pub overrides: Vec<(u16, Dist)>,
    pub setup: Option<Dist>,
    pub failures: Option<(Dist, Dist)>,
    /// Urgent entities interrupt the others.
    pub urgent_first: bool,
}

impl CServer {
    #[inline]
    pub fn service_for(&self, category: u16) -> &Dist {
        by_category(&self.service, &self.overrides, category)
    }
}

/// Distribution of a category, or the general one.
#[inline]
pub fn by_category<'a>(general: &'a Dist, own: &'a [(u16, Dist)], category: u16) -> &'a Dist {
    own.iter().find(|o| o.0 == category).map_or(general, |o| &o.1)
}

#[derive(Debug, Clone, Copy)]
pub enum CField {
    Category,
    Priority,
    Attr(u16),
}

#[derive(Debug, Clone)]
pub struct CClause {
    pub field: CField,
    pub op: CompareOp,
    pub value: AttrVal,
}

#[derive(Debug, Clone)]
pub enum CKind {
    Source(CSource),
    Queue(CQueue),
    Server(CServer),
    Router { rule: RoutingRule, threshold: u32 },
    Pool,
    Sink { sla: f64, completes: bool },
    Delay { duration: Dist, overrides: Vec<(u16, Dist)> },
    Seize,
    /// Pools given back; empty for all of them.
    Release(Vec<u32>),
    Assign(Vec<CAssign>),
    Batch(CBatch),
    /// Copies added, or zero to undo groups.
    Separate { copies: u32 },
    Assembly(CAssembly),
}

/// Piecewise-constant capacity: a constant, or 168 hourly values.
#[derive(Debug, Clone)]
pub enum Capacity {
    Fixed(u32),
    Weekly(Box<[u32]>),
}

impl Capacity {
    pub fn peak(&self) -> u32 {
        match self {
            Capacity::Fixed(c) => *c,
            Capacity::Weekly(v) => v.iter().copied().max().unwrap_or(0),
        }
    }
    /// Capacity at an instant of the simulation.
    pub fn at(&self, clock: &Clock, t: f64) -> u32 {
        match self {
            Capacity::Fixed(c) => *c,
            Capacity::Weekly(v) => clock.units(v, t),
        }
    }
}

#[derive(Debug, Clone)]
pub struct CNode {
    pub kind: CKind,
    pub key: u64,
    pub capacity: Capacity,
    pub cost: CostConfig,
    /// Belongs to a cycle: an entity may come back.
    pub cyclic: bool,
    /// Shared resources that the block takes, and its priority to get them.
    pub needs: Vec<CNeed>,
    pub need_priority: i32,
}

#[derive(Debug, Clone)]
pub struct CEdge {
    pub from: u32,
    pub to: u32,
    pub weight: f64,
    pub any: bool,
    pub clauses: Vec<CClause>,
    /// Position among the inputs of its destination.
    pub input: u32,
}

/// Simulation-ready model.
#[derive(Debug, Clone)]
pub struct CompiledModel {
    pub nodes: Vec<CNode>,
    pub edges: Vec<CEdge>,
    out_start: Vec<u32>,
    out_edges: Vec<u32>,
    feed_start: Vec<u32>,
    feed_nodes: Vec<u32>,
    pub categories: Vec<String>,
    /// Names of the attributes and of their text values.
    pub attributes: Vec<String>,
    pub symbols: Vec<String>,
    pub clock: Clock,
    /// True when at least one sink has a lead-time target.
    pub has_sla: bool,
    /// Destinations that share a state-dependent router with each node: what is
    /// blocked by one of them may leave through another.
    siblings: Vec<Vec<u32>>,
    /// Blocks without places of their own that lead to each node: they have
    /// room when it has.
    through: Vec<Vec<u32>>,
    /// Most units that each node ever has open.
    pub peak: Vec<u32>,
    /// Blocks that take resources (`seize`).
    pub seizers: Vec<u32>,
    pub pools: usize,
    /// Waiting could become circular, so the engine has to watch for it.
    pub deadlock_risk: bool,
}

struct Interner(Vec<String>);

impl Interner {
    fn get(&mut self, s: &str) -> u32 {
        if let Some(i) = self.0.iter().position(|x| x == s) {
            return i as u32;
        }
        self.0.push(s.to_string());
        (self.0.len() - 1) as u32
    }
}

fn field(name: &str, keys: &mut Interner) -> CField {
    match name {
        "category" => CField::Category,
        "priority" => CField::Priority,
        a => CField::Attr(keys.get(a) as u16),
    }
}

fn attr(v: &AttrInit, syms: &mut Interner) -> CAttr {
    match v {
        AttrInit::Number(x) => CAttr::Const(AttrVal::Num(*x)),
        AttrInit::Text(t) => CAttr::Const(AttrVal::Sym(syms.get(t))),
        AttrInit::Sampled(d) => CAttr::Sampled(Dist::compile(d)),
    }
}

fn own(cats: &mut Interner, overrides: &[ServiceOverride]) -> Vec<(u16, Dist)> {
    overrides.iter().map(|o| (cats.get(&o.category) as u16, Dist::compile(&o.distribution))).collect()
}

impl CompiledModel {
    /// Validates and compiles a scenario.
    pub fn new(sc: &Scenario, calendar: &Calendar) -> Result<Self, String> {
        calendar.check()?;
        let errors: Vec<String> =
            validate(sc).into_iter().filter(|i| i.severity == Severity::Error).map(|i| i.message).collect();
        if !errors.is_empty() {
            return Err(errors.join("; "));
        }
        Ok(Self::build(sc, calendar))
    }

    /// Compiles a scenario that is known to be valid.
    pub(crate) fn build(sc: &Scenario, calendar: &Calendar) -> Self {
        let clock = Clock::new(calendar);
        let idx = |id: &str| sc.nodes.iter().position(|n| n.id == id).map_or(NONE, |i| i as u32);
        let opt = |id: &Option<String>| id.as_deref().map_or(NONE, idx);
        let mut cats = Interner(Vec::new());
        let mut keys = Interner(Vec::new());
        let mut syms = Interner(Vec::new());

        let week = |id: &str| -> Box<[u32]> {
            sc.schedule(id).map(|s| s.values.iter().map(|v| v.round().max(0.0) as u32).collect()).unwrap_or_default()
        };

        let mut nodes = Vec::with_capacity(sc.nodes.len());
        let mut has_sla = false;
        for n in &sc.nodes {
            let mut capacity = Capacity::Fixed(0);
            let kind = match &n.kind {
                NodeKind::Source(c) => {
                    let thinned = |rates: Box<[f64]>| {
                        let max = rates.iter().copied().fold(0.0, f64::max) * clock.max_demand;
                        CArrival::Nhpp { rates, max }
                    };
                    let mut recorded: &[String] = &[];
                    let mut arrival = match &c.arrivals {
                        ArrivalProcess::Poisson { rate_per_hour } if clock.varies() => thinned(vec![rate_per_hour / HOUR; SLOTS].into()),
                        ArrivalProcess::Poisson { rate_per_hour } => CArrival::Renewal(Dist::Exp(HOUR / rate_per_hour)),
                        ArrivalProcess::Interarrival { distribution } => CArrival::Renewal(Dist::compile(distribution)),
                        ArrivalProcess::Nhpp { schedule_id, multiplier } => {
                            thinned(sc.schedule(schedule_id).map(|s| s.values.iter().map(|v| v * multiplier / HOUR).collect()).unwrap_or_default())
                        }
                        ArrivalProcess::Appointments { schedule_id, lateness_mean_sec: mean, lateness_sd_sec: sd, no_show_pct } => CArrival::Agenda {
                            counts: sc.schedule(schedule_id).map(|s| s.values.clone().into()).unwrap_or_default(),
                            mean: *mean,
                            sd: *sd,
                            no_show: no_show_pct / 100.0,
                            lead: ((5.0 * sd - mean).max(0.0) / HOUR).ceil() as u32,
                        },
                        ArrivalProcess::Trace { times_sec, categories, repeat_every_sec } => {
                            recorded = categories;
                            CArrival::Trace { times: times_sec.as_slice().into(), classes: Arc::new([]), every: repeat_every_sec.unwrap_or(f64::INFINITY) }
                        }
                    };
                    let total: f64 = c.classes.iter().map(|k| k.weight).sum();
                    let mut acc = 0.0;
                    let mut classes: Vec<CClass> = c
                        .classes
                        .iter()
                        .map(|k| {
                            acc += k.weight / total;
                            CClass {
                                category: cats.get(&k.category) as u16,
                                cum_weight: acc,
                                priority: k.priority,
                                attrs: k
                                    .attributes
                                    .iter()
                                    .map(|(key, v)| (keys.get(key) as u16, attr(v, &mut syms)))
                                    .collect(),
                            }
                        })
                        .collect();
                    if classes.is_empty() {
                        classes.push(CClass { category: cats.get("default") as u16, cum_weight: 1.0, priority: 0, attrs: vec![] });
                    }
                    if let CArrival::Trace { classes: of, .. } = &mut arrival {
                        // Categories that no class describes keep the defaults.
                        *of = recorded
                            .iter()
                            .map(|name| {
                                let category = cats.get(name) as u16;
                                let at = classes.iter().position(|k| k.category == category).unwrap_or_else(|| {
                                    classes.push(CClass { category, cum_weight: 1.0, priority: 0, attrs: vec![] });
                                    classes.len() - 1
                                });
                                at as u32
                            })
                            .collect();
                    }
                    CKind::Source(CSource { arrival, batch: c.batch_size, limit: c.max_entities.unwrap_or(NONE), classes })
                }
                NodeKind::Queue(c) => CKind::Queue(CQueue {
                    capacity: c.capacity.unwrap_or(NONE),
                    discipline: c.discipline,
                    blocking: c.full_policy == FullPolicy::Blocking,
                    divert: opt(&c.divert_to),
                    patience: c.reneging.as_ref().map(|r| Dist::compile(&r.patience)),
                    renege_to: c.reneging.as_ref().map_or(NONE, |r| opt(&r.divert_to)),
                    spt_server: NONE,
                    gated: false,
                    to_seize: false,
                }),
                NodeKind::Gate(c) => {
                    capacity = c.schedule_id.as_deref().map_or(Capacity::Fixed(1), |s| Capacity::Weekly(week(s)));
                    CKind::Queue(CQueue {
                        capacity: NONE,
                        discipline: Discipline::Fifo,
                        blocking: false,
                        divert: NONE,
                        patience: None,
                        renege_to: NONE,
                        spt_server: NONE,
                        gated: true,
                        to_seize: false,
                    })
                }
                NodeKind::Server(c) => {
                    capacity = c.schedule_id.as_deref().map_or(Capacity::Fixed(c.capacity), |s| Capacity::Weekly(week(s)));
                    CKind::Server(CServer {
                        preempt: c.shift_policy == ShiftPolicy::PreemptResume,
                        service: Dist::compile(&c.service),
                        overrides: own(&mut cats, &c.service_overrides),
                        setup: c.setup.as_ref().map(Dist::compile),
                        failures: c.failures.as_ref().map(|f| (Dist::compile(&f.mtbf), Dist::compile(&f.mttr))),
                        urgent_first: c.priority_preemption,
                    })
                }
                NodeKind::Router(c) => {
                    CKind::Router { rule: c.rule, threshold: c.overflow_threshold.unwrap_or(NONE) }
                }
                NodeKind::ResourcePool(c) => {
                    capacity = c.schedule_id.as_deref().map_or(Capacity::Fixed(c.capacity), |s| Capacity::Weekly(week(s)));
                    CKind::Pool
                }
                NodeKind::Sink(c) => {
                    has_sla |= c.sla_target_sec.is_some();
                    CKind::Sink { sla: c.sla_target_sec.unwrap_or(f64::INFINITY), completes: c.counts_as_completed }
                }
                NodeKind::Delay(c) => CKind::Delay { duration: Dist::compile(&c.duration), overrides: own(&mut cats, &c.overrides) },
                NodeKind::Seize(_) => CKind::Seize,
                NodeKind::Release(c) => CKind::Release(c.pools.iter().map(|p| idx(p)).collect()),
                NodeKind::Assign(c) => CKind::Assign(
                    c.operations
                        .iter()
                        .map(|o| {
                            let target = field(&o.target, &mut keys);
                            let value = match (&target, &o.value) {
                                (CField::Category, AttrInit::Text(t)) => CAttr::Const(AttrVal::Sym(cats.get(t))),
                                (_, v) => attr(v, &mut syms),
                            };
                            CAssign { target, op: o.op, value }
                        })
                        .collect(),
                ),
                NodeKind::Batch(c) => CKind::Batch(CBatch {
                    size: c.size,
                    max_wait: c.max_wait_sec.unwrap_or(f64::INFINITY),
                    by_category: c.by_category,
                    category: c.category.as_deref().map_or(NONE, |k| cats.get(k)),
                }),
                NodeKind::Separate(c) => CKind::Separate { copies: if c.mode == SeparateMode::Duplicate { c.copies } else { 0 } },
                NodeKind::Assembly(c) => {
                    let inputs: Vec<&Edge> = sc.edges.iter().filter(|e| e.to == n.id).collect();
                    let units = |from: &str| c.pieces.iter().find(|p| p.from == from).map_or(1, |p| p.units);
                    CKind::Assembly(CAssembly {
                        main: inputs.iter().position(|e| Some(&e.from) == c.main_input.as_ref()).unwrap_or(0) as u32,
                        inputs: inputs.iter().map(|e| units(&e.from)).collect(),
                        same_origin: c.same_origin,
                    })
                }
            };
            let needs = n.kind.needs().iter().map(|r| CNeed { options: r.options().map(|p| idx(p)).collect(), units: r.units }).collect();
            let need_priority = match &n.kind {
                NodeKind::Server(c) => c.resource_priority,
                NodeKind::Seize(c) => c.priority,
                _ => 0,
            };
            nodes.push(CNode { kind, key: hash_id(&n.id), capacity, cost: n.cost.clone(), cyclic: false, needs, need_priority });
        }

        let edges: Vec<CEdge> = sc
            .edges
            .iter()
            .enumerate()
            .map(|(i, e)| CEdge {
                input: sc.edges[..i].iter().filter(|x| x.to == e.to).count() as u32,
                from: idx(&e.from),
                to: idx(&e.to),
                weight: e.weight,
                any: e.condition.as_ref().is_some_and(|c| c.combine == Combinator::Any),
                clauses: e.condition.as_ref().map_or_else(Vec::new, |c| {
                    c.clauses
                        .iter()
                        .map(|k| {
                            let field = field(&k.field, &mut keys);
                            let value = match (&field, &k.value) {
                                (CField::Category, AttrValue::Text(t)) => AttrVal::Sym(cats.get(t)),
                                (_, AttrValue::Text(t)) => AttrVal::Sym(syms.get(t)),
                                (_, AttrValue::Number(x)) => AttrVal::Num(*x),
                            };
                            CClause { field, op: k.op, value }
                        })
                        .collect()
                }),
            })
            .collect();

        let n = nodes.len();
        let peak = nodes
            .iter()
            .map(|n| match &n.capacity {
                Capacity::Fixed(c) => *c,
                Capacity::Weekly(v) => crate::calendar::scale(v.iter().copied().max().unwrap_or(0), clock.max_capacity.max(1.0)),
            })
            .collect();
        let (mut out_start, mut out_edges) = (vec![0u32], Vec::new());
        for i in 0..n {
            out_edges.extend(edges.iter().enumerate().filter(|(_, e)| e.from == i as u32).map(|(k, _)| k as u32));
            out_start.push(out_edges.len() as u32);
        }

        let mut m = CompiledModel {
            nodes,
            edges,
            out_start,
            out_edges,
            feed_start: vec![0; n + 1],
            feed_nodes: Vec::new(),
            categories: cats.0,
            attributes: keys.0,
            symbols: syms.0,
            clock,
            has_sla,
            siblings: vec![Vec::new(); n],
            through: vec![Vec::new(); n],
            peak,
            seizers: Vec::new(),
            pools: 0,
            deadlock_risk: false,
        };

        // Queues that can release entities into each node, looking through routers.
        let mut feeders: Vec<Vec<u32>> = vec![Vec::new(); n];
        for q in 0..n as u32 {
            if !matches!(m.nodes[q as usize].kind, CKind::Queue(_)) {
                continue;
            }
            let reach = m.reachable_targets(q);
            for t in &reach {
                feeders[*t as usize].push(q);
            }
            let seizes = reach.iter().any(|t| matches!(m.nodes[*t as usize].kind, CKind::Seize));
            let first_server = reach.iter().copied().find(|t| matches!(m.nodes[*t as usize].kind, CKind::Server(_)));
            if let CKind::Queue(c) = &mut m.nodes[q as usize].kind {
                c.to_seize = seizes;
                if c.discipline == Discipline::Spt {
                    c.spt_server = first_server.unwrap_or(NONE);
                }
            }
        }
        m.pools = m.nodes.iter().filter(|n| matches!(n.kind, CKind::Pool)).count();
        m.seizers = (0..n as u32).filter(|i| matches!(m.nodes[*i as usize].kind, CKind::Seize)).collect();
        for (i, f) in feeders.iter().enumerate() {
            m.feed_nodes.extend(f);
            m.feed_start[i + 1] = m.feed_nodes.len() as u32;
        }
        for r in 0..n as u32 {
            if matches!(m.nodes[r as usize].kind, CKind::Router { rule: RoutingRule::JoinShortestQueue | RoutingRule::Overflow, .. }) {
                let group = m.reachable_targets(r);
                for t in &group {
                    let others = group.iter().filter(|o| *o != t).copied();
                    let s = &mut m.siblings[*t as usize];
                    s.extend(others);
                    s.sort_unstable();
                    s.dedup();
                }
            }
        }
        for p in 0..n as u32 {
            if !m.passes_through(p) {
                continue;
            }
            for t in m.reachable_targets(p) {
                m.through[t as usize].push(p);
            }
        }
        let flow: Vec<Vec<u32>> = (0..n as u32).map(|i| m.out(i).iter().map(|e| m.edges[*e as usize].to).collect()).collect();
        for i in on_cycles(&flow) {
            m.nodes[i as usize].cyclic = true;
        }
        m.deadlock_risk = !m.circular_waits().is_empty();
        m
    }

    /// Blocks that act on an entity and pass it on at once: they accept it only
    /// if the next one does.
    #[inline]
    pub fn passes_through(&self, i: u32) -> bool {
        matches!(self.nodes[i as usize].kind, CKind::Assign(_) | CKind::Release(_) | CKind::Separate { .. })
    }

    /// Nodes that may end up waiting for each other in a circle.
    ///
    /// Whoever cannot hand over an entity keeps its place, and the entity keeps
    /// the resources it took. Places therefore wait for the next limited node,
    /// what needs a resource waits for its pool, and a pool waits for whatever
    /// can stop an entity between taking a unit and giving it back.
    pub fn circular_waits(&self) -> Vec<u32> {
        let n = self.nodes.len() as u32;
        let kind = |i: u32| &self.nodes[i as usize].kind;
        let bounded = |i: u32| match kind(i) {
            CKind::Queue(q) => q.blocking && q.capacity != NONE && q.patience.is_none(),
            CKind::Server(_) => true,
            _ => self.passes_through(i),
        };
        let pools = |i: u32| self.nodes[i as usize].needs.iter().flat_map(|n| n.options.iter().copied());
        let gives = |i: u32, p: u32| matches!(kind(i), CKind::Release(r) if r.is_empty() || r.contains(&p));
        // What an entity that wants to leave `i` may have to wait for.
        let next = |i: u32| {
            let mut to = Vec::new();
            for t in self.reachable_targets(i) {
                if bounded(t) && t != i {
                    to.push(t);
                } else if matches!((kind(i), kind(t)), (CKind::Queue(_), CKind::Seize)) {
                    to.extend(pools(t));
                }
            }
            to
        };
        let mut adj: Vec<Vec<u32>> = (0..n)
            .map(|i| {
                let mut to = if bounded(i) { next(i) } else { Vec::new() };
                if matches!(kind(i), CKind::Server(_)) {
                    to.extend(pools(i));
                }
                to
            })
            .collect();
        for s in (0..n).filter(|s| matches!(kind(*s), CKind::Seize)) {
            for p in pools(s) {
                let mut seen = vec![false; n as usize];
                let mut stack = vec![s];
                let mut first = true;
                while let Some(i) = stack.pop() {
                    // The first pass through the block is the one that takes it.
                    if !std::mem::take(&mut first) {
                        if gives(i, p) || std::mem::replace(&mut seen[i as usize], true) {
                            continue;
                        }
                        adj[p as usize].extend(pools(i));
                        if matches!(kind(i), CKind::Batch(CBatch { max_wait, .. }) if max_wait.is_infinite()) || matches!(kind(i), CKind::Assembly(_)) {
                            adj[p as usize].extend(self.upstream_pools(i));
                        }
                    }
                    adj[p as usize].extend(next(i).into_iter().filter(|t| !gives(*t, p)));
                    stack.extend(self.reachable_targets(i));
                }
            }
        }
        on_cycles(&adj)
    }

    /// Pools needed to bring an entity to a node.
    pub(crate) fn upstream_pools(&self, node: u32) -> Vec<u32> {
        let mut seen = vec![false; self.nodes.len()];
        let mut stack = vec![node];
        let mut pools = Vec::new();
        while let Some(i) = stack.pop() {
            for e in self.edges.iter().filter(|e| e.to == i) {
                if !std::mem::replace(&mut seen[e.from as usize], true) {
                    pools.extend(self.nodes[e.from as usize].needs.iter().flat_map(|n| &n.options));
                    stack.push(e.from);
                }
            }
        }
        pools
    }

    #[inline]
    pub fn through(&self, node: u32) -> &[u32] {
        &self.through[node as usize]
    }
    #[inline]
    pub fn siblings(&self, node: u32) -> &[u32] {
        &self.siblings[node as usize]
    }
    #[inline]
    pub fn out(&self, node: u32) -> &[u32] {
        &self.out_edges[self.out_start[node as usize] as usize..self.out_start[node as usize + 1] as usize]
    }
    #[inline]
    pub fn feeders(&self, node: u32) -> &[u32] {
        &self.feed_nodes[self.feed_start[node as usize] as usize..self.feed_start[node as usize + 1] as usize]
    }
    /// Non-router nodes that can directly receive entities from `node`.
    pub fn reachable_targets(&self, node: u32) -> Vec<u32> {
        let mut seen = vec![false; self.nodes.len()];
        let mut stack: Vec<u32> = self.out(node).iter().rev().map(|e| self.edges[*e as usize].to).collect();
        let mut res = Vec::new();
        while let Some(t) = stack.pop() {
            if std::mem::replace(&mut seen[t as usize], true) {
                continue;
            }
            if matches!(self.nodes[t as usize].kind, CKind::Router { .. }) {
                stack.extend(self.out(t).iter().rev().map(|e| self.edges[*e as usize].to));
            } else {
                res.push(t);
            }
        }
        res
    }
}

/// Nodes that belong to at least one directed cycle.
pub fn on_cycles(adj: &[Vec<u32>]) -> Vec<u32> {
    let n = adj.len();
    let mut found = Vec::new();
    let mut seen = vec![u32::MAX; n];
    for start in 0..n as u32 {
        let mut stack = adj[start as usize].clone();
        while let Some(i) = stack.pop() {
            if i == start {
                found.push(start);
                break;
            }
            if std::mem::replace(&mut seen[i as usize], start) != start {
                stack.extend(&adj[i as usize]);
            }
        }
    }
    found
}
