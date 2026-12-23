//! Automatic choice of the warm-up period.
//!
//! Uses the MSER-5 rule (White, 1997) on the work in progress averaged over
//! several pilot replications: it discards the initial part whose removal gives
//! the most precise mean of the rest. When the model follows a daily or weekly
//! rhythm, whole cycles are compared instead, so that the usual ups and downs
//! are not mistaken for a transient.

use crate::compile::CompiledModel;
use crate::engine::{Engine, EngineOptions};
use crate::model::*;
use crate::monte_carlo::{parallel, Control};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use std::sync::Arc;

/// Observations of a pilot run without a rhythm, and size of its batches.
const POINTS: usize = 1000;
const BATCH: usize = 5;
/// Least number of cycles simulated when there is a rhythm.
const CYCLES: usize = 12;
const DAY: f64 = 24.0 * HOUR;

/// Outcome of the search of the initial transient.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Warmup {
    /// Period to discard, in seconds.
    pub warmup_sec: f64,
    /// False when the model never settles; the configured period is kept.
    pub settles: bool,
}

/// Number of initial observations to discard, or nothing when the series does
/// not settle before its second half.
pub fn mser(x: &[f64]) -> Option<usize> {
    let n = x.len();
    let (mut sum, mut squares) = (0.0, 0.0);
    let shift = x.last().copied().unwrap_or(0.0);
    let mut best = (f64::INFINITY, 0);
    // From the end, so that each step adds one observation.
    for d in (0..n).rev() {
        let v = x[d] - shift;
        sum += v;
        squares += v * v;
        let k = (n - d) as f64;
        // The last values alone always look steady.
        if n - d < 5.min(n) {
            continue;
        }
        let score = (squares - sum * sum / k).max(0.0) / (k * k);
        if score <= best.0 {
            best = (score, d);
        }
    }
    (best.1 * 2 <= n).then_some(best.1)
}

/// Seconds after which the schedules in use repeat; zero when nothing changes.
pub fn rhythm(sc: &Scenario, calendar: &Calendar) -> f64 {
    let used = sc.nodes.iter().filter_map(|n| n.kind.schedule_id()).filter_map(|id| sc.schedule(id));
    let mut cycle: f64 = if calendar.enabled && !(calendar.special_days.is_empty() && calendar.monthly.is_empty()) { WEEK } else { 0.0 };
    for s in used.filter(|s| s.values.len() == SLOTS) {
        if s.values.chunks(24).any(|d| d != &s.values[..24]) {
            return WEEK;
        }
        if s.values.iter().any(|v| *v != s.values[0]) {
            cycle = cycle.max(DAY);
        }
    }
    cycle
}

/// Simulates some pilot replications from an empty system and measures how
/// long they take to settle.
pub(crate) fn detect(sc: &Scenario, calendar: &Calendar, cfg: &RunConfig, ctl: &Control) -> Result<Warmup, String> {
    let m = CompiledModel::new(sc, calendar)?;
    let cycle = rhythm(sc, calendar);
    let wanted = cfg.warmup_sec + cfg.horizon_sec;
    let (points, step) = if cycle > 0.0 {
        (((wanted / cycle) as usize).clamp(CYCLES, POINTS), cycle)
    } else {
        (POINTS, wanted / POINTS as f64)
    };
    let pilots = cfg.replications.clamp(5, 20);
    let runs = parallel(cfg.max_threads, 0..pilots, |replica| {
        let mut e = Engine::new(Arc::new(m.clone()), &EngineOptions { seed: cfg.seed, replica, ..Default::default() });
        let mut last = 0.0;
        let mut out = Vec::with_capacity(points);
        for k in 1..=points {
            if ctl.is_cancelled() {
                return None;
            }
            let t = k as f64 * step;
            e.run_until(t);
            let wip = e.tally(t).wip;
            out.push((wip - last) / step);
            last = wip;
        }
        Some(out)
    })?;
    let mean: Vec<f64> = (0..points).map(|i| runs.iter().map(|r| r[i]).sum::<f64>() / f64::from(pilots)).collect();
    let (series, unit) = if cycle > 0.0 {
        (mean, step)
    } else {
        (mean.chunks(BATCH).map(|c| c.iter().sum::<f64>() / c.len() as f64).collect(), step * BATCH as f64)
    };
    let found = mser(&series);
    Ok(Warmup { warmup_sec: found.map_or(cfg.warmup_sec, |d| d as f64 * unit), settles: found.is_some() })
}

/// Configuration with the warm-up already chosen for a group of scenarios: the
/// longest that any of them needs.
pub(crate) fn resolve<'a>(
    scenarios: impl IntoIterator<Item = &'a Scenario>,
    calendar: &Calendar,
    cfg: &RunConfig,
    ctl: &Control,
) -> Result<(RunConfig, Option<Warmup>), String> {
    if !cfg.auto_warmup {
        return Ok((cfg.clone(), None));
    }
    let mut out = Warmup { warmup_sec: 0.0, settles: true };
    for sc in scenarios {
        let w = detect(sc, calendar, cfg, ctl)?;
        out = Warmup { warmup_sec: out.warmup_sec.max(w.warmup_sec), settles: out.settles && w.settles };
    }
    Ok((RunConfig { warmup_sec: out.warmup_sec, ..cfg.clone() }, Some(out)))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::rng::{Lane, Stream};

    #[test]
    fn the_rule_finds_the_end_of_the_transient() {
        let mut r = Stream::new(1, 0, 0, Lane::Main);
        let noise: Vec<f64> = (0..200).map(|_| r.u01() - 0.5).collect();
        let settles: Vec<f64> = noise.iter().enumerate().map(|(i, z)| 10.0 + z - 10.0 * (-(i as f64) / 8.0).exp()).collect();
        let d = mser(&settles).unwrap();
        assert!((15..60).contains(&d), "{d}");
        assert!(mser(&noise).unwrap() < 40);
        let grows: Vec<f64> = noise.iter().enumerate().map(|(i, z)| i as f64 + z).collect();
        assert_eq!(mser(&grows), None);
        assert_eq!(mser(&[3.0; 50]), Some(0));
        assert_eq!(mser(&[]), Some(0));
    }
}
