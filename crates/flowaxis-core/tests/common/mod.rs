#![allow(dead_code)]
//! Small builders shared by the integration tests.

use flowaxis_core::*;

pub fn node(id: &str, kind: NodeKind) -> Node {
    Node { id: id.into(), name: id.into(), x: 0.0, y: 0.0, kind, cost: CostConfig::default() }
}
pub fn exp(mean: f64) -> Distribution {
    Distribution::Exponential { mean }
}
pub fn fixed(value: f64) -> Distribution {
    Distribution::Deterministic { value }
}
pub fn class(category: &str, weight: f64, priority: i32) -> EntityClass {
    EntityClass { category: category.into(), weight, priority, attributes: Default::default() }
}
pub fn source(arrivals: ArrivalProcess) -> SourceConfig {
    SourceConfig { arrivals, batch_size: 1, max_entities: None, classes: vec![] }
}
pub fn poisson(rate_per_hour: f64) -> SourceConfig {
    source(ArrivalProcess::Poisson { rate_per_hour })
}
pub fn every(sec: f64) -> SourceConfig {
    source(ArrivalProcess::Interarrival { distribution: fixed(sec) })
}
pub fn server(capacity: u32, service: Distribution) -> ServerConfig {
    ServerConfig {
        capacity,
        schedule_id: None,
        shift_policy: ShiftPolicy::FinishCurrent,
        service,
        service_overrides: vec![],
        setup: None,
        failures: None,
        resources: vec![],
        resource_priority: 0,
        priority_preemption: false,
    }
}
pub fn pool(capacity: u32) -> NodeKind {
    NodeKind::ResourcePool(PoolConfig { capacity, schedule_id: None })
}
pub fn router(rule: RoutingRule, overflow_threshold: Option<u32>) -> NodeKind {
    NodeKind::Router(RouterConfig { rule, overflow_threshold })
}
pub fn sink() -> NodeKind {
    NodeKind::Sink(SinkConfig::default())
}
/// Edges are written as "a>b".
pub fn scenario(nodes: Vec<Node>, edges: &[&str]) -> Scenario {
    let mut s = Scenario::empty("s", "s");
    s.nodes = nodes;
    s.edges = edges
        .iter()
        .enumerate()
        .map(|(i, e)| {
            let (from, to) = e.split_once('>').unwrap();
            Edge { id: format!("e{i}"), from: from.into(), to: to.into(), weight: 1.0, condition: None }
        })
        .collect();
    s
}
/// Source, queue, station and sink.
pub fn line(src: SourceConfig, q: QueueConfig, srv: ServerConfig) -> Scenario {
    scenario(
        vec![node("src", NodeKind::Source(src)), node("q", NodeKind::Queue(q)), node("srv", NodeKind::Server(srv)), node("out", sink())],
        &["src>q", "q>srv", "srv>out"],
    )
}
pub fn cfg(horizon_h: f64, warmup_h: f64, replications: u32) -> RunConfig {
    RunConfig { horizon_sec: horizon_h * HOUR, warmup_sec: warmup_h * HOUR, replications, seed: 12_345, ..Default::default() }
}
pub fn calendar() -> Calendar {
    Calendar::default()
}
pub fn run(s: &Scenario, c: &RunConfig) -> MonteCarloResult {
    run_monte_carlo(s, &calendar(), c, &Control::default()).unwrap()
}
pub fn stats<'a>(r: &'a MonteCarloResult, id: &str) -> &'a monte_carlo::NodeStats {
    r.nodes.iter().find(|n| n.node_id == id).unwrap()
}
pub fn kpi(r: &MonteCarloResult, k: &str) -> f64 {
    r.kpi(k).unwrap()
}
/// The theoretical value lies inside the 95% interval, and that interval is
/// narrow enough for the check to mean something.
#[track_caller]
pub fn assert_ci(e: &stats::Estimate, theory: f64, precision: f64) {
    let hw = 0.5 * (e.ci_high - e.ci_low);
    assert!(hw < precision * theory, "interval too wide: {hw} for {theory}");
    assert!(e.ci_low <= theory && theory <= e.ci_high, "{theory} outside [{}, {}]", e.ci_low, e.ci_high);
}
#[track_caller]
pub fn close(a: f64, b: f64, rel: f64) {
    assert!((a - b).abs() <= rel * b.abs().max(1e-12), "{a} is not within {rel} of {b}");
}
