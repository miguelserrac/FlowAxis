//! Outcomes of analyses kept inside the document.
//!
//! Each outcome remembers a fingerprint of the models that produced it: when
//! the current ones differ, it is out of date, and it becomes valid again if
//! the change is undone.

use crate::compare::Comparison;
use crate::model::{Calendar, Project, Scenario};
use crate::monte_carlo::Series;
use crate::optimize::OptimizeResult;
use crate::sensitivity::SensitivityResult;
use crate::sizing::SizingResult;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

/// Increased whenever the same model and seed give different numbers.
const ENGINE_REVISION: u32 = 2;
/// Configurations kept from an optimisation, besides the relevant ones.
const MAX_CANDIDATES: usize = 400;

/// Identity of everything that determines the outcome of a simulation.
pub fn fingerprint(sc: &Scenario, calendar: &Calendar) -> String {
    let nodes: Vec<_> = sc.nodes.iter().map(|n| (&n.id, &n.kind, &n.cost)).collect();
    let edges: Vec<_> = sc.edges.iter().map(|e| (&e.id, &e.from, &e.to, e.weight, &e.condition)).collect();
    let schedules: Vec<_> = sc.schedules.iter().map(|s| (&s.id, &s.values)).collect();
    let text = serde_json::to_vec(&(ENGINE_REVISION, nodes, edges, schedules, calendar)).unwrap_or_default();
    // FNV-1a, 64 bits: stable across platforms and versions.
    let hash = text.iter().fold(0xcbf2_9ce4_8422_2325u64, |h, b| (h ^ u64::from(*b)).wrapping_mul(0x0100_0000_01b3));
    format!("{hash:016x}")
}

/// Outcome of an analysis with the models it was computed from.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Study<T> {
    /// Seconds since 1970-01-01.
    pub at: i64,
    /// The models changed afterwards.
    #[serde(default)]
    pub stale: bool,
    /// Fingerprint of each scenario involved.
    pub models: BTreeMap<String, String>,
    pub result: T,
}

impl<T> Study<T> {
    pub fn new<'a>(at: i64, scenarios: impl IntoIterator<Item = &'a Scenario>, calendar: &Calendar, result: T) -> Self {
        let models = scenarios.into_iter().map(|s| (s.id.clone(), fingerprint(s, calendar))).collect();
        Self { at, stale: false, models, result }
    }
    fn refresh(&mut self, now: &BTreeMap<String, String>) {
        self.stale = self.models.iter().any(|(id, f)| now.get(id) != Some(f));
    }
}

/// Latest outcome of each kind of analysis.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(default)]
pub struct Studies {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub comparison: Option<Study<Comparison>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub optimization: Option<Study<OptimizeResult>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub sensitivity: Option<Study<SensitivityResult>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub sizing: Option<Study<SizingResult>>,
}

/// Removes what the comparison view does not show.
pub fn slim_comparison(mut c: Comparison) -> Comparison {
    for i in &mut c.items {
        i.result.series = Series::default();
    }
    c
}

/// Limits the number of stored configurations, keeping the relevant ones.
pub fn slim_optimization(mut r: OptimizeResult) -> OptimizeResult {
    if r.candidates.len() <= MAX_CANDIDATES {
        return r;
    }
    let step = r.candidates.len().div_ceil(MAX_CANDIDATES);
    let keep: Vec<usize> = (0..r.candidates.len())
        .filter(|i| {
            let c = &r.candidates[*i];
            i % step == 0 || c.pareto_wait || c.pareto_sla || r.current == Some(*i) || r.recommended == Some(*i)
        })
        .collect();
    let moved = |old: Option<usize>| old.and_then(|o| keep.iter().position(|k| *k == o));
    (r.current, r.recommended) = (moved(r.current), moved(r.recommended));
    r.candidates = keep.iter().map(|i| r.candidates[*i].clone()).collect();
    r
}

/// Marks every stored outcome whose model is no longer the current one.
pub fn refresh_stale(p: &mut Project) {
    let calendar = &p.settings.calendar;
    let now: BTreeMap<String, String> = p.scenarios.iter().map(|s| (s.id.clone(), fingerprint(s, calendar))).collect();
    for s in &mut p.scenarios {
        s.result_stale = s.last_result.as_ref().is_some_and(|r| now.get(&s.id) != Some(&r.model));
    }
    p.studies.comparison.iter_mut().for_each(|s| s.refresh(&now));
    p.studies.optimization.iter_mut().for_each(|s| s.refresh(&now));
    p.studies.sensitivity.iter_mut().for_each(|s| s.refresh(&now));
    p.studies.sizing.iter_mut().for_each(|s| s.refresh(&now));
}
