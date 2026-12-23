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
        ArrivalProcess::Appointments { schedule_id, no_show_pct, .. } => average(sc, Some(schedule_id), 0.0) * (1.0 - no_show_pct / 100.0),
        ArrivalProcess::Trace { times_sec, repeat_every_sec, .. } => {
            let span = repeat_every_sec.or(times_sec.last().copied()).unwrap_or(0.0);
            if span > 0.0 { times_sec.len() as f64 * HOUR / span } else { 0.0 }
        }
    };
    events * f64::from(c.batch_size)
}

struct Network<'a> {
    sc: &'a Scenario,
    index: HashMap<&'a str, usize>,
    /// Outgoing connections of each node, as positions in the scenario.
    out: Vec<Vec<usize>>,
    into: Vec<Vec<usize>>,
    categories: Vec<&'a str>,
    /// Attribute values known for every entity of a category.
    known: HashMap<(usize, &'a str), Option<AttrValue>>,
    /// Mean open channels and availability of every station.
    channels: Vec<f64>,
}

impl<'a> Network<'a> {
    fn new(sc: &'a Scenario) -> Self {
        let index: HashMap<&str, usize> = sc.nodes.iter().enumerate().map(|(i, n)| (n.id.as_str(), i)).collect();
        let (mut out, mut into) = (vec![Vec::new(); sc.nodes.len()], vec![Vec::new(); sc.nodes.len()]);
        for (k, e) in sc.edges.iter().enumerate() {
            if let (Some(i), Some(j)) = (index.get(e.from.as_str()), index.get(e.to.as_str())) {
                out[*i].push(k);
                into[*j].push(k);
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
        // What an assignment changes is no longer the same for a whole category.
        let assigned = sc.nodes.iter().filter_map(|n| match &n.kind {
            NodeKind::Assign(c) => Some(&c.operations),
            _ => None,
        });
        let mut changed: Vec<&str> = Vec::new();
        let mut arrive_later: Vec<&str> = Vec::new();
        for o in assigned.flatten() {
            match &o.value {
                AttrInit::Text(c) if o.target == "category" => arrive_later.push(c),
                _ => changed.push(&o.target),
            }
        }
        for n in &sc.nodes {
            match &n.kind {
                NodeKind::Batch(BatchConfig { category: Some(c), .. }) => arrive_later.push(c),
                NodeKind::Source(SourceConfig { arrivals: ArrivalProcess::Trace { categories, .. }, .. }) => arrive_later.extend(categories.iter().map(String::as_str)),
                _ => {}
            }
        }
        let keys: Vec<&str> = known.keys().map(|k| k.1).chain(changed.iter().copied()).collect();
        for c in arrive_later {
            let at = categories.iter().position(|x| *x == c).unwrap_or_else(|| {
                categories.push(c);
                categories.len() - 1
            });
            known.extend(keys.iter().map(|k| ((at, *k), None)));
        }
        for at in 0..categories.len() {
            known.extend(changed.iter().map(|k| ((at, *k), None)));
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
        Self { sc, index, out, into, categories, known, channels }
    }

    /// Mean time that a category spends in a station or a delay, in hours.
    fn time(&self, node: usize, category: usize) -> f64 {
        let (general, own) = match &self.sc.nodes[node].kind {
            NodeKind::Server(c) => (&c.service, &c.service_overrides),
            NodeKind::Delay(c) => (&c.duration, &c.overrides),
            _ => return 0.0,
        };
        let own = own.iter().find(|o| o.category == self.categories[category]);
        mean(own.map_or(general, |o| &o.distribution)) / HOUR
    }
    fn target(&self, edge: usize) -> usize {
        self.index[self.sc.edges[edge].to.as_str()]
    }
    fn category(&self, name: &str) -> usize {
        self.categories.iter().position(|c| *c == name).unwrap_or(0)
    }

    /// What leaves a node, given what comes through each input.
    fn passed(&self, node: usize, flow: &[f64], edges: &[Vec<f64>]) -> Vec<f64> {
        let total: f64 = flow.iter().sum();
        let mut out = flow.to_vec();
        match &self.sc.nodes[node].kind {
            NodeKind::Assign(c) => {
                for o in &c.operations {
                    if let ("category", AttrInit::Text(t)) = (o.target.as_str(), &o.value) {
                        out.fill(0.0);
                        out[self.category(t)] = total;
                    }
                }
            }
            NodeKind::Batch(c) => {
                out.iter_mut().for_each(|f| *f /= f64::from(c.size.max(1)));
                if let Some(t) = &c.category {
                    let sum = out.iter().sum();
                    out.fill(0.0);
                    out[self.category(t)] = sum;
                }
            }
            NodeKind::Separate(c) if c.mode == SeparateMode::Split => {
                let size = f64::from(self.group_size(node));
                out.iter_mut().for_each(|f| *f *= size);
            }
            NodeKind::Assembly(c) => {
                let units = |e: usize| c.pieces.iter().find(|p| p.from == self.sc.edges[e].from).map_or(1.0, |p| f64::from(p.units.max(1)));
                let input = |e: usize| edges[e].iter().sum::<f64>();
                let made = self.into[node].iter().map(|e| input(*e) / units(*e)).fold(f64::INFINITY, f64::min);
                let main = self.into[node].iter().find(|e| Some(&self.sc.edges[**e].from) == c.main_input.as_ref()).or(self.into[node].first());
                let main = main.filter(|e| made.is_finite() && input(**e) > 0.0);
                out = main.map_or(vec![0.0; flow.len()], |e| edges[*e].iter().map(|f| f * made / input(*e)).collect());
            }
            _ => {}
        }
        out
    }

    /// Size of the groups that reach a node, from the closest blocks upstream.
    fn group_size(&self, node: usize) -> u32 {
        let mut seen = vec![false; self.sc.nodes.len()];
        let mut stack = vec![node];
        while let Some(i) = stack.pop() {
            for e in &self.into[i] {
                let from = self.index[self.sc.edges[*e].from.as_str()];
                if let NodeKind::Batch(c) = &self.sc.nodes[from].kind {
                    return c.size;
                }
                if !std::mem::replace(&mut seen[from], true) {
                    stack.push(from);
                }
            }
        }
        1
    }

    /// Mean time, in hours, that an entity keeps a pool after taking it at a
    /// block, waits not included.
    fn holding(&self, seize: usize, pool: &str, mix: &[f64], splits: &[Vec<(Vec<f64>, bool)>]) -> f64 {
        let (n, k) = (self.sc.nodes.len(), mix.len());
        let total: f64 = mix.iter().sum();
        if total <= 0.0 {
            return 0.0;
        }
        let mut now = vec![vec![0.0; k]; n];
        now[seize] = mix.iter().map(|f| f / total).collect();
        let mut hours = 0.0;
        for step in 0..500 {
            let mut next = vec![vec![0.0; k]; n];
            let mut left = 0.0;
            for i in 0..n {
                let gives = matches!(&self.sc.nodes[i].kind, NodeKind::Release(c) if c.pools.is_empty() || c.pools.iter().any(|p| p == pool));
                if gives || (step > 0 && i == seize) {
                    continue;
                }
                for c in (0..k).filter(|c| now[i][*c] > 0.0) {
                    left += now[i][c];
                    hours += now[i][c] * self.time(i, c);
                    for (e, share) in self.out[i].iter().zip(&splits[i][c].0) {
                        next[self.target(*e)][c] += now[i][c] * share.min(1.0);
                    }
                }
            }
            now = next;
            if left < 1e-6 {
                break;
            }
        }
        hours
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
            NodeKind::Queue(_) | NodeKind::Router(_) | NodeKind::Assign(_) | NodeKind::Release(_) | NodeKind::Gate(_) if depth < 8 => {
                self.out[node].iter().map(|e| self.strength(self.target(*e), depth + 1)).sum()
            }
            _ => 1.0,
        }
    }

    /// Share of a category that follows each output, and whether it is exact.
    fn split(&self, node: usize, category: usize) -> (Vec<f64>, bool) {
        let out: Vec<&Edge> = self.out[node].iter().map(|e| &self.sc.edges[*e]).collect();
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
            NodeKind::Separate(c) if c.mode == SeparateMode::Duplicate => {
                let mut share = vec![0.0; n];
                (0..=c.copies as usize).filter(|_| n > 0).for_each(|i| share[i % n] += 1.0);
                (share, true)
            }
            // The categories inside a group are not tracked.
            NodeKind::Separate(_) => (by(out.iter().map(|e| e.weight).collect()), false),
            _ => (by(out.iter().map(|e| e.weight).collect()), true),
        }
    }
}

/// Shares the work among the pools that can do it so that they are as evenly
/// loaded as possible: if one still has too much, no other share avoids it.
fn balance(wants: &[(Vec<usize>, f64)], units: &[f64]) -> Vec<f64> {
    let mut loads = vec![0.0; units.len()];
    let mut parts: Vec<Vec<f64>> = wants.iter().map(|(options, _)| vec![0.0; options.len()]).collect();
    for round in 0..200 {
        let mut change = 0.0f64;
        for ((options, work), part) in wants.iter().zip(&mut parts) {
            for (p, x) in options.iter().zip(part.iter()) {
                loads[*p] -= x;
            }
            // Fill first the pools with the lowest level.
            let mut order: Vec<usize> = (0..options.len()).filter(|k| units[options[*k]] > 0.0).collect();
            let level = |k: usize| loads[options[k]] / units[options[k]];
            order.sort_by(|a, b| level(*a).total_cmp(&level(*b)));
            let (mut load, mut size, mut top) = (*work, 0.0, 0.0);
            for k in &order {
                if size > 0.0 && level(*k) >= top {
                    break;
                }
                load += loads[options[*k]];
                size += units[options[*k]];
                top = load / size;
            }
            let new: Vec<f64> = match order.is_empty() {
                // Without units anywhere, the first pool gets the blame.
                true => (0..options.len()).map(|k| if k == 0 { *work } else { 0.0 }).collect(),
                false => options.iter().map(|p| (top * units[*p] - loads[*p]).max(0.0)).collect(),
            };
            for (p, x) in options.iter().zip(&new) {
                loads[*p] += x;
            }
            change = part.iter().zip(&new).map(|(a, b)| (a - b).abs()).fold(change, f64::max);
            *part = new;
        }
        if round > 0 && change < 1e-9 {
            break;
        }
    }
    loads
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
        certain[i] = c.max_entities.is_none() && !matches!(c.arrivals, ArrivalProcess::Trace { repeat_every_sec: None, .. });
        if let ArrivalProcess::Trace { categories, .. } = &c.arrivals {
            for x in categories {
                external[i][net.category(x)] += rate / categories.len() as f64;
            }
            if !categories.is_empty() {
                continue;
            }
        }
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
            let work: f64 = flow.iter().enumerate().map(|(x, f)| f * net.time(i, x)).sum();
            let per = if total > 0.0 { work / total } else { mean(&c.service) / HOUR };
            Some(if per > 0.0 { net.channels[i] / per } else { f64::INFINITY })
        }
        _ => None,
    };
    let mut flow = external.clone();
    let mut edges = vec![vec![0.0; k]; sc.edges.len()];
    for _ in 0..600 {
        let mut next = external.clone();
        let mut crossing = vec![vec![0.0; k]; sc.edges.len()];
        for i in 0..n {
            let total: f64 = flow[i].iter().sum();
            let pass = limit(i, &flow[i]).map_or(1.0, |c| if total > c { c / total } else { 1.0 });
            let leaving = net.passed(i, &flow[i], &edges);
            for (c, f) in leaving.iter().enumerate().filter(|(_, f)| **f > 0.0) {
                for (e, share) in net.out[i].iter().zip(&splits[i][c].0) {
                    crossing[*e][c] += f * pass * share;
                    next[net.target(*e)][c] += f * pass * share;
                }
            }
        }
        let change = flow.iter().flatten().zip(next.iter().flatten()).map(|(a, b)| (a - b).abs() / b.abs().max(1.0)).fold(0.0, f64::max);
        (flow, edges) = (next, crossing);
        if change < 1e-9 {
            break;
        }
    }
    // Doubts travel downstream.
    for _ in 0..n {
        for i in 0..n {
            let sure = certain[i] && (0..k).all(|c| flow[i][c] <= 0.0 || splits[i][c].1);
            for e in net.out[i].iter().filter(|_| !sure) {
                certain[net.target(*e)] = false;
            }
        }
    }
    // Units busy on average in every pool.
    let mut wants: Vec<(Vec<usize>, f64)> = Vec::new();
    for (j, m) in sc.nodes.iter().enumerate() {
        for need in m.kind.needs() {
            let hours = match m.kind {
                NodeKind::Seize(_) => flow[j].iter().sum::<f64>() * net.holding(j, &need.pool_id, &flow[j], &splits),
                _ => flow[j].iter().enumerate().map(|(x, f)| f * net.time(j, x)).sum::<f64>(),
            };
            wants.push((need.options().filter_map(|p| net.index.get(p.as_str()).copied()).collect(), f64::from(need.units) * hours));
        }
    }
    let loads = balance(&wants, &net.channels);
    let loses = |i: usize| {
        let feeds = |f: fn(&NodeKind) -> bool| (0..n).any(|q| f(&sc.nodes[q].kind) && net.out[q].iter().any(|e| net.target(*e) == i));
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
                let load = loads[i];
                sure &= sc.nodes.iter().enumerate().all(|(j, m)| certain[j] || m.kind.needs().iter().flat_map(|r| r.options()).all(|p| *p != node.id));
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
