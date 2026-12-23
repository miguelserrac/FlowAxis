//! Translation of the editable graph into contiguous, `u32`-indexed arrays.
//!
//! The event loop never touches strings or hash maps: names, categories and
//! attribute keys are interned here, and adjacency is stored in CSR form.

use crate::dist::Dist;
use crate::model::*;
use crate::rng::hash_id;
use crate::validate::{validate, Severity};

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
    /// Hourly rates in entities per second and their maximum.
    Nhpp { rates: Box<[f64]>, max: f64 },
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
}

#[derive(Debug, Clone)]
pub struct CServer {
    pub preempt: bool,
    pub service: Dist,
    pub overrides: Vec<(u16, Dist)>,
    pub setup: Option<Dist>,
    pub failures: Option<(Dist, Dist)>,
    pub needs: Vec<(u32, u32)>,
    pub resource_priority: i32,
}

impl CServer {
    #[inline]
    pub fn service_for(&self, category: u16) -> &Dist {
        self.overrides.iter().find(|o| o.0 == category).map_or(&self.service, |o| &o.1)
    }
}

#[derive(Debug, Clone)]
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
    /// Capacity at an absolute week time (seconds since Monday 00:00).
    pub fn at(&self, week_time: f64) -> u32 {
        match self {
            Capacity::Fixed(c) => *c,
            Capacity::Weekly(v) => v[slot(week_time)],
        }
    }
}

/// Hour-of-week slot of an absolute week time.
#[inline]
pub fn slot(week_time: f64) -> usize {
    // The small bias absorbs rounding at slot boundaries.
    (((week_time + 1e-6) / HOUR) as u64 % SLOTS as u64) as usize
}

#[derive(Debug, Clone)]
pub struct CNode {
    pub kind: CKind,
    pub key: u64,
    pub capacity: Capacity,
    pub cost: CostConfig,
    /// Belongs to a cycle: an entity may come back.
    pub cyclic: bool,
}

#[derive(Debug, Clone)]
pub struct CEdge {
    pub from: u32,
    pub to: u32,
    pub weight: f64,
    pub any: bool,
    pub clauses: Vec<CClause>,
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
    pub week_offset: f64,
    /// True when at least one sink has a lead-time target.
    pub has_sla: bool,
    /// Destinations that share a state-dependent router with each node: what is
    /// blocked by one of them may leave through another.
    siblings: Vec<Vec<u32>>,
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

impl CompiledModel {
    /// Validates and compiles a scenario.
    pub fn new(sc: &Scenario, calendar: &Calendar) -> Result<Self, String> {
        let errors: Vec<String> =
            validate(sc).into_iter().filter(|i| i.severity == Severity::Error).map(|i| i.message).collect();
        if !errors.is_empty() {
            return Err(errors.join("; "));
        }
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
                    let arrival = match &c.arrivals {
                        ArrivalProcess::Poisson { rate_per_hour } => CArrival::Renewal(Dist::Exp(HOUR / rate_per_hour)),
                        ArrivalProcess::Interarrival { distribution } => CArrival::Renewal(Dist::compile(distribution)),
                        ArrivalProcess::Nhpp { schedule_id, multiplier } => {
                            let rates: Box<[f64]> = sc
                                .schedule(schedule_id)
                                .map(|s| s.values.iter().map(|v| v * multiplier / HOUR).collect())
                                .unwrap_or_default();
                            let max = rates.iter().copied().fold(0.0, f64::max);
                            CArrival::Nhpp { rates, max }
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
                                    .map(|(key, v)| {
                                        let v = match v {
                                            AttrInit::Number(x) => CAttr::Const(AttrVal::Num(*x)),
                                            AttrInit::Text(t) => CAttr::Const(AttrVal::Sym(syms.get(t))),
                                            AttrInit::Sampled(d) => CAttr::Sampled(Dist::compile(d)),
                                        };
                                        (keys.get(key) as u16, v)
                                    })
                                    .collect(),
                            }
                        })
                        .collect();
                    if classes.is_empty() {
                        classes.push(CClass { category: cats.get("default") as u16, cum_weight: 1.0, priority: 0, attrs: vec![] });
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
                }),
                NodeKind::Server(c) => {
                    capacity = c.schedule_id.as_deref().map_or(Capacity::Fixed(c.capacity), |s| Capacity::Weekly(week(s)));
                    CKind::Server(CServer {
                        preempt: c.shift_policy == ShiftPolicy::PreemptResume,
                        service: Dist::compile(&c.service),
                        overrides: c
                            .service_overrides
                            .iter()
                            .map(|o| (cats.get(&o.category) as u16, Dist::compile(&o.distribution)))
                            .collect(),
                        setup: c.setup.as_ref().map(Dist::compile),
                        failures: c.failures.as_ref().map(|f| (Dist::compile(&f.mtbf), Dist::compile(&f.mttr))),
                        needs: c.resources.iter().map(|r| (idx(&r.pool_id), r.units)).collect(),
                        resource_priority: c.resource_priority,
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
            };
            nodes.push(CNode { kind, key: hash_id(&n.id), capacity, cost: n.cost.clone(), cyclic: false });
        }

        let edges: Vec<CEdge> = sc
            .edges
            .iter()
            .map(|e| CEdge {
                from: idx(&e.from),
                to: idx(&e.to),
                weight: e.weight,
                any: e.condition.as_ref().is_some_and(|c| c.combine == Combinator::Any),
                clauses: e.condition.as_ref().map_or_else(Vec::new, |c| {
                    c.clauses
                        .iter()
                        .map(|k| {
                            let field = match k.field.as_str() {
                                "category" => CField::Category,
                                "priority" => CField::Priority,
                                a => CField::Attr(keys.get(a) as u16),
                            };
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
            week_offset: calendar.offset_sec(),
            has_sla,
            siblings: vec![Vec::new(); n],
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
            let first_server = reach.iter().copied().find(|t| matches!(m.nodes[*t as usize].kind, CKind::Server(_)));
            if let CKind::Queue(c) = &mut m.nodes[q as usize].kind {
                if c.discipline == Discipline::Spt {
                    c.spt_server = first_server.unwrap_or(NONE);
                }
            }
        }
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
        let flow: Vec<Vec<u32>> = (0..n as u32).map(|i| m.out(i).iter().map(|e| m.edges[*e as usize].to).collect()).collect();
        for i in on_cycles(&flow) {
            m.nodes[i as usize].cyclic = true;
        }
        m.deadlock_risk = !on_cycles(&m.waits()).is_empty();
        Ok(m)
    }

    /// Who may have to wait for whom while holding a place: a queue that blocks
    /// and a station hold their entities until the next node has room.
    fn waits(&self) -> Vec<Vec<u32>> {
        let bounded = |i: u32| match &self.nodes[i as usize].kind {
            CKind::Queue(q) => q.blocking && q.capacity != NONE,
            CKind::Server(_) => true,
            _ => false,
        };
        (0..self.nodes.len() as u32)
            .map(|i| if bounded(i) { self.reachable_targets(i).into_iter().filter(|t| *t != i && bounded(*t)).collect() } else { Vec::new() })
            .collect()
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
