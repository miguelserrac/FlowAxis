//! Cost-versus-waiting optimiser: greedy marginal allocation, local search and
//! Pareto frontier, always evaluated on common random numbers.

use crate::compile::CompiledModel;
use crate::edit::{capacity_of, set_capacity};
use crate::model::*;
use crate::monte_carlo::{check_config, run_replicas, Control, KPIS};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, HashMap};

/// Integer decision variable: channels of a station, units of a pool or places
/// of a queue. For nodes with a weekly schedule it is the peak capacity, and
/// the whole profile is scaled with it.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Variable {
    pub node_id: String,
    pub min: u32,
    pub max: u32,
}

/// Limit that a configuration has to respect.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(default)]
pub struct Constraint {
    /// A system indicator or, with a block, `utilization`, `waiting` (mean
    /// length of the line) or `wait_sec`.
    pub metric: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub node_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub min: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub max: Option<f64>,
}

/// Measures of one block that can be limited.
pub const NODE_METRICS: [&str; 3] = ["utilization", "waiting", "wait_sec"];

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct OptimizeRequest {
    pub variables: Vec<Variable>,
    /// Maximum operating cost per hour.
    #[serde(default)]
    pub max_budget: Option<f64>,
    /// Lead-time target in seconds applied to every sink during the search.
    #[serde(default)]
    pub target_sla_sec: Option<f64>,
    /// Minimum percentage of entities inside the target. Default 95.
    #[serde(default)]
    pub min_sla_pct: Option<f64>,
    /// More limits, all of which must hold.
    #[serde(default)]
    pub constraints: Vec<Constraint>,
    pub run: RunConfig,
    /// Upper bound of configurations to simulate. Default 250.
    #[serde(default)]
    pub max_evaluations: Option<u32>,
}

/// One evaluated configuration.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Candidate {
    /// Capacity by node identifier.
    pub values: BTreeMap<String, u32>,
    pub cost_per_hour: f64,
    pub total_cost_per_hour: f64,
    pub wait_mean: f64,
    pub wait_p95: f64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub out_of_sla_pct: Option<f64>,
    pub abandon_pct: f64,
    pub throughput_per_hour: f64,
    /// Not dominated in cost and P95 wait.
    pub pareto_wait: bool,
    /// Not dominated in cost and percentage outside the SLA.
    pub pareto_sla: bool,
    /// Meets every restriction and all its replications could finish.
    pub feasible: bool,
    /// Value of each constraint, in the order of the request.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub measures: Vec<Option<f64>>,
    /// Sum of the relative distances to the limits that are not met.
    #[serde(default)]
    pub violation: f64,
    /// Replications stopped by a circular wait or by unlimited growth.
    #[serde(default)]
    pub failed_replications: u32,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct OptimizeResult {
    pub scenario_id: String,
    /// Every evaluated configuration, by increasing cost.
    pub candidates: Vec<Candidate>,
    /// Index of the current configuration of the scenario, if inside the ranges.
    pub current: Option<usize>,
    /// Index of the suggested configuration.
    pub recommended: Option<usize>,
    /// True when the scenario has no operating costs and capacity units were
    /// counted instead.
    pub cost_is_capacity: bool,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub constraints: Vec<Constraint>,
    pub evaluations: u32,
    pub elapsed_ms: u64,
}

struct Search<'a> {
    base: Scenario,
    calendar: &'a Calendar,
    req: &'a OptimizeRequest,
    /// Configuration of the runs, with the warm-up already chosen.
    run: RunConfig,
    ctl: &'a Control,
    seen: HashMap<Vec<u32>, Candidate>,
    limit: usize,
    cost_is_capacity: bool,
    sla_bound: bool,
    /// Variables that are places of a queue, free of cost.
    places: Vec<bool>,
}

fn kpi_index(name: &str) -> usize {
    KPIS.iter().position(|k| *k == name).unwrap_or(0)
}

impl Search<'_> {
    fn exhausted(&self) -> bool {
        self.seen.len() >= self.limit
    }

    fn eval(&mut self, v: &[u32]) -> Result<Candidate, String> {
        if let Some(c) = self.seen.get(v) {
            return Ok(c.clone());
        }
        let mut sc = self.base.clone();
        for (var, x) in self.req.variables.iter().zip(v) {
            set_capacity(&mut sc, &var.node_id, *x)?;
        }
        let m = CompiledModel::new(&sc, self.calendar)?;
        let reps = run_replicas(&m, &self.run, self.ctl)?;
        let mean = |k: &str| {
            let i = kpi_index(k);
            let (mut s, mut n) = (0.0, 0u32);
            for r in reps.iter().filter(|r| r.kpis[i].is_finite()) {
                s += r.kpis[i];
                n += 1;
            }
            (n > 0).then(|| s / f64::from(n))
        };
        // The places of a queue are not staff nor equipment.
        let units: f64 = self
            .req
            .variables
            .iter()
            .zip(v)
            .filter(|(var, _)| !matches!(sc.node(&var.node_id).map(|n| &n.kind), Some(NodeKind::Queue(_))))
            .map(|(_, x)| f64::from(*x))
            .sum();
        let operating = mean("operating_cost_per_hour").unwrap_or(0.0);
        let cost = if self.cost_is_capacity { units } else { operating };
        let out = mean("out_of_sla_pct");
        let failed = reps.iter().filter(|r| r.unstable || r.deadlock.is_some()).count() as u32;
        let measures: Vec<Option<f64>> = self
            .req
            .constraints
            .iter()
            .map(|c| match &c.node_id {
                None => mean(&c.metric),
                Some(id) => {
                    let i = sc.nodes.iter().position(|n| n.id == *id)?;
                    let which = NODE_METRICS.iter().position(|m| *m == c.metric)?;
                    Some(reps.iter().map(|r| r.node_metric(i, which)).sum::<f64>() / reps.len() as f64)
                }
            })
            .collect();
        // Relative distance beyond a limit.
        let beyond = |over: f64, limit: f64| if over > 1e-9 { (over / limit.abs().max(1e-3)).min(100.0) } else { 0.0 };
        let mut violation = f64::from(failed) * 10.0;
        if self.sla_bound {
            let least = self.req.min_sla_pct.unwrap_or(95.0);
            violation += out.map_or(100.0, |o| beyond(least - (100.0 - o), least));
        }
        for (c, v) in self.req.constraints.iter().zip(&measures) {
            // Without entities to measure, nobody waited.
            let v = v.unwrap_or(0.0);
            violation += c.min.map_or(0.0, |m| beyond(m - v, m)) + c.max.map_or(0.0, |m| beyond(v - m, m));
        }
        let feasible = violation == 0.0 && self.req.max_budget.is_none_or(|b| cost <= b + 1e-9);
        let c = Candidate {
            values: self.req.variables.iter().zip(v).map(|(a, x)| (a.node_id.clone(), *x)).collect(),
            cost_per_hour: cost,
            total_cost_per_hour: mean("total_cost_per_hour").unwrap_or(0.0),
            // A network that stops, or that completes nothing, does not work.
            wait_mean: mean("wait_mean").filter(|_| failed == 0).unwrap_or(self.req.run.horizon_sec),
            wait_p95: mean("wait_p95").filter(|_| failed == 0).unwrap_or(self.req.run.horizon_sec),
            out_of_sla_pct: out.map(|o| if failed == 0 { o } else { 100.0 }),
            abandon_pct: mean("abandon_pct").unwrap_or(0.0),
            throughput_per_hour: mean("throughput_per_hour").unwrap_or(0.0),
            pareto_wait: false,
            pareto_sla: false,
            feasible,
            measures,
            violation,
            failed_replications: failed,
        };
        self.seen.insert(v.to_vec(), c.clone());
        Ok(c)
    }

    /// Every combination: small spaces get the exact frontier.
    fn exhaustive(&mut self) -> Result<(), String> {
        let vars = &self.req.variables;
        let mut at: Vec<u32> = vars.iter().map(|v| v.min).collect();
        loop {
            self.eval(&at)?;
            let Some(i) = (0..vars.len()).find(|i| at[*i] < vars[*i].max) else { return Ok(()) };
            at[i] += 1;
            for (x, v) in at[..i].iter_mut().zip(vars) {
                *x = v.min;
            }
        }
    }

    /// Large spaces: greedy growth for each objective and a local search.
    fn heuristic(&mut self) -> Result<(), String> {
        self.greedy(|c| c.wait_p95)?;
        if self.seen.values().any(|c| c.out_of_sla_pct.is_some()) {
            self.greedy(sla_metric)?;
        }
        if !self.req.constraints.is_empty() {
            self.greedy(|c| c.violation)?;
        }
        self.local_search()
    }

    /// Adds, one unit at a time, the capacity with the best improvement per
    /// extra unit of cost.
    fn greedy(&mut self, metric: fn(&Candidate) -> f64) -> Result<(), String> {
        let vars = &self.req.variables;
        let mut at: Vec<u32> = vars.iter().map(|v| v.min).collect();
        let mut here = self.eval(&at)?;
        while !self.exhausted() {
            let mut best: Option<(f64, Vec<u32>, Candidate)> = None;
            for i in 0..vars.len() {
                if at[i] >= vars[i].max {
                    continue;
                }
                let mut next = at.clone();
                next[i] += 1;
                let c = self.eval(&next)?;
                let extra = (c.cost_per_hour - here.cost_per_hour).max(1e-6);
                let gain = (metric(&here) - metric(&c)) / extra;
                if best.as_ref().is_none_or(|b| gain > b.0) {
                    best = Some((gain, next, c));
                }
            }
            let Some((_, next, c)) = best else { break };
            // Spending more only makes sense while it can still be paid for.
            if self.req.max_budget.is_some_and(|b| c.cost_per_hour > b * 1.15) {
                break;
            }
            (at, here) = (next, c);
            if metric(&here) <= 0.0 {
                break;
            }
        }
        Ok(())
    }

    /// Explores unit moves and swaps around the current frontier.
    fn local_search(&mut self) -> Result<(), String> {
        let n = self.req.variables.len();
        let mut visited: Vec<Vec<u32>> = Vec::new();
        for _ in 0..6 {
            let front: Vec<Vec<u32>> = {
                let all: Vec<(&Vec<u32>, &Candidate)> = self.seen.iter().collect();
                let mut f: Vec<Vec<u32>> = all
                    .iter()
                    .filter(|(k, c)| {
                        !visited.contains(k)
                            && (!all.iter().any(|(_, o)| dominates(o, c, |x| x.wait_p95))
                                || !all.iter().any(|(_, o)| dominates(o, c, sla_metric))
                                || (!self.req.constraints.is_empty() && !all.iter().any(|(_, o)| dominates(o, c, |x| x.violation))))
                    })
                    .map(|(k, _)| (*k).clone())
                    .collect();
                f.sort();
                f
            };
            if front.is_empty() {
                break;
            }
            for p in front {
                visited.push(p.clone());
                let mut moves: Vec<Vec<u32>> = Vec::new();
                for i in 0..n {
                    if p[i] > self.req.variables[i].min {
                        let mut down = p.clone();
                        down[i] -= 1;
                        for j in (0..n).filter(|j| *j != i) {
                            if down[j] < self.req.variables[j].max {
                                let mut swap = down.clone();
                                swap[j] += 1;
                                moves.push(swap);
                            }
                        }
                        moves.push(down);
                    }
                    if p[i] < self.req.variables[i].max && self.places[i] {
                        let mut up = p.clone();
                        up[i] += 1;
                        moves.push(up);
                    }
                }
                for mv in moves {
                    if self.exhausted() {
                        return Ok(());
                    }
                    self.eval(&mv)?;
                }
            }
        }
        Ok(())
    }
}

fn sla_metric(c: &Candidate) -> f64 {
    c.out_of_sla_pct.unwrap_or(100.0)
}

/// `a` is at least as good as `b` in both objectives and better in one.
fn dominates(a: &Candidate, b: &Candidate, metric: fn(&Candidate) -> f64) -> bool {
    let (ca, cb, ma, mb) = (a.cost_per_hour, b.cost_per_hour, metric(a), metric(b));
    ca <= cb && ma <= mb && (ca < cb || ma < mb)
}

pub fn optimize(sc: &Scenario, calendar: &Calendar, req: &OptimizeRequest, ctl: &Control) -> Result<OptimizeResult, String> {
    let t0 = std::time::Instant::now();
    check_config(&req.run)?;
    if req.variables.is_empty() || req.variables.len() > 12 {
        return Err("select between 1 and 12 variables".into());
    }
    for (i, v) in req.variables.iter().enumerate() {
        let kind = sc.node(&v.node_id).map(|n| &n.kind);
        if !matches!(kind, Some(NodeKind::Server(_) | NodeKind::ResourcePool(_) | NodeKind::Queue(_))) {
            return Err(format!("`{}` is not a station, a resource pool or a queue", v.node_id));
        }
        if v.min == 0 || v.min > v.max || v.max > MAX_CHANNELS {
            return Err(format!("invalid range for `{}`", v.node_id));
        }
        if req.variables[..i].iter().any(|o| o.node_id == v.node_id) {
            return Err(format!("`{}` is repeated", v.node_id));
        }
    }
    if req.constraints.len() > 12 {
        return Err("at most 12 constraints".into());
    }
    for c in &req.constraints {
        let known = match &c.node_id {
            Some(id) if sc.node(id).is_none() => return Err(format!("`{id}` does not exist")),
            Some(_) => NODE_METRICS.contains(&c.metric.as_str()),
            None => KPIS.contains(&c.metric.as_str()),
        };
        if !known {
            return Err(format!("`{}` cannot be limited", c.metric));
        }
        if c.min.is_none() && c.max.is_none() || [c.min, c.max].iter().flatten().any(|v| !v.is_finite()) {
            return Err(format!("the limit of `{}` needs a number", c.metric));
        }
    }
    let mut base = sc.clone();
    base.last_result = None;
    if let Some(t) = req.target_sla_sec {
        if !(t.is_finite() && t > 0.0) {
            return Err("`target_sla_sec` must be positive".into());
        }
        for n in &mut base.nodes {
            if let NodeKind::Sink(s) = &mut n.kind {
                if s.counts_as_completed {
                    s.sla_target_sec = Some(t);
                }
            }
        }
    }
    let has_cost = req.variables.iter().any(|v| {
        sc.node(&v.node_id).is_some_and(|n| n.cost.fixed_per_hour + n.cost.idle_per_hour + n.cost.active_per_hour > 0.0)
    });
    // The service level binds when asked for and there is a target to measure.
    let sla_bound = (req.target_sla_sec.is_some() || req.min_sla_pct.is_some())
        && base.nodes.iter().any(|n| matches!(&n.kind, NodeKind::Sink(s) if s.sla_target_sec.is_some()));
    let limit = req.max_evaluations.unwrap_or(250).clamp(1, 5_000) as usize;
    ctl.expect(u64::from(req.run.replications) * limit as u64);
    let (run, _) = crate::warmup::resolve([sc], calendar, &req.run, ctl)?;
    let places = req.variables.iter().map(|v| matches!(sc.node(&v.node_id).map(|n| &n.kind), Some(NodeKind::Queue(_)))).collect();
    let mut s = Search { base, calendar, req, run, ctl, seen: HashMap::new(), limit, cost_is_capacity: !has_cost, sla_bound, places };

    // An unlimited queue is outside any range.
    let current: Vec<u32> = req.variables.iter().map(|v| capacity_of(sc, &v.node_id).unwrap_or(0)).collect();
    if current.iter().zip(&req.variables).all(|(c, v)| (v.min..=v.max).contains(c)) {
        s.eval(&current)?;
    }
    let combinations = req.variables.iter().fold(1u64, |n, v| n.saturating_mul(u64::from(v.max - v.min) + 1));
    if combinations <= limit as u64 {
        s.exhaustive()?;
    } else {
        s.heuristic()?;
    }
    let mut all: Vec<(Vec<u32>, Candidate)> = s.seen.into_iter().collect();
    all.sort_by(|a, b| a.1.cost_per_hour.total_cmp(&b.1.cost_per_hour).then(a.1.wait_p95.total_cmp(&b.1.wait_p95)).then(a.0.cmp(&b.0)));
    let snapshot: Vec<Candidate> = all.iter().map(|a| a.1.clone()).collect();
    for (_, c) in &mut all {
        if c.failed_replications > 0 {
            continue;
        }
        c.pareto_wait = !snapshot.iter().any(|o| dominates(o, c, |x| x.wait_p95));
        c.pareto_sla = c.out_of_sla_pct.is_some() && !snapshot.iter().any(|o| dominates(o, c, sla_metric));
    }
    let current = all.iter().position(|a| a.0 == current);
    let candidates: Vec<Candidate> = all.into_iter().map(|a| a.1).collect();
    Ok(OptimizeResult {
        scenario_id: sc.id.clone(),
        recommended: recommend(&candidates, req, sla_bound || !req.constraints.is_empty()),
        current,
        cost_is_capacity: !has_cost,
        constraints: req.constraints.clone(),
        evaluations: candidates.len() as u32,
        candidates,
        elapsed_ms: t0.elapsed().as_millis() as u64,
    })
}

/// With targets to meet, the cheapest feasible option; with only a budget, the
/// shortest wait it can buy; otherwise, the knee of the frontier.
fn recommend(c: &[Candidate], req: &OptimizeRequest, bound: bool) -> Option<usize> {
    let feasible = || c.iter().enumerate().filter(|(_, x)| x.feasible);
    if bound {
        return feasible()
            .min_by(|a, b| a.1.cost_per_hour.total_cmp(&b.1.cost_per_hour).then(a.1.wait_p95.total_cmp(&b.1.wait_p95)))
            .map(|x| x.0);
    }
    if req.max_budget.is_some() {
        return feasible().min_by(|a, b| a.1.wait_p95.total_cmp(&b.1.wait_p95)).map(|x| x.0);
    }
    let front: Vec<(usize, &Candidate)> = c.iter().enumerate().filter(|(_, x)| x.pareto_wait).collect();
    let (first, last) = (front.first()?.1, front.last()?.1);
    let dc = (last.cost_per_hour - first.cost_per_hour).max(1e-9);
    let dw = (first.wait_p95 - last.wait_p95).max(1e-9);
    front
        .iter()
        .min_by(|a, b| {
            let d = |x: &Candidate| {
                let u = (x.cost_per_hour - first.cost_per_hour) / dc;
                let v = (x.wait_p95 - last.wait_p95) / dw;
                u.hypot(v)
            };
            d(a.1).total_cmp(&d(b.1))
        })
        .map(|x| x.0)
}
