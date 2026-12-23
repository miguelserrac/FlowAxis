//! Analytical bottleneck diagnosis from aggregated node statistics.

use crate::compile::CompiledModel;
use crate::model::{NodeKind, Scenario};
use crate::monte_carlo::NodeStats;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum RootCause {
    /// Demand is close to, or above, the installed capacity.
    CapacitySaturation,
    /// Average load is moderate; irregular arrivals or services create the queue.
    HighVariability,
    /// The station finishes its work but the next node has no room.
    DownstreamBlocking,
    /// The station waits for units of a shared pool.
    SharedResourceStarvation,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum Level {
    Healthy,
    Pressure,
    Bottleneck,
}

/// Diagnosis of a station or resource pool.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Bottleneck {
    pub node_id: String,
    /// Combined severity from 0 to 100.
    pub score: f64,
    pub level: Level,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cause: Option<RootCause>,
    /// Node that originates the problem when it is not this one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub related_node: Option<String>,
    /// Effective utilisation, including blocked and starved time.
    pub rho: f64,
    /// Growth of the attributable queue, entities per hour (dLq/dt).
    pub queue_growth_per_hour: f64,
    /// Share of all waiting in the system attributable to this node.
    pub wait_share: f64,
    /// Mean number of upstream channels blocked because of this node.
    pub blocking_upstream: f64,
}

const W_RHO: f64 = 0.40;
const W_GROWTH: f64 = 0.20;
const W_WAIT: f64 = 0.25;
const W_BLOCK: f64 = 0.15;
/// Discount for stations whose trouble originates in another node.
const EXTERNAL: f64 = 0.7;
/// Blocked or starved time from which the cause is considered external.
const EXTERNAL_SHARE: f64 = 0.08;

/// Scores every station and pool, most severe first.
pub fn diagnose(sc: &Scenario, m: &CompiledModel, stats: &[NodeStats]) -> Vec<Bottleneck> {
    let n = sc.nodes.len();
    let is_server = |i: usize| matches!(sc.nodes[i].kind, NodeKind::Server(_));
    let is_pool = |i: usize| matches!(sc.nodes[i].kind, NodeKind::ResourcePool(_));

    // Queue symptoms belong to the stations that drain the queue, in
    // proportion to the work each one takes.
    let mut waiting = vec![0.0; n];
    let mut growth = vec![0.0; n];
    let mut blocking = vec![0.0; n];
    for i in 0..n {
        let s = &stats[i];
        if is_server(i) || is_pool(i) {
            waiting[i] += s.waiting.mean;
            growth[i] += s.growth_per_hour;
            blocking[i] += s.blocking_upstream;
            continue;
        }
        // The requests of a `seize` are already counted by its pools, and what
        // waits for company or for a gate to open is nobody's bottleneck.
        if !matches!(sc.nodes[i].kind, NodeKind::Queue(_) | NodeKind::Source(_)) {
            continue;
        }
        let drains: Vec<usize> = drains(m, sc, i as u32);
        let total: f64 = drains.iter().map(|d| stats[*d].served_per_hour.mean).sum();
        for d in &drains {
            let f = if total > 0.0 { stats[*d].served_per_hour.mean / total } else { 1.0 / drains.len() as f64 };
            waiting[*d] += f * s.waiting.mean;
            growth[*d] += f * s.growth_per_hour;
            blocking[*d] += f * s.blocking_upstream;
        }
    }
    let own = |i: &usize| !matches!(sc.nodes[*i].kind, NodeKind::Seize(_));
    let total_waiting: f64 = (0..n).filter(own).map(|i| stats[i].waiting.mean).sum::<f64>() + stats.iter().map(|s| s.blocking_upstream).sum::<f64>();

    // Stations that are blocked or starved pass on the matching fraction of
    // their symptoms to the node that causes them, along the whole chain.
    let origin: Vec<Option<(RootCause, usize, f64)>> = (0..n)
        .map(|i| {
            let s = &stats[i];
            let NodeKind::Server(cfg) = &sc.nodes[i].kind else { return None };
            if s.starved_share >= EXTERNAL_SHARE && s.starved_share >= s.blocked_share {
                let pool = cfg
                    .resources
                    .iter()
                    .flat_map(|r| r.options())
                    .filter_map(|p| sc.nodes.iter().position(|x| x.id == *p))
                    .max_by(|a, b| stats[*a].utilization.mean.total_cmp(&stats[*b].utilization.mean))?;
                Some((RootCause::SharedResourceStarvation, pool, s.starved_share / s.occupancy.mean))
            } else if s.blocked_share >= EXTERNAL_SHARE {
                let next = m
                    .reachable_targets(i as u32)
                    .into_iter()
                    .flat_map(|t| if is_server(t as usize) { vec![t as usize] } else { drains(m, sc, t) })
                    .filter(|t| *t != i)
                    .max_by(|a, b| blocking[*a].total_cmp(&blocking[*b]))?;
                Some((RootCause::DownstreamBlocking, next, s.blocked_share / s.occupancy.mean))
            } else {
                None
            }
        })
        .collect();
    for v in [&mut waiting, &mut growth] {
        let own = v.clone();
        for _ in 0..4 {
            let prev = v.clone();
            v.clone_from(&own);
            for (i, o) in origin.iter().enumerate() {
                if let Some((_, to, f)) = o {
                    v[*to] += f * prev[i];
                }
            }
        }
        for (i, o) in origin.iter().enumerate() {
            if let Some((_, _, f)) = o {
                v[i] *= 1.0 - f;
            }
        }
    }

    let mut out: Vec<Bottleneck> = (0..n)
        .filter(|i| is_server(*i) || is_pool(*i))
        .map(|i| {
            let s = &stats[i];
            let rho = s.occupancy.mean;
            let own = rho - s.blocked_share - s.starved_share;
            let wait_share = if total_waiting > 1e-9 { ((waiting[i] + blocking[i]) / total_waiting).min(1.0) } else { 0.0 };
            // A tiny queue is not a problem, however large its share.
            let relevance = (waiting[i] + blocking[i]).min(1.0);
            let demand = s.arrivals_per_hour.max(1e-9);
            // Ten percent of the demand piling up means full saturation.
            let g = (growth[i] / demand / 0.10).clamp(0.0, 1.0) * relevance;
            let load = ((rho - 0.5) / 0.45).clamp(0.0, 1.0);
            let mut score = 100.0 * (W_RHO * load + W_GROWTH * g + W_WAIT * wait_share * relevance + W_BLOCK * blocking[i].min(1.0));

            let related = origin[i].map(|o| o.1);
            let cause = if let Some(o) = origin[i] {
                Some(o.0)
            } else if own >= 0.85 || (g > 0.3 && own > 0.6) {
                Some(RootCause::CapacitySaturation)
            } else if relevance >= 0.25 && wait_share >= 0.10 {
                Some(RootCause::HighVariability)
            } else {
                None
            };
            if related.is_some() {
                score *= EXTERNAL;
            }
            let level = if score >= 55.0 {
                Level::Bottleneck
            } else if score >= 30.0 {
                Level::Pressure
            } else {
                Level::Healthy
            };
            Bottleneck {
                node_id: sc.nodes[i].id.clone(),
                score,
                level,
                cause,
                related_node: related.map(|r| sc.nodes[r].id.clone()),
                rho,
                queue_growth_per_hour: growth[i],
                wait_share,
                blocking_upstream: blocking[i],
            }
        })
        .collect();
    out.sort_by(|a, b| b.score.total_cmp(&a.score));
    out
}

/// What makes the entities of a node wait: the stations after it and the pools
/// that they need to go on, looking through blocks that take no time.
pub(crate) fn drains(m: &CompiledModel, sc: &Scenario, node: u32) -> Vec<usize> {
    let mut out: Vec<usize> = Vec::new();
    let mut seen = vec![node];
    let mut stack = vec![node];
    while let Some(i) = stack.pop() {
        for t in m.reachable_targets(i) {
            if seen.contains(&t) {
                continue;
            }
            seen.push(t);
            match &sc.nodes[t as usize].kind {
                NodeKind::Server(_) => out.push(t as usize),
                NodeKind::Seize(_) => out.extend(m.nodes[t as usize].needs.iter().flat_map(|n| &n.options).map(|p| *p as usize)),
                _ if m.passes_through(t) => stack.push(t),
                _ => {}
            }
        }
    }
    out.sort_unstable();
    out.dedup();
    out
}
