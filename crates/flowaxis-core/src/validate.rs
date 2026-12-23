//! Structural and semantic checks of a scenario.

use crate::compile::CompiledModel;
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

/// Largest group or number of pieces.
const MAX_GROUP: u32 = 10_000;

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

/// Longest text of a note, in bytes.
const MAX_NOTE: usize = 8_000;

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
        if [c.fixed_per_hour, c.active_per_hour, c.idle_per_hour, c.holding_per_hour, c.abandon_penalty, c.sla_penalty, c.revenue_per_entity, c.per_use]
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

    let mut notes = HashSet::new();
    for n in &sc.notes {
        let sized = [n.w, n.h].iter().all(|v| (20.0..=100_000.0).contains(v)) && n.x.is_finite() && n.y.is_finite();
        if n.id.is_empty() || !notes.insert(n.id.as_str()) || !sized || n.text.len() > MAX_NOTE || n.color > 6 {
            let title: String = n.text.chars().take(40).collect();
            r.push(
                Severity::Error,
                true,
                "invalid_note",
                None,
                Some(&title),
                format!("frame or note `{}` needs a unique id, a size from 20 to 100000, a color from 0 to 6 and at most {MAX_NOTE} bytes of text", n.id),
            );
        }
    }

    let kind_of = |id: &str| by_id.get(id).map(|n| &n.kind);
    let destination = |id: &str| {
        !matches!(kind_of(id), None | Some(NodeKind::Source(_) | NodeKind::ResourcePool(_)))
    };

    let needs = |n: &Node, list: &[ResourceNeed], r: &mut Report| {
        let mut pools = HashSet::new();
        for q in list {
            let mut options = HashSet::new();
            let mut enough = false;
            let mut peaks = 0;
            for p in q.options() {
                let Some(NodeKind::ResourcePool(c)) = kind_of(p) else {
                    r.bad("unknown_resource", n, p, &format!("unknown resource pool `{p}`"));
                    return;
                };
                let peak = c.schedule_id.as_deref().and_then(|s| sc.schedule(s)).map_or(c.capacity, |s| s.peak().round() as u32);
                enough |= q.units <= peak;
                peaks = peaks.max(peak);
                if !options.insert(p) {
                    r.bad("invalid_resource", n, p, "an alternative resource is repeated");
                }
            }
            if q.units == 0 || !pools.insert(&q.pool_id) {
                r.bad("invalid_resource", n, &q.pool_id, "resource needs must be positive and not repeated");
            } else if !enough {
                r.push(
                    Severity::Error,
                    false,
                    "resource_too_small",
                    Some(n),
                    Some(&q.pool_id),
                    format!("{}: needs {} units but the pool never has more than {peaks}", n.name, q.units),
                );
            }
        }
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
                    ArrivalProcess::Appointments { lateness_mean_sec, lateness_sd_sec, no_show_pct, .. } => {
                        let near = |v: f64| v.is_finite() && v.abs() <= 7.0 * 24.0 * HOUR;
                        if !near(*lateness_mean_sec) || !near(*lateness_sd_sec) || *lateness_sd_sec < 0.0 || !(0.0..=100.0).contains(no_show_pct) {
                            r.bad("invalid_agenda", n, "", "check the punctuality of the appointments and the share of absences (0 to 100)");
                        }
                    }
                    ArrivalProcess::Trace { times_sec, categories, repeat_every_sec } => {
                        let last = times_sec.last().copied().unwrap_or(0.0);
                        if times_sec.is_empty() {
                            r.push(Severity::Error, false, "empty_trace", Some(n), None, format!("{}: there are no recorded arrivals", n.name));
                        } else if times_sec.len() > MAX_TRACE
                            || !times_sec.iter().all(|t| t.is_finite() && *t >= 0.0)
                            || !times_sec.is_sorted()
                            || !(categories.is_empty() || categories.len() == times_sec.len())
                            || categories.iter().any(String::is_empty)
                            || repeat_every_sec.is_some_and(|e| !(e.is_finite() && e >= last && e > 0.0))
                        {
                            r.bad("invalid_trace", n, "", "recorded arrivals need up to 50000 increasing instants, one category for each (or none) and a repetition longer than the record");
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
                    if !destination(d) || d == n.id || matches!(kind_of(d), Some(NodeKind::Assembly(_))) {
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
                needs(n, &c.resources, &mut r);
                if c.priority_preemption && n_feeders(sc, &n.id).any(|q| matches!(&q.kind, NodeKind::Queue(k) if k.discipline != Discipline::Priority)) {
                    r.push(
                        Severity::Warning,
                        false,
                        "preemption_order",
                        Some(n),
                        None,
                        format!("{}: only the first of the queue can interrupt; use the priority discipline before it", n.name),
                    );
                }
            }
            NodeKind::Delay(c) => {
                r.dist(n, "duration", &c.duration);
                for o in &c.overrides {
                    r.dist(n, &o.category, &o.distribution);
                }
            }
            NodeKind::Seize(c) => {
                needs(n, &c.resources, &mut r);
                if c.resources.is_empty() {
                    r.push(Severity::Error, false, "no_resources", Some(n), None, format!("{}: choose the resources that it takes", n.name));
                }
            }
            NodeKind::Release(c) => {
                for p in &c.pools {
                    if !matches!(kind_of(p), Some(NodeKind::ResourcePool(_))) {
                        r.bad("unknown_resource", n, p, &format!("unknown resource pool `{p}`"));
                    }
                }
                let taken = |p: &String| sc.nodes.iter().any(|m| matches!(&m.kind, NodeKind::Seize(s) if s.resources.iter().any(|q| q.options().any(|o| o == p))));
                let any = sc.nodes.iter().any(|m| matches!(m.kind, NodeKind::Seize(_)));
                if !any || c.pools.iter().any(|p| !taken(p)) {
                    r.push(Severity::Warning, false, "nothing_to_release", Some(n), None, format!("{}: no block takes what this one gives back", n.name));
                }
            }
            NodeKind::Assign(c) => {
                for o in &c.operations {
                    let number = !matches!(o.value, AttrInit::Text(_));
                    let ok = match o.target.as_str() {
                        "" => false,
                        "category" => o.op == AssignOp::Set && matches!(&o.value, AttrInit::Text(t) if !t.is_empty()),
                        "priority" => number,
                        _ => number || o.op == AssignOp::Set,
                    };
                    if !ok || matches!(o.value, AttrInit::Number(x) if !x.is_finite()) {
                        r.bad("invalid_assignment", n, &o.target, "a category needs a text, and the priority and any sum or product need a number");
                    }
                    if let AttrInit::Sampled(d) = &o.value {
                        r.dist(n, &o.target, d);
                    }
                }
                if c.operations.is_empty() {
                    r.push(Severity::Warning, false, "empty_assign", Some(n), None, format!("{}: it does not change anything", n.name));
                }
            }
            NodeKind::Batch(c) => {
                if c.size == 0 || c.size > MAX_GROUP || c.max_wait_sec.is_some_and(|w| !(w.is_finite() && w > 0.0)) {
                    r.bad("invalid_group", n, "", "the size must be between 1 and 10000 and the maximum wait positive");
                }
            }
            NodeKind::Separate(c) => {
                if c.mode == SeparateMode::Duplicate && (c.copies == 0 || c.copies > 1_000) {
                    r.bad("invalid_group", n, "", "the number of copies must be between 1 and 1000");
                }
            }
            NodeKind::Assembly(c) => {
                if c.pieces.iter().any(|p| p.units == 0 || p.units > MAX_GROUP) {
                    r.bad("invalid_group", n, "", "the units of each piece must be between 1 and 10000");
                }
                let inputs: Vec<&Edge> = sc.edges.iter().filter(|e| e.to == n.id).collect();
                if inputs.len() == 1 && c.pieces.iter().all(|p| p.from != inputs[0].from || p.units == 1) {
                    r.push(Severity::Warning, false, "single_input", Some(n), None, format!("{}: with one input there is nothing to join", n.name));
                }
            }
            NodeKind::Gate(c) => {
                if c.schedule_id.is_none() {
                    r.push(Severity::Warning, false, "gate_open", Some(n), None, format!("{}: without a schedule it is always open", n.name));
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
        if matches!(kind_of(&e.from), None | Some(NodeKind::Sink(_) | NodeKind::ResourcePool(_))) || !destination(&e.to) {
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

/// Blocks that keep a place or a resource until the next one accepts can end up
/// waiting for each other.
fn circular_waits(sc: &Scenario, r: &mut Report) {
    let loops = CompiledModel::build(sc, &Calendar::default()).circular_waits();
    let nodes: Vec<&Node> = loops.iter().map(|i| &sc.nodes[*i as usize]).collect();
    if let Some(first) = nodes.iter().find(|n| matches!(n.kind, NodeKind::Queue(_))).or(nodes.first()) {
        let names = nodes.iter().map(|n| n.name.as_str()).collect::<Vec<_>>().join(", ");
        r.push(
            Severity::Warning,
            false,
            "deadlock_risk",
            Some(first),
            Some(&names),
            format!("{}: loop of blocks that wait for each other ({names}); they can block forever", first.name),
        );
    }
}

/// Queues connected directly to a node.
fn n_feeders<'a>(sc: &'a Scenario, id: &'a str) -> impl Iterator<Item = &'a Node> {
    sc.edges.iter().filter(move |e| e.to == id).filter_map(|e| sc.node(&e.from))
}

/// Stations and pools that receive more work than they can do on average, and
/// loops that create entities faster than they leave.
fn overload(sc: &Scenario, r: &mut Report) {
    let traffic = crate::traffic::estimate_traffic(sc);
    let of = |i: &Node| traffic.iter().find(|t| t.node_id == i.id);
    let sources: f64 = sc.nodes.iter().filter(|n| matches!(n.kind, NodeKind::Source(_))).filter_map(|n| Some(of(n)?.arrivals_per_hour)).sum();
    for n in sc.nodes.iter().filter(|n| matches!(&n.kind, NodeKind::Separate(c) if c.mode == SeparateMode::Duplicate)) {
        if of(n).is_some_and(|t| t.arrivals_per_hour.is_nan() || t.arrivals_per_hour > 1e6 * sources) {
            r.push(Severity::Warning, false, "endless_copies", Some(n), None, format!("{}: its copies come back and multiply without end", n.name));
        }
    }
    for t in traffic {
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
            let used = sc.nodes.iter().any(|m| m.kind.needs().iter().any(|q| q.options().any(|p| *p == node.id)));
            if !used {
                r.push(Severity::Warning, false, "unused_pool", Some(node), None, format!("{}: no block uses this pool", node.name));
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

    // A loop without any station or delay would never advance the clock.
    let instant = |k: &NodeKind| !matches!(k, NodeKind::Server(_) | NodeKind::Delay(_) | NodeKind::Source(_) | NodeKind::Sink(_) | NodeKind::ResourcePool(_));
    let loops: Vec<Vec<usize>> = (0..n)
        .map(|i| if is(i, instant) { fwd[i].iter().copied().filter(|t| is(*t, instant)).collect() } else { vec![] })
        .collect();
    for i in (0..n).filter(|i| is(*i, instant)) {
        if sweep(&loops, loops[i].clone())[i] {
            let node = &sc.nodes[i];
            r.push(err, false, "instant_loop", Some(node), None, format!("{}: belongs to a loop without any station or delay", node.name));
        }
    }
}
