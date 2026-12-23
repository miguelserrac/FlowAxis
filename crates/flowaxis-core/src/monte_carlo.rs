//! Parallel, deterministic Monte Carlo runs with constant memory per replica.

use crate::bottleneck::{diagnose, Bottleneck};
use crate::compile::{CKind, CompiledModel};
use crate::engine::{Deadlock, Engine, EngineOptions, NodeAcc, C};
use crate::model::*;
use crate::stats::{percentile, Estimate, Histogram, Sketch, Welford};
use rayon::prelude::*;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};

/// Buckets of the evolution charts.
pub const SERIES_BUCKETS: usize = 96;
/// Bins of the distribution charts.
pub const HISTOGRAM_BINS: usize = 60;
/// Slices per replica: granularity of progress reports and cancellation.
const SLICES: u64 = 50;

/// Names of the system indicators, in presentation order.
pub const KPIS: [&str; 27] = [
    "throughput_per_hour",
    "arrivals_per_hour",
    "wip_mean",
    "queue_mean",
    "lead_mean",
    "lead_p50",
    "lead_p90",
    "lead_p95",
    "lead_p99",
    "wait_mean",
    "wait_p50",
    "wait_p90",
    "wait_p95",
    "wait_p99",
    "sla_pct",
    "out_of_sla_pct",
    "abandon_pct",
    "efficiency_pct",
    "operating_cost_per_hour",
    "holding_cost_per_hour",
    "penalty_cost_per_hour",
    "total_cost_per_hour",
    "revenue_per_hour",
    "net_per_hour",
    "unfinished",
    "unfinished_age_mean",
    "unfinished_age_max",
];

/// Whether a larger value is an improvement; `None` for neutral indicators.
pub fn higher_is_better(kpi: &str) -> Option<bool> {
    match kpi {
        "throughput_per_hour" | "sla_pct" | "efficiency_pct" | "revenue_per_hour" | "net_per_hour" => Some(true),
        "arrivals_per_hour" | "unfinished_age_max" => None,
        _ => Some(false),
    }
}

/// Progress and cancellation shared with whoever launched the run.
#[derive(Default)]
pub struct Control {
    cancelled: AtomicBool,
    done: AtomicU64,
    total: AtomicU64,
}

impl Control {
    pub fn cancel(&self) {
        self.cancelled.store(true, Ordering::Relaxed);
    }
    pub fn is_cancelled(&self) -> bool {
        self.cancelled.load(Ordering::Relaxed)
    }
    /// Completed fraction between 0 and 1.
    pub fn progress(&self) -> f64 {
        let t = self.total.load(Ordering::Relaxed);
        if t == 0 {
            0.0
        } else {
            (self.done.load(Ordering::Relaxed) as f64 / t as f64).min(1.0)
        }
    }
    pub(crate) fn expect(&self, replicas: u64) {
        self.total.fetch_add(replicas * SLICES, Ordering::Relaxed);
    }
}

/// Statistics of one node averaged across replications.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct NodeStats {
    pub node_id: String,
    /// Share of open capacity doing productive work (or units in use), 0 to 1.
    pub utilization: Estimate,
    /// Same, including setup, repairs, blocking and waiting for resources.
    pub occupancy: Estimate,
    /// Mean number of entities (or resource requests) waiting.
    pub waiting: Estimate,
    /// Mean wait per entity (or request), in seconds.
    pub wait_sec: Estimate,
    pub served_per_hour: Estimate,
    pub arrivals_per_hour: f64,
    pub max_waiting: f64,
    pub open: f64,
    pub setup_share: f64,
    pub blocked_share: f64,
    pub starved_share: f64,
    pub down_share: f64,
    /// Mean number of upstream holders blocked by this node.
    pub blocking_upstream: f64,
    /// Trend of the waiting line, entities per hour.
    pub growth_per_hour: f64,
    pub balked_per_hour: f64,
    pub reneged_per_hour: f64,
    pub lost_per_hour: f64,
    pub cost_per_hour: f64,
}

/// Percentile band across replications over time.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Band {
    pub p10: Vec<f64>,
    pub p50: Vec<f64>,
    pub p90: Vec<f64>,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Series {
    pub bucket_sec: f64,
    pub wip: Band,
    pub waiting: Band,
    pub throughput_per_hour: Band,
    pub wait_sec: Band,
}

/// Something that limits what can be concluded from a run.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum WarningCode {
    /// Replications that stopped because blocks waited for each other forever.
    /// `value` is how many.
    Deadlock,
    /// Replications stopped because the work in progress grew without limit.
    Unstable,
    /// A waiting line that keeps growing. `value` is entities per hour.
    SustainedGrowth,
    /// Many entities had not finished, so times of completed ones look better
    /// than what everybody suffered. `value` is the mean number still inside.
    Unfinished,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct RunWarning {
    pub code: WarningCode,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub node_id: Option<String>,
    pub value: f64,
}

/// Replications that ended in a circular wait. Their indicators only cover the
/// time until that instant.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct DeadlockReport {
    pub replications: u32,
    /// Earliest and mean simulated instant, in seconds from the start.
    pub first_sec: f64,
    pub mean_sec: f64,
    /// Blocks that waited for each other in the earliest case.
    pub nodes: Vec<String>,
}

/// Aggregated outcome of a Monte Carlo run.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct MonteCarloResult {
    pub scenario_id: String,
    /// Fingerprint of the simulated model; empty in documents of format 1.
    #[serde(default)]
    pub model: String,
    pub config: RunConfig,
    /// System indicators by name. Absent when they do not apply.
    pub kpis: BTreeMap<String, Estimate>,
    pub nodes: Vec<NodeStats>,
    pub bottlenecks: Vec<Bottleneck>,
    pub lead_histogram: Histogram,
    pub wait_histogram: Histogram,
    pub series: Series,
    /// Tightest lead-time target among the sinks.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sla_target_sec: Option<f64>,
    pub events: u64,
    /// Replications stopped because the work in progress grew without limit.
    pub unstable_replications: u32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub deadlock: Option<DeadlockReport>,
    #[serde(default)]
    pub warnings: Vec<RunWarning>,
    /// Largest engine heap among replicas, in bytes.
    pub engine_bytes: u64,
    pub elapsed_ms: u64,
}

impl MonteCarloResult {
    pub fn kpi(&self, name: &str) -> Option<f64> {
        self.kpis.get(name).map(|e| e.mean)
    }
}

/// Scalar statistics of one node in one replica.
#[derive(Debug, Clone, Copy, Default)]
struct NodeReplica {
    utilization: f64,
    occupancy: f64,
    waiting: f64,
    wait_sec: f64,
    has_wait: bool,
    served: f64,
    plain: [f64; 13],
}

/// Everything kept from one replica.
pub(crate) struct Replica {
    /// Indicators in the order of `KPIS`; NaN when not applicable.
    pub kpis: [f64; KPIS.len()],
    nodes: Vec<NodeReplica>,
    series: [Vec<f32>; 4],
    events: u64,
    pub unstable: bool,
    pub deadlock: Option<Deadlock>,
    bytes: u64,
}

pub fn check_config(c: &RunConfig) -> Result<(), String> {
    if !(c.horizon_sec.is_finite() && c.horizon_sec > 0.0 && c.horizon_sec <= 10.0 * 365.0 * 24.0 * HOUR) {
        return Err("`horizon_sec` must be between 0 and ten years".into());
    }
    if !(c.warmup_sec.is_finite() && c.warmup_sec >= 0.0 && c.warmup_sec <= 10.0 * 365.0 * 24.0 * HOUR) {
        return Err("`warmup_sec` must be between 0 and ten years".into());
    }
    if c.replications == 0 || c.replications > 10_000 {
        return Err("`replications` must be between 1 and 10000".into());
    }
    if c.seed > MAX_SEED {
        return Err("`seed` must be below 2^53".into());
    }
    Ok(())
}

fn share(a: f64, b: f64) -> f64 {
    if b > 0.0 {
        a / b
    } else {
        0.0
    }
}

/// Operating, holding and penalty cost plus revenue of a node.
pub(crate) fn node_cost(kind: &CKind, c: &CostConfig, a: &NodeAcc, hours: f64) -> [f64; 4] {
    let h = |x: C| a.area(x) / HOUR;
    let operating = match kind {
        CKind::Server(_) | CKind::Pool => {
            let open = h(C::Open);
            let active = h(C::Busy) + h(C::Setup);
            c.fixed_per_hour * open + c.active_per_hour * active + c.idle_per_hour * (open - active).max(0.0)
        }
        _ => c.fixed_per_hour * hours,
    };
    let operating = operating + c.per_use * a.served as f64;
    let holding = c.holding_per_hour * h(C::Wip);
    let penalty = c.abandon_penalty * a.lost as f64 + c.sla_penalty * a.sla_late as f64;
    [operating, holding, penalty, c.revenue_per_entity * a.completed as f64]
}

pub(crate) fn system_kpis(m: &CompiledModel, e: &Engine) -> [f64; KPIS.len()] {
    let t = &e.totals;
    let secs = e.measured().max(1e-9);
    let hours = secs / HOUR;
    let done = t.completed as f64;
    let per_done = |x: f64| if t.completed > 0 { x / done } else { f64::NAN };
    let q = |s: &Sketch, p: f64| if s.count > 0 { s.quantile(p) } else { f64::NAN };
    let exits = (t.completed + t.abandoned) as f64;
    let measured = (t.sla_measured + t.abandoned) as f64;
    let sla = if m.has_sla && measured > 0.0 { 100.0 * t.sla_ok as f64 / measured } else { f64::NAN };
    let mut cost = [0.0; 4];
    for (n, a) in m.nodes.iter().zip(&e.acc) {
        for (c, x) in cost.iter_mut().zip(node_cost(&n.kind, &n.cost, a, hours)) {
            *c += x / hours;
        }
    }
    let total = cost[0] + cost[1] + cost[2];
    let inside = e.unfinished();
    let age = |x: f64| if inside.count > 0 { x } else { f64::NAN };
    [
        done / hours,
        t.arrivals as f64 / hours,
        t.wip_area / secs,
        t.waiting_area / secs,
        per_done(t.lead_sum),
        q(&t.lead, 0.50),
        q(&t.lead, 0.90),
        q(&t.lead, 0.95),
        q(&t.lead, 0.99),
        per_done(t.wait_sum),
        q(&t.wait, 0.50),
        q(&t.wait, 0.90),
        q(&t.wait, 0.95),
        q(&t.wait, 0.99),
        sla,
        100.0 - sla,
        if exits > 0.0 { 100.0 * t.abandoned as f64 / exits } else { 0.0 },
        if t.lead_sum > 0.0 { 100.0 * t.value_sum / t.lead_sum } else { f64::NAN },
        cost[0],
        cost[1],
        cost[2],
        total,
        cost[3],
        cost[3] - total,
        f64::from(inside.count),
        age(inside.age_mean),
        age(inside.age_max),
    ]
}

fn node_replica(m: &CompiledModel, e: &Engine, i: usize) -> NodeReplica {
    let a = &e.acc[i];
    let secs = e.measured().max(1e-9);
    let hours = secs / HOUR;
    let open = a.area(C::Open);
    let extra = a.area(C::Setup) + a.area(C::Blocked) + a.area(C::WaitResource) + a.area(C::Down);
    // Least-squares slope of the waiting line from its first two moments.
    let slope = 12.0 / secs.powi(3) * (a.t_waiting - 0.5 * secs * a.area(C::Waiting));
    let cost = node_cost(&m.nodes[i].kind, &m.nodes[i].cost, a, hours);
    NodeReplica {
        utilization: share(a.area(C::Busy), open),
        occupancy: share(a.area(C::Busy) + extra, open),
        waiting: a.area(C::Waiting) / secs,
        wait_sec: share(a.wait_sum, a.wait_count as f64),
        has_wait: a.wait_count > 0,
        served: a.served as f64 / hours,
        plain: [
            a.arrivals as f64 / hours,
            f64::from(a.max_waiting),
            open / secs,
            share(a.area(C::Setup), open),
            share(a.area(C::Blocked), open),
            share(a.area(C::WaitResource), open),
            share(a.area(C::Down), open),
            a.area(C::BlockedOnMe) / secs,
            slope * HOUR,
            a.balked as f64 / hours,
            a.reneged as f64 / hours,
            a.lost as f64 / hours,
            (cost[0] + cost[1] + cost[2]) / hours,
        ],
    }
}

/// Runs every replica on a bounded pool. Replica order is preserved, so the
/// aggregation below never depends on thread scheduling.
pub(crate) fn run_replicas(
    m: &CompiledModel,
    cfg: &RunConfig,
    buckets: usize,
    sketches: Option<&Mutex<(Sketch, Sketch)>>,
    ctl: &Control,
) -> Result<Vec<Replica>, String> {
    let total = cfg.warmup_sec + cfg.horizon_sec;
    let run = |replica: u32| -> Option<Replica> {
        // A private copy keeps reference counting local to each thread.
        let model = Arc::new(m.clone());
        let mut e = Engine::new(
            model,
            &EngineOptions {
                seed: cfg.seed,
                replica,
                warmup_sec: cfg.warmup_sec,
                series: (buckets > 0).then_some((total, buckets)),
                trace_moves: 0,
            },
        );
        for k in 1..=SLICES {
            if ctl.is_cancelled() {
                return None;
            }
            if !e.stopped() {
                e.run_until(if k == SLICES { total } else { total * k as f64 / SLICES as f64 });
            }
            ctl.done.fetch_add(1, Ordering::Relaxed);
        }
        e.sync();
        if e.deadlock.is_some() {
            e.freeze_series(total);
        }
        if let Some(s) = sketches {
            if let Ok(mut g) = s.lock() {
                g.0.merge(&e.totals.lead);
                g.1.merge(&e.totals.wait);
            }
        }
        let series = e.series.take().map_or_else(Default::default, |s| {
            let per_hour = (HOUR / (total / buckets as f64)) as f32;
            let wait = s.wait_sum.iter().zip(&s.done).map(|(w, n)| if *n > 0 { w / *n as f32 } else { f32::NAN }).collect();
            [s.wip, s.waiting, s.done.iter().map(|d| *d as f32 * per_hour).collect(), wait]
        });
        Some(Replica {
            kpis: system_kpis(m, &e),
            nodes: (0..m.nodes.len()).map(|i| node_replica(m, &e, i)).collect(),
            series,
            events: e.events,
            unstable: e.unstable,
            deadlock: e.deadlock.clone(),
            bytes: e.memory_bytes() as u64,
        })
    };
    let pool = rayon::ThreadPoolBuilder::new()
        .num_threads(cfg.max_threads as usize)
        .build()
        .map_err(|e| format!("cannot start worker threads: {e}"))?;
    let out: Vec<Option<Replica>> = pool.install(|| (0..cfg.replications).into_par_iter().map(run).collect());
    out.into_iter().collect::<Option<Vec<_>>>().ok_or_else(|| "cancelled".to_string())
}

fn estimate(values: impl Iterator<Item = f64>) -> Estimate {
    let mut w = Welford::default();
    values.filter(|v| v.is_finite()).for_each(|v| w.push(v));
    w.estimate()
}

fn band(reps: &[Replica], k: usize) -> Band {
    let n = reps.first().map_or(0, |r| r.series[k].len());
    let mut b = Band::default();
    let mut col: Vec<f64> = Vec::with_capacity(reps.len());
    for i in 0..n {
        col.clear();
        col.extend(reps.iter().map(|r| f64::from(r.series[k][i])).filter(|v| v.is_finite()));
        b.p10.push(percentile(&mut col, 0.10));
        b.p50.push(percentile(&mut col, 0.50));
        b.p90.push(percentile(&mut col, 0.90));
    }
    b
}

pub(crate) fn aggregate(
    sc: &Scenario,
    m: &CompiledModel,
    cfg: &RunConfig,
    reps: &[Replica],
    sketches: &(Sketch, Sketch),
    elapsed_ms: u64,
) -> MonteCarloResult {
    let kpis: BTreeMap<String, Estimate> = KPIS
        .iter()
        .enumerate()
        .map(|(k, name)| ((*name).to_string(), estimate(reps.iter().map(|r| r.kpis[k]))))
        .filter(|(_, e)| e.n > 0)
        .collect();
    let nodes: Vec<NodeStats> = sc
        .nodes
        .iter()
        .enumerate()
        .map(|(i, n)| {
            let est = |f: fn(&NodeReplica) -> f64| estimate(reps.iter().map(|r| f(&r.nodes[i])));
            let avg = |k: usize| estimate(reps.iter().map(|r| r.nodes[i].plain[k])).mean;
            NodeStats {
                node_id: n.id.clone(),
                utilization: est(|r| r.utilization),
                occupancy: est(|r| r.occupancy),
                waiting: est(|r| r.waiting),
                wait_sec: est(|r| if r.has_wait { r.wait_sec } else { f64::NAN }),
                served_per_hour: est(|r| r.served),
                arrivals_per_hour: avg(0),
                max_waiting: avg(1),
                open: avg(2),
                setup_share: avg(3),
                blocked_share: avg(4),
                starved_share: avg(5),
                down_share: avg(6),
                blocking_upstream: avg(7),
                growth_per_hour: avg(8),
                balked_per_hour: avg(9),
                reneged_per_hour: avg(10),
                lost_per_hour: avg(11),
                cost_per_hour: avg(12),
            }
        })
        .collect();
    let deadlock = deadlocks(sc, reps);
    let warnings = warnings(sc, cfg, reps, &kpis, &nodes, deadlock.as_ref());
    let sla = sc
        .nodes
        .iter()
        .filter_map(|n| if let NodeKind::Sink(s) = &n.kind { s.sla_target_sec } else { None })
        .fold(f64::INFINITY, f64::min);
    MonteCarloResult {
        scenario_id: sc.id.clone(),
        model: String::new(),
        config: cfg.clone(),
        kpis,
        bottlenecks: diagnose(sc, m, &nodes),
        nodes,
        lead_histogram: sketches.0.histogram(HISTOGRAM_BINS),
        wait_histogram: sketches.1.histogram(HISTOGRAM_BINS),
        series: Series {
            bucket_sec: (cfg.warmup_sec + cfg.horizon_sec) / SERIES_BUCKETS as f64,
            wip: band(reps, 0),
            waiting: band(reps, 1),
            throughput_per_hour: band(reps, 2),
            wait_sec: band(reps, 3),
        },
        sla_target_sec: sla.is_finite().then_some(sla),
        events: reps.iter().map(|r| r.events).sum(),
        unstable_replications: reps.iter().filter(|r| r.unstable).count() as u32,
        deadlock,
        warnings,
        engine_bytes: reps.iter().map(|r| r.bytes).max().unwrap_or(0),
        elapsed_ms,
    }
}

fn deadlocks(sc: &Scenario, reps: &[Replica]) -> Option<DeadlockReport> {
    let found: Vec<&Deadlock> = reps.iter().filter_map(|r| r.deadlock.as_ref()).collect();
    let first = found.iter().min_by(|a, b| a.time.total_cmp(&b.time))?;
    Some(DeadlockReport {
        replications: found.len() as u32,
        first_sec: first.time,
        mean_sec: found.iter().map(|d| d.time).sum::<f64>() / found.len() as f64,
        nodes: first.nodes.iter().map(|i| sc.nodes[*i as usize].id.clone()).collect(),
    })
}

/// Entities that must accumulate during the run before talking about growth.
const GROWTH_MIN: f64 = 3.0;

fn warnings(
    sc: &Scenario,
    cfg: &RunConfig,
    reps: &[Replica],
    kpis: &BTreeMap<String, Estimate>,
    nodes: &[NodeStats],
    deadlock: Option<&DeadlockReport>,
) -> Vec<RunWarning> {
    let mut out = Vec::new();
    let mut warn = |code, node_id: Option<&str>, value| out.push(RunWarning { code, node_id: node_id.map(Into::into), value });
    if let Some(d) = deadlock {
        warn(WarningCode::Deadlock, d.nodes.first().map(String::as_str), f64::from(d.replications));
    }
    let unstable = reps.iter().filter(|r| r.unstable).count();
    if unstable > 0 {
        warn(WarningCode::Unstable, None, unstable as f64);
    }
    // A line that only grows gains during the run twice its mean length; one
    // that fluctuates gains a small part of it.
    let hours = cfg.horizon_sec / HOUR;
    for (i, n) in sc.nodes.iter().enumerate() {
        let g = estimate(reps.iter().filter(|r| r.deadlock.is_none()).map(|r| r.nodes[i].plain[8]));
        let gained = g.mean * hours;
        if g.n > 0 && g.ci_low > 0.0 && gained >= GROWTH_MIN && gained > 1.2 * nodes[i].waiting.mean {
            warn(WarningCode::SustainedGrowth, Some(&n.id), g.mean);
        }
    }
    let k = |name: &str| kpis.get(name).map_or(0.0, |e| e.mean);
    let inside = k("unfinished");
    let entered = inside + k("throughput_per_hour") * hours;
    let share = if entered > 0.0 { inside / entered } else { 0.0 };
    if inside >= 5.0 && (share >= 0.05 || (share >= 0.01 && k("unfinished_age_mean") > 3.0 * k("lead_mean"))) {
        warn(WarningCode::Unfinished, None, inside);
    }
    out
}

/// Runs a scenario and also returns the per-replica indicators.
pub(crate) fn run_detailed(
    sc: &Scenario,
    calendar: &Calendar,
    cfg: &RunConfig,
    ctl: &Control,
) -> Result<(MonteCarloResult, Vec<Replica>), String> {
    check_config(cfg)?;
    let m = CompiledModel::new(sc, calendar)?;
    let t0 = std::time::Instant::now();
    let sketches = Mutex::new((Sketch::default(), Sketch::default()));
    let reps = run_replicas(&m, cfg, SERIES_BUCKETS, Some(&sketches), ctl)?;
    let sketches = sketches.into_inner().map_err(|_| "worker failure".to_string())?;
    let mut res = aggregate(sc, &m, cfg, &reps, &sketches, t0.elapsed().as_millis() as u64);
    res.model = crate::study::fingerprint(sc, calendar);
    Ok((res, reps))
}

/// Runs a Monte Carlo experiment on a scenario.
pub fn run_monte_carlo(sc: &Scenario, calendar: &Calendar, cfg: &RunConfig, ctl: &Control) -> Result<MonteCarloResult, String> {
    ctl.expect(u64::from(cfg.replications));
    run_detailed(sc, calendar, cfg, ctl).map(|r| r.0)
}
