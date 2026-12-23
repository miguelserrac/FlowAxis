//! Interactive playback: advances one engine in step with the screen and
//! summarises its state in compact frames.

use crate::compile::{AttrVal, CKind, CompiledModel};
use crate::engine::{Doing, Engine, EngineOptions, C};
use crate::model::{AttrValue, Calendar, Scenario};
use crate::monte_carlo::{system_kpis, KPIS};
use serde::Serialize;
use std::collections::HashMap;
use std::sync::Arc;
use std::time::{Duration, Instant};

const TOKENS: usize = 12;
/// Movements animated per frame; the rest are only counted.
const MOVES: usize = 40;

/// Snapshot of one node. `h` is the smoothed load used by the heat map.
#[derive(Debug, Clone, Serialize)]
pub struct NodeFrame {
    /// Entities waiting (or resource requests).
    pub q: u32,
    /// Entities seated in channels, or units in use.
    pub b: u32,
    /// Open channels or units.
    pub o: u32,
    pub blocked: u32,
    pub starved: u32,
    pub down: u32,
    pub h: f32,
    /// Mean utilisation since the end of the warm-up.
    pub u: f32,
    /// Entities that went through.
    pub n: u64,
    /// Lost by balking or impatience.
    pub l: u64,
    /// Mean wait in seconds.
    pub w: f32,
    /// Category and identifier of the first entities, for the tokens.
    pub t: Vec<(u16, u32)>,
}

/// Entity followed on screen.
#[derive(Debug, Clone, Serialize)]
pub struct FollowFrame {
    pub id: u32,
    pub created_at: f64,
    /// `[instant, node]` of the latest steps.
    pub route: Vec<(f64, u32)>,
    /// When it left the system or joined another entity.
    pub left: Option<f64>,
    /// Missing once it has left.
    pub now: Option<FollowState>,
}

#[derive(Debug, Clone, Serialize)]
pub struct FollowState {
    pub node: u32,
    pub doing: Doing,
    pub category: u16,
    pub priority: i32,
    pub waited: f64,
    pub worked: f64,
    pub attributes: Vec<(String, AttrValue)>,
    /// `[pool, units]` that it keeps.
    pub held: Vec<(u32, u32)>,
    pub group: u32,
}

/// System indicators of the live view.
#[derive(Debug, Clone, Serialize)]
pub struct LiveKpis {
    pub wip: u32,
    pub throughput_per_hour: Option<f64>,
    pub wait_mean: Option<f64>,
    pub wait_p95: Option<f64>,
    pub lead_mean: Option<f64>,
    pub sla_pct: Option<f64>,
    pub abandon_pct: Option<f64>,
    pub cost_per_hour: Option<f64>,
    pub completed: u64,
    pub abandoned: u64,
    pub events: u64,
    pub engine_bytes: usize,
}

/// State sent to the interface about thirty times per second.
#[derive(Debug, Clone, Serialize)]
pub struct StateFrame {
    /// Changes whenever the simulated model is rebuilt.
    pub epoch: u32,
    pub time: f64,
    pub playing: bool,
    pub speed: f64,
    /// False during the warm-up period.
    pub warm: bool,
    pub unstable: bool,
    /// Blocks that wait for each other and will never move again.
    pub deadlock: Option<Vec<u32>>,
    pub nodes: Vec<NodeFrame>,
    /// `[edge, category, priority, step, entity]`; `step` orders the segments of
    /// a path that crosses routers.
    pub moves: Vec<[i64; 5]>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub follow: Option<FollowFrame>,
    /// Instant at which the playback will stop by itself.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub until: Option<f64>,
    pub kpis: LiveKpis,
}

/// Identifiers behind the indices used by the frames.
#[derive(Debug, Clone, Serialize)]
pub struct LiveIndex {
    pub epoch: u32,
    pub scenario_id: String,
    pub nodes: Vec<String>,
    pub edges: Vec<String>,
    pub categories: Vec<String>,
}

pub struct LiveSim {
    engine: Engine,
    index: LiveIndex,
    heat: Vec<f32>,
    last: Vec<[f64; 3]>,
    last_time: f64,
    paths: HashMap<(u32, u32), Vec<u32>>,
    smoothing: f64,
}

impl LiveSim {
    /// `smoothing` is the time constant of the heat map, in simulated seconds.
    pub fn new(sc: &Scenario, calendar: &Calendar, seed: u64, warmup: f64, smoothing: f64, epoch: u32) -> Result<Self, String> {
        let m = Arc::new(CompiledModel::new(sc, calendar)?);
        let index = LiveIndex {
            epoch,
            scenario_id: sc.id.clone(),
            nodes: sc.nodes.iter().map(|n| n.id.clone()).collect(),
            edges: sc.edges.iter().map(|e| e.id.clone()).collect(),
            categories: m.categories.clone(),
        };
        let n = m.nodes.len();
        let engine = Engine::new(m, &EngineOptions { seed, replica: 0, warmup_sec: warmup, trace_moves: MOVES, ..Default::default() });
        Ok(Self { engine, index, heat: vec![0.0; n], last: vec![[0.0; 3]; n], last_time: 0.0, paths: HashMap::new(), smoothing })
    }
    /// Follows an entity by its identifier, or none.
    pub fn follow(&mut self, id: Option<u32>) -> bool {
        self.engine.follow(id)
    }
    fn follow_frame(&self) -> Option<FollowFrame> {
        let t = self.engine.trail()?;
        let m = self.engine.model();
        let name = |v: &AttrVal| match v {
            AttrVal::Num(x) => AttrValue::Number(*x),
            AttrVal::Sym(s) => AttrValue::Text(m.symbols.get(*s as usize).cloned().unwrap_or_default()),
        };
        Some(FollowFrame {
            id: t.id,
            created_at: t.created_at,
            route: t.route.iter().copied().collect(),
            left: t.left,
            now: self.engine.followed().map(|f| FollowState {
                node: f.node,
                doing: f.doing,
                category: f.category,
                priority: f.priority,
                waited: f.waited,
                worked: f.worked,
                attributes: f.attrs.iter().map(|(k, v)| (m.attributes.get(*k as usize).cloned().unwrap_or_default(), name(v))).collect(),
                held: f.held,
                group: f.group,
            }),
        })
    }
    pub fn index(&self) -> &LiveIndex {
        &self.index
    }
    pub fn time(&self) -> f64 {
        self.engine.now()
    }
    /// Advances the clock by `dt`, giving up when the time budget is spent.
    /// Returns false when the budget was not enough.
    pub fn advance(&mut self, dt: f64, budget: Duration) -> bool {
        let target = self.engine.now() + dt;
        let t0 = Instant::now();
        loop {
            for _ in 0..512 {
                if self.engine.stopped() || !self.engine.step(target) {
                    self.engine.run_until(target);
                    return true;
                }
            }
            if t0.elapsed() > budget {
                return false;
            }
        }
    }
    /// Advances as far as possible within the budget.
    pub fn advance_max(&mut self, budget: Duration) {
        let t0 = Instant::now();
        while t0.elapsed() < budget && !self.engine.stopped() {
            for _ in 0..512 {
                if self.engine.stopped() || !self.engine.step(f64::INFINITY) {
                    return;
                }
            }
        }
    }
    /// Processes exactly one event.
    pub fn step_event(&mut self) {
        if !self.engine.stopped() {
            self.engine.step(f64::INFINITY);
        }
    }

    /// Edges between two physical nodes, looking through routers.
    fn path(&mut self, from: u32, to: u32) -> &[u32] {
        let m = self.engine.model().clone();
        self.paths.entry((from, to)).or_insert_with(|| {
            let mut stack: Vec<Vec<u32>> = m.out(from).iter().map(|e| vec![*e]).collect();
            while let Some(p) = stack.pop() {
                let at = m.edges[p[p.len() - 1] as usize].to;
                if at == to {
                    return p;
                }
                if matches!(m.nodes[at as usize].kind, CKind::Router { .. }) && p.len() < 16 {
                    stack.extend(m.out(at).iter().map(|e| [p.as_slice(), &[*e]].concat()));
                }
            }
            Vec::new()
        })
    }

    pub fn frame(&mut self, playing: bool, speed: f64) -> StateFrame {
        self.engine.sync();
        let m = self.engine.model().clone();
        let now = self.engine.now();
        let dt = now - self.last_time;
        let alpha = if dt > 0.0 { 1.0 - (-dt / self.smoothing).exp() } else { 0.0 } as f32;
        self.last_time = now;
        let mut nodes = Vec::with_capacity(m.nodes.len());
        for (i, n) in m.nodes.iter().enumerate() {
            let a = &self.engine.acc[i];
            let busy = a.area(C::Busy) + a.area(C::Setup) + a.area(C::Blocked) + a.area(C::WaitResource) + a.area(C::Down);
            let area = [busy, a.area(C::Open), a.area(C::Waiting)];
            let prev = std::mem::replace(&mut self.last[i], area);
            let station = matches!(n.kind, CKind::Server(_) | CKind::Pool);
            // The accumulators restart when the warm-up ends.
            if dt > 0.0 && area[1] >= prev[1] && area[2] >= prev[2] {
                let x = if station {
                    let open = area[1] - prev[1];
                    if open > 0.0 { (area[0] - prev[0]) / open } else { 0.0 }
                } else {
                    let q = (area[2] - prev[2]) / dt;
                    q / (q + 6.0)
                };
                self.heat[i] += alpha * (x as f32 - self.heat[i]);
            }
            let cap = a.get(C::Open);
            nodes.push(NodeFrame {
                q: a.get(C::Waiting),
                b: match n.kind {
                    CKind::Pool | CKind::Delay { .. } => a.get(C::Busy),
                    CKind::Server(_) => a.get(C::Wip),
                    _ => 0,
                },
                o: cap,
                blocked: a.get(C::Blocked),
                starved: a.get(C::WaitResource),
                down: a.get(C::Down),
                h: self.heat[i],
                u: if area[1] > 0.0 { (a.area(C::Busy) / area[1]) as f32 } else { 0.0 },
                n: if matches!(n.kind, CKind::Source(_)) { a.arrivals } else { a.served },
                l: a.lost,
                w: if a.wait_count > 0 { (a.wait_sum / a.wait_count as f64) as f32 } else { 0.0 },
                t: self.engine.tokens(i as u32, TOKENS),
            });
        }
        // Routers hold no entities: their counters come from the paths crossed.
        let mut moves = Vec::new();
        for mv in self.engine.take_moves() {
            for (step, e) in self.path(mv.from, mv.to).iter().enumerate() {
                moves.push([i64::from(*e), i64::from(mv.category), i64::from(mv.priority), step as i64, i64::from(mv.entity)]);
            }
        }
        let k = system_kpis(&m, &self.engine);
        let get = |name: &str| KPIS.iter().position(|x| *x == name).map(|i| k[i]).filter(|v| v.is_finite());
        let measured = self.engine.measured() > 0.0;
        let t = &self.engine.totals;
        StateFrame {
            epoch: self.index.epoch,
            time: now,
            playing,
            speed,
            warm: self.engine.warm,
            unstable: self.engine.unstable,
            deadlock: self.engine.deadlock.as_ref().map(|d| d.nodes.clone()),
            nodes,
            moves,
            follow: self.follow_frame(),
            until: None,
            kpis: LiveKpis {
                wip: self.engine.wip(),
                throughput_per_hour: get("throughput_per_hour").filter(|_| measured),
                wait_mean: get("wait_mean"),
                wait_p95: get("wait_p95"),
                lead_mean: get("lead_mean"),
                sla_pct: get("sla_pct"),
                abandon_pct: get("abandon_pct"),
                cost_per_hour: get("total_cost_per_hour").filter(|_| measured),
                completed: t.completed,
                abandoned: t.abandoned,
                events: self.engine.events,
                engine_bytes: self.engine.memory_bytes(),
            },
        }
    }
}
