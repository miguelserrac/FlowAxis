//! Warnings that prevent misleading conclusions, and common random numbers.

mod common;
use common::*;
use flowaxis_core::engine::{Engine, EngineOptions};
use flowaxis_core::monte_carlo::WarningCode;
use flowaxis_core::optimize::Variable;
use flowaxis_core::*;
use std::collections::BTreeMap;

fn blocking(capacity: u32) -> QueueConfig {
    QueueConfig { capacity: Some(capacity), full_policy: FullPolicy::Blocking, ..Default::default() }
}

/// Rework loop through a two-place blocking queue.
fn rework(q: QueueConfig, channels: u32) -> Scenario {
    scenario(
        vec![
            node("src", NodeKind::Source(poisson(50.0))),
            node("q", NodeKind::Queue(q)),
            node("srv", NodeKind::Server(server(channels, exp(60.0)))),
            node("r", router(RoutingRule::Probabilistic, None)),
            node("out", sink()),
        ],
        &["src>q", "q>srv", "srv>r", "r>q", "r>out"],
    )
}
fn codes(s: &Scenario) -> Vec<String> {
    validate(s).into_iter().map(|i| i.code).collect()
}
fn warned(r: &MonteCarloResult, c: WarningCode) -> bool {
    r.warnings.iter().any(|w| w.code == c)
}

#[test]
fn circular_waits_stop_the_run_and_name_the_blocks() {
    let s = rework(blocking(2), 1);
    assert!(codes(&s).contains(&"deadlock_risk".to_string()));
    for h in [10.0, 100.0] {
        let r = run(&s, &cfg(h, 0.0, 5));
        let d = r.deadlock.clone().unwrap();
        assert_eq!(d.replications, 5);
        assert_eq!(d.nodes, ["q", "srv"]);
        assert!(d.first_sec > 0.0 && d.first_sec <= d.mean_sec && d.mean_sec < h * HOUR);
        assert!(warned(&r, WarningCode::Deadlock));
        // After the instant of the deadlock nothing else is completed.
        assert_eq!(*r.series.throughput_per_hour.p90.last().unwrap(), 0.0);
    }
}

#[test]
fn every_circular_wait_is_found_soon() {
    // Without detection the clock would go on with nothing completed.
    let s = rework(blocking(2), 2);
    let m = std::sync::Arc::new(compile::CompiledModel::new(&s, &calendar()).unwrap());
    for replica in 0..40 {
        let o = EngineOptions { seed: 5, replica, warmup_sec: 0.0, ..Default::default() };
        let mut e = Engine::new(m.clone(), &o);
        e.run_until(3_000.0 * HOUR);
        let d = e.deadlock.clone().unwrap();
        assert!(e.now() == d.time && e.unfinished().count >= 4);
    }
}

#[test]
fn what_can_still_move_is_not_a_deadlock() {
    // Enough places, a balking queue or impatient entities always find a way.
    let renege = Some(Reneging { patience: fixed(600.0), divert_to: None });
    let cases = [
        rework(QueueConfig { full_policy: FullPolicy::Balking, ..blocking(2) }, 1),
        rework(QueueConfig { reneging: renege, ..blocking(2) }, 1),
        rework(QueueConfig::default(), 1),
    ];
    for s in cases {
        assert!(!codes(&s).contains(&"deadlock_risk".to_string()));
        let r = run(&s, &cfg(300.0, 0.0, 5));
        assert!(r.deadlock.is_none(), "{:?}", r.deadlock);
    }
    // A long line of blocked stations without a loop is only congestion.
    let s = scenario(
        vec![
            node("src", NodeKind::Source(poisson(50.0))),
            node("a", NodeKind::Server(server(1, exp(60.0)))),
            node("b", NodeKind::Server(server(1, exp(60.0)))),
            node("c", NodeKind::Server(server(1, exp(90.0)))),
            node("out", sink()),
        ],
        &["src>a", "a>b", "b>c", "c>out"],
    );
    let r = run(&s, &cfg(300.0, 0.0, 5));
    assert!(r.deadlock.is_none() && kpi(&r, "throughput_per_hour") > 20.0);
}

#[test]
fn a_station_that_repeats_its_own_work_does_not_block_itself() {
    let s = scenario(
        vec![
            node("src", NodeKind::Source(poisson(20.0))),
            node("q", NodeKind::Queue(QueueConfig::default())),
            node("srv", NodeKind::Server(server(1, exp(60.0)))),
            node("r", router(RoutingRule::Probabilistic, None)),
            node("out", sink()),
        ],
        &["src>q", "q>srv", "srv>r", "r>srv", "r>out"],
    );
    let r = run(&s, &cfg(500.0, 0.0, 5));
    assert!(r.deadlock.is_none());
    close(kpi(&r, "throughput_per_hour"), 20.0, 0.05);
}

#[test]
fn the_optimizer_discards_configurations_that_lock() {
    let mut s = rework(blocking(2), 1);
    s.nodes[2].cost.fixed_per_hour = 10.0;
    let req = OptimizeRequest {
        variables: vec![Variable { node_id: "srv".into(), min: 1, max: 3 }],
        max_budget: None,
        target_sla_sec: None,
        min_sla_pct: None,
        constraints: vec![],
        run: cfg(200.0, 0.0, 4),
        max_evaluations: None,
    };
    let r = optimize(&s, &calendar(), &req, &Control::default()).unwrap();
    assert!(r.candidates.iter().any(|c| c.failed_replications > 0));
    for c in r.candidates.iter().filter(|c| c.failed_replications > 0) {
        assert!(!c.feasible && !c.pareto_wait && !c.pareto_sla);
    }
    assert!(r.recommended.is_none_or(|i| r.candidates[i].failed_replications == 0));
}

#[test]
fn overload_is_announced_before_and_after_simulating() {
    let s = line(poisson(120.0), QueueConfig::default(), server(1, exp(60.0)));
    let issue = validate(&s).into_iter().find(|i| i.code == "overload").unwrap();
    assert_eq!(issue.node_id.as_deref(), Some("srv"));
    assert!(issue.detail.unwrap().contains("2.00"));
    let r = run(&s, &cfg(100.0, 0.0, 5));
    let g = r.warnings.iter().find(|w| w.code == WarningCode::SustainedGrowth).unwrap();
    assert_eq!(g.node_id.as_deref(), Some("q"));
    close(g.value, 60.0, 0.05);
    // Those still inside waited much longer than the average of the rest.
    assert!(warned(&r, WarningCode::Unfinished));
    close(kpi(&r, "unfinished"), 6_000.0, 0.05);
    assert!(kpi(&r, "unfinished_age_max") > kpi(&r, "unfinished_age_mean"));

    // The excess of a small queue leaves: it is a loss, not growth.
    let q = QueueConfig { capacity: Some(5), full_policy: FullPolicy::Balking, ..Default::default() };
    let s = line(poisson(120.0), q, server(1, exp(60.0)));
    assert_eq!(codes(&s), ["overload_loss"]);
    assert!(run(&s, &cfg(100.0, 0.0, 5)).warnings.is_empty());

    let s = line(poisson(48.0), QueueConfig::default(), server(1, exp(60.0)));
    assert!(codes(&s).is_empty());
    assert!(run(&s, &cfg(500.0, 50.0, 10)).warnings.is_empty());
}

#[test]
fn traffic_equations_follow_rework_routes_pools_and_schedules() {
    let rho = |s: &Scenario, id: &str| traffic::estimate_traffic(s).into_iter().find(|t| t.node_id == id).unwrap().rho.unwrap();
    // Half of the entities repeat: twice the arrivals.
    close(rho(&rework(QueueConfig::default(), 2), "srv"), 100.0 / 120.0, 1e-3);

    // Conditional routing by category, with its own service time.
    let mut src = poisson(60.0);
    src.classes = vec![class("a", 1.0, 0), class("b", 3.0, 0)];
    let mut quick = server(1, fixed(60.0));
    quick.service_overrides = vec![ServiceOverride { category: "b".into(), distribution: fixed(30.0) }];
    quick.resources = vec![ResourceNeed { pool_id: "p".into(), units: 2, alternatives: vec![] }];
    let mut s = scenario(
        vec![
            node("src", NodeKind::Source(src)),
            node("r", router(RoutingRule::Conditional, None)),
            node("x", NodeKind::Server(quick)),
            node("y", NodeKind::Server(server(1, fixed(60.0)))),
            node("p", pool(3)),
            node("out", sink()),
        ],
        &["src>r", "r>x", "r>y", "x>out", "y>out"],
    );
    let is_b = Clause { field: "category".into(), op: CompareOp::Eq, value: AttrValue::Text("b".into()) };
    s.edges[1].condition = Some(Condition { combine: Combinator::All, clauses: vec![is_b] });
    close(rho(&s, "x"), 45.0 * 30.0 / 3600.0, 1e-9);
    close(rho(&s, "y"), 15.0 * 60.0 / 3600.0, 1e-9);
    close(rho(&s, "p"), 2.0 * 0.375 / 3.0, 1e-9);

    // Open half of the week: half of the capacity.
    let mut srv = server(1, fixed(60.0));
    srv.schedule_id = Some("w".into());
    let mut s = line(poisson(20.0), QueueConfig::default(), srv);
    let values = (0..168).map(|h| f64::from(u8::from(h % 2 == 0))).collect();
    s.schedules.push(Schedule { id: "w".into(), name: "w".into(), kind: ScheduleKind::Capacity, values });
    close(rho(&s, "srv"), 20.0 / 30.0, 1e-9);
}

/// Service time that each entity received, by its order of arrival.
fn services(s: &Scenario) -> BTreeMap<u32, f64> {
    let m = std::sync::Arc::new(compile::CompiledModel::new(s, &calendar()).unwrap());
    let o = EngineOptions { seed: 9, replica: 3, warmup_sec: 0.0, trace_moves: 8, ..Default::default() };
    let mut e = Engine::new(m.clone(), &o);
    let at = |id: &str| s.nodes.iter().position(|n| n.id == id).unwrap() as u32;
    let (srv, out) = (at("srv"), at("out"));
    let (mut start, mut done) = (BTreeMap::new(), BTreeMap::new());
    while e.step(200.0 * HOUR) {
        let now = e.now();
        for mv in e.take_moves() {
            if mv.to == srv {
                start.insert(mv.entity, now);
            } else if mv.from == srv && mv.to == out {
                done.insert(mv.entity, now - start[&mv.entity]);
            }
        }
    }
    done
}

#[test]
fn an_entity_keeps_its_service_time_whatever_the_order() {
    let build = |discipline, channels| {
        let mut src = poisson(50.0);
        src.classes = vec![class("a", 1.0, 0), class("b", 1.0, 5)];
        line(src, QueueConfig { discipline, ..Default::default() }, server(channels, exp(60.0)))
    };
    let base = services(&build(Discipline::Fifo, 1));
    assert!(base.len() > 5_000);
    for other in [build(Discipline::Priority, 1), build(Discipline::Lifo, 1), build(Discipline::Spt, 1), build(Discipline::Fifo, 3)] {
        let other = services(&other);
        let mut common = 0;
        for (id, t) in &base {
            if let Some(o) = other.get(id) {
                assert!((t - o).abs() < 1e-6, "entity {id}: {t} and {o}");
                common += 1;
            }
        }
        assert!(common > 5_000);
    }
}

#[test]
fn units_of_a_closed_shift_do_not_exceed_full_use() {
    let need = ResourceNeed { pool_id: "p".into(), units: 1, alternatives: vec![] };
    let mut s = line(every(3600.0), QueueConfig::default(), ServerConfig { resources: vec![need], ..server(1, fixed(3500.0)) });
    let values = (0..168).map(|h| f64::from(u8::from(h % 2 == 1))).collect();
    s.schedules.push(Schedule { id: "w".into(), name: "w".into(), kind: ScheduleKind::Capacity, values });
    s.nodes.push(node("p", NodeKind::ResourcePool(PoolConfig { capacity: 1, schedule_id: Some("w".into()) })));
    let r = run(&s, &cfg(48.0, 0.0, 2));
    let u = stats(&r, "p").utilization.mean;
    assert!(u > 0.9 && u <= 1.0, "{u}");
}

#[test]
fn a_queue_with_several_outputs_never_leaves_a_free_station_idle() {
    let s = scenario(
        vec![
            node("src", NodeKind::Source(poisson(60.0))),
            node("q", NodeKind::Queue(QueueConfig::default())),
            node("a", NodeKind::Server(server(1, exp(100.0)))),
            node("b", NodeKind::Server(server(1, exp(100.0)))),
            node("out", sink()),
        ],
        &["src>q", "q>a", "q>b", "a>out", "b>out"],
    );
    let r = run(&s, &cfg(2_000.0, 100.0, 10));
    // Same as an M/M/2 queue with a load of 5/6.
    let (a, rho) = (60.0 * 100.0 / 3600.0, 60.0 * 100.0 / 7200.0);
    let wait: f64 = 100.0 * (a * a / 2.0 / (1.0 - rho)) / (1.0 + a + a * a / 2.0 / (1.0 - rho)) / (2.0 * (1.0 - rho));
    close(kpi(&r, "wait_mean"), wait, 0.05);
}

#[test]
fn holders_blocked_by_an_overflow_router_take_the_first_exit() {
    // The slow exit is asked first; the fast one frees up much earlier.
    let s = scenario(
        vec![
            node("src", NodeKind::Source(poisson(200.0))),
            node("q", NodeKind::Queue(QueueConfig::default())),
            node("a", NodeKind::Server(server(1, fixed(1.0)))),
            node("r", router(RoutingRule::JoinShortestQueue, None)),
            node("slow", NodeKind::Server(server(1, fixed(36_000.0)))),
            node("fast", NodeKind::Server(server(1, fixed(36.0)))),
            node("out", sink()),
        ],
        &["src>q", "q>a", "a>r", "r>slow", "r>fast", "slow>out", "fast>out"],
    );
    let r = run(&s, &cfg(100.0, 0.0, 2));
    close(stats(&r, "fast").served_per_hour.mean, 100.0, 0.03);
}

#[test]
fn the_peaks_of_a_week_are_not_unlimited_growth() {
    use flowaxis_core::templates::{build, Lang, Template};
    let p = build(Template::Clinic, Lang::En);
    let r = run(&p.scenarios[0], &p.settings.run);
    let staff = r.nodes.iter().find(|n| n.node_id == "doctors").unwrap();
    assert!(staff.occupancy.mean < 0.9);
    assert!(!warned(&r, WarningCode::SustainedGrowth), "{:?}", r.warnings);
}
