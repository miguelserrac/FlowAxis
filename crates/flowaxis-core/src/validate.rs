//! Structural and semantic checks of a scenario.

use crate::dist;
use crate::model::*;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum Severity {
    /// The scenario cannot be simulated.
    Error,
    /// The scenario runs, but something looks unintended.
    Warning,
}

/// One finding. `code` is stable and used by the interface to translate the text.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Issue {
    pub severity: Severity,
    pub code: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub node_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub edge_id: Option<String>,
    /// Extra data for the message, such as an unknown identifier.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub detail: Option<String>,
    pub message: String,
    /// True when the problem is an incoherent definition (rejected by editing
    /// operations) and not just an unfinished model.
    #[serde(skip)]
    pub structural: bool,
}

#[derive(Default)]
struct Report(Vec<Issue>);

impl Report {
    fn push(&mut self, sev: Severity, structural: bool, code: &str, node: Option<&Node>, detail: Option<&str>, msg: String) {
        self.0.push(Issue {
            severity: sev,
            code: code.into(),
            node_id: node.map(|n| n.id.clone()),
            edge_id: None,
            detail: detail.map(Into::into),
            message: msg,
            structural,
        });
    }
    fn bad(&mut self, code: &str, n: &Node, detail: &str, msg: &str) {
        self.push(Severity::Error, true, code, Some(n), Some(detail), format!("{}: {msg}", n.name));
    }
    fn dist(&mut self, n: &Node, field: &str, d: &Distribution) {
        if let Err(e) = dist::check(d) {
            self.push(
                Severity::Error,
                true,
                "invalid_distribution",
                Some(n),
                Some(&format!("{field}: {e}")),
                format!("{}: invalid distribution in {field}: {e}", n.name),
            );
        }
    }
    fn edge(&mut self, code: &str, e: &Edge, msg: String) {
        self.0.push(Issue {
            severity: Severity::Error,
            code: code.into(),
            node_id: None,
            edge_id: Some(e.id.clone()),
            detail: None,
            message: msg,
            structural: true,
        });
    }
}

/// Problems that make the definition itself incoherent. Editing operations
/// refuse any change that introduces one of these.
pub fn validate_structure(sc: &Scenario) -> Vec<Issue> {
    let mut v = validate(sc);
    v.retain(|i| i.structural);
    v
}

/// Full validation: structure, connectivity and suspicious settings.
pub fn validate(sc: &Scenario) -> Vec<Issue> {
    let mut r = Report::default();
    let mut by_id: HashMap<&str, &Node> = HashMap::new();
    for n in &sc.nodes {
        if n.id.is_empty() || n.id.len() > 64 {
            r.bad("invalid_id", n, &n.id, "identifiers must have 1 to 64 characters");
        }
        if by_id.insert(&n.id, n).is_some() {
            r.bad("duplicate_id", n, &n.id, "duplicated identifier");
        }
        if !(n.x.is_finite() && n.y.is_finite()) {
            r.bad("invalid_position", n, "", "the position must be finite");
        }
        let c = &n.cost;
        if [c.fixed_per_hour, c.active_per_hour, c.idle_per_hour, c.holding_per_hour, c.abandon_penalty, c.sla_penalty, c.revenue_per_entity]
            .iter()
            .any(|v| !v.is_finite() || *v < 0.0)
        {
            r.bad("invalid_cost", n, "", "costs must be zero or positive");
        }
    }

    let mut sched = HashSet::new();
    for s in &sc.schedules {
        let ok = s.values.len() == SLOTS && s.values.iter().all(|v| v.is_finite() && *v >= 0.0);
        let too_big = s.kind == ScheduleKind::Capacity && s.peak() > f64::from(MAX_CHANNELS);
        if !ok || too_big || !sched.insert(s.id.as_str()) || s.id.is_empty() {
            r.push(
                Severity::Error,
                true,
                "invalid_schedule",
                None,
                Some(&s.name),
                format!("schedule `{}` needs a unique id and 168 valid hourly values", s.name),
            );
        }
    }

    let kind_of = |id: &str| by_id.get(id).map(|n| &n.kind);
    let destination = |id: &str| {
        matches!(kind_of(id), Some(NodeKind::Queue(_) | NodeKind::Server(_) | NodeKind::Router(_) | NodeKind::Sink(_)))
    };

    for n in &sc.nodes {
        if let Some(s) = n.kind.schedule_id() {
            match sc.schedule(s) {
                None => r.bad("unknown_schedule", n, s, &format!("unknown schedule `{s}`")),
                Some(d) if d.values.iter().all(|v| *v <= 0.0) => r.push(
                    Severity::Warning,
                    false,
                    "empty_schedule",
                    Some(n),
                    Some(&d.name),
                    format!("{}: schedule `{}` is zero all week", n.name, d.name),
                ),
                _ => {}
            }
        }
        match &n.kind {
            NodeKind::Source(c) => {
                match &c.arrivals {
                    ArrivalProcess::Poisson { rate_per_hour } => {
                        if !(rate_per_hour.is_finite() && *rate_per_hour > 0.0) {
                            r.bad("invalid_rate", n, "rate_per_hour", "the arrival rate must be positive");
                        }
                    }
                    ArrivalProcess::Interarrival { distribution } => {
                        r.dist(n, "arrivals", distribution);
                        if matches!(distribution, Distribution::Deterministic { value } if *value <= 0.0) {
                            r.bad("invalid_rate", n, "arrivals", "the time between arrivals must be positive");
                        }
                    }
                    ArrivalProcess::Nhpp { multiplier, .. } => {
                        if !(multiplier.is_finite() && *multiplier > 0.0) {
                            r.bad("invalid_rate", n, "multiplier", "the rate multiplier must be positive");
                        }
                    }
                }
                if c.batch_size == 0 || c.batch_size > 100_000 {
                    r.bad("invalid_batch", n, "", "the batch size must be between 1 and 100000");
                }
                if c.max_entities == Some(0) {
                    r.bad("invalid_limit", n, "", "the entity limit must be positive");
                }
                if !c.classes.is_empty()
                    && (c.classes.iter().any(|k| !k.weight.is_finite() || k.weight < 0.0 || k.category.is_empty())
                        || c.classes.iter().map(|k| k.weight).sum::<f64>() <= 0.0)
                {
                    r.bad("invalid_classes", n, "", "entity classes need a category and non-negative weights with a positive sum");
                }
                for k in &c.classes {
                    for (key, a) in &k.attributes {
                        if let AttrInit::Sampled(d) = a {
                            r.dist(n, key, d);
                        }
                    }
                }
            }
            NodeKind::Queue(c) => {
                if c.capacity == Some(0) {
                    r.bad("invalid_capacity", n, "", "the queue capacity must be positive");
                }
                if let Some(rg) = &c.reneging {
                    r.dist(n, "patience", &rg.patience);
                }
                for d in [c.divert_to.as_deref(), c.reneging.as_ref().and_then(|g| g.divert_to.as_deref())].into_iter().flatten() {
                    if !destination(d) || d == n.id {
                        r.bad("invalid_divert", n, d, &format!("invalid diversion target `{d}`"));
                    }
                }
            }
            NodeKind::Server(c) => {
                if c.schedule_id.is_none() && (c.capacity == 0 || c.capacity > MAX_CHANNELS) {
                    r.bad("invalid_capacity", n, "", "a station needs between 1 and 1000 channels");
                }
                r.dist(n, "service", &c.service);
                for o in &c.service_overrides {
                    r.dist(n, &o.category, &o.distribution);
                }
                if let Some(d) = &c.setup {
                    r.dist(n, "setup", d);
                }
                if let Some(f) = &c.failures {
                    r.dist(n, "mtbf", &f.mtbf);
                    r.dist(n, "mttr", &f.mttr);
                    if dist::check(&f.mtbf).is_ok() && dist::Dist::compile(&f.mtbf).mean() < 1.0 {
                        r.bad("invalid_mtbf", n, "", "the mean time between failures must be at least one second");
                    }
                }
                let mut pools = HashSet::new();
                for q in &c.resources {
                    match kind_of(&q.pool_id) {
                        Some(NodeKind::ResourcePool(p)) => {
                            let peak = p
                                .schedule_id
                                .as_deref()
                                .and_then(|s| sc.schedule(s))
                                .map_or(p.capacity, |s| s.peak().round() as u32);
                            if q.units == 0 || !pools.insert(&q.pool_id) {
                                r.bad("invalid_resource", n, &q.pool_id, "resource needs must be positive and not repeated");
                            } else if q.units > peak {
                                r.push(
                                    Severity::Error,
                                    false,
                                    "resource_too_small",
                                    Some(n),
                                    Some(&q.pool_id),
                                    format!("{}: needs {} units but the pool never has more than {peak}", n.name, q.units),
                                );
                            }
                        }
                        _ => r.bad("unknown_resource", n, &q.pool_id, &format!("unknown resource pool `{}`", q.pool_id)),
                    }
                }
            }
            NodeKind::ResourcePool(c) => {
                if c.schedule_id.is_none() && c.capacity == 0 {
                    r.bad("invalid_capacity", n, "", "the pool capacity must be positive");
                }
            }
            NodeKind::Sink(c) => {
                if c.sla_target_sec.is_some_and(|s| !(s.is_finite() && s > 0.0)) {
                    r.bad("invalid_sla", n, "", "the SLA target must be positive");
                }
            }
            NodeKind::Router(_) => {}
        }
    }

    let mut edge_ids = HashSet::new();
    let mut pairs = HashSet::new();
    for e in &sc.edges {
        let label = format!("{} -> {}", e.from, e.to);
        if e.id.is_empty() || !edge_ids.insert(&e.id) {
            r.edge("duplicate_id", e, format!("duplicated edge identifier `{}`", e.id));
        }
        if !matches!(
            kind_of(&e.from),
            Some(NodeKind::Source(_) | NodeKind::Queue(_) | NodeKind::Server(_) | NodeKind::Router(_))
        ) || !destination(&e.to)
        {
            r.edge("invalid_edge", e, format!("{label}: these nodes cannot be connected"));
        } else if !pairs.insert((&e.from, &e.to)) {
            r.edge("duplicate_edge", e, format!("{label}: the connection already exists"));
        }
        if !(e.weight.is_finite() && e.weight >= 0.0) {
            r.edge("invalid_weight", e, format!("{label}: the weight must be zero or positive"));
        }
        if e.condition.as_ref().is_some_and(|c| c.clauses.is_empty() || c.clauses.iter().any(|k| k.field.is_empty())) {
            r.edge("invalid_condition", e, format!("{label}: the condition is incomplete"));
        }
    }
    if r.0.iter().any(|i| i.structural) {
        return r.0;
    }
    connectivity(sc, &mut r);
    if !r.0.iter().any(|i| i.severity == Severity::Error) {
        circular_waits(sc, &mut r);
        overload(sc, &mut r);
    }
    r.0
}

/// Stations and blocking queues that hold their entities until the next one has
/// room can end up waiting for each other when they form a loop.
fn circular_waits(sc: &Scenario, r: &mut Report) {
    let bounded = |id: &str| {
        matches!(sc.node(id).map(|n| &n.kind), Some(NodeKind::Server(_)))
            || matches!(sc.node(id).map(|n| &n.kind), Some(NodeKind::Queue(c)) if c.capacity.is_some() && c.full_policy == FullPolicy::Blocking && c.reneging.is_none())
    };
    let at = |id: &str| sc.nodes.iter().position(|n| n.id == id).unwrap_or(0) as u32;
    let adj: Vec<Vec<u32>> = sc
        .nodes
        .iter()
        .map(|n| {
            let mut to = Vec::new();
            let mut seen = HashSet::new();
            let mut stack: Vec<&str> = if bounded(&n.id) { vec![&n.id] } else { vec![] };
            while let Some(i) = stack.pop() {
                for e in sc.edges.iter().filter(|e| e.from == i) {
                    if !seen.insert(e.to.as_str()) {
                        continue;
                    }
                    if matches!(sc.node(&e.to).map(|n| &n.kind), Some(NodeKind::Router(_))) {
                        stack.push(&e.to);
                    } else if bounded(&e.to) && e.to != n.id {
                        to.push(at(&e.to));
                    }
                }
            }
            to
        })
        .collect();
    let loops = crate::compile::on_cycles(&adj);
    if let Some(first) = loops.iter().map(|i| &sc.nodes[*i as usize]).find(|n| matches!(n.kind, NodeKind::Queue(_))).or(loops.first().map(|i| &sc.nodes[*i as usize])) {
        let names: Vec<&str> = loops.iter().map(|i| sc.nodes[*i as usize].name.as_str()).collect();
        r.push(
            Severity::Warning,
            false,
            "deadlock_risk",
            Some(first),
            Some(&names.join(", ")),
            format!("{}: loop of blocks that wait for each other ({}); they can block forever", first.name, names.join(", ")),
        );
    }
}

/// Stations and pools that receive more work than they can do on average.
fn overload(sc: &Scenario, r: &mut Report) {
    for t in crate::traffic::estimate_traffic(sc) {
        let (Some(rho), Some(n)) = (t.rho, sc.node(&t.node_id)) else { continue };
        // A schedule that never opens is reported on its own.
        if !t.certain || !(0.9995..1e6).contains(&rho) {
            continue;
        }
        let (code, what) = if t.lossy { ("overload_loss", "part of it will leave without service") } else { ("overload", "the queue will grow without limit") };
        r.push(
            Severity::Warning,
            false,
            code,
            Some(n),
            Some(&format!("ρ = {rho:.2}")),
            format!("{}: receives {rho:.2} times the work it can do; {what}", n.name),
        );
    }
}

fn connectivity(sc: &Scenario, r: &mut Report) {
    let err = Severity::Error;
    let n = sc.nodes.len();
    let index: HashMap<&str, usize> = sc.nodes.iter().enumerate().map(|(i, n)| (n.id.as_str(), i)).collect();
    let mut fwd = vec![Vec::new(); n];
    let mut has_in = vec![false; n];
    for e in &sc.edges {
        fwd[index[e.from.as_str()]].push(index[e.to.as_str()]);
        has_in[index[e.to.as_str()]] = true;
    }
    // Diversions are paths too, but they do not replace the normal exit.
    let mut all = fwd.clone();
    for (i, node) in sc.nodes.iter().enumerate() {
        if let NodeKind::Queue(c) = &node.kind {
            for d in c.divert_to.iter().chain(c.reneging.iter().filter_map(|g| g.divert_to.as_ref())) {
                all[i].push(index[d.as_str()]);
                has_in[index[d.as_str()]] = true;
            }
        }
    }
    let is = |i: usize, f: fn(&NodeKind) -> bool| f(&sc.nodes[i].kind);
    let source = |k: &NodeKind| matches!(k, NodeKind::Source(_));
    let sink = |k: &NodeKind| matches!(k, NodeKind::Sink(_));

    if !(0..n).any(|i| is(i, source)) {
        r.push(err, false, "no_source", None, None, "the model has no source".into());
    }
    if !(0..n).any(|i| is(i, sink)) {
        r.push(err, false, "no_sink", None, None, "the model has no sink".into());
    }

    let sweep = |adj: &[Vec<usize>], start: Vec<usize>| {
        let mut seen = vec![false; n];
        let mut stack = start;
        while let Some(i) = stack.pop() {
            if !std::mem::replace(&mut seen[i], true) {
                stack.extend(&adj[i]);
            }
        }
        seen
    };
    let mut back = vec![Vec::new(); n];
    for (i, o) in all.iter().enumerate() {
        for t in o {
            back[*t].push(i);
        }
    }
    let from_source = sweep(&all, (0..n).filter(|i| is(*i, source)).collect());
    let to_sink = sweep(&back, (0..n).filter(|i| is(*i, sink)).collect());

    for (i, node) in sc.nodes.iter().enumerate() {
        if let NodeKind::ResourcePool(_) = node.kind {
            let used = sc.nodes.iter().any(|m| matches!(&m.kind, NodeKind::Server(s) if s.resources.iter().any(|q| q.pool_id == node.id)));
            if !used {
                r.push(Severity::Warning, false, "unused_pool", Some(node), None, format!("{}: no station uses this pool", node.name));
            }
            continue;
        }
        if !is(i, sink) && fwd[i].is_empty() {
            r.push(err, false, "no_output", Some(node), None, format!("{}: has no output connection", node.name));
        } else if from_source[i] && !to_sink[i] {
            r.push(err, false, "no_exit", Some(node), None, format!("{}: entities are trapped in a cycle without exit", node.name));
        }
        if !is(i, source) && !has_in[i] {
            r.push(Severity::Warning, false, "orphan", Some(node), None, format!("{}: receives no entities", node.name));
        } else if !from_source[i] {
            r.push(Severity::Warning, false, "unreachable", Some(node), None, format!("{}: cannot be reached from any source", node.name));
        }
        if let NodeKind::Router(c) = &node.kind {
            let outs: Vec<&Edge> = sc.edges.iter().filter(|e| e.from == node.id).collect();
            if c.rule == RoutingRule::Conditional && !outs.is_empty() && outs.iter().all(|e| e.condition.is_some()) {
                r.push(
                    Severity::Warning,
                    false,
                    "no_default_path",
                    Some(node),
                    None,
                    format!("{}: no default path; unmatched entities follow the last edge", node.name),
                );
            }
            if c.rule == RoutingRule::Probabilistic && !outs.is_empty() && outs.iter().map(|e| e.weight).sum::<f64>() <= 0.0 {
                r.push(err, false, "zero_weights", Some(node), None, format!("{}: every output weight is zero", node.name));
            }
        }
    }

    // A loop without any station would never advance the clock.
    let instant = |k: &NodeKind| matches!(k, NodeKind::Router(_) | NodeKind::Queue(_));
    let loops: Vec<Vec<usize>> = (0..n)
        .map(|i| if is(i, instant) { fwd[i].iter().copied().filter(|t| is(*t, instant)).collect() } else { vec![] })
        .collect();
    for i in (0..n).filter(|i| is(*i, instant)) {
        if sweep(&loops, loops[i].clone())[i] {
            let node = &sc.nodes[i];
            r.push(err, false, "instant_loop", Some(node), None, format!("{}: belongs to a loop without any station", node.name));
        }
    }
}
