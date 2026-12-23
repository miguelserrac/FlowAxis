//! Mean flows of a network before simulating it.
//!
//! Solves the traffic equations: what enters each node is what its sources
//! create plus what the previous nodes let through. A station never passes on
//! more than its capacity. The result says which stations receive more work
//! than they can do, whatever the randomness.

use crate::dist::{check, Dist};
use crate::model::*;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use std::collections::HashMap;

/// Expected load of a node in the long run.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct NodeTraffic {
    pub node_id: String,
    pub arrivals_per_hour: f64,
    /// Entities per hour that the node can serve; absent when it has no limit.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub capacity_per_hour: Option<f64>,
    /// Offered load per unit of capacity; above 1 the queue grows without end.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub rho: Option<f64>,
    /// False when part of the flow depends on something unknown in advance.
    pub certain: bool,
    /// The excess leaves the system (full queues, impatience) instead of waiting.
    pub lossy: bool,
}

fn mean(d: &Distribution) -> f64 {
    check(d).map_or(0.0, |()| Dist::compile(d).mean())
}

/// Weekly average of a schedule, or the fixed value.
fn average(sc: &Scenario, schedule: Option<&str>, fixed: f64) -> f64 {
    let s = schedule.and_then(|id| sc.schedule(id)).filter(|s| !s.values.is_empty());
    s.map_or(fixed, |s| s.values.iter().sum::<f64>() / s.values.len() as f64)
}

/// Mean arrivals per hour of a source.
pub fn source_rate(sc: &Scenario, c: &SourceConfig) -> f64 {
    let events = match &c.arrivals {
        ArrivalProcess::Poisson { rate_per_hour } => *rate_per_hour,
        ArrivalProcess::Interarrival { distribution } => {
            let m = mean(distribution);
            if m > 0.0 { HOUR / m } else { 0.0 }
        }
        ArrivalProcess::Nhpp { schedule_id, multiplier } => average(sc, Some(schedule_id), 0.0) * multiplier,
    };
    events * f64::from(c.batch_size)
}

struct Network<'a> {
    sc: &'a Scenario,
    index: HashMap<&'a str, usize>,
    out: Vec<Vec<&'a Edge>>,
    categories: Vec<&'a str>,
    /// Attribute values known for every entity of a category.
    known: HashMap<(usize, &'a str), Option<AttrValue>>,
    /// Mean open channels and availability of every station.
    channels: Vec<f64>,
}

impl<'a> Network<'a> {
    fn new(sc: &'a Scenario) -> Self {
        let index: HashMap<&str, usize> = sc.nodes.iter().enumerate().map(|(i, n)| (n.id.as_str(), i)).collect();
        let mut out = vec![Vec::new(); sc.nodes.len()];
        for e in &sc.edges {
            if let (Some(i), true) = (index.get(e.from.as_str()), index.contains_key(e.to.as_str())) {
                out[*i].push(e);
            }
        }
        let mut categories: Vec<&str> = Vec::new();
        let mut known: HashMap<(usize, &str), Option<AttrValue>> = HashMap::new();
        for n in &sc.nodes {
            let NodeKind::Source(c) = &n.kind else { continue };
            if c.classes.is_empty() && !categories.contains(&"default") {
                categories.push("default");
            }
            for k in &c.classes {
                let at = categories.iter().position(|x| *x == k.category).unwrap_or_else(|| {
                    categories.push(&k.category);
                    categories.len() - 1
                });
                let mut learn = |key: &'a str, v: Option<AttrValue>| {
                    known.entry((at, key)).and_modify(|old| if *old != v { *old = None }).or_insert(v);
                };
                learn("priority", Some(AttrValue::Number(f64::from(k.priority))));
                for (key, v) in &k.attributes {
                    learn(key, match v {
                        AttrInit::Number(x) => Some(AttrValue::Number(*x)),
                        AttrInit::Text(t) => Some(AttrValue::Text(t.clone())),
                        AttrInit::Sampled(_) => None,
                    });
                }
            }
        }
        let channels = sc
            .nodes
            .iter()
            .map(|n| match &n.kind {
                NodeKind::Server(c) => {
                    let up = c.failures.as_ref().map_or(1.0, |f| {
                        let (up, down) = (mean(&f.mtbf), mean(&f.mttr));
                        if up + down > 0.0 { up / (up + down) } else { 1.0 }
                    });
                    average(sc, c.schedule_id.as_deref(), f64::from(c.capacity)) * up
                }
                NodeKind::ResourcePool(c) => average(sc, c.schedule_id.as_deref(), f64::from(c.capacity)),
                _ => f64::INFINITY,
            })
            .collect();
        Self { sc, index, out, categories, known, channels }
    }

    /// Mean service time of a category at a station, in hours.
    fn service(&self, c: &ServerConfig, category: usize) -> f64 {
        let own = c.service_overrides.iter().find(|o| o.category == self.categories[category]);
        mean(own.map_or(&c.service, |o| &o.distribution)) / HOUR
    }

    /// Whether a category satisfies a condition; `None` when it is not known.
    fn holds(&self, c: &Condition, category: usize) -> Option<bool> {
        let results = c.clauses.iter().map(|k| {
            let actual = if k.field == "category" {
                Some(AttrValue::Text(self.categories[category].to_string()))
            } else {
                match self.known.get(&(category, k.field.as_str())) {
                    Some(v) => Some(v.clone()?),
                    None => None,
                }
            };
            Some(match (actual, &k.value) {
                (Some(AttrValue::Number(a)), AttrValue::Number(b)) => k.op.test(a.partial_cmp(b)),
                (Some(AttrValue::Text(a)), AttrValue::Text(b)) => match k.op {
                    CompareOp::Eq => a == *b,
                    CompareOp::Ne => a != *b,
                    _ => false,
                },
                _ => k.op == CompareOp::Ne,
            })
        });
        let results: Vec<Option<bool>> = results.collect();
        let any = c.combine == Combinator::Any;
        if results.contains(&Some(any)) {
            Some(any)
        } else if results.contains(&None) {
            None
        } else {
            Some(!any)
        }
    }

    /// Relative capacity seen by a balancing router through each output.
    fn strength(&self, node: usize, depth: usize) -> f64 {
        match &self.sc.nodes[node].kind {
            NodeKind::Server(c) => self.channels[node] / mean(&c.service).max(1e-9),
            NodeKind::Queue(_) | NodeKind::Router(_) if depth < 8 => {
                self.out[node].iter().map(|e| self.strength(self.index[e.to.as_str()], depth + 1)).sum()
            }
            _ => 1.0,
        }
    }

    /// Share of a category that follows each output, and whether it is exact.
    fn split(&self, node: usize, category: usize) -> (Vec<f64>, bool) {
        let out = &self.out[node];
        let n = out.len();
        let by = |w: Vec<f64>| {
            let total: f64 = w.iter().sum();
            if total > 0.0 { w.iter().map(|x| x / total).collect() } else { vec![1.0 / n.max(1) as f64; n] }
        };
        let strengths = || by(out.iter().map(|e| self.strength(self.index[e.to.as_str()], 0)).collect());
        match &self.sc.nodes[node].kind {
            NodeKind::Queue(_) => (strengths(), true),
            NodeKind::Router(c) => match c.rule {
                RoutingRule::Probabilistic => (by(out.iter().map(|e| e.weight).collect()), true),
                RoutingRule::RoundRobin => (vec![1.0 / n.max(1) as f64; n], true),
                RoutingRule::JoinShortestQueue | RoutingRule::Overflow => (strengths(), true),
                RoutingRule::Conditional => {
                    let mut share = vec![0.0; n];
                    for (i, e) in out.iter().enumerate() {
                        match e.condition.as_ref().map(|c| self.holds(c, category)) {
                            Some(Some(true)) => {
                                share[i] = 1.0;
                                return (share, true);
                            }
                            Some(None) => return (vec![1.0 / n as f64; n], false),
                            _ => {}
                        }
                    }
                    let fallback = out.iter().position(|e| e.condition.is_none()).unwrap_or(n.saturating_sub(1));
                    if n > 0 {
                        share[fallback] = 1.0;
                    }
                    (share, true)
                }
            },
            _ => (by(out.iter().map(|e| e.weight).collect()), true),
        }
    }
}

/// Solves the mean flows of a structurally valid scenario.
pub fn estimate_traffic(sc: &Scenario) -> Vec<NodeTraffic> {
    let net = Network::new(sc);
    let (n, k) = (sc.nodes.len(), net.categories.len().max(1));
    if net.categories.is_empty() {
        return Vec::new();
    }
    let mut external = vec![vec![0.0; k]; n];
    let mut certain = vec![true; n];
    for (i, node) in sc.nodes.iter().enumerate() {
        let NodeKind::Source(c) = &node.kind else { continue };
        let rate = source_rate(sc, c);
        // A limited source is a transient: it says nothing about the long run.
        certain[i] = c.max_entities.is_none();
        let total: f64 = c.classes.iter().map(|x| x.weight).sum();
        if c.classes.is_empty() {
            external[i][net.categories.iter().position(|x| *x == "default").unwrap_or(0)] += rate;
        }
        for x in &c.classes {
            if let Some(at) = net.categories.iter().position(|y| *y == x.category) {
                external[i][at] += rate * x.weight / total.max(1e-12);
            }
        }
    }
    let splits: Vec<Vec<(Vec<f64>, bool)>> = (0..n).map(|i| (0..k).map(|c| net.split(i, c)).collect()).collect();
    // Entities per hour a station can serve with the current mix.
    let limit = |i: usize, flow: &[f64]| match &sc.nodes[i].kind {
        NodeKind::Server(c) => {
            let total: f64 = flow.iter().sum();
            let work: f64 = flow.iter().enumerate().map(|(x, f)| f * net.service(c, x)).sum();
            let per = if total > 0.0 { work / total } else { mean(&c.service) / HOUR };
            Some(if per > 0.0 { net.channels[i] / per } else { f64::INFINITY })
        }
        _ => None,
    };
    let mut flow = external.clone();
    for _ in 0..600 {
        let mut next = external.clone();
        for i in 0..n {
            let total: f64 = flow[i].iter().sum();
            let pass = limit(i, &flow[i]).map_or(1.0, |c| if total > c { c / total } else { 1.0 });
            for (c, f) in flow[i].iter().enumerate().filter(|(_, f)| **f > 0.0) {
                for (e, share) in net.out[i].iter().zip(&splits[i][c].0) {
                    next[net.index[e.to.as_str()]][c] += f * pass * share;
                }
            }
        }
        let change = flow.iter().flatten().zip(next.iter().flatten()).map(|(a, b)| (a - b).abs() / b.abs().max(1.0)).fold(0.0, f64::max);
        flow = next;
        if change < 1e-9 {
            break;
        }
    }
    // Doubts travel downstream.
    for _ in 0..n {
        for i in 0..n {
            let sure = certain[i] && (0..k).all(|c| flow[i][c] <= 0.0 || splits[i][c].1);
            for e in net.out[i].iter().filter(|_| !sure) {
                certain[net.index[e.to.as_str()]] = false;
            }
        }
    }
    let loses = |i: usize| {
        let feeds = |f: fn(&NodeKind) -> bool| (0..n).any(|q| f(&sc.nodes[q].kind) && net.out[q].iter().any(|e| net.index[e.to.as_str()] == i));
        feeds(|k| matches!(k, NodeKind::Source(_)))
            || feeds(|k| matches!(k, NodeKind::Queue(c) if c.reneging.is_some() || (c.capacity.is_some() && c.full_policy == FullPolicy::Balking)))
    };
    sc.nodes
        .iter()
        .enumerate()
        .map(|(i, node)| {
            let arrivals: f64 = flow[i].iter().sum();
            let (mut capacity, mut rho, mut sure) = (limit(i, &flow[i]), None, certain[i]);
            if let NodeKind::ResourcePool(_) = node.kind {
                let mut load = 0.0;
                for (j, m) in sc.nodes.iter().enumerate() {
                    let NodeKind::Server(c) = &m.kind else { continue };
                    let Some(need) = c.resources.iter().find(|r| r.pool_id == node.id) else { continue };
                    load += f64::from(need.units) * flow[j].iter().enumerate().map(|(x, f)| f * net.service(c, x)).sum::<f64>();
                    sure &= certain[j];
                }
                rho = Some(if net.channels[i] > 0.0 { load / net.channels[i] } else if load > 0.0 { f64::INFINITY } else { 0.0 });
            } else if let Some(c) = capacity {
                rho = Some(if arrivals <= 0.0 { 0.0 } else { arrivals / c });
            }
            capacity = capacity.filter(|c| c.is_finite());
            NodeTraffic {
                node_id: node.id.clone(),
                arrivals_per_hour: arrivals,
                capacity_per_hour: capacity,
                rho: rho.map(|r| r.min(1e6)),
                certain: sure,
                lossy: loses(i),
            }
        })
        .collect()
}
