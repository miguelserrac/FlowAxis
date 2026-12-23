//! Staffing by time slots: how many channels or units each part of the week
//! needs so that enough people wait no longer than a target.
//!
//! A pilot run with unlimited capacity measures the load that every hour would
//! bring, including the work that spills over from the previous ones. The
//! Erlang C formula turns it into a first proposal, and simulations of the real
//! model correct it where it falls short or is more than enough.

use crate::compile::{CKind, CompiledModel};
use crate::edit::fresh_id;
use crate::engine::{Engine, EngineOptions, Watch, C};
use crate::model::*;
use crate::monte_carlo::{check_config, parallel, system_kpis, Control, KPIS};
use crate::queueing::erlang_c;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use std::sync::Arc;

/// Simulations used to correct the proposal, and to trim it afterwards.
const CORRECTIONS: u32 = 10;
const TRIMS: u32 = 4;
/// Waits observed in a slot before drawing conclusions about it.
const ENOUGH: u32 = 20;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(default, deny_unknown_fields)]
pub struct SizingRequest {
    /// Station or resource pool.
    pub node_id: String,
    /// Wait that should not be exceeded, in seconds.
    pub target_wait_sec: f64,
    /// Percentage of entities that must meet it in every slot.
    pub target_level_pct: f64,
    /// Hours of each slot; the capacity only changes between slots.
    pub block_hours: u32,
    /// Units while open, even without work.
    pub min_units: u32,
    pub max_units: u32,
    /// Keeps closed the hours in which the current schedule is at zero.
    pub keep_closed: bool,
    pub run: RunConfig,
}

impl Default for SizingRequest {
    fn default() -> Self {
        Self {
            node_id: String::new(),
            target_wait_sec: 300.0,
            target_level_pct: 90.0,
            block_hours: 1,
            min_units: 1,
            max_units: 50,
            keep_closed: true,
            run: RunConfig::default(),
        }
    }
}

/// Service measured in a simulation of the week.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Service {
    /// Percentage served within the target in each hour; absent without waits.
    pub level_pct: Vec<Option<f64>>,
    /// Percentage in the whole week.
    pub overall_pct: f64,
    pub wait_mean_sec: f64,
    /// Open unit-hours per week.
    pub unit_hours: f64,
    pub operating_cost_per_hour: f64,
    pub failed_replications: u32,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct SizingResult {
    pub scenario_id: String,
    pub request: SizingRequest,
    /// Proposed units by hour of the week.
    pub units: Vec<u32>,
    pub previous: Vec<u32>,
    /// Arrivals per hour, and units that they would keep busy.
    pub demand: Vec<f64>,
    pub load: Vec<f64>,
    pub before: Service,
    pub after: Service,
    /// Hours of the week that still miss the target.
    pub short: Vec<u32>,
    pub simulations: u32,
    pub elapsed_ms: u64,
}

/// Outcome of simulating the week, by hour.
struct Week {
    arrivals: Vec<f64>,
    busy: Vec<f64>,
    within: Vec<u32>,
    total: Vec<u32>,
    wait_sum: f64,
    cost: f64,
    failed: u32,
}

impl Week {
    fn level(&self, slots: impl Iterator<Item = usize>) -> Option<f64> {
        let (ok, all) = slots.fold((0u64, 0u64), |a, h| (a.0 + u64::from(self.within[h]), a.1 + u64::from(self.total[h])));
        (all > 0).then(|| 100.0 * ok as f64 / all as f64)
    }
    fn service(&self, units: &[u32]) -> Service {
        let all: u32 = self.total.iter().sum();
        Service {
            level_pct: (0..SLOTS).map(|h| self.level(h..h + 1)).collect(),
            overall_pct: self.level(0..SLOTS).unwrap_or(100.0),
            wait_mean_sec: self.wait_sum / f64::from(all.max(1)),
            unit_hours: units.iter().map(|u| f64::from(*u)).sum(),
            operating_cost_per_hour: self.cost,
            failed_replications: self.failed,
        }
    }
}

struct Bench<'a> {
    calendar: Calendar,
    run: RunConfig,
    target_sec: f64,
    /// Blocks whose waits count for the target.
    watched: Vec<String>,
    node: usize,
    ctl: &'a Control,
    simulations: u32,
}

impl Bench<'_> {
    fn simulate(&mut self, sc: &Scenario) -> Result<Week, String> {
        self.simulations += 1;
        let m = CompiledModel::new(sc, &self.calendar)?;
        let watched: Vec<u32> = (0..sc.nodes.len()).filter(|i| self.watched.contains(&sc.nodes[*i].id)).map(|i| i as u32).collect();
        let start = m.clock.next_hour(self.run.warmup_sec.max(1.0) - 1.0, 1);
        let hours = (self.run.horizon_sec / HOUR) as usize;
        let node = self.node;
        let cost = KPIS.iter().position(|k| *k == "operating_cost_per_hour").unwrap_or(0);
        let ctl = self.ctl;
        let runs = parallel(self.run.max_threads, 0..self.run.replications, |replica| {
            let options = EngineOptions {
                seed: self.run.seed,
                replica,
                warmup_sec: start,
                watch: Some(Watch::new(watched.clone(), self.target_sec)),
                ..Default::default()
            };
            let mut e = Engine::new(Arc::new(m.clone()), &options);
            e.run_until(start);
            let read = |e: &mut Engine| {
                e.sync();
                let a = &e.acc[node];
                (a.arrivals as f64, a.area(C::Busy) + a.area(C::Setup) + a.area(C::Blocked) + a.area(C::WaitResource))
            };
            let mut last = read(&mut e);
            let (mut arrivals, mut busy) = (vec![0.0; SLOTS], vec![0.0; SLOTS]);
            for h in 0..hours {
                if ctl.is_cancelled() {
                    return None;
                }
                let t = start + h as f64 * HOUR;
                let slot = m.clock.slot(t);
                e.run_until(t + HOUR);
                let now = read(&mut e);
                arrivals[slot] += now.0 - last.0;
                busy[slot] += (now.1 - last.1) / HOUR;
                last = now;
            }
            ctl.advance_replica();
            let kpis = system_kpis(&m, &e);
            Some((arrivals, busy, e.watch.take(), kpis[cost], e.stopped()))
        })?;
        let weeks = f64::from(self.run.replications) * hours as f64 / SLOTS as f64;
        let mut out = Week {
            arrivals: vec![0.0; SLOTS],
            busy: vec![0.0; SLOTS],
            within: vec![0; SLOTS],
            total: vec![0; SLOTS],
            wait_sum: 0.0,
            cost: 0.0,
            failed: 0,
        };
        for (arrivals, busy, watch, cost, failed) in &runs {
            for h in 0..SLOTS {
                out.arrivals[h] += arrivals[h] / weeks;
                out.busy[h] += busy[h] / weeks;
                if let Some(w) = watch {
                    out.within[h] += w.within[h];
                    out.total[h] += w.total[h];
                    out.wait_sum += w.wait_sum[h];
                }
            }
            out.cost += cost / runs.len() as f64;
            out.failed += u32::from(*failed);
        }
        Ok(out)
    }
}

/// Weekly capacity of a station or pool.
fn profile(sc: &Scenario, node_id: &str) -> Option<Vec<u32>> {
    let (capacity, schedule) = match &sc.node(node_id)?.kind {
        NodeKind::Server(c) => (c.capacity, &c.schedule_id),
        NodeKind::ResourcePool(c) => (c.capacity, &c.schedule_id),
        _ => return None,
    };
    Some(match schedule.as_deref().and_then(|s| sc.schedule(s)) {
        Some(s) => s.values.iter().map(|v| v.round().max(0.0) as u32).collect(),
        None => vec![capacity; SLOTS],
    })
}

/// Copy of a scenario whose station or pool follows a new weekly profile.
pub fn with_profile(sc: &Scenario, node_id: &str, units: &[u32], name: &str) -> Result<Scenario, String> {
    if units.len() != SLOTS {
        return Err(format!("a weekly profile has {SLOTS} values"));
    }
    let mut out = Scenario { last_result: None, result_stale: false, ..sc.clone() };
    let id = fresh_id(&out, "sched");
    let old = out.node(node_id).and_then(|n| n.kind.schedule_id()).map(str::to_string);
    match out.node_mut(node_id).map(|n| &mut n.kind) {
        Some(NodeKind::Server(ServerConfig { capacity, schedule_id, .. }) | NodeKind::ResourcePool(PoolConfig { capacity, schedule_id })) => {
            *capacity = units.iter().copied().max().unwrap_or(1).max(1);
            *schedule_id = Some(id.clone());
        }
        _ => return Err(format!("`{node_id}` is not a station or a resource pool")),
    }
    // The previous profile only stays if someone else needs it.
    if let Some(old) = old.filter(|o| !out.nodes.iter().any(|n| n.kind.schedule_id() == Some(o))) {
        out.schedules.retain(|s| s.id != old);
    }
    let values = units.iter().map(|u| f64::from(*u)).collect();
    out.schedules.push(Schedule { id, name: name.into(), kind: ScheduleKind::Capacity, values });
    Ok(out)
}

/// Share of the time in which a channel works, breakdowns included.
fn availability(sc: &Scenario, node_id: &str) -> f64 {
    let Some(NodeKind::Server(ServerConfig { failures: Some(f), .. })) = sc.node(node_id).map(|n| &n.kind) else { return 1.0 };
    let mean = |d: &Distribution| crate::dist::Dist::compile(d).mean();
    let (up, down) = (mean(&f.mtbf), mean(&f.mttr));
    if up + down > 0.0 { up / (up + down) } else { 1.0 }
}

/// Fewest units that serve the target share in time for a steady load.
fn staff(load: f64, holding_sec: f64, target_sec: f64, share: f64) -> u32 {
    let mut c = (load.floor() as u32 + 1).max(1);
    while c < 100_000 {
        let spare = f64::from(c) - load;
        let late = erlang_c(load, c) * libm::exp(-spare * target_sec / holding_sec.max(1e-9));
        if 1.0 - late >= share {
            break;
        }
        c += 1;
    }
    c
}

pub fn size(sc: &Scenario, calendar: &Calendar, req: &SizingRequest, ctl: &Control) -> Result<SizingResult, String> {
    let t0 = std::time::Instant::now();
    check_config(&req.run)?;
    let previous = profile(sc, &req.node_id).ok_or_else(|| format!("`{}` is not a station or a resource pool", req.node_id))?;
    if !(req.target_wait_sec.is_finite() && req.target_wait_sec >= 0.0) {
        return Err("`target_wait_sec` must be zero or a positive number".into());
    }
    if !(req.target_level_pct > 0.0 && req.target_level_pct < 100.0) {
        return Err("`target_level_pct` must be between 0 and 100".into());
    }
    if ![1, 2, 3, 4, 6, 8, 12, 24].contains(&req.block_hours) {
        return Err("`block_hours` must divide the day: 1, 2, 3, 4, 6, 8, 12 or 24".into());
    }
    if req.max_units == 0 || req.min_units > req.max_units || req.max_units > MAX_CHANNELS {
        return Err(format!("the units must go up and stay between 0 and {MAX_CHANNELS}"));
    }
    let node = sc.nodes.iter().position(|n| n.id == req.node_id).unwrap_or(0);
    let watched = watched(sc, calendar, node)?;
    if watched.is_empty() {
        return Err(format!("nobody waits for `{}`: connect a queue before it", req.node_id));
    }
    // A usual week, without months or special days, observed as a whole.
    let usual = Calendar { monthly: Vec::new(), special_days: Vec::new(), ..calendar.clone() };
    let run = RunConfig {
        horizon_sec: (req.run.horizon_sec / WEEK).ceil().max(1.0) * WEEK,
        warmup_sec: req.run.warmup_sec.max(24.0 * HOUR),
        ..req.run.clone()
    };
    ctl.expect(u64::from(run.replications) * u64::from(CORRECTIONS + TRIMS + 3));
    let mut bench = Bench { calendar: usual, run, target_sec: req.target_wait_sec, watched, node, ctl, simulations: 0 };
    let now = bench.simulate(sc)?;

    // Load without limits: the capacity grows until nobody waits.
    let mut free = Scenario { last_result: None, ..sc.clone() };
    if let Some(NodeKind::Server(c)) = free.node_mut(&req.node_id).map(|n| &mut n.kind) {
        c.failures = None;
    }
    let mut pilot = None;
    for units in [60, 250, MAX_CHANNELS] {
        let w = bench.simulate(&with_profile(&free, &req.node_id, &[units; SLOTS], "")?)?;
        let enough = w.busy.iter().all(|b| *b < 0.5 * f64::from(units));
        pilot = Some(w);
        if enough {
            break;
        }
    }
    let Some(pilot) = pilot else { return Err("cancelled".into()) };

    let block = req.block_hours as usize;
    let hours = |b: usize| b * block..(b + 1) * block;
    let blocks = SLOTS / block;
    let has_schedule = sc.nodes[node].kind.schedule_id().is_some();
    let closed: Vec<bool> = (0..SLOTS).map(|h| req.keep_closed && has_schedule && previous[h] == 0).collect();
    let up = availability(sc, &req.node_id);
    // Requests of several units at once behave like fewer, larger ones.
    let bundle = f64::from(sc.nodes.iter().flat_map(|n| n.kind.needs()).filter(|r| r.options().any(|p| *p == req.node_id)).map(|r| r.units).max().unwrap_or(1).max(1));
    let (arrivals, busy): (f64, f64) = (pilot.arrivals.iter().sum(), pilot.busy.iter().sum());
    let holding = if arrivals > 0.0 { busy / bundle / arrivals * HOUR } else { HOUR };
    let share = req.target_level_pct / 100.0;
    let limit = |u: u32| u.clamp(req.min_units, req.max_units);
    let mut plan: Vec<u32> = (0..blocks)
        .map(|b| {
            let load = hours(b).map(|h| pilot.busy[h]).fold(0.0, f64::max) / bundle;
            let units = if load > 0.0 { f64::from(staff(load, holding, req.target_wait_sec, share)) * bundle / up } else { 0.0 };
            limit((units - 1e-9).ceil() as u32)
        })
        .collect();
    let spread = |plan: &[u32]| -> Vec<u32> { (0..SLOTS).map(|h| if closed[h] { 0 } else { plan[h / block] }).collect() };
    let open = |b: usize| hours(b).any(|h| !closed[h]);
    // A slot fails when its own waits do; with few of them, chance decides.
    let fails = |w: &Week, b: usize| {
        let seen: u32 = hours(b).map(|h| w.total[h]).sum();
        open(b) && seen >= ENOUGH && w.level(hours(b).filter(|h| !closed[*h])).is_some_and(|l| l < req.target_level_pct)
    };
    let mut test = |plan: &[u32]| -> Result<Week, String> { bench.simulate(&with_profile(sc, &req.node_id, &spread(plan), "")?) };

    let mut week = test(&plan)?;
    for _ in 0..CORRECTIONS {
        let low: Vec<usize> = (0..blocks).filter(|b| fails(&week, *b) && plan[*b] < req.max_units).collect();
        if low.is_empty() {
            break;
        }
        for b in low {
            // Far from the target it is worth going faster.
            let gap = req.target_level_pct - week.level(hours(b)).unwrap_or(0.0);
            let step = 1 + (f64::from(plan[b]) * gap / 400.0) as u32;
            plan[b] = limit(plan[b] + step);
        }
        week = test(&plan)?;
    }
    // Then removes what is not needed, as long as nothing gets worse.
    let failing = |w: &Week| (0..blocks).filter(|b| fails(w, *b)).count();
    let mut firm = vec![false; blocks];
    for _ in 0..TRIMS {
        let spare: Vec<usize> = (0..blocks)
            .filter(|b| !firm[*b] && open(*b) && plan[*b] > req.min_units.max(1))
            .filter(|b| week.level(hours(*b)).is_some_and(|l| l > req.target_level_pct + 0.25 * (100.0 - req.target_level_pct)))
            .collect();
        if spare.is_empty() {
            break;
        }
        let mut trial = plan.clone();
        spare.iter().for_each(|b| trial[*b] -= 1);
        let mut w = test(&trial)?;
        // The units that were needed after all come back, also those of the
        // slot before, whose line reaches the next one.
        let worse: Vec<usize> = (0..blocks).filter(|b| fails(&w, *b) && !fails(&week, *b)).collect();
        if !worse.is_empty() {
            for b in worse {
                for k in [b, (b + blocks - 1) % blocks] {
                    trial[k] = plan[k];
                    firm[k] = true;
                }
            }
            w = test(&trial)?;
        }
        if failing(&w) > failing(&week) {
            break;
        }
        (plan, week) = (trial, w);
    }
    let units = spread(&plan);
    let result = SizingResult {
        scenario_id: sc.id.clone(),
        before: now.service(&previous),
        after: week.service(&units),
        short: (0..blocks).filter(|b| fails(&week, *b)).flat_map(hours).filter(|h| !closed[*h]).map(|h| h as u32).collect(),
        units,
        previous,
        demand: pilot.arrivals,
        load: pilot.busy,
        request: req.clone(),
        simulations: bench.simulations,
        elapsed_ms: t0.elapsed().as_millis() as u64,
    };
    Ok(result)
}

/// Blocks where entities wait for a station or pool: the queues before it, the
/// blocks that take its units and the node itself.
fn watched(sc: &Scenario, calendar: &Calendar, node: usize) -> Result<Vec<String>, String> {
    let m = CompiledModel::new(sc, calendar)?;
    let queue = |i: &u32| matches!(m.nodes[*i as usize].kind, CKind::Queue(_));
    let mut out: Vec<u32> = m.feeders(node as u32).iter().copied().filter(queue).collect();
    match &sc.nodes[node].kind {
        NodeKind::Server(_) => {
            // Without a queue, arrivals are served at once or lost.
            let direct = (0..m.nodes.len() as u32)
                .any(|i| matches!(m.nodes[i as usize].kind, CKind::Source(_)) && m.reachable_targets(i).contains(&(node as u32)));
            if direct {
                out.push(node as u32);
            }
        }
        _ => {
            out = vec![node as u32];
            for (i, n) in sc.nodes.iter().enumerate() {
                if matches!(n.kind, NodeKind::Seize(_)) && n.kind.needs().iter().flat_map(ResourceNeed::options).any(|p| *p == sc.nodes[node].id) {
                    out.push(i as u32);
                    out.extend(m.feeders(i as u32).iter().copied().filter(queue));
                }
            }
        }
    }
    Ok(out.into_iter().map(|i| sc.nodes[i as usize].id.clone()).collect())
}
