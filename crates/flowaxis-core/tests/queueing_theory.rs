//! Simulated results against closed-form queueing theory.

mod common;
use common::*;
use flowaxis_core::*;

/// Erlang-C probability of waiting.
fn erlang_c(c: u32, a: f64) -> f64 {
    let b = erlang_b(c, a);
    let rho = a / f64::from(c);
    b / (1.0 - rho + rho * b)
}
fn erlang_b(c: u32, a: f64) -> f64 {
    (1..=c).fold(1.0, |b, k| a * b / (f64::from(k) + a * b))
}

#[test]
fn mm1_converges_to_theory() {
    // lambda = 40/h, mu = 50/h, rho = 0.8
    let r = run(&line(poisson(40.0), QueueConfig::default(), server(1, exp(72.0))), &cfg(4_000.0, 200.0, 40));
    let (lambda, mu) = (40.0 / HOUR, 1.0 / 72.0);
    let rho = lambda / mu;
    let wq = rho / (mu - lambda);
    assert_ci(&stats(&r, "q").waiting, lambda * wq, 0.05);
    assert_ci(&r.kpis["wait_mean"], wq, 0.05);
    assert_ci(&stats(&r, "srv").utilization, rho, 0.01);
    assert_ci(&r.kpis["lead_mean"], wq + 1.0 / mu, 0.05);
    // P(Wq > t) = rho * exp(-(mu - lambda) t)
    let p95 = (rho / 0.05f64).ln() / (mu - lambda);
    close(kpi(&r, "wait_p95"), p95, 0.03);
}

#[test]
fn mmc_converges_to_erlang_c() {
    // lambda = 100/h, service 6 min, c = 12 (a = 10, rho = 0.833)
    let r = run(&line(poisson(100.0), QueueConfig::default(), server(12, exp(360.0))), &cfg(3_000.0, 100.0, 40));
    let (lambda, mu, c) = (100.0 / HOUR, 1.0 / 360.0, 12u32);
    let pw = erlang_c(c, lambda / mu);
    let wq = pw / (f64::from(c) * mu - lambda);
    assert_ci(&stats(&r, "q").waiting, lambda * wq, 0.05);
    assert_ci(&stats(&r, "q").wait_sec, wq, 0.05);
    close(stats(&r, "srv").utilization.mean, lambda / mu / f64::from(c), 0.005);
}

#[test]
fn md1_and_mg1_follow_pollaczek_khinchine() {
    let (lambda, s) = (40.0 / HOUR, 72.0);
    let rho = lambda * s;
    let pk = |cv2: f64| rho * s * (1.0 + cv2) / (2.0 * (1.0 - rho));
    let conf = cfg(3_000.0, 100.0, 40);
    let r = run(&line(poisson(40.0), QueueConfig::default(), server(1, fixed(s))), &conf);
    assert_ci(&r.kpis["wait_mean"], pk(0.0), 0.05);
    let d = Distribution::Gamma { shape: 4.0, scale: s / 4.0 };
    let r = run(&line(poisson(40.0), QueueConfig::default(), server(1, d)), &conf);
    assert_ci(&r.kpis["wait_mean"], pk(0.25), 0.05);
}

#[test]
fn finite_queue_loses_the_mm1k_fraction() {
    // M/M/1/K with K = 5 places in total (4 waiting + 1 in service).
    let q = QueueConfig { capacity: Some(4), ..Default::default() };
    let r = run(&line(poisson(45.0), q, server(1, exp(72.0))), &cfg(3_000.0, 50.0, 30));
    let rho = 0.9f64;
    let loss = (1.0 - rho) * rho.powi(5) / (1.0 - rho.powi(6));
    assert_ci(&r.kpis["abandon_pct"], 100.0 * loss, 0.05);
}

#[test]
fn station_without_queue_is_erlang_b() {
    let s = scenario(
        vec![node("src", NodeKind::Source(poisson(60.0))), node("srv", NodeKind::Server(server(5, exp(240.0)))), node("out", sink())],
        &["src>srv", "srv>out"],
    );
    let r = run(&s, &cfg(2_000.0, 50.0, 30));
    assert_ci(&r.kpis["abandon_pct"], 100.0 * erlang_b(5, 4.0), 0.05);
}

#[test]
fn exponential_patience_matches_erlang_a() {
    // M/M/c+M solved numerically from its birth-death chain.
    let (lambda, mu, theta, c) = (60.0 / HOUR, 1.0 / 240.0, 1.0 / 300.0, 4usize);
    let mut p = vec![1.0f64];
    for n in 1..400 {
        let out = mu * n.min(c) as f64 + theta * n.saturating_sub(c) as f64;
        p.push(p[n - 1] * lambda / out);
    }
    let z: f64 = p.iter().sum();
    let lq: f64 = p.iter().enumerate().map(|(n, x)| n.saturating_sub(c) as f64 * x / z).sum();
    let q = QueueConfig { reneging: Some(Reneging { patience: exp(300.0), divert_to: None }), ..Default::default() };
    let r = run(&line(poisson(60.0), q, server(4, exp(240.0))), &cfg(3_000.0, 50.0, 30));
    assert_ci(&stats(&r, "q").waiting, lq, 0.05);
    assert_ci(&r.kpis["abandon_pct"], 100.0 * theta * lq / lambda, 0.05);
}

#[test]
fn priorities_follow_cobham() {
    // Non-preemptive M/M/1 with two classes; lead time is read per sink.
    let mut src = poisson(40.0);
    src.classes = vec![class("high", 30.0, 10), class("low", 70.0, 1)];
    let mut s = scenario(
        vec![
            node("src", NodeKind::Source(src)),
            node("q", NodeKind::Queue(QueueConfig { discipline: Discipline::Priority, ..Default::default() })),
            node("srv", NodeKind::Server(server(1, exp(72.0)))),
            node("r", router(RoutingRule::Conditional, None)),
            node("hi", sink()),
            node("lo", NodeKind::Sink(SinkConfig { sla_target_sec: None, counts_as_completed: false })),
        ],
        &["src>q", "q>srv", "srv>r", "r>hi", "r>lo"],
    );
    s.edges[3].condition = Some(Condition {
        combine: Combinator::All,
        clauses: vec![Clause { field: "priority".into(), op: CompareOp::Ge, value: AttrValue::Number(5.0) }],
    });
    let r = run(&s, &cfg(3_000.0, 100.0, 40));
    let (rho1, rho) = (0.24, 0.8);
    let w0 = rho * 72.0;
    assert_ci(&r.kpis["wait_mean"], w0 / (1.0 - rho1), 0.05);
    let w2 = w0 / ((1.0 - rho1) * (1.0 - rho));
    let all = 0.3 * w0 / (1.0 - rho1) + 0.7 * w2;
    assert_ci(&stats(&r, "q").wait_sec, all, 0.06);
}

#[test]
fn littles_law_holds_on_a_network() {
    let p = templates::build(templates::Template::Factory, templates::Lang::En);
    let r = run(&p.scenarios[0], &cfg(2_000.0, 200.0, 10));
    let done_and_scrap = kpi(&r, "arrivals_per_hour");
    let l = kpi(&r, "wip_mean");
    // Scrap has the same route up to the exit, so W is almost the lead time.
    close(l, done_and_scrap * kpi(&r, "lead_mean") / HOUR, 0.03);
}

#[test]
fn thinning_reproduces_the_hourly_rate() {
    let mut src = source(ArrivalProcess::Nhpp { schedule_id: "p".into(), multiplier: 1.5 });
    src.batch_size = 1;
    let mut s = scenario(vec![node("src", NodeKind::Source(src)), node("out", sink())], &["src>out"]);
    let rate = |h: usize| if h % 24 < 6 { 0.0 } else { 10.0 + 30.0 * ((h % 24) as f64 / 24.0 * std::f64::consts::TAU).sin().abs() + (h / 24) as f64 };
    s.schedules = vec![Schedule { id: "p".into(), name: "p".into(), kind: ScheduleKind::Rate, values: (0..SLOTS).map(rate).collect() }];
    // One week, 96 buckets of 105 minutes: compare each with the integral.
    let conf = cfg(168.0, 0.0, 400);
    let m = std::sync::Arc::new(compile::CompiledModel::new(&s, &calendar()).unwrap());
    let mut counts = vec![0.0; SLOTS];
    for replica in 0..conf.replications {
        let o = engine::EngineOptions { seed: 7, replica, ..Default::default() };
        let mut e = engine::Engine::new(m.clone(), &o);
        let mut before = 0;
        for (h, c) in counts.iter_mut().enumerate() {
            e.run_until((h + 1) as f64 * HOUR);
            *c += (e.totals.completed - before) as f64;
            before = e.totals.completed;
        }
    }
    let n = f64::from(conf.replications);
    let mut chi2 = 0.0;
    for (h, c) in counts.iter().enumerate() {
        let expected = 1.5 * rate(h) * n;
        if expected == 0.0 {
            assert_eq!(*c, 0.0, "arrivals while closed at hour {h}");
        } else {
            // Poisson counts: five standard deviations per slot.
            assert!((c - expected).abs() < 5.0 * expected.sqrt(), "hour {h}: {c} vs {expected}");
            chi2 += (c - expected).powi(2) / expected;
        }
    }
    // 126 open slots: the chi-square statistic stays near its mean.
    assert!((70.0..190.0).contains(&chi2), "chi2 = {chi2}");
    let total: f64 = (0..SLOTS).map(|h| 1.5 * rate(h)).sum();
    close(counts.iter().sum::<f64>() / n, total, 0.01);
}

#[test]
fn calendar_offset_shifts_the_profile() {
    let src = source(ArrivalProcess::Nhpp { schedule_id: "p".into(), multiplier: 1.0 });
    let mut s = scenario(vec![node("src", NodeKind::Source(src)), node("out", sink())], &["src>out"]);
    // Only Tuesdays from 10:00 to 11:00.
    let values = (0..SLOTS).map(|h| if h == 34 { 500.0 } else { 0.0 }).collect();
    s.schedules = vec![Schedule { id: "p".into(), name: "p".into(), kind: ScheduleKind::Rate, values }];
    let cal = Calendar { start_day: 1, start_hour: 10.0, ..Default::default() };
    let r = run_monte_carlo(&s, &cal, &cfg(1.0, 0.0, 50), &Control::default()).unwrap();
    close(kpi(&r, "throughput_per_hour"), 500.0, 0.03);
}
