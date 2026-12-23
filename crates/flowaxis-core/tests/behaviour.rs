//! Node policies, determinism, comparison, optimisation and persistence.

mod common;
use common::*;
use flowaxis_core::edit::{apply_edits, EditOp};
use flowaxis_core::optimize::Variable;
use flowaxis_core::templates::{build, Lang, Template};
use flowaxis_core::*;

const ALL: [Template; 8] = Template::ALL;

fn bits(r: &MonteCarloResult) -> String {
    let mut r = r.clone();
    (r.elapsed_ms, r.config.max_threads) = (0, 0);
    serde_json::to_string(&r).unwrap()
}

#[test]
fn same_seed_is_bit_identical_whatever_the_threads() {
    for t in ALL {
        let p = build(t, Lang::Es);
        let mut c = cfg(72.0, 12.0, 6);
        c.max_threads = 1;
        let a = run(&p.scenarios[0], &c);
        c.max_threads = 4;
        assert_eq!(bits(&a), bits(&run(&p.scenarios[0], &c)), "{t:?}");
        c.seed += 1;
        assert_ne!(bits(&a), bits(&run(&p.scenarios[0], &c)), "{t:?}");
    }
}

#[test]
fn templates_are_clean_and_stable() {
    for t in ALL {
        for lang in [Lang::Es, Lang::En] {
            let p = build(t, lang);
            assert!(p.scenarios[0].locked && p.scenarios.len() == 2);
            for s in &p.scenarios {
                assert_eq!(validate(s), vec![], "{t:?} {}", s.name);
            }
        }
        let r = run(&build(t, Lang::Es).scenarios[0], &cfg(168.0, 24.0, 10));
        assert_eq!(r.unstable_replications, 0);
        assert!(kpi(&r, "throughput_per_hour") > 1.0);
        // Everything that enters leaves, apart from the work in progress.
        assert!(kpi(&r, "wip_mean") < 200.0, "{t:?} wip {}", kpi(&r, "wip_mean"));
        // Engine memory stays within a few megabytes.
        assert!(r.engine_bytes < 4 << 20, "{t:?}: {} bytes", r.engine_bytes);
    }
}

#[test]
fn blocking_stops_the_upstream_station() {
    // Fast station, one-place blocking buffer, slow station.
    let nodes = |policy| {
        vec![
            node("src", NodeKind::Source(every(10.0))),
            node("q", NodeKind::Queue(QueueConfig::default())),
            node("fast", NodeKind::Server(server(1, fixed(10.0)))),
            node("buf", NodeKind::Queue(QueueConfig { capacity: Some(1), full_policy: policy, ..Default::default() })),
            node("slow", NodeKind::Server(server(1, fixed(40.0)))),
            node("out", sink()),
        ]
    };
    let edges = ["src>q", "q>fast", "fast>buf", "buf>slow", "slow>out"];
    let r = run(&scenario(nodes(FullPolicy::Blocking), &edges), &cfg(10.0, 1.0, 2));
    // Steady state: the fast station works 10 s and stays blocked 30 s.
    close(stats(&r, "fast").blocked_share, 0.75, 0.01);
    close(stats(&r, "fast").utilization.mean, 0.25, 0.01);
    close(kpi(&r, "throughput_per_hour"), 90.0, 0.02);
    assert_eq!(kpi(&r, "abandon_pct"), 0.0);
    let top = &r.bottlenecks[0];
    assert_eq!((top.node_id.as_str(), top.cause), ("slow", Some(bottleneck::RootCause::CapacitySaturation)));
    let fast = r.bottlenecks.iter().find(|b| b.node_id == "fast").unwrap();
    assert_eq!((fast.cause, fast.related_node.as_deref()), (Some(bottleneck::RootCause::DownstreamBlocking), Some("slow")));

    let r = run(&scenario(nodes(FullPolicy::Balking), &edges), &cfg(10.0, 1.0, 2));
    assert_eq!(stats(&r, "fast").blocked_share, 0.0);
    close(kpi(&r, "abandon_pct"), 75.0, 0.02);
}

#[test]
fn source_waits_outside_a_blocking_queue() {
    let q = QueueConfig { capacity: Some(1), full_policy: FullPolicy::Blocking, ..Default::default() };
    let mut src = every(10.0);
    src.max_entities = Some(20);
    let r = run(&line(src, q, server(1, fixed(30.0))), &cfg(1.0, 0.0, 1));
    assert_eq!(kpi(&r, "throughput_per_hour"), 20.0);
    // Entity k arrives at 10k and starts at 30k - 20: waits 20(k - 1).
    close(kpi(&r, "wait_mean"), 190.0, 1e-9);
}

#[test]
fn balking_and_reneging_divert_when_possible() {
    let s = |q: QueueConfig| {
        scenario(
            vec![
                node("src", NodeKind::Source(every(10.0))),
                node("q", NodeKind::Queue(q)),
                node("srv", NodeKind::Server(server(1, fixed(20.0)))),
                node("out", sink()),
                node("other", NodeKind::Sink(SinkConfig { sla_target_sec: None, counts_as_completed: false })),
            ],
            &["src>q", "q>srv", "srv>out"],
        )
    };
    let q = QueueConfig { capacity: Some(2), divert_to: Some("other".into()), ..Default::default() };
    let r = run(&s(q), &cfg(5.0, 1.0, 1));
    assert_eq!(kpi(&r, "abandon_pct"), 0.0);
    close(stats(&r, "other").served_per_hour.mean, 180.0, 0.01);
    close(stats(&r, "q").balked_per_hour, 180.0, 0.01);

    let q = QueueConfig { reneging: Some(Reneging { patience: fixed(60.0), divert_to: None }), ..Default::default() };
    let r = run(&s(q), &cfg(5.0, 1.0, 1));
    close(kpi(&r, "abandon_pct"), 50.0, 0.01);
    assert!(kpi(&r, "wait_p99") <= 60.0 * 1.02);
}

#[test]
fn spt_reduces_the_mean_wait() {
    let d = Distribution::Lognormal { mean: 80.0, std_dev: 90.0 };
    let q = |discipline| QueueConfig { discipline, ..Default::default() };
    let c = cfg(500.0, 20.0, 10);
    let fifo = run(&line(poisson(40.0), q(Discipline::Fifo), server(1, d.clone())), &c);
    let spt = run(&line(poisson(40.0), q(Discipline::Spt), server(1, d.clone())), &c);
    let lifo = run(&line(poisson(40.0), q(Discipline::Lifo), server(1, d)), &c);
    assert!(kpi(&spt, "wait_mean") < 0.7 * kpi(&fifo, "wait_mean"));
    // LIFO keeps the mean but stretches the tail.
    close(kpi(&lifo, "wait_mean"), kpi(&fifo, "wait_mean"), 0.06);
    assert!(kpi(&lifo, "wait_p99") > 1.3 * kpi(&fifo, "wait_p99"));
}

#[test]
fn failures_reduce_availability() {
    let mut srv = server(2, fixed(1.0));
    srv.failures = Some(Failures { mtbf: exp(9.0 * HOUR), mttr: exp(HOUR) });
    let r = run(&line(poisson(60.0), QueueConfig::default(), srv), &cfg(5_000.0, 50.0, 20));
    assert_ci(&stats(&r, "srv").occupancy, 0.1 + 0.9 * (60.0 / HOUR / 2.0) / 0.9, 0.05);
    close(stats(&r, "srv").down_share, 0.1, 0.05);
}

#[test]
fn interrupted_service_resumes_without_losing_time() {
    // One job of 100 s, one failure at 60 s lasting 500 s.
    let mut src = every(1.0);
    src.max_entities = Some(1);
    let mut srv = server(1, fixed(100.0));
    srv.failures = Some(Failures { mtbf: fixed(61.0), mttr: fixed(500.0) });
    let r = run(&line(src, QueueConfig::default(), srv), &cfg(1.0, 0.0, 1));
    // Starts at 1 s, pauses at 61 s, resumes at 561 s and ends at 601 s.
    close(kpi(&r, "lead_mean"), 600.0, 1e-9);
}

#[test]
fn setup_only_when_the_category_changes() {
    let mut src = every(100.0);
    src.classes = vec![class("a", 1.0, 0), class("b", 1.0, 0)];
    let mut srv = server(1, fixed(10.0));
    srv.setup = Some(fixed(20.0));
    let r = run(&line(src.clone(), QueueConfig::default(), srv.clone()), &cfg(500.0, 0.0, 4));
    // Independent fair classes change half of the times: 10 s of each 100 s.
    close(stats(&r, "srv").setup_share, 0.10, 0.02);
    src.classes.pop();
    let r = run(&line(src, QueueConfig::default(), srv), &cfg(50.0, 0.0, 1));
    assert_eq!(stats(&r, "srv").setup_share, 0.0);
}

#[test]
fn shifts_change_the_open_capacity() {
    let shift = |policy| {
        let mut srv = server(1, fixed(3.0 * HOUR));
        srv.schedule_id = Some("s".into());
        srv.shift_policy = policy;
        let mut src = every(7.0 * HOUR);
        src.max_entities = Some(1);
        let mut s = line(src, QueueConfig::default(), srv);
        // Open from 6 to 8 and again from 20 to 24.
        let v = (0..24).map(|h| if (6..8).contains(&h) || h >= 20 { 1.0 } else { 0.0 }).collect();
        let mut d = Schedule { id: "s".into(), name: "s".into(), kind: ScheduleKind::Capacity, values: v };
        d.normalize();
        s.schedules = vec![d];
        run(&s, &cfg(48.0, 0.0, 1))
    };
    // Arrives at 7:00. Finishing: 7:00-10:00. Preempting: 7:00-8:00 + 20:00-22:00.
    close(kpi(&shift(ShiftPolicy::FinishCurrent), "lead_mean"), 3.0 * HOUR, 1e-9);
    let r = shift(ShiftPolicy::PreemptResume);
    close(kpi(&r, "lead_mean"), 15.0 * HOUR, 1e-9);
    close(kpi(&r, "wait_mean"), 12.0 * HOUR, 1e-9);
    close(stats(&r, "srv").open, 0.25, 1e-9);
}

#[test]
fn preemption_returns_shared_resources() {
    let mut a = server(1, fixed(4.0 * HOUR));
    a.resources = vec![ResourceNeed { pool_id: "p".into(), units: 1, alternatives: vec![] }];
    let mut b = a.clone();
    a.schedule_id = Some("s".into());
    a.shift_policy = ShiftPolicy::PreemptResume;
    b.service = fixed(HOUR);
    let one = |at: f64| NodeKind::Source(SourceConfig { max_entities: Some(1), ..every(at) });
    let mut s = scenario(
        vec![
            node("s1", one(HOUR)),
            node("s2", one(2.5 * HOUR)),
            node("a", NodeKind::Server(a)),
            node("b", NodeKind::Server(b)),
            node("p", pool(1)),
            node("out", sink()),
        ],
        &["s1>a", "s2>b", "a>out", "b>out"],
    );
    // Station A closes from 3:00 to 10:00, so B can use the unit from 3:00.
    let v = (0..24).map(|h| if (3..10).contains(&h) { 0.0 } else { 1.0 }).collect();
    let mut d = Schedule { id: "s".into(), name: "s".into(), kind: ScheduleKind::Capacity, values: v };
    d.normalize();
    s.schedules = vec![d];
    let r = run(&s, &cfg(24.0, 0.0, 1));
    // B: 2:30 -> 4:00. A: 1:00 -> 3:00, 10:00 -> 12:00.
    close(kpi(&r, "lead_mean"), 0.5 * (1.5 + 11.0) * HOUR, 1e-9);
}

#[test]
fn shared_pool_limits_both_stations() {
    let mk = |units| {
        let mut srv = server(4, fixed(60.0));
        srv.resources = vec![ResourceNeed { pool_id: "p".into(), units: 1, alternatives: vec![] }];
        let (a, b) = (srv.clone(), srv);
        scenario(
            vec![
                node("s1", NodeKind::Source(poisson(80.0))),
                node("s2", NodeKind::Source(poisson(80.0))),
                node("q1", NodeKind::Queue(QueueConfig::default())),
                node("q2", NodeKind::Queue(QueueConfig::default())),
                node("a", NodeKind::Server(a)),
                node("b", NodeKind::Server(b)),
                node("p", pool(units)),
                node("out", sink()),
            ],
            &["s1>q1", "q1>a", "s2>q2", "q2>b", "a>out", "b>out"],
        )
    };
    let r = run(&mk(3), &cfg(500.0, 20.0, 10));
    close(stats(&r, "p").utilization.mean, 160.0 / 60.0 / 3.0, 0.02);
    assert!(stats(&r, "a").starved_share > 0.05);
    assert_eq!(r.bottlenecks[0].node_id, "p");
    let a = r.bottlenecks.iter().find(|x| x.node_id == "a").unwrap();
    assert_eq!((a.cause, a.related_node.as_deref()), (Some(bottleneck::RootCause::SharedResourceStarvation), Some("p")));
    // With one unit per channel there is nothing left to wait for.
    assert_eq!(stats(&run(&mk(8), &cfg(100.0, 5.0, 3)), "a").starved_share, 0.0);
}

#[test]
fn multi_unit_requests_are_not_starved() {
    let mut big = server(1, fixed(60.0));
    big.resources = vec![ResourceNeed { pool_id: "p".into(), units: 3, alternatives: vec![] }];
    let mut small = server(3, fixed(60.0));
    small.resources = vec![ResourceNeed { pool_id: "p".into(), units: 1, alternatives: vec![] }];
    let s = scenario(
        vec![
            node("s1", NodeKind::Source(poisson(6.0))),
            node("s2", NodeKind::Source(poisson(140.0))),
            node("q1", NodeKind::Queue(QueueConfig::default())),
            node("q2", NodeKind::Queue(QueueConfig::default())),
            node("big", NodeKind::Server(big)),
            node("small", NodeKind::Server(small)),
            node("p", pool(3)),
            node("out", sink()),
        ],
        &["s1>q1", "q1>big", "s2>q2", "q2>small", "big>out", "small>out"],
    );
    let r = run(&s, &cfg(500.0, 20.0, 5));
    close(stats(&r, "big").served_per_hour.mean, 6.0, 0.05);
}

#[test]
fn dynamic_routing_balances_the_load() {
    let s = |kind: NodeKind| {
        scenario(
            vec![
                node("src", NodeKind::Source(poisson(100.0))),
                node("r", kind),
                node("q1", NodeKind::Queue(QueueConfig::default())),
                node("q2", NodeKind::Queue(QueueConfig::default())),
                node("a", NodeKind::Server(server(1, exp(60.0)))),
                node("b", NodeKind::Server(server(1, exp(60.0)))),
                node("out", sink()),
            ],
            &["src>r", "r>q1", "r>q2", "q1>a", "q2>b", "a>out", "b>out"],
        )
    };
    let c = cfg(500.0, 20.0, 10);
    let wait = |k| kpi(&run(&s(k), &c), "wait_mean");
    let random = wait(router(RoutingRule::Probabilistic, None));
    let turns = wait(router(RoutingRule::RoundRobin, None));
    let jsq = wait(router(RoutingRule::JoinShortestQueue, None));
    assert!(jsq < turns && turns < random, "{jsq} {turns} {random}");
    let r = run(&s(router(RoutingRule::Overflow, Some(3))), &c);
    let (a, b) = (stats(&r, "a").served_per_hour.mean, stats(&r, "b").served_per_hour.mean);
    assert!(a > 1.15 * b && stats(&r, "q1").max_waiting <= 3.0, "{a} {b}");
}

#[test]
fn conditions_read_attributes_and_defaults() {
    let mut src = every(10.0);
    let mut fragile = class("x", 1.0, 0);
    fragile.attributes.insert("kg".into(), AttrInit::Sampled(Distribution::Uniform { min: 0.0, max: 10.0 }));
    fragile.attributes.insert("zone".into(), AttrInit::Text("north".into()));
    src.classes = vec![fragile];
    let mut s = scenario(
        vec![node("src", NodeKind::Source(src)), node("r", router(RoutingRule::Conditional, None)), node("heavy", sink()), node("rest", sink())],
        &["src>r", "r>heavy", "r>rest"],
    );
    let clause = |field: &str, op, value| Clause { field: field.into(), op, value };
    s.edges[1].condition = Some(Condition {
        combine: Combinator::All,
        clauses: vec![clause("kg", CompareOp::Gt, AttrValue::Number(7.0)), clause("zone", CompareOp::Eq, AttrValue::Text("north".into()))],
    });
    let r = run(&s, &cfg(200.0, 0.0, 4));
    close(stats(&r, "heavy").served_per_hour.mean, 108.0, 0.02);
}

#[test]
fn costs_add_up() {
    let mut s = line(every(100.0), QueueConfig::default(), server(1, fixed(50.0)));
    s.nodes[2].cost = CostConfig { fixed_per_hour: 10.0, active_per_hour: 4.0, idle_per_hour: 2.0, ..Default::default() };
    s.nodes[3].kind = NodeKind::Sink(SinkConfig { sla_target_sec: Some(40.0), counts_as_completed: true });
    s.nodes[3].cost = CostConfig { sla_penalty: 0.5, revenue_per_entity: 3.0, ..Default::default() };
    let r = run(&s, &cfg(100.0, 1.0, 1));
    close(kpi(&r, "operating_cost_per_hour"), 13.0, 1e-3);
    close(kpi(&r, "penalty_cost_per_hour"), 18.0, 1e-3);
    close(kpi(&r, "revenue_per_hour"), 108.0, 1e-3);
    close(kpi(&r, "net_per_hour"), 77.0, 1e-3);
    assert_eq!(kpi(&r, "sla_pct"), 0.0);
}

#[test]
fn common_random_numbers_sharpen_comparisons() {
    let base = line(poisson(40.0), QueueConfig::default(), server(2, exp(140.0)));
    let mut alt = base.clone();
    alt.id = "alt".into();
    // An extra node must not disturb the streams of the others.
    alt.nodes.insert(0, node("extra", pool(1)));
    let c = cfg(100.0, 10.0, 20);
    let r = compare_scenarios(&[&base, &alt], &calendar(), &c, &Control::default()).unwrap();
    for (k, d) in &r.items[1].deltas {
        assert_eq!((d.absolute, d.significant), (0.0, false), "{k}");
    }
    assert_eq!(r.items[1].diff.len(), 1);

    edit::set_capacity(&mut alt, "srv", 3).unwrap();
    let r = compare_scenarios(&[&base, &alt], &calendar(), &c, &Control::default()).unwrap();
    let d = &r.items[1].deltas["wait_mean"];
    assert!(d.significant && d.improves == Some(true) && d.absolute < 0.0);
    // Arrivals are identical, so their difference has no variance at all.
    assert_eq!(r.items[1].deltas["arrivals_per_hour"].absolute, 0.0);
    assert!(r.items[1].diff.iter().any(|x| x.field.as_deref() == Some("capacity")));
}

#[test]
fn optimizer_returns_a_non_dominated_frontier() {
    let mut s = scenario(
        vec![
            node("src", NodeKind::Source(poisson(60.0))),
            node("q1", NodeKind::Queue(QueueConfig::default())),
            node("a", NodeKind::Server(server(3, exp(120.0)))),
            node("q2", NodeKind::Queue(QueueConfig::default())),
            node("b", NodeKind::Server(server(5, exp(200.0)))),
            node("out", sink()),
        ],
        &["src>q1", "q1>a", "a>q2", "q2>b", "b>out"],
    );
    s.nodes[2].cost.fixed_per_hour = 30.0;
    s.nodes[4].cost.fixed_per_hour = 20.0;
    let var = |id: &str, min, max| Variable { node_id: id.into(), min, max };
    let mut req = OptimizeRequest {
        variables: vec![var("a", 2, 6), var("b", 3, 9)],
        max_budget: None,
        target_sla_sec: None,
        min_sla_pct: None,
        constraints: vec![],
        run: cfg(60.0, 5.0, 8),
        max_evaluations: None,
    };
    let r = optimize(&s, &calendar(), &req, &Control::default()).unwrap();
    let front: Vec<_> = r.candidates.iter().filter(|c| c.pareto_wait).collect();
    assert!(front.len() >= 4);
    for w in front.windows(2) {
        assert!(w[0].cost_per_hour < w[1].cost_per_hour && w[0].wait_p95 > w[1].wait_p95);
    }
    for f in &front {
        assert!(!r.candidates.iter().any(|c| c.cost_per_hour < f.cost_per_hour && c.wait_p95 <= f.wait_p95));
    }
    // Independent check: no combination of this small grid is missed.
    let mut grid = Vec::new();
    for a in 2..=6 {
        for b in 3..=9 {
            let mut v = s.clone();
            edit::set_capacity(&mut v, "a", a).unwrap();
            edit::set_capacity(&mut v, "b", b).unwrap();
            grid.push(kpi(&run(&v, &req.run), "wait_p95").min(f64::MAX));
            let cost = f64::from(a * 30 + b * 20);
            let beaten = front.iter().any(|f| f.cost_per_hour <= cost + 1e-6 && f.wait_p95 <= grid[grid.len() - 1] * 1.02);
            assert!(beaten, "missed a={a} b={b}");
        }
    }
    assert_eq!(r.candidates[r.current.unwrap()].values["b"], 5);
    assert_eq!(r.evaluations, 35);

    // With fewer evaluations than combinations the guided search takes over
    // and still reaches a good part of the frontier.
    req.max_evaluations = Some(24);
    let guided = optimize(&s, &calendar(), &req, &Control::default()).unwrap();
    assert!(guided.evaluations <= 24);
    let shared = front.iter().filter(|f| guided.candidates.iter().any(|c| c.values == f.values)).count();
    assert!(shared * 3 >= front.len() * 2, "{shared} of {}", front.len());
    req.max_evaluations = None;

    req.max_budget = Some(200.0);
    let r = optimize(&s, &calendar(), &req, &Control::default()).unwrap();
    assert!(r.candidates[r.recommended.unwrap()].cost_per_hour <= 200.0 + 1e-6);
    (req.max_budget, req.target_sla_sec) = (None, Some(900.0));
    let r = optimize(&s, &calendar(), &req, &Control::default()).unwrap();
    assert!(r.candidates[r.recommended.unwrap()].out_of_sla_pct.unwrap() <= 5.0);

    // Without an explicit target, the compliance applies to the model's own.
    for n in &mut s.nodes {
        if let NodeKind::Sink(k) = &mut n.kind {
            k.sla_target_sec = Some(900.0);
        }
    }
    (req.target_sla_sec, req.min_sla_pct) = (None, Some(95.0));
    let same = optimize(&s, &calendar(), &req, &Control::default()).unwrap();
    assert_eq!(same.candidates[same.recommended.unwrap()].values, r.candidates[r.recommended.unwrap()].values);
}

#[test]
fn edits_are_atomic_and_validated() {
    let s = line(poisson(40.0), QueueConfig::default(), server(1, exp(60.0)));
    let patch = |v: serde_json::Value| EditOp::PatchNode { id: "srv".into(), patch: v.as_object().unwrap().clone() };
    let ops = [
        patch(serde_json::json!({"config": {"capacity": 3, "service": {"type": "uniform", "min": 10.0, "max": 20.0}}})),
        EditOp::UpsertNode { node: node("p", pool(2)) },
        patch(serde_json::json!({"config": {"resources": [{"pool_id": "p"}]}})),
    ];
    let (out, touched) = apply_edits(&s, &ops).unwrap();
    assert_eq!(edit::capacity_of(&out, "srv"), Some(3));
    assert_eq!(touched.nodes, ["p", "srv"]);
    let (out, _) = apply_edits(&out, &[EditOp::DeleteNode { id: "p".into() }]).unwrap();
    assert!(matches!(&out.node("srv").unwrap().kind, NodeKind::Server(c) if c.resources.is_empty()));

    let bad = [ops[0].clone(), patch(serde_json::json!({"config": {"service": {"type": "exponential", "mean": -1.0}}}))];
    assert!(apply_edits(&s, &bad).unwrap_err().contains("mean"));
    assert!(apply_edits(&s, &[patch(serde_json::json!({"config": {"unknown_field": 1}}))]).is_err());
    let back = Edge { id: String::new(), from: "out".into(), to: "q".into(), weight: 1.0, condition: None };
    assert!(apply_edits(&s, &[EditOp::SetEdge { edge: back }]).is_err());
}

#[test]
fn validation_finds_dead_ends_and_loops() {
    let codes = |s: &Scenario| validate(s).into_iter().map(|i| i.code).collect::<Vec<_>>();
    let mut s = line(poisson(40.0), QueueConfig::default(), server(1, exp(60.0)));
    s.edges.pop();
    assert!(codes(&s).contains(&"no_output".to_string()));
    let s = scenario(
        vec![
            node("src", NodeKind::Source(poisson(1.0))),
            node("r", router(RoutingRule::RoundRobin, None)),
            node("q", NodeKind::Queue(QueueConfig::default())),
            node("out", sink()),
        ],
        &["src>r", "r>q", "q>r", "r>out"],
    );
    assert!(codes(&s).contains(&"instant_loop".to_string()));
    let s = scenario(
        vec![node("src", NodeKind::Source(poisson(1.0))), node("a", NodeKind::Server(server(1, exp(1.0)))), node("b", NodeKind::Server(server(1, exp(1.0)))), node("out", sink())],
        &["src>a", "a>b", "b>a"],
    );
    assert!(codes(&s).contains(&"no_exit".to_string()) && codes(&s).contains(&"orphan".to_string()));
}

#[test]
fn unstable_models_stop_instead_of_exhausting_memory() {
    let mut src = poisson(3_000.0);
    src.batch_size = 2_000;
    let r = run(&line(src, QueueConfig::default(), server(1, exp(600.0))), &cfg(1_000.0, 0.0, 1));
    assert_eq!(r.unstable_replications, 1);
}

#[test]
fn documents_round_trip() {
    let mut p = build(Template::Warehouse, Lang::En);
    p.scenarios[1].last_result = Some(Box::new(run(&p.scenarios[1], &cfg(24.0, 0.0, 3))));
    let text = persist::to_json(&p).unwrap();
    let back = persist::from_json(&text).unwrap();
    assert_eq!(p.scenarios[0], back.scenarios[0]);
    assert_eq!(back.scenarios[1].last_result.as_ref().unwrap().kpis.len(), p.scenarios[1].last_result.as_ref().unwrap().kpis.len());
    // Summaries only: the document stays small.
    assert!(text.len() < 400_000, "{}", text.len());
    assert!(persist::from_json("{}").is_err());
    assert!(persist::from_json(&text.replacen("\"schema_version\": 2", "\"schema_version\": 9", 1)).unwrap_err().contains("format 9"));
}

#[test]
fn distributions_match_their_moments() {
    use flowaxis_core::dist::{density_preview, Dist};
    let point = |value, weight| EmpiricalPoint { value, weight };
    let all = [
        fixed(5.0),
        exp(5.0),
        Distribution::TruncatedNormal { mean: 2.0, std_dev: 3.0 },
        Distribution::Lognormal { mean: 5.0, std_dev: 4.0 },
        Distribution::Weibull { shape: 1.7, scale: 6.0 },
        Distribution::Gamma { shape: 0.6, scale: 4.0 },
        Distribution::Gamma { shape: 3.0, scale: 2.0 },
        Distribution::Triangular { min: 1.0, mode: 2.0, max: 9.0 },
        Distribution::Uniform { min: 2.0, max: 6.0 },
        Distribution::Empirical { points: vec![point(1.0, 3.0), point(4.0, 1.0)], interpolate: false },
        Distribution::Empirical { points: vec![point(0.0, 3.0), point(4.0, 1.0), point(10.0, 0.0)], interpolate: true },
    ];
    let mut r = rng::Stream::new(1, 0, 9, rng::Lane::Main);
    for d in &all {
        let c = Dist::compile(d);
        let n = 400_000;
        let mut xs: Vec<f64> = (0..n).map(|_| c.sample(&mut r)).collect();
        close(xs.iter().sum::<f64>() / f64::from(n), c.mean(), 0.01);
        assert!(xs.iter().all(|x| *x >= 0.0));
        if !matches!(d, Distribution::Empirical { interpolate: false, .. }) {
            close(stats::percentile(&mut xs, 0.95), c.quantile(0.95), 0.02);
        }
        let p = density_preview(d, 400).unwrap();
        if !p.discrete && !matches!(d, Distribution::Gamma { shape: 0.6, .. }) {
            let area: f64 = p.points.windows(2).map(|w| 0.5 * (w[0].1 + w[1].1) * (w[1].0 - w[0].0)).sum();
            assert!((area - 1.0).abs() < 0.03, "{d:?}: {area}");
        }
    }
}

#[test]
fn live_playback_reports_compact_frames() {
    let p = build(Template::Clinic, Lang::Es);
    let mut l = live::LiveSim::new(&p.scenarios[0], &calendar(), 1, 0.0, 1_800.0, 3).unwrap();
    assert!(l.advance(12.0 * HOUR, std::time::Duration::from_secs(5)));
    let f = l.frame(true, 1.0);
    assert_eq!((f.epoch, f.nodes.len()), (3, p.scenarios[0].nodes.len()));
    close(f.time, 12.0 * HOUR, 1e-9);
    assert!(f.kpis.completed > 20 && !f.moves.is_empty());
    assert!(serde_json::to_string(&f).unwrap().len() < 8_000);
}

#[test]
fn an_entity_can_be_followed_until_it_leaves() {
    let p = build(Template::Clinic, Lang::Es);
    let sc = &p.scenarios[0];
    let soon = std::time::Duration::from_secs(5);
    let mut l = live::LiveSim::new(sc, &calendar(), 1, 0.0, 1_800.0, 1).unwrap();
    l.advance(9.0 * HOUR, soon);
    while l.frame(false, 1.0).nodes.iter().all(|n| n.t.is_empty()) {
        l.step_event();
    }
    let f = l.frame(false, 1.0);
    assert!(f.follow.is_none());
    let (node, id) = f.nodes.iter().enumerate().find_map(|(i, n)| n.t.first().map(|t| (i as u32, t.1))).unwrap();
    assert!(l.follow(Some(id)) && !l.follow(Some(u32::MAX - 1)) && l.follow(Some(id)));
    let first = l.frame(false, 1.0).follow.unwrap();
    assert_eq!((first.id, first.now.as_ref().unwrap().node, first.left), (id, node, None));
    let mut last = first;
    for _ in 0..20_000 {
        l.step_event();
        let f = l.frame(false, 1.0);
        let now = f.follow.unwrap();
        if let Some(s) = &now.now {
            assert_eq!(s.node, now.route.last().unwrap().1);
            assert!(s.waited + s.worked <= f.time - now.created_at + 1e-6);
        }
        assert_eq!(now.created_at, last.created_at);
        last = now;
        if last.left.is_some() {
            break;
        }
    }
    let end = last.route.last().unwrap();
    assert_eq!(last.left, Some(end.0), "it leaves when it reaches an exit");
    assert!(matches!(sc.nodes[end.1 as usize].kind, NodeKind::Sink(_)) && last.now.is_none());
    assert!(last.route.windows(2).all(|w| w[0].0 <= w[1].0));
    assert!(l.follow(None) && l.frame(false, 1.0).follow.is_none());
}

#[test]
fn following_somebody_changes_nothing() {
    // With groups, resources kept and assemblies.
    for template in Template::ALL {
        let p = build(template, Lang::Es);
        let sc = &p.scenarios[0];
        let run = |follow: bool| {
            let mut l = live::LiveSim::new(sc, &calendar(), 7, 0.0, 1_800.0, 1).unwrap();
            for k in 0..60 {
                l.advance(HOUR, std::time::Duration::from_secs(9));
                let f = l.frame(false, 1.0);
                if follow && f.follow.as_ref().is_none_or(|x| x.left.is_some()) {
                    let all: Vec<u32> = f.nodes.iter().flat_map(|n| n.t.iter().map(|t| t.1)).collect();
                    if !all.is_empty() {
                        assert!(l.follow(Some(all[k % all.len()])), "{template:?}");
                        assert!(l.frame(false, 1.0).follow.unwrap().now.is_some());
                    }
                }
            }
            let k = l.frame(false, 1.0).kpis;
            (k.events, k.completed, k.wait_mean.map(f64::to_bits))
        };
        assert_eq!(run(false), run(true), "{template:?}");
    }
}

#[test]
fn frames_and_notes_do_not_change_the_simulation() {
    let mut sc = build(Template::Clinic, Lang::Es).scenarios.remove(0);
    let plain = sc.clone();
    let note = |id: &str, kind, text: &str| Annotation { id: id.into(), kind, x: -300.0, y: -200.0, w: 500.0, h: 120.0, text: text.into(), color: 1 };
    sc.notes = vec![note("a", AnnotationKind::Frame, "Admisión <1>"), note("b", AnnotationKind::Note, "Primera línea\nSegunda línea bastante más larga que el ancho")];
    assert!(sc.same_dynamics(&plain) && validate(&sc).iter().all(|i| i.code != "invalid_note"));
    assert_eq!(study::fingerprint(&sc, &calendar()), study::fingerprint(&plain, &calendar()));
    let svg = diagram::svg(&sc, &text::Text { lang: Lang::Es, currency: "€" });
    assert!(svg.contains("Admisión &lt;1&gt;") && svg.contains("Segunda línea"));
    let same = persist::from_json(&persist::to_json(&Project { scenarios: vec![sc.clone()], active_scenario: sc.id.clone(), ..build(Template::Blank, Lang::Es) }).unwrap()).unwrap();
    assert_eq!(same.scenarios[0].notes, sc.notes);
    sc.notes.push(note("a", AnnotationKind::Note, ""));
    assert!(validate(&sc).iter().any(|i| i.code == "invalid_note" && i.structural));
}
