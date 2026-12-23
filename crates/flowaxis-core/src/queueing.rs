//! Queueing theory calculator: closed-form results of the classic stations and
//! their comparison with a simulated model that meets the same assumptions.

use crate::dist::{check, Dist};
use crate::model::*;
use crate::monte_carlo::MonteCarloResult;
use crate::stats::Estimate;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

/// Longest line considered when solving a model state by state.
const MAX_STATES: usize = 200_000;
/// States shown in the distribution of the number in the system.
const SHOWN: usize = 60;

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum QueueModel {
    /// Unlimited queue: Erlang C.
    #[default]
    MMc,
    /// Room for `capacity` entities, those in service included.
    MMcK,
    /// No queue: who finds every server busy leaves.
    ErlangB,
    /// Unlimited queue with exponential patience.
    ErlangA,
    /// One server and any service time (Pollaczek-Khinchine).
    MG1,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(default, deny_unknown_fields)]
pub struct QueueRequest {
    pub model: QueueModel,
    pub arrivals_per_hour: f64,
    pub service_mean_sec: f64,
    /// Standard deviation of the service time, only for `m_g1`.
    pub service_sd_sec: f64,
    pub servers: u32,
    /// Entities that fit in the station, only for `m_mc_k`.
    pub capacity: u32,
    /// Mean patience, only for `erlang_a`.
    pub patience_mean_sec: f64,
    /// Wait used to measure the service level.
    pub target_wait_sec: f64,
    /// When present, also finds the fewest servers that serve this percentage
    /// of the arrivals within the target wait.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub target_level_pct: Option<f64>,
}

impl Default for QueueRequest {
    fn default() -> Self {
        Self {
            model: QueueModel::MMc,
            arrivals_per_hour: 30.0,
            service_mean_sec: 300.0,
            service_sd_sec: 300.0,
            servers: 3,
            capacity: 10,
            patience_mean_sec: 600.0,
            target_wait_sec: 60.0,
            target_level_pct: None,
        }
    }
}

/// Long-run behaviour of the station. Times refer to the entities that are
/// served, in seconds.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct QueueReport {
    /// Offered load per server.
    pub rho: f64,
    /// False when the queue grows without limit; the rest is then empty.
    pub stable: bool,
    /// Share of the time that each server works, 0 to 1.
    pub utilization: f64,
    /// Probability that an admitted entity has to wait.
    pub wait_probability: f64,
    pub queue_mean: f64,
    pub system_mean: f64,
    pub wait_mean_sec: f64,
    pub lead_mean_sec: f64,
    /// Percentage of arrivals that leave without service.
    pub lost_pct: f64,
    pub throughput_per_hour: f64,
    /// Percentage of arrivals served within the target wait. Absent for
    /// `m_g1`, whose distribution depends on more than the deviation.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub level_pct: Option<f64>,
    /// Probability of 0, 1, 2... entities in the station.
    pub states: Vec<f64>,
    /// Fewest servers that reach the target level.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub servers_needed: Option<u32>,
}

/// Erlang B blocking probability with offered load `a`.
pub fn erlang_b(a: f64, c: u32) -> f64 {
    (1..=c).fold(1.0, |b, k| a * b / (f64::from(k) + a * b))
}

/// Erlang C probability of waiting; one when the station is overloaded.
pub fn erlang_c(a: f64, c: u32) -> f64 {
    let rho = a / f64::from(c);
    if rho >= 1.0 {
        return 1.0;
    }
    let b = erlang_b(a, c);
    b / (1.0 - rho * (1.0 - b))
}

/// Stationary probabilities of a birth-death chain, up to `max` or to where
/// they stop mattering. `down(n)` is the rate from `n` to `n - 1`.
fn states(up: f64, down: impl Fn(usize) -> f64, max: usize) -> Vec<f64> {
    let mut p = vec![1.0];
    let (mut sum, mut top) = (1.0, 1.0f64);
    while p.len() <= max {
        let next = p[p.len() - 1] * up / down(p.len());
        p.push(next);
        sum += next;
        top = top.max(next);
        if top > 1e200 {
            p.iter_mut().for_each(|x| *x /= top);
            (sum, top) = (sum / top, 1.0);
        }
        if next < sum * 1e-17 && next <= p[p.len() - 2] {
            break;
        }
    }
    p.iter_mut().for_each(|x| *x /= sum);
    p
}

/// Probability that `k` departures at rate `r` take no longer than `t`, for
/// every `k` up to `n`.
fn erlang_cdfs(n: usize, r: f64, t: f64) -> Vec<f64> {
    let x = r * t;
    // Poisson probabilities computed from logarithms to avoid underflow.
    let mut log = -x;
    let mut left = 1.0;
    let mut out = Vec::with_capacity(n + 1);
    for k in 0..=n {
        out.push(left);
        left = (left - libm::exp(log)).max(0.0);
        log += if x > 0.0 { libm::log(x / (k + 1) as f64) } else { f64::NEG_INFINITY };
    }
    out
}

fn validate(r: &QueueRequest) -> Result<(), String> {
    let pos = |v: f64, n: &str| if v.is_finite() && v > 0.0 { Ok(()) } else { Err(format!("`{n}` must be a positive number")) };
    let zero = |v: f64, n: &str| if v.is_finite() && v >= 0.0 { Ok(()) } else { Err(format!("`{n}` must be zero or a positive number")) };
    pos(r.arrivals_per_hour, "arrivals_per_hour")?;
    pos(r.service_mean_sec, "service_mean_sec")?;
    zero(r.target_wait_sec, "target_wait_sec")?;
    if r.servers == 0 || r.servers > 10_000 {
        return Err("`servers` must be between 1 and 10000".into());
    }
    match r.model {
        QueueModel::MMcK if r.capacity < r.servers || r.capacity as usize > MAX_STATES => {
            return Err(format!("`capacity` must be between the number of servers and {MAX_STATES}"));
        }
        QueueModel::ErlangA => pos(r.patience_mean_sec, "patience_mean_sec")?,
        QueueModel::MG1 => {
            zero(r.service_sd_sec, "service_sd_sec")?;
            if r.servers != 1 {
                return Err("M/G/1 has a single server".into());
            }
        }
        _ => {}
    }
    if r.target_level_pct.is_some_and(|p| !(p > 0.0 && p < 100.0)) {
        return Err("`target_level_pct` must be between 0 and 100".into());
    }
    Ok(())
}

fn solve(r: &QueueRequest) -> QueueReport {
    let (lambda, mu, c) = (r.arrivals_per_hour / HOUR, 1.0 / r.service_mean_sec, f64::from(r.servers));
    let (a, rho, s, t) = (lambda / mu, lambda / mu / c, r.servers as usize, r.target_wait_sec);
    let unlimited = matches!(r.model, QueueModel::MMc | QueueModel::MG1);
    if unlimited && rho >= 1.0 {
        return QueueReport { rho, utilization: 1.0, throughput_per_hour: c * mu * HOUR, ..Default::default() };
    }
    let mut out = QueueReport { rho, stable: true, ..Default::default() };
    // Share lost and mean line.
    let (lost, line);
    let mut served_wait = None;
    match r.model {
        QueueModel::MMc => {
            let wait = erlang_c(a, r.servers);
            (lost, line) = (0.0, wait * rho / (1.0 - rho));
            out.wait_probability = wait;
            out.level_pct = Some(100.0 * (1.0 - wait * libm::exp(-(c * mu - lambda) * t)));
            out.states = states(lambda, |n| mu * n.min(s) as f64, SHOWN.max(s) + 2 * SHOWN);
            // The chain above is cut: scale it with the exact idle probability.
            let tail: f64 = out.states.last().copied().unwrap_or(0.0) * rho / (1.0 - rho);
            out.states.iter_mut().for_each(|p| *p /= 1.0 + tail);
        }
        QueueModel::MG1 => {
            let scv = (r.service_sd_sec * mu).powi(2);
            (lost, line) = (0.0, rho * rho * (1.0 + scv) / (2.0 * (1.0 - rho)));
            out.wait_probability = rho;
        }
        QueueModel::ErlangB => {
            (lost, line) = (erlang_b(a, r.servers), 0.0);
            out.level_pct = Some(100.0 * (1.0 - lost));
            out.states = states(lambda, |n| mu * n as f64, s);
        }
        QueueModel::MMcK => {
            let k = r.capacity as usize;
            let mut p = states(lambda, |n| mu * n.min(s) as f64, k);
            p.resize(k + 1, 0.0);
            lost = p[k];
            line = p.iter().enumerate().skip(s).map(|(n, p)| (n - s) as f64 * p).sum();
            let quick = erlang_cdfs(k - s, c * mu, t);
            let served = |n: usize| if n < s { 1.0 } else { quick[n - s + 1] };
            out.wait_probability = p[s..k].iter().sum::<f64>() / (1.0 - lost).max(1e-300);
            out.level_pct = Some(100.0 * (0..k).map(|n| p[n] * served(n)).sum::<f64>());
            out.states = p;
        }
        QueueModel::ErlangA => {
            let theta = 1.0 / r.patience_mean_sec;
            let p = states(lambda, |n| mu * n.min(s) as f64 + theta * n.saturating_sub(s) as f64, MAX_STATES);
            line = p.iter().enumerate().skip(s).map(|(n, p)| (n - s) as f64 * p).sum::<f64>();
            lost = theta * line / lambda;
            out.wait_probability = p.iter().skip(s).sum();
            let busy = p.get(s - 1).copied().unwrap_or(0.0);
            // Density of the wait of those who are served, from the one of the
            // offered wait (Baccelli and Hebuterne).
            let served = |x: f64| lambda * busy * libm::exp(lambda * -libm::expm1(-theta * x) / theta - (c * mu + theta) * x);
            let at_once: f64 = p.iter().take(s).sum();
            out.level_pct = Some(100.0 * (at_once + integral(served, t)).min(1.0));
            let total = |x: f64| x * served(x);
            // The integral stops where nothing is left, past the maximum.
            let mut end = (libm::log(rho) / theta).max(0.0) + 1.0 / (c * mu + theta);
            let mut top = total(end);
            while total(end) > top * 1e-14 {
                end *= 1.5;
                top = top.max(total(end));
            }
            served_wait = Some(integral(total, end) / (1.0 - lost));
            out.states = p;
        }
    }
    out.throughput_per_hour = lambda * (1.0 - lost) * HOUR;
    out.utilization = a * (1.0 - lost) / c;
    out.lost_pct = 100.0 * lost;
    out.queue_mean = line;
    out.system_mean = line + a * (1.0 - lost);
    // Little's law. With impatience, the line also holds those who give up.
    out.wait_mean_sec = served_wait.unwrap_or(line / (lambda * (1.0 - lost)));
    out.lead_mean_sec = out.wait_mean_sec + r.service_mean_sec;
    out.states.truncate(SHOWN);
    out
}

/// Simpson's rule between zero and `t`.
fn integral(f: impl Fn(f64) -> f64, t: f64) -> f64 {
    const N: usize = 10_000;
    let h = t / N as f64;
    let inner: f64 = (1..N).map(|i| f(i as f64 * h) * if i % 2 == 1 { 4.0 } else { 2.0 }).sum();
    h / 3.0 * (f(0.0) + inner + f(t))
}

/// Solves a station.
pub fn analyze(r: &QueueRequest) -> Result<QueueReport, String> {
    validate(r)?;
    let mut out = solve(r);
    let Some(target) = r.target_level_pct.filter(|_| r.model != QueueModel::MG1) else { return Ok(out) };
    let level = |servers: u32| {
        // The places to wait stay the same.
        let capacity = r.capacity - r.servers.min(r.capacity) + servers;
        solve(&QueueRequest { servers, capacity, ..r.clone() }).level_pct.unwrap_or(0.0)
    };
    let mut hi = 1u32;
    while hi < 20_000 && level(hi) < target {
        hi *= 2;
    }
    if level(hi) < target {
        return Ok(out);
    }
    let mut lo = hi / 2;
    while hi - lo > 1 {
        let mid = lo + (hi - lo) / 2;
        if level(mid) >= target { hi = mid } else { lo = mid }
    }
    out.servers_needed = Some(hi);
    Ok(out)
}

/// Why a scenario cannot be compared with the theory.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum Obstacle {
    /// It is not one source, at most one queue, one station and exits.
    Shape,
    /// Arrivals are not Poisson at a constant rate, one by one.
    Arrivals,
    /// The queue order depends on the service time.
    Discipline,
    /// Service times are not exponential and there are several servers, a
    /// limited room or impatience.
    Service,
    /// Shifts, setups, breakdowns, shared resources or interruptions.
    Station,
    /// Patience is not exponential.
    Patience,
    /// Limited room and impatience at once.
    Mixed,
    /// The calendar changes the demand.
    Calendar,
}

/// Station of a scenario described as a queueing model.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Recognized {
    pub request: QueueRequest,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub queue_id: Option<String>,
    pub station_id: String,
}

/// Finds the queueing model equivalent to a scenario, if there is one.
pub fn recognize(sc: &Scenario, calendar: &Calendar) -> Result<Recognized, Vec<Obstacle>> {
    let one = |f: fn(&NodeKind) -> bool| {
        let mut all = sc.nodes.iter().filter(|n| f(&n.kind));
        all.next().filter(|_| all.next().is_none())
    };
    let source = one(|k| matches!(k, NodeKind::Source(_)));
    let station = one(|k| matches!(k, NodeKind::Server(_)));
    let queue = one(|k| matches!(k, NodeKind::Queue(_)));
    let known = sc.nodes.iter().all(|n| matches!(n.kind, NodeKind::Source(_) | NodeKind::Server(_) | NodeKind::Queue(_) | NodeKind::Sink(_)));
    let (Some(source), Some(station), true) = (source, station, known) else { return Err(vec![Obstacle::Shape]) };
    let next = |id: &str| sc.edges.iter().filter(|e| e.from == id).map(|e| e.to.as_str()).collect::<Vec<_>>();
    let to_sink = |id: &str| next(id).iter().all(|t| sc.node(t).is_some_and(|n| matches!(n.kind, NodeKind::Sink(_))));
    let line = match queue {
        Some(q) => next(&source.id) == [q.id.as_str()] && next(&q.id) == [station.id.as_str()],
        None => !sc.nodes.iter().any(|n| matches!(n.kind, NodeKind::Queue(_))) && next(&source.id) == [station.id.as_str()],
    };
    let (NodeKind::Source(src), NodeKind::Server(srv)) = (&source.kind, &station.kind) else { return Err(vec![Obstacle::Shape]) };
    if !line || !to_sink(&station.id) {
        return Err(vec![Obstacle::Shape]);
    }
    let mut why = Vec::new();
    let rate = match &src.arrivals {
        ArrivalProcess::Poisson { rate_per_hour } => Some(*rate_per_hour),
        ArrivalProcess::Interarrival { distribution: Distribution::Exponential { mean } } if *mean > 0.0 => Some(HOUR / mean),
        _ => None,
    };
    let rate = rate.filter(|_| src.batch_size == 1 && src.max_entities.is_none());
    if rate.is_none() {
        why.push(Obstacle::Arrivals);
    }
    if calendar.enabled && calendar.start_date.is_some() && !(calendar.special_days.is_empty() && calendar.monthly.is_empty()) {
        why.push(Obstacle::Calendar);
    }
    let one_time = srv.service_overrides.iter().all(|o| src.classes.iter().all(|c| c.category != o.category));
    if srv.schedule_id.is_some() || srv.setup.is_some() || srv.failures.is_some() || !srv.resources.is_empty() || srv.priority_preemption || !one_time {
        why.push(Obstacle::Station);
    }
    let q = queue.and_then(|q| if let NodeKind::Queue(c) = &q.kind { Some(c) } else { None });
    if q.is_some_and(|q| q.discipline == Discipline::Spt) {
        why.push(Obstacle::Discipline);
    }
    // Whoever does not fit has to leave; waiting outside is still waiting.
    let limited = q.and_then(|q| q.capacity.filter(|_| q.full_policy == FullPolicy::Balking));
    let patience = q.and_then(|q| q.reneging.as_ref()).map(|r| &r.patience);
    if q.is_some_and(|q| q.divert_to.is_some() || q.reneging.as_ref().is_some_and(|r| r.divert_to.is_some())) {
        why.push(Obstacle::Shape);
    }
    if limited.is_some() && patience.is_some() {
        why.push(Obstacle::Mixed);
    }
    let patience_mean = match patience {
        Some(Distribution::Exponential { mean }) => Some(*mean),
        Some(_) => {
            why.push(Obstacle::Patience);
            None
        }
        None => None,
    };
    let memoryless = matches!(srv.service, Distribution::Exponential { .. });
    // The losses of a station without queue depend only on the mean service.
    let single = srv.capacity == 1 && q.is_some() && limited.is_none() && patience.is_none();
    if !memoryless && q.is_some() && !single {
        why.push(Obstacle::Service);
    }
    let Some(rate) = rate.filter(|_| why.is_empty() && check(&srv.service).is_ok()) else { return Err(why) };
    let service = Dist::compile(&srv.service);
    let model = match () {
        () if q.is_none() => QueueModel::ErlangB,
        () if limited.is_some() => QueueModel::MMcK,
        () if patience_mean.is_some() => QueueModel::ErlangA,
        () if !memoryless => QueueModel::MG1,
        () => QueueModel::MMc,
    };
    let request = QueueRequest {
        model,
        arrivals_per_hour: rate,
        service_mean_sec: service.mean(),
        service_sd_sec: service.std_dev(),
        servers: srv.capacity,
        capacity: srv.capacity + limited.unwrap_or(0),
        patience_mean_sec: patience_mean.unwrap_or(600.0),
        ..Default::default()
    };
    Ok(Recognized { request, queue_id: queue.map(|q| q.id.clone()), station_id: station.id.clone() })
}

/// One measure according to the theory and to the simulation.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Contrast {
    /// `utilization`, `queue_mean`, `wait_mean_sec`, `system_mean`,
    /// `lost_pct` or `throughput_per_hour`.
    pub metric: String,
    pub theory: f64,
    pub simulated: Estimate,
    /// The theoretical value lies inside the confidence interval.
    pub agrees: bool,
}

/// Compares the theory with the outcome of a simulation of the same scenario.
pub fn contrast(found: &Recognized, r: &MonteCarloResult) -> Result<Vec<Contrast>, String> {
    let theory = analyze(&found.request)?;
    if !theory.stable {
        return Ok(Vec::new());
    }
    let node = |id: &str| r.nodes.iter().find(|n| n.node_id == id);
    let mut out = Vec::new();
    let mut add = |metric: &str, theory: f64, simulated: Option<Estimate>| {
        let Some(simulated) = simulated.filter(|e| e.n > 1) else { return };
        // Rounding matters when every replication gives the same value.
        let slack = 1e-9 * theory.abs().max(1.0);
        let agrees = simulated.ci_low - slack <= theory && theory <= simulated.ci_high + slack;
        out.push(Contrast { metric: metric.into(), theory, simulated, agrees });
    };
    add("utilization", theory.utilization, node(&found.station_id).map(|n| n.utilization));
    if let Some(q) = found.queue_id.as_deref().and_then(node) {
        add("queue_mean", theory.queue_mean, Some(q.waiting));
        add("wait_mean_sec", theory.wait_mean_sec, Some(q.wait_sec));
    }
    add("system_mean", theory.system_mean, r.kpis.get("wip_mean").copied());
    if theory.lost_pct > 0.0 {
        add("lost_pct", theory.lost_pct, r.kpis.get("abandon_pct").copied());
    }
    add("throughput_per_hour", theory.throughput_per_hour, r.kpis.get("throughput_per_hour").copied());
    Ok(out)
}
