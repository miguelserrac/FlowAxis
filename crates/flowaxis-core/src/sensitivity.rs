//! How the outcome reacts to the assumptions: one factor at a time, along a
//! range, or two factors at once. Every point shares its random numbers with
//! the base model, so the differences come from the factor and not from luck.

use crate::compile::CompiledModel;
use crate::edit::{capacity_of, fresh_id, set_capacity};
use crate::model::*;
use crate::monte_carlo::{check_config, run_replicas, Control, Replica, KPIS};
use crate::stats::Welford;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

const MAX_TORNADO: usize = 24;
const MAX_STEPS: u32 = 41;
const MAX_GRID: u32 = 15;

/// Assumption that can be changed. Unless stated otherwise its values multiply
/// what the model says: 1 leaves it as it is, 1.2 adds 20%.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum Factor {
    /// Arrivals of a source, or of all of them without a target.
    Arrivals,
    /// Service times of a station or duration of a delay.
    ServiceTime,
    /// Channels, units or places, as an absolute number.
    Capacity,
    /// Patience in a queue.
    Patience,
    SetupTime,
    /// Time between breakdowns of a station.
    TimeToFailure,
    RepairTime,
    /// Percentage, from 0 to 100, of the entities of a probabilistic router
    /// that take a connection. The target is the connection.
    RouteShare,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Parameter {
    pub factor: Factor,
    /// Identifier of the block or connection.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub target: String,
    pub low: f64,
    pub high: f64,
    /// Points between both ends, included; ignored in a tornado.
    #[serde(default)]
    pub steps: u32,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum SensitivityMode {
    /// Each parameter at both ends, with the others unchanged.
    #[default]
    Tornado,
    /// One parameter along its range.
    Sweep,
    /// Every combination of two parameters.
    Grid,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct SensitivityRequest {
    #[serde(default)]
    pub mode: SensitivityMode,
    pub parameters: Vec<Parameter>,
    #[serde(default)]
    pub run: RunConfig,
}

/// Mean and half-width of its 95% confidence interval.
pub type Reading = [f64; 2];

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Point {
    /// Value of each parameter; absent when it keeps that of the model.
    pub values: Vec<Option<f64>>,
    /// One per indicator of `SensitivityResult::kpis`.
    pub readings: Vec<Option<Reading>>,
    /// Paired difference with the base model.
    pub changes: Vec<Option<Reading>>,
    /// Replications stopped by a circular wait or by unlimited growth.
    #[serde(default)]
    pub failed_replications: u32,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct SensitivityResult {
    pub scenario_id: String,
    pub mode: SensitivityMode,
    pub parameters: Vec<Parameter>,
    /// Value of each parameter in the model.
    pub current: Vec<f64>,
    pub kpis: Vec<String>,
    pub base: Point,
    /// Tornado: low and high of each parameter. Grid: the second parameter
    /// changes first.
    pub points: Vec<Point>,
    pub elapsed_ms: u64,
}

/// Distribution of the same shape with every value multiplied.
pub fn stretch(d: &Distribution, k: f64) -> Distribution {
    match d.clone() {
        Distribution::Deterministic { value } => Distribution::Deterministic { value: value * k },
        Distribution::Exponential { mean } => Distribution::Exponential { mean: mean * k },
        Distribution::TruncatedNormal { mean, std_dev } => Distribution::TruncatedNormal { mean: mean * k, std_dev: std_dev * k },
        Distribution::Lognormal { mean, std_dev } => Distribution::Lognormal { mean: mean * k, std_dev: std_dev * k },
        Distribution::Weibull { shape, scale } => Distribution::Weibull { shape, scale: scale * k },
        Distribution::Gamma { shape, scale } => Distribution::Gamma { shape, scale: scale * k },
        Distribution::Triangular { min, mode, max } => Distribution::Triangular { min: min * k, mode: mode * k, max: max * k },
        Distribution::Uniform { min, max } => Distribution::Uniform { min: min * k, max: max * k },
        Distribution::Empirical { mut points, interpolate } => {
            points.iter_mut().for_each(|p| p.value *= k);
            Distribution::Empirical { points, interpolate }
        }
    }
}

/// Value of a parameter in the model, or nothing if it has none.
pub fn current_value(sc: &Scenario, p: &Parameter) -> Option<f64> {
    let kind = sc.node(&p.target).map(|n| &n.kind);
    let fits = match (p.factor, kind) {
        (Factor::Capacity, _) => return capacity_of(sc, &p.target).map(f64::from),
        (Factor::RouteShare, _) => {
            let e = sc.edges.iter().find(|e| e.id == p.target)?;
            let NodeKind::Router(RouterConfig { rule: RoutingRule::Probabilistic, .. }) = &sc.node(&e.from)?.kind else { return None };
            let total: f64 = sc.edges.iter().filter(|x| x.from == e.from).map(|x| x.weight).sum();
            let several = sc.edges.iter().filter(|x| x.from == e.from && x.weight > 0.0).count() > 1;
            return (total > 0.0 && several).then(|| 100.0 * e.weight / total);
        }
        (Factor::Arrivals, None) => p.target.is_empty(),
        (Factor::Arrivals, Some(NodeKind::Source(_))) => true,
        (Factor::ServiceTime, Some(NodeKind::Server(_) | NodeKind::Delay(_))) => true,
        (Factor::Patience, Some(NodeKind::Queue(c))) => c.reneging.is_some(),
        (Factor::SetupTime, Some(NodeKind::Server(c))) => c.setup.is_some(),
        (Factor::TimeToFailure | Factor::RepairTime, Some(NodeKind::Server(c))) => c.failures.is_some(),
        _ => false,
    };
    fits.then_some(1.0)
}

fn scale_arrivals(sc: &mut Scenario, i: usize, k: f64) {
    let NodeKind::Source(c) = &mut sc.nodes[i].kind else { return };
    let agenda = match &mut c.arrivals {
        ArrivalProcess::Poisson { rate_per_hour } => {
            *rate_per_hour *= k;
            return;
        }
        ArrivalProcess::Interarrival { distribution } => {
            *distribution = stretch(distribution, 1.0 / k);
            return;
        }
        ArrivalProcess::Nhpp { multiplier, .. } => {
            *multiplier *= k;
            return;
        }
        ArrivalProcess::Trace { times_sec, repeat_every_sec, .. } => {
            times_sec.iter_mut().for_each(|t| *t /= k);
            if let Some(r) = repeat_every_sec {
                *r /= k;
            }
            return;
        }
        ArrivalProcess::Appointments { schedule_id, .. } => schedule_id.clone(),
    };
    // Other blocks may use the same agenda.
    let Some(mut s) = sc.schedule(&agenda).cloned() else { return };
    s.id = fresh_id(sc, "sched");
    s.values.iter_mut().for_each(|v| *v *= k);
    let id = s.id.clone();
    sc.schedules.push(s);
    if let NodeKind::Source(SourceConfig { arrivals: ArrivalProcess::Appointments { schedule_id, .. }, .. }) = &mut sc.nodes[i].kind {
        *schedule_id = id;
    }
}

/// Changes a parameter of a scenario.
pub fn apply(sc: &mut Scenario, p: &Parameter, value: f64) -> Result<(), String> {
    if current_value(sc, p).is_none() {
        return Err(format!("`{}` has no {:?} to change", p.target, p.factor));
    }
    match p.factor {
        Factor::Capacity => return set_capacity(sc, &p.target, value.round() as u32),
        Factor::RouteShare => {
            let Some(from) = sc.edges.iter().find(|e| e.id == p.target).map(|e| e.from.clone()) else { return Ok(()) };
            let rest: f64 = sc.edges.iter().filter(|e| e.from == from && e.id != p.target).map(|e| e.weight).sum();
            for e in sc.edges.iter_mut().filter(|e| e.from == from) {
                // The others keep their proportions.
                e.weight = if e.id == p.target { value } else { e.weight * (100.0 - value) / rest };
            }
            return Ok(());
        }
        Factor::Arrivals => {
            for i in 0..sc.nodes.len() {
                if p.target.is_empty() || sc.nodes[i].id == p.target {
                    scale_arrivals(sc, i, value);
                }
            }
            return Ok(());
        }
        _ => {}
    }
    let Some(n) = sc.node_mut(&p.target) else { return Ok(()) };
    let longer = |d: &mut Distribution| *d = stretch(d, value);
    match (p.factor, &mut n.kind) {
        (Factor::ServiceTime, NodeKind::Server(c)) => {
            longer(&mut c.service);
            c.service_overrides.iter_mut().for_each(|o| longer(&mut o.distribution));
        }
        (Factor::ServiceTime, NodeKind::Delay(c)) => {
            longer(&mut c.duration);
            c.overrides.iter_mut().for_each(|o| longer(&mut o.distribution));
        }
        (Factor::Patience, NodeKind::Queue(c)) => c.reneging.iter_mut().for_each(|r| longer(&mut r.patience)),
        (Factor::SetupTime, NodeKind::Server(c)) => c.setup.iter_mut().for_each(longer),
        (Factor::TimeToFailure, NodeKind::Server(c)) => c.failures.iter_mut().for_each(|f| longer(&mut f.mtbf)),
        (Factor::RepairTime, NodeKind::Server(c)) => c.failures.iter_mut().for_each(|f| longer(&mut f.mttr)),
        _ => {}
    }
    Ok(())
}

/// Values between both ends; capacities only take whole numbers.
fn ladder(p: &Parameter) -> Vec<f64> {
    let n = p.steps.max(2);
    let mut out: Vec<f64> = (0..n)
        .map(|i| p.low + (p.high - p.low) * f64::from(i) / f64::from(n - 1))
        .map(|v| if p.factor == Factor::Capacity { v.round() } else { v })
        .collect();
    out.dedup();
    out
}

fn check_parameter(sc: &Scenario, p: &Parameter) -> Result<f64, String> {
    let now = current_value(sc, p).ok_or_else(|| format!("`{}` has no {:?} to change", p.target, p.factor))?;
    let (least, most) = match p.factor {
        Factor::Capacity => (1.0, f64::from(MAX_CHANNELS)),
        Factor::RouteShare => (0.0, 100.0),
        _ => (0.01, 100.0),
    };
    if !(p.low.is_finite() && p.high.is_finite() && least <= p.low && p.low < p.high && p.high <= most) {
        return Err(format!("the range of `{}` must go up and stay between {least} and {most}", p.target));
    }
    Ok(now)
}

/// Five significant digits.
fn short(v: f64) -> f64 {
    if v == 0.0 || !v.is_finite() {
        return 0.0;
    }
    let k = 10f64.powi(4 - v.abs().log10().floor() as i32);
    (v * k).round() / k
}

fn read(reps: &[Replica], base: Option<&[Replica]>, k: usize) -> Option<Reading> {
    let mut w = Welford::default();
    for (i, r) in reps.iter().enumerate() {
        let v = r.kpis[k] - base.map_or(0.0, |b| b[i].kpis[k]);
        if v.is_finite() {
            w.push(v);
        }
    }
    (w.n > 0).then(|| [short(w.mean), short(w.half_width())])
}

pub fn analyze(sc: &Scenario, calendar: &Calendar, req: &SensitivityRequest, ctl: &Control) -> Result<SensitivityResult, String> {
    let t0 = std::time::Instant::now();
    check_config(&req.run)?;
    if req.run.replications < 2 {
        return Err("a sensitivity analysis needs at least 2 replications".into());
    }
    let ps = &req.parameters;
    let current = ps.iter().map(|p| check_parameter(sc, p)).collect::<Result<Vec<f64>, String>>()?;
    let mut plan: Vec<Vec<Option<f64>>> = Vec::new();
    match req.mode {
        SensitivityMode::Tornado => {
            if ps.is_empty() || ps.len() > MAX_TORNADO {
                return Err(format!("select between 1 and {MAX_TORNADO} parameters"));
            }
            for (i, p) in ps.iter().enumerate() {
                for v in [p.low, p.high] {
                    plan.push((0..ps.len()).map(|k| (k == i).then_some(v)).collect());
                }
            }
        }
        SensitivityMode::Sweep => {
            if ps.len() != 1 || !(2..=MAX_STEPS).contains(&ps[0].steps) {
                return Err(format!("a sweep needs one parameter with 2 to {MAX_STEPS} steps"));
            }
            plan.extend(ladder(&ps[0]).into_iter().map(|v| vec![Some(v)]));
        }
        SensitivityMode::Grid => {
            if ps.len() != 2 || ps.iter().any(|p| !(2..=MAX_GRID).contains(&p.steps)) {
                return Err(format!("a map needs two parameters with 2 to {MAX_GRID} steps"));
            }
            if (ps[0].factor, &ps[0].target) == (ps[1].factor, &ps[1].target) {
                return Err("the two parameters must be different".into());
            }
            for a in ladder(&ps[0]) {
                plan.extend(ladder(&ps[1]).into_iter().map(|b| vec![Some(a), Some(b)]));
            }
        }
    }
    ctl.expect(u64::from(req.run.replications) * (plan.len() as u64 + 1));
    let (run, _) = crate::warmup::resolve([sc], calendar, &req.run, ctl)?;
    let simulate = |values: &[Option<f64>]| -> Result<Vec<Replica>, String> {
        let mut variant = Scenario { last_result: None, ..sc.clone() };
        for (p, v) in ps.iter().zip(values) {
            if let Some(v) = v {
                apply(&mut variant, p, *v)?;
            }
        }
        run_replicas(&CompiledModel::new(&variant, calendar)?, &run, ctl)
    };
    let base = simulate(&vec![None; ps.len()])?;
    let point = |values: Vec<Option<f64>>, reps: &[Replica]| Point {
        readings: (0..KPIS.len()).map(|k| read(reps, None, k)).collect(),
        // A map shows levels; its differences would only take room.
        changes: if req.mode == SensitivityMode::Grid { Vec::new() } else { (0..KPIS.len()).map(|k| read(reps, Some(&base), k)).collect() },
        failed_replications: reps.iter().filter(|r| r.unstable || r.deadlock.is_some()).count() as u32,
        values,
    };
    let mut points = Vec::with_capacity(plan.len());
    for values in plan {
        let reps = simulate(&values)?;
        points.push(point(values, &reps));
    }
    Ok(SensitivityResult {
        scenario_id: sc.id.clone(),
        mode: req.mode,
        parameters: ps.clone(),
        current,
        kpis: KPIS.iter().map(|k| (*k).to_string()).collect(),
        base: point(vec![None; ps.len()], &base),
        points,
        elapsed_ms: t0.elapsed().as_millis() as u64,
    })
}
