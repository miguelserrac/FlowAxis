//! Scenario comparison with common random numbers and paired intervals.

use crate::model::*;
use crate::monte_carlo::{check_config, higher_is_better, Control, MonteCarloResult, Runner, KPIS};
use crate::stats::Welford;
use crate::warmup;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::BTreeMap;

/// Paired difference of an indicator against the baseline.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Delta {
    pub absolute: f64,
    /// Relative to the baseline mean; absent when the baseline is zero.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub percent: Option<f64>,
    /// 95% confidence interval of the paired difference.
    pub ci_low: f64,
    pub ci_high: f64,
    /// The interval excludes zero.
    pub significant: bool,
    /// Whether the change is an improvement; absent when neutral.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub improves: Option<bool>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum ChangeKind {
    Added,
    Removed,
    Changed,
}

/// One difference in topology or parameters.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct DiffEntry {
    pub change: ChangeKind,
    /// `node`, `edge` or `schedule`.
    pub object: String,
    pub name: String,
    /// Path of the parameter, for changed objects.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub field: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub before: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub after: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct ComparisonItem {
    pub scenario_id: String,
    pub name: String,
    pub result: MonteCarloResult,
    /// Differences against the first scenario; empty for the baseline itself.
    pub deltas: BTreeMap<String, Delta>,
    pub diff: Vec<DiffEntry>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Comparison {
    pub config: RunConfig,
    pub items: Vec<ComparisonItem>,
}

/// Runs two or more scenarios on identical random streams. The first one is
/// the baseline.
pub fn compare_scenarios(scenarios: &[&Scenario], calendar: &Calendar, cfg: &RunConfig, ctl: &Control) -> Result<Comparison, String> {
    if scenarios.len() < 2 || scenarios.len() > 8 {
        return Err("select between 2 and 8 scenarios".into());
    }
    if cfg.replications < 2 {
        return Err("a comparison needs at least 2 replications".into());
    }
    check_config(cfg)?;
    let named = |sc: &Scenario, e: String| format!("{}: {e}", sc.name);
    let (cfg, warmup) = warmup::resolve(scenarios.iter().copied(), calendar, cfg, ctl)?;
    let mut runs = Vec::new();
    for sc in scenarios {
        runs.push(Runner::new(sc, calendar, &cfg, warmup.clone(), ctl).map_err(|e| named(sc, e))?);
    }
    // The differences are paired: every scenario needs the same replications.
    let mut next = Some(cfg.replications);
    while let Some(n) = next {
        for (run, sc) in runs.iter_mut().zip(scenarios) {
            run.extend_to(n).map_err(|e| named(sc, e))?;
        }
        next = runs.iter().filter_map(Runner::wants).max();
    }
    let mut items: Vec<ComparisonItem> = Vec::new();
    let mut base = Vec::new();
    for (sc, run) in scenarios.iter().zip(runs) {
        let (result, reps) = run.finish();
        let mut deltas = BTreeMap::new();
        if items.is_empty() {
            base = reps;
        } else {
            for (k, name) in KPIS.iter().enumerate() {
                let mut w = Welford::default();
                let mut b = Welford::default();
                for (x, y) in reps.iter().zip(&base) {
                    if x.kpis[k].is_finite() && y.kpis[k].is_finite() {
                        w.push(x.kpis[k] - y.kpis[k]);
                        b.push(y.kpis[k]);
                    }
                }
                if w.n < 2 {
                    continue;
                }
                let hw = w.half_width();
                let significant = w.mean.abs() > hw && w.mean.abs() > 1e-12;
                deltas.insert(
                    (*name).to_string(),
                    Delta {
                        absolute: w.mean,
                        percent: (b.mean.abs() > 1e-9).then(|| 100.0 * w.mean / b.mean.abs()),
                        ci_low: w.mean - hw,
                        ci_high: w.mean + hw,
                        significant,
                        improves: higher_is_better(name).filter(|_| w.mean != 0.0).map(|up| up == (w.mean > 0.0)),
                    },
                );
            }
        }
        let diff = if items.is_empty() { Vec::new() } else { diff_scenarios(scenarios[0], sc) };
        items.push(ComparisonItem { scenario_id: sc.id.clone(), name: sc.name.clone(), result, deltas, diff });
    }
    let config = items.first().map_or(cfg, |i| i.result.config.clone());
    Ok(Comparison { config, items })
}

fn flatten(v: &Value, path: String, out: &mut BTreeMap<String, String>) {
    let join = |k: &str| if path.is_empty() { k.to_string() } else { format!("{path}.{k}") };
    match v {
        Value::Object(m) => m.iter().for_each(|(k, x)| flatten(x, join(k), out)),
        // Long lists of data are only summarised.
        Value::Array(a) if a.len() > 24 => {
            let hash = crate::rng::hash_id(&v.to_string()) & 0xFFFF;
            out.insert(path, format!("{} [{} … {}] #{hash:04x}", a.len(), a[0], a[a.len() - 1]));
        }
        Value::Array(a) => a.iter().enumerate().for_each(|(i, x)| flatten(x, join(&(i + 1).to_string()), out)),
        Value::Null => {}
        Value::String(s) => {
            out.insert(path, s.clone());
        }
        other => {
            out.insert(path, other.to_string());
        }
    }
}

fn flat<T: Serialize>(v: &T, skip: &[&str]) -> BTreeMap<String, String> {
    let mut value = serde_json::to_value(v).unwrap_or(Value::Null);
    if let Value::Object(m) = &mut value {
        skip.iter().for_each(|k| {
            m.remove(*k);
        });
    }
    let mut out = BTreeMap::new();
    flatten(&value, String::new(), &mut out);
    out
}

/// Differences of `b` with respect to `a`, ignoring the layout.
pub fn diff_scenarios(a: &Scenario, b: &Scenario) -> Vec<DiffEntry> {
    let mut out = Vec::new();
    let mut whole = |change, object: &str, name: String| {
        out.push(DiffEntry { change, object: object.into(), name, field: None, before: None, after: None });
    };
    let edge_name = |sc: &Scenario, e: &Edge| {
        let n = |id: &str| sc.node(id).map_or_else(|| id.to_string(), |n| n.name.clone());
        format!("{} → {}", n(&e.from), n(&e.to))
    };
    let edge_of = |sc: &Scenario, e: &Edge| sc.edges.iter().position(|x| x.from == e.from && x.to == e.to);
    a.nodes.iter().filter(|n| b.node(&n.id).is_none()).for_each(|n| whole(ChangeKind::Removed, "node", n.name.clone()));
    b.nodes.iter().filter(|n| a.node(&n.id).is_none()).for_each(|n| whole(ChangeKind::Added, "node", n.name.clone()));
    a.edges.iter().filter(|e| edge_of(b, e).is_none()).for_each(|e| whole(ChangeKind::Removed, "edge", edge_name(a, e)));
    b.edges.iter().filter(|e| edge_of(a, e).is_none()).for_each(|e| whole(ChangeKind::Added, "edge", edge_name(b, e)));

    let mut fields = |object: &str, name: &str, x: BTreeMap<String, String>, y: BTreeMap<String, String>| {
        let mut keys: Vec<&String> = x.keys().chain(y.keys()).collect();
        keys.sort();
        keys.dedup();
        for k in keys {
            if x.get(k) != y.get(k) {
                out.push(DiffEntry {
                    change: ChangeKind::Changed,
                    object: object.into(),
                    name: name.into(),
                    field: Some(k.trim_start_matches("config.").to_string()),
                    before: x.get(k).cloned(),
                    after: y.get(k).cloned(),
                });
            }
        }
    };
    for n in &b.nodes {
        if let Some(o) = a.node(&n.id) {
            let skip = ["id", "x", "y"];
            fields("node", &n.name, flat(o, &skip), flat(n, &skip));
        }
    }
    for e in &b.edges {
        if let Some(o) = edge_of(a, e) {
            let skip = ["id", "from", "to"];
            fields("edge", &edge_name(b, e), flat(&a.edges[o], &skip), flat(e, &skip));
        }
    }
    let brief = |s: &Schedule| {
        let mean = s.values.iter().sum::<f64>() / s.values.len().max(1) as f64;
        BTreeMap::from([("profile".to_string(), format!("max {} · avg {:.2}", s.peak(), mean))])
    };
    for s in &b.schedules {
        match a.schedule(&s.id) {
            Some(o) if o.values != s.values => {
                let (x, mut y) = (brief(o), brief(s));
                if x == y {
                    y.insert("profile".into(), format!("{} *", y["profile"]));
                }
                fields("schedule", &s.name, x, y);
            }
            _ => {}
        }
    }
    out
}
