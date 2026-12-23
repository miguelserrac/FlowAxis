//! Randomly generated networks: whatever the combination of policies, counters
//! must agree, nobody waits for something free and circular waits are found.

mod common;
use common::*;
use flowaxis_core::compile::CompiledModel;
use flowaxis_core::engine::{Engine, EngineOptions};
use flowaxis_core::*;
use rayon::prelude::*;
use std::sync::Arc;

/// Small deterministic generator (xorshift), independent from the engine.
struct Rand(u64);
impl Rand {
    fn below(&mut self, n: u64) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        (self.0 >> 11) % n
    }
    fn chance(&mut self, pct: u64) -> bool {
        self.below(100) < pct
    }
    fn pick<T: Clone>(&mut self, v: &[T]) -> T {
        v[self.below(v.len() as u64) as usize].clone()
    }
}

/// One of the blocks that are neither queues nor stations.
fn block(r: &mut Rand, pools: u64) -> NodeKind {
    let any = |r: &mut Rand| format!("pool{}", r.below(pools.max(1)));
    match r.below(if pools > 0 { 13 } else { 7 }) {
        0 => NodeKind::Delay(DelayConfig { duration: exp(100.0), overrides: vec![] }),
        1 => NodeKind::Batch(BatchConfig {
            size: 1 + r.below(4) as u32,
            max_wait_sec: r.chance(60).then_some(300.0),
            by_category: r.chance(40),
            category: r.chance(20).then(|| "a".into()),
        }),
        2 => NodeKind::Separate(SeparateConfig::default()),
        3 => NodeKind::Separate(SeparateConfig { mode: SeparateMode::Duplicate, copies: 1 }),
        4 => NodeKind::Assembly(AssemblyConfig { same_origin: r.chance(30), ..Default::default() }),
        5 => NodeKind::Gate(GateConfig { schedule_id: Some("shift".into()) }),
        6 => {
            let set = |target: &str, op, value| Assignment { target: target.into(), op, value };
            let operations = r.pick(&[
                vec![set("priority", AssignOp::Add, AttrInit::Number(1.0))],
                vec![set("size", AssignOp::Set, AttrInit::Sampled(exp(3.0))), set("category", AssignOp::Set, AttrInit::Text("b".into()))],
            ]);
            NodeKind::Assign(AssignConfig { operations })
        }
        7..=9 => {
            let pool_id = any(r);
            let alternatives = (0..pools).map(|p| format!("pool{p}")).filter(|p| *p != pool_id && r.chance(30)).collect();
            NodeKind::Seize(SeizeConfig { resources: vec![ResourceNeed { pool_id, units: 1, alternatives }], priority: r.below(3) as i32 })
        }
        _ => NodeKind::Release(ReleaseConfig { pools: if r.chance(60) { vec![] } else { vec![any(r)] } }),
    }
}

fn model(r: &mut Rand, rich: bool) -> Scenario {
    let mut nodes = Vec::new();
    let mut edges: Vec<(String, String)> = Vec::new();
    let mut classes = vec![class("a", 2.0, 0), class("b", 1.0, 3)];
    classes[1].attributes.insert("size".into(), AttrInit::Sampled(Distribution::Uniform { min: 0.0, max: 10.0 }));
    for i in 0..=r.below(2) {
        let mut s = poisson(20.0 + r.below(60) as f64);
        s.batch_size = 1 + r.below(3) as u32;
        s.classes = classes.clone();
        nodes.push(node(&format!("src{i}"), NodeKind::Source(s)));
    }
    let sources = nodes.len();
    let pools = r.below(3);
    for i in 0..pools {
        let schedule_id = r.chance(40).then(|| "shift".to_string());
        nodes.push(node(&format!("pool{i}"), NodeKind::ResourcePool(PoolConfig { capacity: 1 + r.below(3) as u32, schedule_id })));
    }
    let stages = 2 + r.below(6);
    for i in 0..stages {
        let id = format!("n{i}");
        let kind = match r.below(if rich { 20 } else { 10 }) {
            10.. => block(r, pools),
            0..=3 => {
                let mut q = QueueConfig { discipline: r.pick(&[Discipline::Fifo, Discipline::Lifo, Discipline::Priority, Discipline::Spt]), ..Default::default() };
                if r.chance(60) {
                    q.capacity = Some(1 + r.below(4) as u32);
                }
                q.full_policy = r.pick(&[FullPolicy::Blocking, FullPolicy::Balking]);
                if r.chance(25) {
                    q.reneging = Some(Reneging { patience: exp(120.0), divert_to: r.chance(50).then(|| "out".into()) });
                }
                NodeKind::Queue(q)
            }
            4..=7 => {
                let mut s = server(1 + r.below(3) as u32, exp(20.0 + r.below(100) as f64));
                s.shift_policy = r.pick(&[ShiftPolicy::FinishCurrent, ShiftPolicy::PreemptResume]);
                s.schedule_id = r.chance(35).then(|| "shift".to_string());
                s.setup = r.chance(30).then(|| exp(10.0));
                s.failures = r.chance(30).then(|| Failures { mtbf: exp(900.0), mttr: exp(200.0) });
                for p in 0..pools {
                    if r.chance(50) {
                        s.resources.push(ResourceNeed { pool_id: format!("pool{p}"), units: 1, alternatives: vec![] });
                    }
                }
                s.resource_priority = r.below(3) as i32;
                s.priority_preemption = rich && r.chance(40);
                NodeKind::Server(s)
            }
            _ => router(r.pick(&[RoutingRule::Probabilistic, RoutingRule::RoundRobin, RoutingRule::JoinShortestQueue, RoutingRule::Overflow]), r.chance(50).then_some(2)),
        };
        nodes.push(node(&id, kind));
    }
    nodes.push(node("out", sink()));
    let mut link = |a: String, b: String| {
        if !edges.contains(&(a.clone(), b.clone())) {
            edges.push((a, b));
        }
    };
    for i in 0..sources {
        link(format!("src{i}"), format!("n{}", r.below(stages.min(2))));
    }
    for i in 0..stages {
        let next = |k: u64| if k >= stages { "out".to_string() } else { format!("n{k}") };
        link(format!("n{i}"), next(i + 1));
        if r.chance(45) {
            link(format!("n{i}"), next(i + 1 + r.below(3)));
        }
        // Rework: back to an earlier stage.
        if r.chance(25) {
            link(format!("n{i}"), format!("n{}", r.below(i + 1)));
        }
    }
    let text: Vec<String> = edges.iter().map(|(a, b)| format!("{a}>{b}")).collect();
    let mut s = scenario(nodes, &text.iter().map(String::as_str).collect::<Vec<_>>());
    let values = (0..168).map(|h| [2.0, 1.0, 3.0, 0.0][h % 4]).collect();
    s.schedules.push(Schedule { id: "shift".into(), name: "shift".into(), kind: ScheduleKind::Capacity, values });
    s
}

fn describe(s: &Scenario) -> String {
    let nodes: Vec<String> = s.nodes.iter().map(|n| format!("{}: {}", n.id, serde_json::to_string(&n.kind).unwrap())).collect();
    let edges: Vec<String> = s.edges.iter().map(|e| format!("{}>{}", e.from, e.to)).collect();
    format!("{}\n{}", nodes.join("\n"), edges.join(" "))
}

/// Checks one generated model; true when it ended in a circular wait.
fn check(index: u64, rich: bool) -> bool {
    let mut r = Rand((index + 1).wrapping_mul(0x9E37_79B9_7F4A_7C15));
    let s = loop {
        let s = model(&mut r, rich);
        if !validate(&s).iter().any(|i| i.severity == Severity::Error) {
            break s;
        }
    };
    let m = Arc::new(CompiledModel::new(&s, &calendar()).unwrap());
    let o = EngineOptions { seed: index, replica: 0, warmup_sec: 0.0, series: None, trace_moves: 0 };
    let mut e = Engine::new(m.clone(), &o);
    for _ in 0..4_000 {
        if e.stopped() || !e.step(1e9) {
            break;
        }
        e.audit().unwrap_or_else(|x| panic!("model {index}: {x}\n{}", describe(&s)));
    }
    let t = &e.totals;
    let done = t.completed + t.other_exits + t.abandoned + t.merged;
    assert_eq!(t.arrivals + t.copies, done + u64::from(e.wip()), "model {index}: entities are conserved");

    // Four more weeks: whoever is still blocked by then was never going to
    // move, and the engine must have said so. Overloaded networks stop when
    // they pile up too many entities or events.
    let from = e.now();
    let most = e.events + 300_000;
    while !e.stopped() && e.wip() < 20_000 && e.events < most && e.step(from + 4.0 * WEEK) {}
    if let Some(d) = e.deadlock.take() {
        assert!(m.deadlock_risk && !d.nodes.is_empty(), "model {index}: {d:?}\n{}", describe(&s));
        // Other blocks may still get part of the units of a pool.
        let places = |n: &&u32| matches!(s.nodes[**n as usize].kind, NodeKind::Queue(_) | NodeKind::Server(_));
        let served = |e: &Engine| d.nodes.iter().filter(|n| places(n)).map(|n| e.acc[*n as usize].served).collect::<Vec<_>>();
        let (before, stuck) = (served(&e), e.frozen());
        for _ in 0..20_000 {
            e.deadlock = None;
            e.step(1e9);
        }
        // The blocks of the ring may go on with others for a while, but only
        // when there are blocks that keep units or displace entities.
        assert!(rich || before == served(&e), "model {index}: not a real deadlock {d:?}\n{}", describe(&s));
        let after: std::collections::HashSet<_> = e.whereabouts().into_iter().collect();
        assert!(!stuck.is_empty() && stuck.iter().all(|s| after.contains(s)), "model {index}: they moved {d:?}\n{}", describe(&s));
        return true;
    }
    // With a long line outside, a holder may just be waiting for its turn.
    // Priorities with preemption may postpone some entities forever.
    let starves = s.nodes.iter().any(|n| matches!(&n.kind, NodeKind::Server(s) if s.priority_preemption));
    if !starves && e.now() - from > WEEK && e.wip() < 300 {
        for (n, _, since) in e.blocked_since() {
            assert!(e.now() - since < WEEK, "model {index}: node {n} blocked since {since}\n{}", describe(&s));
        }
    }
    false
}

#[test]
fn random_networks_stay_consistent() {
    let locked = (0..400u64).into_par_iter().filter(|i| check(*i, false)).count();
    assert!(locked > 20, "only {locked} deadlocks: the generator lost its purpose");
}

#[test]
fn random_networks_with_every_block_stay_consistent() {
    let locked = (0..400u64).into_par_iter().filter(|i| check(*i, true)).count();
    assert!(locked > 20, "only {locked} deadlocks: the generator lost its purpose");
}
