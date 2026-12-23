//! Delays, resources kept across steps, assignments, groups, assemblies,
//! gates, agendas, recorded arrivals, interruptions and real dates.

mod common;
use common::*;
use flowaxis_core::edit::{apply_edits, EditOp};
use flowaxis_core::traffic::estimate_traffic;
use flowaxis_core::*;

fn need(pool: &str, units: u32) -> ResourceNeed {
    ResourceNeed { pool_id: pool.into(), units, alternatives: vec![] }
}
fn seize(needs: &[(&str, u32)]) -> NodeKind {
    NodeKind::Seize(SeizeConfig { resources: needs.iter().map(|n| need(n.0, n.1)).collect(), priority: 0 })
}
fn release(pools: &[&str]) -> NodeKind {
    NodeKind::Release(ReleaseConfig { pools: pools.iter().map(|p| (*p).into()).collect() })
}
fn delay(duration: Distribution) -> NodeKind {
    NodeKind::Delay(DelayConfig { duration, overrides: vec![] })
}
fn queue(q: QueueConfig) -> NodeKind {
    NodeKind::Queue(q)
}
fn plain() -> NodeKind {
    queue(QueueConfig::default())
}
fn batch(size: u32) -> BatchConfig {
    BatchConfig { size, max_wait_sec: None, by_category: false, category: None }
}
fn when(field: &str, op: CompareOp, value: AttrValue) -> Option<Condition> {
    Some(Condition { combine: Combinator::All, clauses: vec![Clause { field: field.into(), op, value }] })
}
fn codes(s: &Scenario) -> Vec<String> {
    validate(s).into_iter().map(|i| i.code).collect()
}
fn limited(mut s: SourceConfig, n: u32) -> SourceConfig {
    s.max_entities = Some(n);
    s
}
fn hours(id: &str, kind: ScheduleKind, f: impl Fn(usize) -> f64) -> Schedule {
    Schedule { id: id.into(), name: id.into(), kind, values: (0..168).map(f).collect() }
}

#[test]
fn a_delay_has_no_limit_of_places() {
    let s = scenario(vec![node("src", NodeKind::Source(poisson(60.0))), node("d", delay(exp(600.0))), node("out", sink())], &["src>d", "d>out"]);
    assert_eq!(codes(&s), Vec::<String>::new());
    let r = run(&s, &cfg(400.0, 10.0, 10));
    // M/G/infinity: as many inside as arrivals per hour times the duration.
    assert_ci(&r.kpis["wip_mean"], 10.0, 0.03);
    assert_eq!(kpi(&r, "wait_mean"), 0.0);
    assert_eq!(stats(&r, "d").waiting.mean, 0.0);
}

#[test]
fn a_resource_kept_across_steps_behaves_like_a_station() {
    // The same queue served by two channels or by two units taken and given
    // back: with common random numbers, the results have to be identical.
    let mut src = poisson(100.0);
    src.classes = vec![class("a", 3.0, 0), class("b", 1.0, 4)];
    for discipline in [Discipline::Fifo, Discipline::Lifo, Discipline::Priority] {
        for patience in [None, Some(Reneging { patience: exp(300.0), divert_to: None })] {
            let q = QueueConfig { discipline, reneging: patience, ..Default::default() };
            let station = line(src.clone(), q.clone(), server(2, exp(60.0)));
            let kept = scenario(
                vec![
                    node("src", NodeKind::Source(src.clone())),
                    node("q", queue(q)),
                    node("take", seize(&[("p", 1)])),
                    node("srv", delay(exp(60.0))),
                    node("give", release(&[])),
                    node("out", sink()),
                    node("p", pool(2)),
                ],
                &["src>q", "q>take", "take>srv", "srv>give", "give>out"],
            );
            assert_eq!(codes(&kept), Vec::<String>::new());
            let c = cfg(300.0, 10.0, 3);
            let (a, b) = (run(&station, &c), run(&kept, &c));
            for k in ["wait_mean", "lead_p95", "wip_mean", "abandon_pct", "throughput_per_hour"] {
                close(kpi(&b, k), kpi(&a, k), 1e-9);
            }
            close(stats(&b, "p").utilization.mean, stats(&a, "srv").utilization.mean, 1e-9);
        }
    }
}

#[test]
fn without_a_queue_the_line_forms_in_the_block_by_priority() {
    let mut src = limited(every(10.0), 3);
    src.classes = vec![class("a", 1.0, 0)];
    let mut urgent = limited(every(25.0), 1);
    urgent.classes = vec![class("b", 1.0, 5)];
    let s = scenario(
        vec![
            node("src", NodeKind::Source(src)),
            node("vip", NodeKind::Source(urgent)),
            node("take", seize(&[("p", 1)])),
            node("work", delay(fixed(100.0))),
            node("out", sink()),
            node("p", pool(1)),
        ],
        &["src>take", "vip>take", "take>work", "work>out"],
    );
    let r = run(&s, &cfg(1.0, 0.0, 1));
    // Starts at 10, 110 (urgent), 210 and 310. What nobody gives back returns
    // when the entity leaves.
    close(kpi(&r, "wait_mean"), (0.0 + 85.0 + 190.0 + 280.0) / 4.0, 1e-9);
    close(stats(&r, "p").utilization.mean, 400.0 / 3600.0, 1e-9);
}

#[test]
fn units_are_given_back_even_if_there_is_no_room_after() {
    let slow = QueueConfig { capacity: Some(1), full_policy: FullPolicy::Blocking, ..Default::default() };
    let s = scenario(
        vec![
            node("src", NodeKind::Source(limited(every(1.0), 3))),
            node("q", plain()),
            node("take", seize(&[("p", 1)])),
            node("a", NodeKind::Server(server(1, fixed(10.0)))),
            node("give", release(&["p"])),
            node("buf", queue(slow)),
            node("b", NodeKind::Server(server(1, fixed(400.0)))),
            node("out", sink()),
            node("p", pool(3)),
        ],
        &["src>q", "q>take", "take>a", "a>give", "give>buf", "buf>b", "b>out"],
    );
    let r = run(&s, &cfg(1.0, 0.0, 1));
    // The third finishes at 31 and stays in the station until 411, but its
    // unit is free from the beginning of that wait.
    close(stats(&r, "a").blocked_share, 380.0 / 3600.0, 1e-9);
    close(stats(&r, "p").utilization.mean, (10.0 + 19.0 + 28.0) / 3.0 / 3600.0, 1e-9);
}

fn crossed(first: [&str; 2], second: [&str; 2]) -> Scenario {
    let step = |n: usize, p: [&str; 2]| {
        vec![
            node(&format!("src{n}"), NodeKind::Source(poisson(20.0))),
            node(&format!("q{n}"), plain()),
            node(&format!("x{n}"), seize(&[(p[0], 1)])),
            node(&format!("d{n}"), delay(exp(40.0))),
            node(&format!("y{n}"), seize(&[(p[1], 1)])),
            node(&format!("e{n}"), delay(exp(40.0))),
            node(&format!("r{n}"), release(&[])),
        ]
    };
    let mut nodes = step(1, first);
    nodes.extend(step(2, second));
    nodes.extend([node("A", pool(1)), node("B", pool(1)), node("out", sink())]);
    let text: Vec<String> =
        [1, 2].iter().flat_map(|n| ["src>q", "q>x", "x>d", "d>y", "y>e", "e>r"].map(|e| e.replace('>', &format!("{n}>")) + &n.to_string())).chain(["r1>out".into(), "r2>out".into()]).collect();
    scenario(nodes, &text.iter().map(String::as_str).collect::<Vec<_>>())
}

#[test]
fn resources_taken_in_opposite_order_are_a_deadlock() {
    let s = crossed(["A", "B"], ["B", "A"]);
    let risk = validate(&s).into_iter().find(|i| i.code == "deadlock_risk").unwrap();
    assert_eq!(risk.detail.as_deref(), Some("A, B"));
    let r = run(&s, &cfg(500.0, 0.0, 5));
    let d = r.deadlock.unwrap();
    assert_eq!(d.replications, 5);
    assert!(d.nodes.contains(&"A".to_string()) && d.nodes.contains(&"B".to_string()), "{:?}", d.nodes);
    // In the same order for everybody there is no circle.
    let s = crossed(["A", "B"], ["A", "B"]);
    assert_eq!(codes(&s), Vec::<String>::new());
    assert!(run(&s, &cfg(500.0, 0.0, 5)).deadlock.is_none());
}

#[test]
fn asking_for_more_of_what_one_holds_can_deadlock() {
    let s = scenario(
        vec![
            node("src", NodeKind::Source(poisson(40.0))),
            node("x", seize(&[("p", 1)])),
            node("d", delay(exp(60.0))),
            node("y", seize(&[("p", 1)])),
            node("e", delay(exp(20.0))),
            node("out", sink()),
            node("p", pool(2)),
        ],
        &["src>x", "x>d", "d>y", "y>e", "e>out"],
    );
    assert!(codes(&s).contains(&"deadlock_risk".to_string()));
    let d = run(&s, &cfg(200.0, 0.0, 3)).deadlock.unwrap();
    assert!(d.nodes.contains(&"p".to_string()));
}

#[test]
fn a_group_that_never_fills_while_holding_everything_is_a_deadlock() {
    let s = |wait| {
        scenario(
            vec![
                node("src", NodeKind::Source(poisson(60.0))),
                node("take", seize(&[("p", 1)])),
                node("b", NodeKind::Batch(BatchConfig { max_wait_sec: wait, ..batch(3) })),
                node("d", delay(fixed(10.0))),
                node("out", sink()),
                node("p", pool(2)),
            ],
            &["src>take", "take>b", "b>d", "d>out"],
        )
    };
    assert!(codes(&s(None)).contains(&"deadlock_risk".to_string()));
    let d = run(&s(None), &cfg(20.0, 0.0, 2)).deadlock.unwrap();
    assert_eq!((d.replications, d.nodes), (2, vec!["b".to_string(), "p".to_string()]));
    let r = run(&s(Some(60.0)), &cfg(20.0, 0.0, 2));
    assert!(r.deadlock.is_none() && kpi(&r, "throughput_per_hour") > 40.0);
}

#[test]
fn a_counter_limits_the_repetitions() {
    let add = Assignment { target: "pass".into(), op: AssignOp::Add, value: AttrInit::Number(1.0) };
    let tag = |o| Assignment { target: "category".into(), op: AssignOp::Set, value: AttrInit::Text(o) };
    // With or without a queue: whoever repeats does not wait for itself.
    for back in ["q", "srv"] {
        let mut s = scenario(
            vec![
                node("src", NodeKind::Source(every(100.0))),
                node("q", plain()),
                node("srv", NodeKind::Server(server(1, fixed(10.0)))),
                node("n", NodeKind::Assign(AssignConfig { operations: vec![add.clone(), tag("again".into())] })),
                node("r", router(RoutingRule::Conditional, None)),
                node("out", sink()),
            ],
            &["src>q", "q>srv", "srv>n", "n>r", &format!("r>{back}"), "r>out"],
        );
        s.edges[4].condition = when("pass", CompareOp::Lt, AttrValue::Number(3.0));
        let r = run(&s, &cfg(100.0, 1.0, 1));
        assert!(r.deadlock.is_none());
        close(stats(&r, "srv").served_per_hour.mean, 3.0 * 36.0, 0.01);
        close(kpi(&r, "lead_mean"), 30.0, 1e-9);
    }
}

#[test]
fn an_assignment_changes_priority_category_and_attributes() {
    let set = |target: &str, op, value| Assignment { target: target.into(), op, value };
    let ops = vec![
        set("x", AssignOp::Set, AttrInit::Number(4.0)),
        set("x", AssignOp::Multiply, AttrInit::Number(3.0)),
        set("x", AssignOp::Add, AttrInit::Number(-2.0)),
        set("priority", AssignOp::Set, AttrInit::Number(7.0)),
        set("category", AssignOp::Set, AttrInit::Text("done".into())),
        set("note", AssignOp::Set, AttrInit::Text("hi".into())),
    ];
    let mut s = scenario(
        vec![
            node("src", NodeKind::Source(every(100.0))),
            node("n", NodeKind::Assign(AssignConfig { operations: ops })),
            node("r", router(RoutingRule::Conditional, None)),
            node("yes", sink()),
            node("no", sink()),
        ],
        &["src>n", "n>r", "r>yes", "r>no"],
    );
    let mut all = when("x", CompareOp::Eq, AttrValue::Number(10.0)).unwrap();
    for (f, v) in [("priority", AttrValue::Number(7.0)), ("category", AttrValue::Text("done".into())), ("note", AttrValue::Text("hi".into()))] {
        all.clauses.extend(when(f, CompareOp::Eq, v).unwrap().clauses);
    }
    s.edges[2].condition = Some(all);
    let r = run(&s, &cfg(10.0, 0.0, 1));
    assert_eq!((stats(&r, "yes").served_per_hour.mean, stats(&r, "no").served_per_hour.mean), (36.0, 0.0));
    let NodeKind::Assign(c) = &mut s.nodes[1].kind else { panic!() };
    c.operations = vec![set("category", AssignOp::Add, AttrInit::Text("x".into()))];
    assert_eq!(codes(&s), ["invalid_assignment"]);
}

#[test]
fn groups_travel_as_one_and_separate_again() {
    let s = |b: BatchConfig, split: bool| {
        let mut nodes = vec![
            node("src", NodeKind::Source(every(10.0))),
            node("b", NodeKind::Batch(b)),
            node("q", plain()),
            node("oven", NodeKind::Server(server(1, fixed(30.0)))),
            node("out", sink()),
        ];
        let mut edges = vec!["src>b", "b>q", "q>oven"];
        if split {
            nodes.push(node("s", NodeKind::Separate(SeparateConfig::default())));
            edges.extend(["oven>s", "s>out"]);
        } else {
            edges.push("oven>out");
        }
        scenario(nodes, &edges)
    };
    // Four pieces wait 30, 20, 10 and 0 seconds and share the oven.
    for split in [true, false] {
        let r = run(&s(batch(4), split), &cfg(100.0, 1.0, 1));
        close(kpi(&r, "wait_mean"), 15.0, 1e-3);
        close(kpi(&r, "lead_mean"), 45.0, 1e-3);
        close(kpi(&r, "throughput_per_hour"), 360.0, 1e-3);
        close(stats(&r, "oven").served_per_hour.mean, 90.0, 1e-3);
        // Little's law with the pieces, not with the groups.
        close(kpi(&r, "wip_mean"), 4.5, 1e-3);
    }
    // An incomplete group leaves 25 s after its first piece: three of them.
    let r = run(&s(BatchConfig { max_wait_sec: Some(25.0), ..batch(50) }, true), &cfg(100.0, 1.0, 1));
    close(stats(&r, "b").served_per_hour.mean, 120.0, 1e-3);
    close(kpi(&r, "wait_mean"), (25.0 + 15.0 + 5.0) / 3.0, 1e-3);
}

#[test]
fn groups_can_be_of_one_category() {
    let mut src = poisson(120.0);
    src.classes = vec![class("a", 1.0, 0), class("b", 1.0, 1)];
    let mut s = scenario(
        vec![
            node("src", NodeKind::Source(src)),
            node("b", NodeKind::Batch(BatchConfig { by_category: true, ..batch(5) })),
            node("r", router(RoutingRule::Conditional, None)),
            node("a", sink()),
            node("other", sink()),
        ],
        &["src>b", "b>r", "r>a", "r>other"],
    );
    s.edges[2].condition = when("category", CompareOp::Eq, AttrValue::Text("a".into()));
    let r = run(&s, &cfg(500.0, 10.0, 5));
    assert_ci(&stats(&r, "a").served_per_hour, 60.0, 0.03);
    // On average each piece waits for two more of its own category.
    assert_ci(&r.kpis["wait_mean"], 120.0, 0.03);
    // The group can also have a category of its own.
    let NodeKind::Batch(b) = &mut s.nodes[1].kind else { panic!() };
    b.category = Some("a".into());
    assert_eq!(stats(&run(&s, &cfg(100.0, 1.0, 1)), "other").served_per_hour.mean, 0.0);
}

#[test]
fn copies_work_in_parallel_and_join_again() {
    let s = |same_origin| {
        scenario(
            vec![
                node("src", NodeKind::Source(poisson(30.0))),
                node("fork", NodeKind::Separate(SeparateConfig { mode: SeparateMode::Duplicate, copies: 1 })),
                node("x", delay(exp(300.0))),
                node("y", delay(exp(300.0))),
                node("join", NodeKind::Assembly(AssemblyConfig { same_origin, ..Default::default() })),
                node("out", sink()),
            ],
            &["src>fork", "fork>x", "fork>y", "x>join", "y>join", "join>out"],
        )
    };
    assert_eq!(codes(&s(true)), Vec::<String>::new());
    let r = run(&s(true), &cfg(1000.0, 10.0, 10));
    // The slowest of two independent exponential times.
    assert_ci(&r.kpis["lead_mean"], 450.0, 0.03);
    assert_ci(&r.kpis["throughput_per_hour"], 30.0, 0.03);
    // Joining with whatever comes first is quicker.
    assert!(kpi(&run(&s(false), &cfg(1000.0, 10.0, 3)), "lead_mean") < 440.0);
}

#[test]
fn an_assembly_waits_for_every_piece() {
    let mut s = scenario(
        vec![
            node("frames", NodeKind::Source(every(100.0))),
            node("wheels", NodeKind::Source(every(60.0))),
            node("a", NodeKind::Assembly(AssemblyConfig {
                pieces: vec![AssemblyPiece { from: "wheels".into(), units: 2 }],
                main_input: Some("frames".into()),
                same_origin: false,
            })),
            node("out", sink()),
        ],
        &["wheels>a", "frames>a", "a>out"],
    );
    assert_eq!(codes(&s), Vec::<String>::new());
    let r = run(&s, &cfg(10.0, 0.0, 1));
    // One every two minutes, limited by the wheels, and the frames pile up.
    close(kpi(&r, "throughput_per_hour"), 30.0, 0.01);
    assert!(stats(&r, "a").growth_per_hour > 5.0);
    let flow = estimate_traffic(&s);
    close(flow.iter().find(|t| t.node_id == "out").unwrap().arrivals_per_hour, 30.0, 1e-6);
    // The other way round, the wheels are the main piece.
    let NodeKind::Assembly(c) = &mut s.nodes[2].kind else { panic!() };
    c.main_input = None;
    assert!(kpi(&run(&s, &cfg(10.0, 0.0, 1)), "lead_mean") < 0.1 * kpi(&r, "lead_mean"));
    // Without its block, the reference to it disappears.
    let (n, _) = apply_edits(&s, &[EditOp::DeleteNode { id: "wheels".into() }]).unwrap();
    assert!(matches!(&n.nodes[1].kind, NodeKind::Assembly(c) if c.pieces.is_empty()));
}

#[test]
fn a_gate_holds_the_flow_until_it_opens() {
    let mut s = scenario(
        vec![
            node("src", NodeKind::Source(every(600.0))),
            node("g", NodeKind::Gate(GateConfig { schedule_id: Some("open".into()) })),
            node("out", sink()),
        ],
        &["src>g", "g>out"],
    );
    s.schedules.push(hours("open", ScheduleKind::Capacity, |h| f64::from(u8::from(h % 4 == 3))));
    assert_eq!(codes(&s), Vec::<String>::new());
    let r = run(&s, &cfg(48.0, 4.0, 1));
    // Closed three hours: the eighteen that came wait 3 h, ..., 10 min. The
    // six that come while it is open do not wait.
    let sum: f64 = (1..=18).map(|k| 600.0 * f64::from(k)).sum();
    close(kpi(&r, "wait_mean"), sum / 24.0, 0.02);
    close(stats(&r, "g").max_waiting, 18.0, 0.06);
}

#[test]
fn appointments_follow_the_agenda() {
    let agenda = |mean, sd, no_show_pct| ArrivalProcess::Appointments { schedule_id: "a".into(), lateness_mean_sec: mean, lateness_sd_sec: sd, no_show_pct };
    let build = |arrivals| {
        let mut s = line(source(arrivals), QueueConfig::default(), server(1, fixed(900.0)));
        s.schedules.push(hours("a", ScheduleKind::Rate, |h| if (9..13).contains(&(h % 24)) { 4.0 } else { 0.0 }));
        s
    };
    // Punctual, one every fifteen minutes and each lasts fifteen: nobody waits.
    let r = run(&build(agenda(0.0, 0.0, 0.0)), &cfg(168.0, 0.0, 2));
    close(kpi(&r, "throughput_per_hour"), 16.0 / 24.0, 1e-9);
    assert_eq!(kpi(&r, "wait_mean"), 0.0);
    // Everybody early: they wait outside their own hour, not lost.
    let r = run(&build(agenda(-3.0 * HOUR, 0.0, 0.0)), &cfg(168.0, 0.0, 1));
    close(kpi(&r, "throughput_per_hour"), 16.0 / 24.0, 1e-9);
    // Unpunctual people collide; absences lighten the day.
    let late = run(&build(agenda(0.0, 600.0, 0.0)), &cfg(1680.0, 0.0, 4));
    assert!(kpi(&late, "wait_mean") > 60.0);
    let r = run(&build(agenda(0.0, 600.0, 25.0)), &cfg(1680.0, 0.0, 8));
    assert_ci(&r.kpis["throughput_per_hour"], 12.0 / 24.0, 0.04);
    assert!(kpi(&r, "wait_mean") < kpi(&late, "wait_mean"));
    close(estimate_traffic(&build(agenda(0.0, 0.0, 25.0)))[0].arrivals_per_hour, 0.5, 1e-9);
    assert_eq!(codes(&build(agenda(0.0, 1.0, 101.0))), ["invalid_agenda"]);
}

#[test]
fn recorded_arrivals_are_reproduced() {
    let trace = |times_sec: &[f64], categories: &[&str], repeat_every_sec| {
        let mut src = source(ArrivalProcess::Trace { times_sec: times_sec.to_vec(), categories: categories.iter().map(|c| (*c).into()).collect(), repeat_every_sec });
        src.classes = vec![class("a", 1.0, 3)];
        let mut s = scenario(
            vec![node("src", NodeKind::Source(src)), node("r", router(RoutingRule::Conditional, None)), node("a", sink()), node("b", sink())],
            &["src>r", "r>a", "r>b"],
        );
        s.edges[1].condition = when("category", CompareOp::Eq, AttrValue::Text("a".into()));
        s
    };
    let s = trace(&[0.0, 60.0, 60.0, 4000.0], &["a", "b", "a", "a"], None);
    let r = run(&s, &cfg(1.0, 0.0, 3));
    assert_eq!((stats(&r, "a").served_per_hour.mean, stats(&r, "b").served_per_hour.mean), (2.0, 1.0));
    assert_eq!(kpi(&run(&s, &cfg(10.0, 0.0, 1)), "throughput_per_hour"), 0.4);
    let r = run(&trace(&[0.0, 600.0], &[], Some(HOUR)), &cfg(9.5, 0.0, 1));
    assert_eq!(stats(&r, "a").served_per_hour.mean * 9.5, 20.0);
    for (t, c, e) in [(&[5.0, 1.0][..], &[][..], None), (&[1.0], &["a", "b"], None), (&[1.0, 9.0], &[], Some(8.0)), (&[-1.0], &[], None)] {
        assert_eq!(codes(&trace(t, c, e)), ["invalid_trace"]);
    }
    assert!(codes(&trace(&[], &[], None)).contains(&"empty_trace".to_string()));
}

#[test]
fn urgent_entities_interrupt_the_others() {
    let two = |urgent_only: bool| {
        let mut src = poisson(40.0);
        src.classes = vec![class("low", 1.0, 0), class("high", 1.0, 5)];
        let mut srv = server(1, exp(60.0));
        srv.priority_preemption = true;
        let mut s = scenario(
            vec![
                node("src", NodeKind::Source(src)),
                node("q", queue(QueueConfig { discipline: Discipline::Priority, ..Default::default() })),
                node("srv", NodeKind::Server(srv)),
                node("r", router(RoutingRule::Conditional, None)),
                node("out", sink()),
                node("rest", NodeKind::Sink(SinkConfig { counts_as_completed: false, ..Default::default() })),
            ],
            &["src>q", "q>srv", "srv>r", "r>out", "r>rest"],
        );
        let who = if urgent_only { "high" } else { "low" };
        s.edges[3].condition = when("category", CompareOp::Eq, AttrValue::Text(who.into()));
        assert_eq!(codes(&s), Vec::<String>::new());
        run(&s, &cfg(6000.0, 20.0, 12))
    };
    // Preemptive resume M/M/1 with a third of the capacity for each class: the
    // urgent see an empty system; the others wait for everybody.
    let r = two(true);
    assert_ci(&r.kpis["lead_mean"], 60.0 / (1.0 - 1.0 / 3.0), 0.03);
    assert_ci(&r.kpis["wip_mean"], 2.0, 0.05);
    let r = two(false);
    assert_ci(&r.kpis["lead_mean"], 60.0 / ((1.0 - 1.0 / 3.0) * (1.0 - 2.0 / 3.0)), 0.05);
    close(stats(&r, "srv").utilization.mean, 2.0 / 3.0, 0.02);
}

#[test]
fn an_interrupted_service_gives_back_its_resources_and_resumes() {
    let mut low = limited(every(10.0), 1);
    low.classes = vec![class("low", 1.0, 0)];
    let mut high = limited(every(30.0), 1);
    high.classes = vec![class("high", 1.0, 5)];
    let mut srv = server(1, fixed(100.0));
    srv.priority_preemption = true;
    srv.resources = vec![need("p", 1)];
    let s = scenario(
        vec![
            node("low", NodeKind::Source(low)),
            node("high", NodeKind::Source(high)),
            node("q", queue(QueueConfig { discipline: Discipline::Priority, ..Default::default() })),
            node("srv", NodeKind::Server(srv)),
            node("p", pool(1)),
            node("out", sink()),
        ],
        &["low>q", "high>q", "q>srv", "srv>out"],
    );
    let r = run(&s, &cfg(1.0, 0.0, 1));
    // 10-30 low, 30-130 high, 130-210 low again: leads of 200 and 100.
    close(kpi(&r, "lead_mean"), 150.0, 1e-9);
    close(kpi(&r, "wait_mean"), 50.0, 1e-9);
    close(stats(&r, "p").utilization.mean, 200.0 / 3600.0, 1e-9);
}

#[test]
fn alternative_resources_are_used_in_order_of_preference() {
    let mut srv = server(3, fixed(100.0));
    srv.resources = vec![ResourceNeed { pool_id: "a".into(), units: 1, alternatives: vec!["b".into()] }];
    let mut src = every(200.0);
    src.batch_size = 2;
    let mut s = line(src, QueueConfig::default(), srv);
    s.nodes.extend([node("a", pool(1)), node("b", pool(1)), node("c", pool(1))]);
    let r = run(&s, &cfg(100.0, 0.0, 1));
    close(stats(&r, "a").utilization.mean, 0.5, 0.01);
    close(stats(&r, "b").utilization.mean, 0.5, 0.01);
    assert_eq!(kpi(&r, "wait_mean"), 0.0);
    // Alone, the preferred one does everything.
    let NodeKind::Source(c) = &mut s.nodes[0].kind else { panic!() };
    c.batch_size = 1;
    let r = run(&s, &cfg(100.0, 0.0, 1));
    assert_eq!(stats(&r, "b").served_per_hour.mean, 0.0);
    // Deleting the preferred pool leaves the alternative.
    let (n, _) = apply_edits(&s, &[EditOp::DeleteNode { id: "a".into() }]).unwrap();
    assert_eq!(n.node("srv").unwrap().kind.needs()[0], need("b", 1));
    // Two needs that can only be met with the right combination.
    let NodeKind::Server(c) = &mut s.nodes[2].kind else { panic!() };
    c.resources.push(need("a", 1));
    c.resources[0].pool_id = "a".into();
    c.resources[1] = need("c", 1);
    c.resources[1].alternatives = vec!["a".into()];
    assert!(kpi(&run(&s, &cfg(10.0, 0.0, 1)), "wait_mean") == 0.0);
}

#[test]
fn the_calendar_knows_months_and_special_days() {
    let mut s = line(poisson(60.0), QueueConfig::default(), server(1, fixed(1.0)));
    let NodeKind::Server(c) = &mut s.nodes[2].kind else { panic!() };
    c.schedule_id = Some("w".into());
    s.schedules.push(hours("w", ScheduleKind::Capacity, |_| 1.0));
    // January 2027: Friday the 1st is closed and nobody comes; demand doubles in
    // February.
    let mut cal = Calendar { start_date: Some("2027-01-01".into()), ..Default::default() };
    cal.monthly = (0..12).map(|m| if m == 1 { 2.0 } else { 1.0 }).collect();
    cal.special_days = vec![SpecialDay { date: "01-01".into(), demand: 0.0, capacity: 0.0, ..Default::default() }];
    let go = |s: &Scenario, cal: &Calendar, days: f64| run_monte_carlo(s, cal, &cfg(days * 24.0, 0.0, 20), &Control::default()).unwrap();
    assert_eq!(go(&s, &cal, 1.0).kpi("throughput_per_hour"), Some(0.0));
    let r = go(&s, &cal, 31.0 + 28.0);
    assert_ci(&r.kpis["arrivals_per_hour"], 60.0 * (30.0 + 2.0 * 28.0) / 59.0, 0.01);
    close(stats(&r, "srv").open, 58.0 / 59.0, 1e-6);
    // Regular arrivals speed up in the same proportion.
    let NodeKind::Source(c) = &mut s.nodes[0].kind else { panic!() };
    *c = every(60.0);
    close(kpi(&go(&s, &cal, 59.0), "arrivals_per_hour"), 60.0 * 86.0 / 59.0, 1e-3);
    // Without a date, months do not count.
    cal.start_date = None;
    close(kpi(&go(&s, &cal, 59.0), "arrivals_per_hour"), 60.0, 1e-3);
    cal.special_days[0].date = "02-30".into();
    assert!(run_monte_carlo(&s, &cal, &cfg(1.0, 0.0, 1), &Control::default()).unwrap_err().contains("02-30"));
}

#[test]
fn each_use_can_have_a_cost() {
    let mut s = line(every(100.0), QueueConfig::default(), server(1, fixed(10.0)));
    s.nodes[2].cost.per_use = 2.5;
    close(kpi(&run(&s, &cfg(10.0, 0.0, 1)), "total_cost_per_hour"), 2.5 * 35.9, 1e-6);
}

#[test]
fn the_load_of_a_kept_resource_is_estimated() {
    let s = scenario(
        vec![
            node("src", NodeKind::Source(poisson(30.0))),
            node("q", plain()),
            node("take", seize(&[("beds", 1)])),
            node("care", delay(exp(600.0))),
            node("test", NodeKind::Server(server(5, exp(300.0)))),
            node("give", release(&["beds"])),
            node("out", sink()),
            node("beds", pool(7)),
        ],
        &["src>q", "q>take", "take>care", "care>test", "test>give", "give>out"],
    );
    // 30 per hour, a quarter of an hour each: 7.5 beds for 7.
    let t = estimate_traffic(&s);
    close(t.last().unwrap().rho.unwrap(), 7.5 / 7.0, 1e-6);
    assert_eq!(codes(&s), ["overload"]);
    let r = run(&s, &cfg(300.0, 20.0, 4));
    assert!(r.warnings.iter().any(|w| w.code == monte_carlo::WarningCode::SustainedGrowth));
    assert_eq!(r.bottlenecks[0].node_id, "beds");
}

#[test]
fn incoherent_definitions_are_rejected() {
    let base = |kind| {
        scenario(
            vec![node("src", NodeKind::Source(every(100.0))), node("x", kind), node("srv", NodeKind::Server(server(1, fixed(1.0)))), node("out", sink()), node("p", pool(1))],
            &["src>x", "x>srv", "srv>out"],
        )
    };
    let has = |kind, code: &str| {
        let found = codes(&base(kind));
        assert!(found.contains(&code.to_string()), "{code}: {found:?}");
    };
    has(seize(&[]), "no_resources");
    has(seize(&[("p", 2)]), "resource_too_small");
    has(seize(&[("srv", 1)]), "unknown_resource");
    has(release(&["p"]), "nothing_to_release");
    has(NodeKind::Batch(batch(0)), "invalid_group");
    has(NodeKind::Separate(SeparateConfig { mode: SeparateMode::Duplicate, copies: 0 }), "invalid_group");
    has(NodeKind::Assembly(AssemblyConfig::default()), "single_input");
    has(NodeKind::Gate(GateConfig::default()), "gate_open");
    has(NodeKind::Assign(AssignConfig::default()), "empty_assign");
    has(delay(exp(-1.0)), "invalid_distribution");
    // Going round without spending time is a loop that never ends.
    let s = scenario(
        vec![node("src", NodeKind::Source(every(100.0))), node("n", NodeKind::Assign(AssignConfig::default())), node("r", router(RoutingRule::Probabilistic, None)), node("out", sink())],
        &["src>n", "n>r", "r>n", "r>out"],
    );
    assert!(codes(&s).contains(&"instant_loop".to_string()));
}

#[test]
fn copies_that_come_back_and_multiply_are_announced() {
    let s = |weight| {
        let mut s = scenario(
            vec![
                node("src", NodeKind::Source(every(100.0))),
                node("dup", NodeKind::Separate(SeparateConfig { mode: SeparateMode::Duplicate, copies: 1 })),
                node("wait", delay(fixed(10.0))),
                node("r", router(RoutingRule::Probabilistic, None)),
                node("out", sink()),
            ],
            &["src>dup", "dup>wait", "wait>r", "r>dup", "r>out"],
        );
        s.edges[3].weight = weight;
        s
    };
    assert_eq!(codes(&s(0.5)), Vec::<String>::new());
    assert_eq!(codes(&s(2.0)), ["endless_copies"]);
}

#[test]
fn who_waits_outside_goes_before_who_comes_back() {
    let add = Assignment { target: "pass".into(), op: AssignOp::Add, value: AttrInit::Number(1.0) };
    let mut s = scenario(
        vec![
            node("src", NodeKind::Source(SourceConfig { batch_size: 2, ..limited(every(100.0), 2) })),
            node("a", NodeKind::Server(server(2, fixed(1.0)))),
            node("b", NodeKind::Server(server(1, fixed(10.0)))),
            node("n", NodeKind::Assign(AssignConfig { operations: vec![add] })),
            node("r", router(RoutingRule::Conditional, None)),
            node("q", plain()),
            node("out", sink()),
        ],
        &["src>a", "a>b", "b>n", "n>r", "r>q", "r>out", "q>b"],
    );
    s.edges[4].condition = when("pass", CompareOp::Lt, AttrValue::Number(3.0));
    let r = run(&s, &cfg(1.0, 0.0, 1));
    // Ten seconds in one of the two channels, not the thirty of three turns.
    close(stats(&r, "a").blocked_share, 10.0 / 7200.0, 1e-9);
}

#[test]
fn results_do_not_depend_on_the_number_of_threads() {
    let s = crossed(["A", "B"], ["A", "B"]);
    let with = |n| rayon::ThreadPoolBuilder::new().num_threads(n).build().unwrap().install(|| serde_json::to_string(&run(&s, &cfg(200.0, 10.0, 9)).kpis).unwrap());
    let one = with(1);
    assert_eq!(one, with(3));
    assert_eq!(one, with(8));
}

#[test]
fn work_is_shared_among_alternative_pools_before_announcing_an_overload() {
    // Two kinds of work of 1.5 units each, with one own unit each and `both`.
    let s = |both| {
        let line = |k: &str| vec![node(&format!("src{k}"), NodeKind::Source(every(100.0))), node(&format!("srv{k}"), {
            let mut c = server(20, fixed(150.0));
            c.resources = vec![ResourceNeed { pool_id: format!("own{k}"), units: 1, alternatives: vec!["both".into()] }];
            NodeKind::Server(c)
        })];
        let mut nodes = [line("a"), line("b")].concat();
        nodes.extend([node("owna", pool(1)), node("ownb", pool(1)), node("both", pool(both)), node("out", sink())]);
        scenario(nodes, &["srca>srva", "srcb>srvb", "srva>out", "srvb>out"])
    };
    let rho = |s: &Scenario, id: &str| estimate_traffic(s).into_iter().find(|t| t.node_id == id).unwrap().rho.unwrap();
    assert_eq!(codes(&s(2)), Vec::<String>::new());
    for id in ["owna", "ownb", "both"] {
        close(rho(&s(2), id), 0.75, 1e-6);
        close(rho(&s(1), id), 1.0, 1e-6);
    }
}
