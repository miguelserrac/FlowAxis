//! Analyses that surround a simulation: theory, fits, precision and warm-up.

mod common;
use common::*;
use flowaxis_core::fit::{fit, Note, Verdict};
use flowaxis_core::queueing::{analyze, contrast, recognize, Obstacle, QueueModel, QueueRequest};
use flowaxis_core::optimize::{Constraint, Variable};
use flowaxis_core::rng::{Lane, Stream};
use flowaxis_core::sensitivity::{Factor, Parameter, SensitivityMode, SensitivityRequest};
use flowaxis_core::sizing::SizingRequest;
use flowaxis_core::*;

fn request(model: QueueModel) -> QueueRequest {
    QueueRequest { model, ..Default::default() }
}

#[test]
fn the_calculator_matches_published_values() {
    // Two servers, 10 arrivals per hour of 6 minutes each: rho 0.5.
    let r = analyze(&QueueRequest { arrivals_per_hour: 10.0, service_mean_sec: 360.0, servers: 2, target_wait_sec: 360.0, ..Default::default() }).unwrap();
    close(r.rho, 0.5, 1e-12);
    close(r.wait_probability, 1.0 / 3.0, 1e-12);
    close(r.queue_mean, 1.0 / 3.0, 1e-12);
    close(r.wait_mean_sec, 120.0, 1e-12);
    close(r.level_pct.unwrap(), 100.0 * (1.0 - (-1.0f64).exp() / 3.0), 1e-12);
    close(r.states[0], 1.0 / 3.0, 1e-9);
    // Erlang B with two erlangs and three circuits: 4/19.
    let b = analyze(&QueueRequest { model: QueueModel::ErlangB, arrivals_per_hour: 20.0, service_mean_sec: 360.0, servers: 3, ..Default::default() }).unwrap();
    close(b.lost_pct, 400.0 / 19.0, 1e-12);
    // M/D/1 waits half as much as M/M/1.
    let g = |sd| analyze(&QueueRequest { model: QueueModel::MG1, arrivals_per_hour: 8.0, service_mean_sec: 360.0, service_sd_sec: sd, servers: 1, ..Default::default() }).unwrap();
    close(g(0.0).wait_mean_sec * 2.0, g(360.0).wait_mean_sec, 1e-12);
    close(g(360.0).wait_mean_sec, 360.0 * 0.8 / 0.2, 1e-12);
    // An overloaded queue has no long run.
    let full = analyze(&QueueRequest { arrivals_per_hour: 40.0, service_mean_sec: 360.0, servers: 3, ..Default::default() }).unwrap();
    assert!(!full.stable && full.level_pct.is_none());
}

#[test]
fn the_models_contain_each_other() {
    let base = QueueRequest { arrivals_per_hour: 31.0, service_mean_sec: 340.0, servers: 4, target_wait_sec: 90.0, ..Default::default() };
    let c = analyze(&base).unwrap();
    // A huge room is an unlimited queue; no room is a loss system.
    let k = |capacity| analyze(&QueueRequest { model: QueueModel::MMcK, capacity, ..base.clone() }).unwrap();
    let wide = k(3_000);
    for (a, b) in [(wide.wait_mean_sec, c.wait_mean_sec), (wide.level_pct.unwrap(), c.level_pct.unwrap()), (wide.states[7], c.states[7])] {
        close(a, b, 1e-6);
    }
    let b = analyze(&QueueRequest { model: QueueModel::ErlangB, ..base.clone() }).unwrap();
    close(k(4).lost_pct, b.lost_pct, 1e-9);
    // Endless patience never gives up; with patience, the level is that of the
    // state equations: everyone served sooner or later when the target is far.
    let a = |patience_mean_sec, target_wait_sec| analyze(&QueueRequest { model: QueueModel::ErlangA, patience_mean_sec, target_wait_sec, ..base.clone() }).unwrap();
    let patient = a(1e9, 90.0);
    close(patient.level_pct.unwrap(), c.level_pct.unwrap(), 1e-4);
    close(patient.wait_mean_sec, c.wait_mean_sec, 1e-4);
    let far = a(200.0, 20_000.0);
    close(far.level_pct.unwrap(), 100.0 - far.lost_pct, 1e-6);
    // Staffing: the answer is the first one that reaches the target.
    let need = analyze(&QueueRequest { target_level_pct: Some(90.0), ..base.clone() }).unwrap().servers_needed.unwrap();
    let level = |servers| analyze(&QueueRequest { servers, ..base.clone() }).unwrap().level_pct.unwrap_or(0.0);
    assert!(level(need) >= 90.0 && level(need - 1) < 90.0);
    assert!(analyze(&QueueRequest { servers: 0, ..base.clone() }).is_err());
    assert!(analyze(&QueueRequest { capacity: 2, ..request(QueueModel::MMcK) }).is_err());
}

#[test]
fn theory_and_simulation_are_only_compared_when_they_describe_the_same() {
    let patience = Reneging { patience: exp(500.0), divert_to: None };
    let cases = [
        (QueueModel::MMc, line(poisson(50.0), QueueConfig::default(), server(3, exp(180.0)))),
        (QueueModel::MMcK, line(poisson(70.0), QueueConfig { capacity: Some(4), ..Default::default() }, server(3, exp(180.0)))),
        (QueueModel::ErlangA, line(poisson(70.0), QueueConfig { reneging: Some(patience), ..Default::default() }, server(3, exp(180.0)))),
        (QueueModel::MG1, line(poisson(14.0), QueueConfig::default(), server(1, Distribution::Uniform { min: 60.0, max: 300.0 }))),
        (QueueModel::ErlangB, scenario(vec![node("src", NodeKind::Source(poisson(50.0))), node("srv", NodeKind::Server(server(3, fixed(180.0)))), node("out", sink())], &["src>srv", "srv>out"])),
    ];
    for (model, s) in cases {
        let found = recognize(&s, &calendar()).unwrap();
        assert_eq!(found.request.model, model);
        let all = contrast(&found, &run(&s, &cfg(3_000.0, 50.0, 20))).unwrap();
        assert!(all.len() >= 3, "{model:?}");
        for c in &all {
            // A 95% interval misses now and then: the distance has to be small.
            assert!(c.agrees || (c.theory / c.simulated.mean - 1.0).abs() < 0.03, "{model:?}: {c:?}");
        }
        assert!(all.iter().filter(|c| c.agrees).count() * 2 > all.len(), "{model:?}: {all:?}");
    }
    let mut s = line(poisson(50.0), QueueConfig::default(), server(3, fixed(180.0)));
    assert_eq!(recognize(&s, &calendar()), Err(vec![Obstacle::Service]));
    if let NodeKind::Server(c) = &mut s.nodes[2].kind {
        c.failures = Some(Failures { mtbf: exp(9e4), mttr: exp(600.0) });
    }
    assert!(recognize(&s, &calendar()).unwrap_err().contains(&Obstacle::Station));
    let factory = templates::build(templates::Template::Factory, templates::Lang::En);
    assert_eq!(recognize(&factory.scenarios[0], &calendar()), Err(vec![Obstacle::Shape]));
}

fn draw(d: &Distribution, n: usize, seed: u64) -> Vec<f64> {
    let c = dist::Dist::compile(d);
    let mut r = Stream::new(seed, 0, 1, Lane::Main);
    (0..n).map(|_| c.sample(&mut r)).collect()
}

fn family(d: &Distribution) -> std::mem::Discriminant<Distribution> {
    std::mem::discriminant(d)
}

#[test]
fn a_fit_recovers_the_parameters() {
    let near = |a: f64, b: f64| assert!((a / b - 1.0).abs() < 0.08, "{a} vs {b}");
    for d in [
        Distribution::Exponential { mean: 90.0 },
        Distribution::Lognormal { mean: 300.0, std_dev: 150.0 },
        Distribution::Weibull { shape: 2.2, scale: 80.0 },
        Distribution::Gamma { shape: 3.0, scale: 40.0 },
        Distribution::TruncatedNormal { mean: 120.0, std_dev: 30.0 },
        Distribution::Uniform { min: 20.0, max: 60.0 },
        Distribution::Triangular { min: 30.0, mode: 50.0, max: 120.0 },
    ] {
        let r = fit(&draw(&d, 3_000, 11)).unwrap();
        let mine = r.candidates.iter().find(|c| family(&c.distribution) == family(&d)).unwrap();
        // Each test is wrong one time in twenty; much less than that is a flaw.
        assert!(mine.ks_p > 0.01 && mine.ad_p > 0.01, "{d:?}: ks {} ad {}", mine.ks_p, mine.ad_p);
        match (&d, &mine.distribution) {
            (Distribution::Exponential { mean: a }, Distribution::Exponential { mean: b }) => near(*b, *a),
            (Distribution::Lognormal { mean: a, std_dev: s }, Distribution::Lognormal { mean: b, std_dev: t })
            | (Distribution::TruncatedNormal { mean: a, std_dev: s }, Distribution::TruncatedNormal { mean: b, std_dev: t })
            | (Distribution::Weibull { shape: a, scale: s }, Distribution::Weibull { shape: b, scale: t })
            | (Distribution::Gamma { shape: a, scale: s }, Distribution::Gamma { shape: b, scale: t })
            | (Distribution::Uniform { min: a, max: s }, Distribution::Uniform { min: b, max: t }) => {
                near(*b, *a);
                near(*t, *s);
            }
            (Distribution::Triangular { .. }, Distribution::Triangular { min, mode, max }) => {
                near(*min, 30.0);
                assert!((mode - 50.0).abs() < 6.0, "{mode}");
                near(*max, 120.0);
            }
            other => panic!("{other:?}"),
        }
        assert!(r.candidates.iter().any(|c| c.verdict == Verdict::Rejected), "{d:?} is not like all the others");
        assert_eq!(r.candidates[0].quantiles.len(), r.observed.len());
        let area: f64 = r.bins.iter().sum::<f64>() * r.bin_width;
        assert!((0.98..=1.001).contains(&area));
        let table = dist::Dist::compile(&r.empirical);
        near(table.mean(), r.mean);
    }
}

#[test]
fn the_tests_reject_as_often_as_they_should() {
    // With parameters taken from the data, tabulated values would almost never
    // reject; the bootstrap keeps the significance near its nominal 5%.
    let d = Distribution::Exponential { mean: 60.0 };
    let rejected = (0..120)
        .filter(|seed| {
            let r = fit(&draw(&d, 80, 1_000 + seed)).unwrap();
            r.candidates.iter().any(|c| family(&c.distribution) == family(&d) && c.ks_p < fit::ALPHA)
        })
        .count();
    assert!((1..=14).contains(&rejected), "{rejected} of 120");
}

#[test]
fn a_fit_admits_that_nothing_fits() {
    // Two very different kinds of work.
    let mut x = draw(&Distribution::TruncatedNormal { mean: 60.0, std_dev: 5.0 }, 400, 1);
    x.extend(draw(&Distribution::TruncatedNormal { mean: 600.0, std_dev: 20.0 }, 400, 2));
    let r = fit(&x).unwrap();
    assert!(r.candidates.iter().all(|c| c.verdict == Verdict::Rejected));
    assert_eq!(r.notes, [Note::NoneFits]);
    assert!(dist::check(&r.empirical).is_ok());

    assert!(fit(&[1.0, 2.0]).is_err());
    assert!(fit(&[1.0, 2.0, 3.0, -1.0, 4.0]).unwrap_err().contains("value 4"));
    let same = fit(&[30.0; 40]).unwrap();
    assert!(same.candidates.is_empty() && same.notes == [Note::Constant]);
    let few = fit(&[0.0, 5.0, 9.0, 12.0, 14.0, 30.0]).unwrap();
    assert!(few.notes.contains(&Note::FewData) && few.notes.contains(&Note::Zeros));
    assert!(few.candidates.iter().all(|c| !matches!(c.distribution, Distribution::Lognormal { .. })));
    let minutes: Vec<f64> = draw(&Distribution::Gamma { shape: 3.0, scale: 60.0 }, 500, 3).iter().map(|v| (v / 60.0).ceil() * 60.0).collect();
    assert!(fit(&minutes).unwrap().notes.contains(&Note::Rounded));
}

fn mm1() -> Scenario {
    line(poisson(50.0), QueueConfig::default(), server(1, exp(60.0)))
}

#[test]
fn replications_stop_at_the_precision() {
    let target = |relative_pct, max_replications| RunConfig {
        precision: Some(Precision { kpi: "wait_mean".into(), relative_pct, max_replications }),
        ..cfg(200.0, 20.0, 5)
    };
    let r = run(&mm1(), &target(5.0, 2_000));
    let e = &r.kpis["wait_mean"];
    let reached = 50.0 * (e.ci_high - e.ci_low) / e.mean;
    assert!(reached <= 5.0 && r.precision.as_ref().unwrap().met);
    assert!((10..1_500).contains(&r.config.replications) && e.n == r.config.replications, "{}", r.config.replications);
    // Same decisions with any number of threads.
    let one = run(&mm1(), &RunConfig { max_threads: 1, ..target(5.0, 2_000) });
    assert_eq!(one.kpis, r.kpis);
    assert_eq!((&one.series, &one.week, &one.wait_histogram), (&r.series, &r.week, &r.wait_histogram));

    let short = run(&mm1(), &target(1.0, 25));
    assert_eq!((short.config.replications, short.precision.as_ref().unwrap().met), (25, false));
    assert!(short.warnings.iter().any(|w| w.code == monte_carlo::WarningCode::Imprecise));
    assert!(monte_carlo::check_config(&target(0.0, 25)).is_err());
    assert!(monte_carlo::check_config(&target(5.0, 2)).is_err());
    let unknown = RunConfig { precision: Some(Precision { kpi: "happiness".into(), ..Default::default() }), ..cfg(1.0, 0.0, 2) };
    assert!(monte_carlo::check_config(&unknown).is_err());

    // A comparison gives every scenario the same replications.
    let mut b = mm1();
    b.id = "b".into();
    let c = compare_scenarios(&[&mm1(), &b], &calendar(), &target(6.0, 2_000), &Control::default()).unwrap();
    assert_eq!(c.items[0].result.config.replications, c.items[1].result.config.replications);
    assert_eq!(c.items[1].deltas["wait_mean"].absolute, 0.0);
}

#[test]
fn the_warmup_is_found_or_not() {
    let auto = |h, n| RunConfig { auto_warmup: true, ..cfg(h, 0.0, n) };
    // Long services: an empty station takes hours to fill up.
    let slow = line(poisson(20.0), QueueConfig::default(), server(110, Distribution::Lognormal { mean: 18_000.0, std_dev: 3_000.0 }));
    let r = run(&slow, &auto(200.0, 10));
    let w = r.warmup.unwrap();
    assert!(w.settles && (4.0..60.0).contains(&(w.warmup_sec / HOUR)), "{}", w.warmup_sec / HOUR);
    assert_eq!(r.config.warmup_sec, w.warmup_sec);
    close(r.kpis["wip_mean"].mean, 100.0, 0.02);
    // An overloaded station never settles.
    let growing = line(poisson(80.0), QueueConfig::default(), server(1, exp(60.0)));
    let r = run(&growing, &auto(200.0, 5));
    assert!(!r.warmup.unwrap().settles);
    assert!(r.warnings.iter().any(|w| w.code == monte_carlo::WarningCode::NotSettled));
    // With shifts, only whole cycles are discarded.
    let p = templates::build(templates::Template::Clinic, templates::Lang::En);
    let r = run_monte_carlo(&p.scenarios[0], &p.settings.calendar, &auto(168.0, 5), &Control::default()).unwrap();
    let w = r.warmup.unwrap();
    assert_eq!(w.warmup_sec % (24.0 * HOUR), 0.0);
}

#[test]
fn evolution_by_hour_month_and_block() {
    // Open from 8:00 to 20:00 with twice the arrivals in the afternoon.
    let mut s = line(
        source(ArrivalProcess::Nhpp { schedule_id: "p".into(), multiplier: 1.0 }),
        QueueConfig::default(),
        server(1, exp(60.0)),
    );
    let values = (0..SLOTS).map(|h| match h % 24 { 8..=13 => 25.0, 14..=19 => 50.0, _ => 0.0 }).collect();
    s.schedules = vec![Schedule { id: "p".into(), name: "p".into(), kind: ScheduleKind::Rate, values }];
    let monthly = (1..=12).map(|m| if m == 2 { 0.5 } else { 1.0 }).collect();
    let cal = Calendar { start_date: Some("2026-01-10".into()), monthly, ..Default::default() };
    let r = run_monte_carlo(&s, &cal, &cfg(24.0 * 80.0, 24.0 * 2.0, 6), &Control::default()).unwrap();

    let week = r.week.as_ref().unwrap();
    assert_eq!(week.wait_sec.iter().filter(|w| w.is_some()).count(), 7 * 12);
    assert!(week.wait_sec[17].unwrap() > 2.0 * week.wait_sec[10].unwrap());

    let months: Vec<&str> = r.periods.iter().map(|p| p.month.as_str()).collect();
    assert_eq!(months, ["2026-01", "2026-02", "2026-03", "2026-04"]);
    assert_eq!((r.periods[0].start_sec, r.periods[1].start_sec), (48.0 * HOUR, 22.0 * 24.0 * HOUR));
    // 450 a day; half of that in February.
    close(r.periods[0].arrivals.mean, 20.0 * 450.0, 0.03);
    close(r.periods[1].arrivals.mean, 28.0 * 225.0, 0.03);
    assert!(r.periods[1].wait_mean.unwrap().mean < r.periods[2].wait_mean.unwrap().mean);
    let total: f64 = r.periods.iter().map(|p| p.completed.mean).sum();
    close(total, kpi(&r, "throughput_per_hour") * 24.0 * 80.0, 1e-9);

    // The means over time agree with the totals of the run without warm-up.
    let r = run_monte_carlo(&s, &Calendar::default(), &cfg(168.0, 0.0, 6), &Control::default()).unwrap();
    assert!(r.periods.is_empty());
    let mean = |v: &[f64]| v.iter().sum::<f64>() / v.len() as f64;
    let of = |id: &str| r.series.nodes.iter().find(|n| n.node_id == id).unwrap();
    close(mean(&of("srv").utilization), stats(&r, "srv").utilization.mean, 2e-3);
    close(mean(&of("q").waiting), stats(&r, "q").waiting.mean, 2e-3);
    assert!(of("q").utilization.is_empty());
}

fn parameter(factor: Factor, target: &str, low: f64, high: f64, steps: u32) -> Parameter {
    Parameter { factor, target: target.into(), low, high, steps }
}

#[test]
fn sensitivity_ranks_and_sweeps_the_assumptions() {
    let mut s = line(poisson(80.0), QueueConfig::default(), server(2, exp(60.0)));
    s.nodes.insert(3, node("extra", NodeKind::Delay(DelayConfig { duration: fixed(30.0), overrides: vec![] })));
    s.edges[2].to = "extra".into();
    s.edges.push(Edge { id: "e9".into(), from: "extra".into(), to: "out".into(), weight: 1.0, condition: None });
    let run = cfg(300.0, 20.0, 10);
    let ask = |mode, parameters| sensitivity::analyze(&s, &calendar(), &SensitivityRequest { mode, parameters, run: run.clone() }, &Control::default());
    let wait = monte_carlo::KPIS.iter().position(|k| *k == "wait_mean").unwrap();
    let lead = monte_carlo::KPIS.iter().position(|k| *k == "lead_mean").unwrap();

    let r = ask(
        SensitivityMode::Tornado,
        vec![parameter(Factor::Arrivals, "", 0.8, 1.2, 0), parameter(Factor::ServiceTime, "extra", 0.5, 1.5, 0), parameter(Factor::Capacity, "srv", 2.0, 3.0, 0)],
    )
    .unwrap();
    assert_eq!((r.points.len(), r.current.clone()), (6, vec![1.0, 1.0, 2.0]));
    let change = |i: usize, k: usize| r.points[i].changes[k].unwrap();
    // More arrivals wait more; a delay without limit of places never queues.
    assert!(change(0, wait)[0] < 0.0 && change(1, wait)[0] > 0.0 && change(1, wait)[0] > change(1, wait)[1]);
    // Only who is still inside at the end changes.
    assert!(change(2, wait)[0].abs() < 1e-2 && change(3, wait)[0].abs() < 1e-2);
    close(change(3, lead)[0], 15.0, 1e-3);
    assert!(change(3, lead)[1] < 0.01, "common random numbers leave no noise");
    // Same capacity as the model: the very same run.
    assert_eq!(change(4, wait), [0.0, 0.0]);
    assert!(change(5, wait)[0] < 0.0);

    let r = ask(SensitivityMode::Sweep, vec![parameter(Factor::ServiceTime, "srv", 0.5, 1.3, 5)]).unwrap();
    let curve: Vec<f64> = r.points.iter().map(|p| p.readings[wait].unwrap()[0]).collect();
    assert!(curve.windows(2).all(|w| w[0] < w[1]), "{curve:?}");
    close(r.points[2].values[0].unwrap(), 0.9, 1e-12);

    let r = ask(SensitivityMode::Grid, vec![parameter(Factor::Capacity, "srv", 2.0, 4.0, 9), parameter(Factor::Arrivals, "src", 0.5, 1.0, 2)]).unwrap();
    // Repeated whole numbers are simulated once.
    assert_eq!(r.points.iter().map(|p| (p.values[0].unwrap(), p.values[1].unwrap())).collect::<Vec<_>>(), [(2.0, 0.5), (2.0, 1.0), (3.0, 0.5), (3.0, 1.0), (4.0, 0.5), (4.0, 1.0)]);

    for bad in [
        ask(SensitivityMode::Sweep, vec![parameter(Factor::Patience, "q", 0.5, 2.0, 3)]),
        ask(SensitivityMode::Sweep, vec![parameter(Factor::Arrivals, "", 2.0, 1.0, 3)]),
        ask(SensitivityMode::Tornado, vec![]),
        ask(SensitivityMode::Grid, vec![parameter(Factor::Arrivals, "", 0.5, 1.0, 3); 2]),
    ] {
        assert!(bad.is_err());
    }
}

#[test]
fn every_factor_changes_what_it_says() {
    let mut srv = server(2, exp(60.0));
    srv.setup = Some(fixed(10.0));
    srv.failures = Some(Failures { mtbf: exp(1e5), mttr: exp(600.0) });
    let q = QueueConfig { capacity: Some(5), reneging: Some(Reneging { patience: exp(300.0), divert_to: None }), ..Default::default() };
    let mut s = line(source(ArrivalProcess::Appointments { schedule_id: "a".into(), lateness_mean_sec: 0.0, lateness_sd_sec: 0.0, no_show_pct: 0.0 }), q, srv);
    s.schedules.push(Schedule { id: "a".into(), name: "a".into(), kind: ScheduleKind::Rate, values: vec![6.0; SLOTS] });
    s.nodes.push(node("r", router(RoutingRule::Probabilistic, None)));
    s.edges[2].to = "r".into();
    for (id, to, weight) in [("x", "out", 3.0), ("y", "q", 1.0)] {
        s.edges.push(Edge { id: id.into(), from: "r".into(), to: to.into(), weight, condition: None });
    }
    let p = |factor, target: &str| parameter(factor, target, 0.5, 2.0, 2);
    assert_eq!(sensitivity::current_value(&s, &p(Factor::RouteShare, "y")), Some(25.0));
    let mut v = s.clone();
    for (f, target, value) in [
        (Factor::Arrivals, "", 2.0),
        (Factor::ServiceTime, "srv", 2.0),
        (Factor::SetupTime, "srv", 3.0),
        (Factor::TimeToFailure, "srv", 0.5),
        (Factor::RepairTime, "srv", 2.0),
        (Factor::Patience, "q", 0.5),
        (Factor::Capacity, "q", 9.0),
        (Factor::Capacity, "srv", 4.0),
        (Factor::RouteShare, "y", 40.0),
    ] {
        sensitivity::apply(&mut v, &p(f, target), value).unwrap();
    }
    assert_eq!(v.schedule(v.nodes[0].kind.schedule_id().unwrap()).unwrap().values, vec![12.0; SLOTS]);
    assert_eq!(v.schedule("a").unwrap().values, vec![6.0; SLOTS]);
    let NodeKind::Server(c) = &v.nodes[2].kind else { panic!() };
    assert_eq!((c.capacity, &c.service, c.setup.as_ref()), (4, &exp(120.0), Some(&fixed(30.0))));
    assert_eq!(c.failures, Some(Failures { mtbf: exp(5e4), mttr: exp(1200.0) }));
    let NodeKind::Queue(c) = &v.nodes[1].kind else { panic!() };
    assert_eq!((c.capacity, &c.reneging.as_ref().unwrap().patience), (Some(9), &exp(150.0)));
    let shares: Vec<f64> = v.edges.iter().filter(|e| e.from == "r").map(|e| e.weight).collect();
    assert_eq!(shares, [60.0, 40.0]);
    assert!(sensitivity::apply(&mut v, &p(Factor::Patience, "srv"), 1.0).is_err());
}

#[test]
fn shifts_are_sized_and_checked() {
    // Calm nights, busy afternoons.
    let rate = |h: usize| match h % 24 { 9..=13 => 40.0, 14..=19 => 90.0, _ => 5.0 };
    let mut s = line(source(ArrivalProcess::Nhpp { schedule_id: "p".into(), multiplier: 1.0 }), QueueConfig::default(), server(3, exp(300.0)));
    s.schedules = vec![Schedule { id: "p".into(), name: "p".into(), kind: ScheduleKind::Rate, values: (0..SLOTS).map(rate).collect() }];
    s.nodes[2].cost.fixed_per_hour = 20.0;
    let req = SizingRequest { node_id: "srv".into(), target_wait_sec: 120.0, target_level_pct: 85.0, run: cfg(168.0, 24.0, 12), ..Default::default() };
    let r = sizing::size(&s, &calendar(), &req, &Control::default()).unwrap();
    // The load is the arrivals by the service time, five minutes.
    close(r.load[11], 40.0 / 12.0, 0.06);
    close(r.demand[40], 90.0, 0.05);
    assert!(r.before.overall_pct < 60.0 && r.after.overall_pct >= 85.0, "{} {}", r.before.overall_pct, r.after.overall_pct);
    assert!(r.short.is_empty(), "{:?}", r.short);
    assert!(r.units[3] <= 2 && r.units[16] > r.units[11] && (9..=14).contains(&r.units[16]), "{:?}", &r.units[..24]);
    assert_eq!(r.previous, vec![3; SLOTS]);
    // Applying it gives the service that was promised.
    let v = sizing::with_profile(&s, "srv", &r.units, "shifts").unwrap();
    assert_eq!(v.schedule(v.nodes[2].kind.schedule_id().unwrap()).unwrap().values[16], f64::from(r.units[16]));
    let check = run(&v, &cfg(168.0, 24.0, 12));
    close(kpi(&check, "operating_cost_per_hour"), r.after.unit_hours * 20.0 / 168.0, 0.02);

    // Slots of eight hours keep one capacity; closed hours stay closed.
    let hours = (0..SLOTS).map(|h| if h % 24 < 8 { 0.0 } else { 4.0 }).collect();
    s.schedules.push(Schedule { id: "open".into(), name: "open".into(), kind: ScheduleKind::Capacity, values: hours });
    if let NodeKind::Server(c) = &mut s.nodes[2].kind {
        c.schedule_id = Some("open".into());
    }
    let r = sizing::size(&s, &calendar(), &SizingRequest { block_hours: 8, max_units: 6, ..req.clone() }, &Control::default()).unwrap();
    assert!(r.units[..8].iter().all(|u| *u == 0));
    assert!(r.units[8..16].iter().all(|u| *u == r.units[8]) && r.units.iter().all(|u| *u <= 6));
    assert!(r.short.contains(&18), "six are not enough in the afternoon");
    assert!(!sizing::with_profile(&s, "srv", &r.units, "x").unwrap().schedules.iter().any(|x| x.id == "open"));

    for bad in [SizingRequest { node_id: "q".into(), ..req.clone() }, SizingRequest { block_hours: 5, ..req.clone() }, SizingRequest { target_level_pct: 100.0, ..req }] {
        assert!(sizing::size(&s, &calendar(), &bad, &Control::default()).is_err());
    }
}

#[test]
fn a_kept_resource_is_sized_too() {
    let needs = SeizeConfig { resources: vec![ResourceNeed { pool_id: "beds".into(), units: 1, alternatives: vec![] }], priority: 0 };
    let s = scenario(
        vec![
            node("src", NodeKind::Source(poisson(6.0))),
            node("q", NodeKind::Queue(QueueConfig::default())),
            node("take", NodeKind::Seize(needs)),
            node("stay", NodeKind::Delay(DelayConfig { duration: exp(7200.0), overrides: vec![] })),
            node("free", NodeKind::Release(ReleaseConfig::default())),
            node("out", sink()),
            node("beds", pool(12)),
        ],
        &["src>q", "q>take", "take>stay", "stay>free", "free>out"],
    );
    let req = SizingRequest { node_id: "beds".into(), target_wait_sec: 600.0, target_level_pct: 90.0, block_hours: 24, run: cfg(336.0, 48.0, 8), ..Default::default() };
    let r = sizing::size(&s, &calendar(), &req, &Control::default()).unwrap();
    close(r.load.iter().sum::<f64>() / 168.0, 12.0, 0.06);
    assert!(r.units.iter().all(|u| (14..=20).contains(u)), "{:?}", r.units);
    assert!(r.after.overall_pct > 88.0);
}

#[test]
fn the_optimizer_meets_several_limits_at_once() {
    // A small room loses people; a large one makes them wait.
    let mut s = line(poisson(100.0), QueueConfig { capacity: Some(2), ..Default::default() }, server(2, exp(60.0)));
    s.nodes[2].cost.fixed_per_hour = 15.0;
    let var = |id: &str, min, max| Variable { node_id: id.into(), min, max };
    let limit = |metric: &str, node_id: Option<&str>, max| Constraint { metric: metric.into(), node_id: node_id.map(Into::into), min: None, max: Some(max) };
    let mut req = OptimizeRequest {
        variables: vec![var("q", 1, 12), var("srv", 1, 5)],
        max_budget: None,
        target_sla_sec: None,
        min_sla_pct: None,
        constraints: vec![limit("abandon_pct", None, 2.0), limit("wait_mean", None, 40.0), limit("utilization", Some("srv"), 0.9)],
        run: cfg(150.0, 10.0, 6),
        max_evaluations: None,
    };
    let r = optimize(&s, &calendar(), &req, &Control::default()).unwrap();
    let best = &r.candidates[r.recommended.unwrap()];
    assert!(best.feasible && best.violation == 0.0);
    let m: Vec<f64> = best.measures.iter().map(|m| m.unwrap()).collect();
    assert!(m[0] <= 2.0 && m[1] <= 40.0 && m[2] <= 0.9, "{m:?}");
    for c in &r.candidates {
        let ok = c.measures.iter().zip([2.0, 40.0, 0.9]).all(|(m, max)| m.unwrap() <= max);
        assert_eq!(c.feasible, ok);
        // Nothing cheaper would have done.
        assert!(!ok || c.cost_per_hour >= best.cost_per_hour);
    }
    // The guided search reaches the same cost with far fewer simulations.
    req.max_evaluations = Some(35);
    let guided = optimize(&s, &calendar(), &req, &Control::default()).unwrap();
    let found = guided.recommended.map(|i| guided.candidates[i].cost_per_hour);
    close(found.unwrap(), best.cost_per_hour, 1e-3);
    // Places in a queue are not counted as staff.
    s.nodes[2].cost.fixed_per_hour = 0.0;
    let free = optimize(&s, &calendar(), &req, &Control::default()).unwrap();
    assert!(free.cost_is_capacity && free.candidates.iter().all(|c| c.cost_per_hour == f64::from(c.values["srv"])));
    req.constraints = vec![limit("happiness", None, 1.0)];
    assert!(optimize(&s, &calendar(), &req, &Control::default()).is_err());
}

#[test]
fn the_summary_follows_the_figures() {
    use flowaxis_core::summary::{summarize, Tone};
    use flowaxis_core::templates::Lang;
    let say = |s: &Scenario, c: &RunConfig, lang| summarize(s, &ProjectSettings::default(), &run(s, c), lang);
    let calm = line(poisson(20.0), QueueConfig::default(), server(2, exp(60.0)));
    let f = say(&calm, &cfg(300.0, 20.0, 20), Lang::Es);
    assert!(f.iter().any(|x| x.tone == Tone::Good && x.text == "Ninguna estación está saturada."), "{f:?}");
    assert!(f.iter().all(|x| x.tone != Tone::Bad));

    let full = line(poisson(80.0), QueueConfig::default(), server(1, exp(60.0)));
    let f = say(&full, &cfg(100.0, 0.0, 4), Lang::En);
    assert_eq!((f[0].tone, f[0].node_id.as_deref()), (Tone::Bad, Some("q")));
    assert!(f[0].text.starts_with("The line at “q” keeps growing"), "{}", f[0].text);
    assert!(f.iter().any(|x| x.text.contains("still inside at the end")));
    // Every template says something in both languages, without gaps.
    for t in templates::Template::ALL {
        for lang in [Lang::Es, Lang::En] {
            let p = templates::build(t, lang);
            let r = run_monte_carlo(&p.scenarios[0], &p.settings.calendar, &RunConfig { replications: 3, ..p.settings.run.clone() }, &Control::default()).unwrap();
            let f = summarize(&p.scenarios[0], &p.settings, &r, lang);
            assert!(f.len() >= 2 && f.iter().all(|x| x.text.ends_with('.') && !x.text.contains("NaN") && !x.text.contains('–')), "{t:?}: {f:?}");
        }
    }
}
