//! Parallel, deterministic Monte Carlo runs with constant memory per replica.

use crate::bottleneck::{diagnose, drains, Bottleneck};
use crate::compile::{CKind, CompiledModel};
use crate::engine::{Deadlock, Engine, EngineOptions, NodeAcc, WaitMap, C};
use crate::model::*;
use crate::stats::{percentile, Estimate, Histogram, Sketch, Welford};
use crate::warmup::{self, Warmup};
use rayon::prelude::*;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::ops::Range;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::Arc;

/// Buckets of the evolution charts.
pub const SERIES_BUCKETS: usize = 96;
/// Bins of the distribution charts.
pub const HISTOGRAM_BINS: usize = 60;
/// Slices per replica: granularity of progress reports and cancellation.
const SLICES: u64 = SERIES_BUCKETS as u64;
/// Replicas whose details are kept at once before adding them to the total.
const CHUNK: u32 = 64;
/// Replications needed before trusting an interval to decide when to stop.
const MIN_FOR_PRECISION: u32 = 10;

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
    /// A whole replica ended.
    pub(crate) fn advance_replica(&self) {
        self.done.fetch_add(SLICES, Ordering::Relaxed);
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
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub nodes: Vec<NodeSeries>,
}

/// Evolution of one block, as the mean of the replications.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct NodeSeries {
    pub node_id: String,
    /// Share of the open capacity in use, 0 to 1; empty without capacity.
    pub utilization: Vec<f64>,
    pub waiting: Vec<f64>,
}

/// Mean wait of the completed entities by the hour of the week in which they
/// arrived, slot 0 being Monday 00:00.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct WeekMap {
    /// Seconds; absent in the hours without arrivals.
    pub wait_sec: Vec<Option<f64>>,
    /// Completed entities per week that arrived in that hour.
    pub entities: Vec<f64>,
}

/// Averages of one month, or of four weeks when the calendar has no dates.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Period {
    /// `YYYY-MM`, or empty without dates.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub month: String,
    /// Seconds since the beginning of the simulation.
    pub start_sec: f64,
    pub end_sec: f64,
    pub arrivals: Estimate,
    pub completed: Estimate,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub wait_mean: Option<Estimate>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub lead_mean: Option<Estimate>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sla_pct: Option<Estimate>,
    pub abandoned: Estimate,
    pub total_cost: Estimate,
}

/// How well the chosen indicator is known.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct PrecisionReport {
    /// Half-width of the interval as a percentage of the mean.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reached_pct: Option<f64>,
    pub met: bool,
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
    /// The model never settles, so no warm-up could be chosen.
    NotSettled,
    /// The replications ended before reaching the target precision. `value` is
    /// the one reached, in percent.
    Imprecise,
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
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub week: Option<WeekMap>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub periods: Vec<Period>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub warmup: Option<Warmup>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub precision: Option<PrecisionReport>,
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
    periods: Vec<[f64; PERIOD_FIELDS]>,
    detail: Option<Box<Detail>>,
    events: u64,
    pub unstable: bool,
    pub deadlock: Option<Deadlock>,
    bytes: u64,
}

impl Replica {
    /// One of `optimize::NODE_METRICS`.
    pub fn node_metric(&self, node: usize, which: usize) -> f64 {
        let n = &self.nodes[node];
        [n.utilization, n.waiting, n.wait_sec][which]
    }
}

/// Arrivals, completed, wait, lead, inside the target, measured, abandoned and
/// cost.
const PERIOD_FIELDS: usize = 8;

/// Parts of a replica that are added to the total and forgotten.
struct Detail {
    lead: Sketch,
    wait: Sketch,
    week: WaitMap,
    /// Busy, open and waiting areas by node and bucket.
    nodes: Vec<[f32; 3]>,
}

#[derive(Default)]
struct Merged {
    lead: Sketch,
    wait: Sketch,
    week: WaitMap,
    nodes: Vec<[f64; 3]>,
}

impl Merged {
    fn add(&mut self, d: &Detail) {
        self.lead.merge(&d.lead);
        self.wait.merge(&d.wait);
        for i in 0..SLOTS {
            self.week.sum[i] += d.week.sum[i];
            self.week.count[i] = self.week.count[i].saturating_add(d.week.count[i]);
        }
        self.nodes.resize(d.nodes.len(), [0.0; 3]);
        for (a, b) in self.nodes.iter_mut().zip(&d.nodes) {
            (0..3).for_each(|k| a[k] += f64::from(b[k]));
        }
    }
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
    if let Some(p) = &c.precision {
        if !KPIS.contains(&p.kpi.as_str()) {
            return Err(format!("`{}` is not an indicator", p.kpi));
        }
        if !(p.relative_pct.is_finite() && (0.1..=100.0).contains(&p.relative_pct)) {
            return Err("`relative_pct` must be between 0.1 and 100".into());
        }
        if p.max_replications < c.replications || p.max_replications > 10_000 {
            return Err("`max_replications` must be between the initial replications and 10000".into());
        }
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

/// Calculates something for each index on a bounded pool. The order of the
/// outcome never depends on the scheduling of the threads.
pub(crate) fn parallel<T: Send>(threads: u32, range: Range<u32>, f: impl Fn(u32) -> Option<T> + Sync) -> Result<Vec<T>, String> {
    let pool = rayon::ThreadPoolBuilder::new()
        .num_threads(threads as usize)
        .build()
        .map_err(|e| format!("cannot start worker threads: {e}"))?;
    let out: Vec<Option<T>> = pool.install(|| range.into_par_iter().map(&f).collect());
    out.into_iter().collect::<Option<Vec<_>>>().ok_or_else(|| "cancelled".to_string())
}

/// Runs one replica. With `periods`, the limits of the months, it also keeps
/// its evolution.
fn run_replica(m: &CompiledModel, cfg: &RunConfig, replica: u32, periods: Option<&[f64]>, ctl: &Control) -> Option<Replica> {
    let total = cfg.warmup_sec + cfg.horizon_sec;
    let options = EngineOptions { seed: cfg.seed, replica, warmup_sec: cfg.warmup_sec, wait_map: periods.is_some(), ..Default::default() };
    // A private copy keeps reference counting local to each thread.
    let mut e = Engine::new(Arc::new(m.clone()), &options);
    let mut limits = periods.unwrap_or_default().iter().copied().peekable();
    let mut months: Vec<[f64; PERIOD_FIELDS]> = Vec::new();
    let mut series: [Vec<f32>; 4] = Default::default();
    let mut nodes: Vec<[f32; 3]> = Vec::new();
    let mut last = e.tally(0.0);
    let width = total / SLICES as f64;
    for k in 1..=SLICES {
        if ctl.is_cancelled() {
            return None;
        }
        let t = if k == SLICES { total } else { width * k as f64 };
        while let Some(limit) = limits.next_if(|l| *l <= t) {
            if !e.stopped() {
                e.run_until(limit);
            }
            months.push(period_totals(m, &mut e));
        }
        if !e.stopped() {
            e.run_until(t);
        }
        if periods.is_some() {
            let now = e.tally(t);
            let done = (now.completed - last.completed) as f64;
            let wait = if done > 0.0 { (now.wait_sum - last.wait_sum) / done } else { f64::NAN };
            let row = [(now.wip - last.wip) / width, (now.waiting - last.waiting) / width, done * HOUR / width, wait];
            series.iter_mut().zip(row).for_each(|(s, v)| s.push(v as f32));
            nodes.extend(now.nodes.iter().zip(&last.nodes).map(|(a, b)| -> [f32; 3] { std::array::from_fn(|k| (a[k] - b[k]) as f32) }));
            last = now;
        }
        ctl.done.fetch_add(1, Ordering::Relaxed);
    }
    e.sync();
    let kpis = system_kpis(m, &e);
    let detail = e.wait_map.take().map(|week| {
        Box::new(Detail { lead: std::mem::take(&mut e.totals.lead), wait: std::mem::take(&mut e.totals.wait), week: *week, nodes })
    });
    Some(Replica {
        kpis,
        nodes: (0..m.nodes.len()).map(|i| node_replica(m, &e, i)).collect(),
        series,
        // What happened in each period is the change between its limits.
        periods: months.windows(2).map(|w| std::array::from_fn(|k| w[1][k] - w[0][k])).collect(),
        detail,
        events: e.events,
        unstable: e.unstable,
        deadlock: e.deadlock.clone(),
        bytes: e.memory_bytes() as u64,
    })
}

/// Totals since the end of the warm-up.
fn period_totals(m: &CompiledModel, e: &mut Engine) -> [f64; PERIOD_FIELDS] {
    e.sync();
    let hours = e.measured() / HOUR;
    let cost: f64 = m.nodes.iter().zip(&e.acc).map(|(n, a)| node_cost(&n.kind, &n.cost, a, hours)).map(|c| c[0] + c[1] + c[2]).sum();
    let t = &e.totals;
    let sla = if m.has_sla { (t.sla_ok as f64, (t.sla_measured + t.abandoned) as f64) } else { (0.0, 0.0) };
    [t.arrivals as f64, t.completed as f64, t.wait_sum, t.lead_sum, sla.0, sla.1, t.abandoned as f64, cost]
}

/// Replicas of a scenario without any detail, for the analyses that evaluate
/// many of them.
pub(crate) fn run_replicas(m: &CompiledModel, cfg: &RunConfig, ctl: &Control) -> Result<Vec<Replica>, String> {
    parallel(cfg.max_threads, 0..cfg.replications, |r| run_replica(m, cfg, r, None, ctl))
}

/// Limits of the months within the measured time, from the end of the warm-up.
/// Without dates, periods of four weeks. Empty when there is only one.
fn period_limits(calendar: &Calendar, cfg: &RunConfig) -> Vec<(f64, String)> {
    const DAY: f64 = 24.0 * HOUR;
    let (from, to) = (cfg.warmup_sec, cfg.warmup_sec + cfg.horizon_sec);
    let first = calendar.start_date.as_deref().filter(|_| calendar.enabled).and_then(crate::calendar::parse_date);
    let mut out = vec![(from, String::new())];
    if let Some(first) = first {
        let midnight = first as f64 * DAY + calendar.start_hour * HOUR;
        let (mut y, mut m, _) = crate::calendar::civil_from_days(((midnight + from + 1e-6) / DAY).floor() as i64);
        out[0].1 = format!("{y:04}-{m:02}");
        loop {
            (y, m) = if m == 12 { (y + 1, 1) } else { (y, m + 1) };
            let t = crate::calendar::days_from_civil(y, m, 1) as f64 * DAY - midnight;
            if t >= to - 1.0 {
                break;
            }
            out.push((t, format!("{y:04}-{m:02}")));
        }
    } else {
        let mut t = from + 28.0 * DAY;
        while t < to - 1.0 {
            out.push((t, String::new()));
            t += 28.0 * DAY;
        }
    }
    if out.len() < 2 || cfg.horizon_sec < 28.0 * DAY {
        return Vec::new();
    }
    out.push((to, String::new()));
    out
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

/// Mean evolution of the blocks that have a capacity or a waiting line.
fn node_series(m: &CompiledModel, sc: &Scenario, areas: &[[f64; 3]], replicas: usize, width: f64) -> Vec<NodeSeries> {
    let n = sc.nodes.len();
    let share = |i: usize, f: fn(&[f64; 3], f64) -> f64| -> Vec<f64> {
        areas.iter().skip(i).step_by(n).map(|a| round4(f(a, replicas as f64 * width))).collect()
    };
    (0..n)
        .filter_map(|i| {
            let staffed = matches!(m.nodes[i].kind, CKind::Server(_) | CKind::Pool);
            let waiting = share(i, |a, t| a[2] / t);
            if !staffed && (matches!(m.nodes[i].kind, CKind::Source(_)) || waiting.iter().all(|w| *w == 0.0)) {
                return None;
            }
            let utilization = if staffed { share(i, |a, _| if a[1] > 0.0 { a[0] / a[1] } else { 0.0 }) } else { Vec::new() };
            Some(NodeSeries { node_id: sc.nodes[i].id.clone(), utilization, waiting })
        })
        .collect()
}

/// Four significant digits: charts need no more, and files stay small.
fn round4(v: f64) -> f64 {
    if v == 0.0 || !v.is_finite() {
        return 0.0;
    }
    let k = 10f64.powi(3 - v.abs().log10().floor() as i32);
    (v * k).round() / k
}

fn week_map(w: &WaitMap, cfg: &RunConfig, replicas: usize) -> Option<WeekMap> {
    let weeks = cfg.horizon_sec / WEEK * replicas as f64;
    let slot = |i: usize| (w.count[i] > 0).then(|| round4(w.sum[i] / f64::from(w.count[i])));
    w.count.iter().any(|c| *c > 0).then(|| WeekMap {
        wait_sec: (0..SLOTS).map(slot).collect(),
        entities: w.count.iter().map(|c| round4(f64::from(*c) / weeks)).collect(),
    })
}

fn periods(limits: &[(f64, String)], reps: &[Replica]) -> Vec<Period> {
    let ok: Vec<&Replica> = reps.iter().filter(|r| r.deadlock.is_none() && !r.unstable).collect();
    limits
        .windows(2)
        .enumerate()
        .map(|(i, w)| {
            let total = |k: usize| estimate(ok.iter().map(|r| r.periods[i][k]));
            let ratio = |a: usize, b: usize, by: f64| {
                let e = estimate(ok.iter().map(|r| if r.periods[i][b] > 0.0 { by * r.periods[i][a] / r.periods[i][b] } else { f64::NAN }));
                (e.n > 0).then_some(e)
            };
            Period {
                month: w[0].1.clone(),
                start_sec: w[0].0,
                end_sec: w[1].0,
                arrivals: total(0),
                completed: total(1),
                wait_mean: ratio(2, 1, 1.0),
                lead_mean: ratio(3, 1, 1.0),
                sla_pct: ratio(4, 5, 100.0),
                abandoned: total(6),
                total_cost: total(7),
            }
        })
        .collect()
}

fn aggregate(
    sc: &Scenario,
    m: &CompiledModel,
    cfg: &RunConfig,
    reps: &[Replica],
    merged: &Merged,
    limits: &[(f64, String)],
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
    let warnings = warnings(sc, m, cfg, reps, &kpis, &nodes, deadlock.as_ref());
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
        lead_histogram: merged.lead.histogram(HISTOGRAM_BINS),
        wait_histogram: merged.wait.histogram(HISTOGRAM_BINS),
        series: Series {
            bucket_sec: (cfg.warmup_sec + cfg.horizon_sec) / SERIES_BUCKETS as f64,
            wip: band(reps, 0),
            waiting: band(reps, 1),
            throughput_per_hour: band(reps, 2),
            wait_sec: band(reps, 3),
            nodes: node_series(m, sc, &merged.nodes, reps.len(), (cfg.warmup_sec + cfg.horizon_sec) / SERIES_BUCKETS as f64),
        },
        week: week_map(&merged.week, cfg, reps.len()),
        periods: periods(limits, reps),
        warmup: None,
        precision: None,
        sla_target_sec: sla.is_finite().then_some(sla),
        events: reps.iter().map(|r| r.events).sum(),
        unstable_replications: reps.iter().filter(|r| r.unstable).count() as u32,
        deadlock,
        warnings,
        engine_bytes: reps.iter().map(|r| r.bytes).max().unwrap_or(0),
        elapsed_ms: 0,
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
/// Occupancy below which a block still keeps up with what arrives.
const SATURATED: f64 = 0.9;

fn warnings(
    sc: &Scenario,
    m: &CompiledModel,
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
        // Only a saturated block can make its line grow forever. The peaks of
        // the week can also leave more entities at the end than at the start.
        let busy = match n.kind {
            NodeKind::Server(_) | NodeKind::ResourcePool(_) => vec![i],
            NodeKind::Queue(_) => drains(m, sc, i as u32),
            _ => Vec::new(),
        };
        let spare = !busy.is_empty() && busy.iter().all(|d| nodes[*d].occupancy.mean < SATURATED);
        if !spare && g.n > 0 && g.ci_low > 0.0 && gained >= GROWTH_MIN && gained > 1.2 * nodes[i].waiting.mean {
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

/// Monte Carlo experiment that can grow, to reach a precision or to match the
/// replications of other scenarios.
pub(crate) struct Runner<'a> {
    sc: &'a Scenario,
    calendar: &'a Calendar,
    cfg: RunConfig,
    warmup: Option<Warmup>,
    m: CompiledModel,
    limits: Vec<(f64, String)>,
    merged: Merged,
    pub reps: Vec<Replica>,
    ctl: &'a Control,
    elapsed: std::time::Duration,
}

impl<'a> Runner<'a> {
    /// The warm-up must be already resolved.
    pub fn new(sc: &'a Scenario, calendar: &'a Calendar, cfg: &RunConfig, warmup: Option<Warmup>, ctl: &'a Control) -> Result<Self, String> {
        check_config(cfg)?;
        let m = CompiledModel::new(sc, calendar)?;
        ctl.expect(u64::from(cfg.precision.as_ref().map_or(cfg.replications, |p| p.max_replications)));
        Ok(Self {
            sc,
            calendar,
            limits: period_limits(calendar, cfg),
            cfg: cfg.clone(),
            warmup,
            m,
            merged: Merged::default(),
            reps: Vec::new(),
            ctl,
            elapsed: std::time::Duration::ZERO,
        })
    }

    pub fn extend_to(&mut self, n: u32) -> Result<(), String> {
        let t0 = std::time::Instant::now();
        let limits: Vec<f64> = self.limits.iter().map(|l| l.0).collect();
        while (self.reps.len() as u32) < n {
            let from = self.reps.len() as u32;
            let run = |r| run_replica(&self.m, &self.cfg, r, Some(&limits), self.ctl);
            let mut chunk = parallel(self.cfg.max_threads, from..n.min(from + CHUNK), run)?;
            for r in &mut chunk {
                if let Some(d) = r.detail.take() {
                    self.merged.add(&d);
                }
            }
            self.reps.append(&mut chunk);
        }
        self.elapsed += t0.elapsed();
        Ok(())
    }

    /// Half-width of the chosen indicator as a percentage of its mean.
    fn reached(&self, p: &Precision) -> Option<f64> {
        let k = KPIS.iter().position(|k| *k == p.kpi)?;
        let e = estimate(self.reps.iter().map(|r| r.kpis[k]));
        let half = 0.5 * (e.ci_high - e.ci_low);
        if e.n < 2 {
            None
        } else if half <= 0.0 {
            Some(0.0)
        } else {
            Some(100.0 * half / e.mean.abs())
        }
    }

    /// Replications to reach the target precision; nothing when it is enough.
    pub fn wants(&self) -> Option<u32> {
        let p = self.cfg.precision.as_ref()?;
        let n = self.reps.len() as u32;
        if n >= p.max_replications {
            return None;
        }
        if n < MIN_FOR_PRECISION {
            return Some(MIN_FOR_PRECISION.min(p.max_replications));
        }
        let now = self.reached(p)?;
        if now <= p.relative_pct {
            return None;
        }
        // The width falls with the square root of the number of replications.
        let more = f64::from(n) * (now / p.relative_pct).powi(2) * 1.05;
        Some((more.min(3.0 * f64::from(n)).ceil() as u32).max(n + 5).min(p.max_replications))
    }

    pub fn finish(self) -> (MonteCarloResult, Vec<Replica>) {
        let cfg = RunConfig { replications: self.reps.len() as u32, ..self.cfg.clone() };
        let mut res = aggregate(self.sc, &self.m, &cfg, &self.reps, &self.merged, &self.limits);
        res.model = crate::study::fingerprint(self.sc, self.calendar);
        res.elapsed_ms = self.elapsed.as_millis() as u64;
        if self.warmup.as_ref().is_some_and(|w| !w.settles) {
            res.warnings.push(RunWarning { code: WarningCode::NotSettled, node_id: None, value: 0.0 });
        }
        res.warmup = self.warmup.clone();
        res.precision = cfg.precision.as_ref().map(|p| {
            let reached_pct = self.reached(p);
            PrecisionReport { reached_pct, met: reached_pct.is_some_and(|r| r <= p.relative_pct) }
        });
        if let Some(p) = res.precision.as_ref().filter(|p| !p.met) {
            res.warnings.push(RunWarning { code: WarningCode::Imprecise, node_id: None, value: p.reached_pct.unwrap_or(0.0) });
        }
        (res, self.reps)
    }
}

/// Runs a Monte Carlo experiment on a scenario.
pub fn run_monte_carlo(sc: &Scenario, calendar: &Calendar, cfg: &RunConfig, ctl: &Control) -> Result<MonteCarloResult, String> {
    check_config(cfg)?;
    let (cfg, warmup) = warmup::resolve([sc], calendar, cfg, ctl)?;
    let mut run = Runner::new(sc, calendar, &cfg, warmup, ctl)?;
    let mut next = Some(cfg.replications);
    while let Some(n) = next {
        run.extend_to(n)?;
        next = run.wants();
    }
    Ok(run.finish().0)
}
