//! Model Context Protocol server: typed tools and resources over the hub.
//!
//! Every tool validates its arguments before touching the project. None of them
//! executes code, reaches the network or receives a path: the project can only be
//! saved where the user already saved it.

use crate::hub::{Hub, HubEvent, Origin};
use crate::live::LiveCommand;
use flowaxis_core::edit::{EditOp, Touched};
use flowaxis_core::optimize::{Candidate, Constraint, Variable};
use flowaxis_core::queueing::{QueueReport, QueueRequest};
use flowaxis_core::sensitivity::{Parameter, Reading, SensitivityMode, SensitivityRequest};
use flowaxis_core::sizing::SizingRequest;
use flowaxis_core::templates::Lang;
use flowaxis_core::*;
use rmcp::handler::server::{router::tool::ToolRouter, wrapper::Parameters};
use rmcp::model::*;
use rmcp::service::RequestContext;
use rmcp::{tool, tool_handler, tool_router, ErrorData, RoleServer, ServerHandler};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::sync::Arc;

const MODEL_URI: &str = "flowaxis://model/current";
const RESULT_URI: &str = "flowaxis://simulation/latest";
const SCHEMA_URI: &str = "flowaxis://schema/nodes";

const INSTRUCTIONS: &str = "FlowAxis is a discrete-event simulator of queueing networks and operational flows. \
Durations are in seconds, rates per hour, and a higher priority number is served first. \
Weekly schedules have 168 hourly values starting on Monday 00:00. \
A station keeps its shared resources during the service only; use seize and release to keep them across several blocks. \
Typical workflow: get_model, edit with apply_batch_edits, validate_model, run_monte_carlo, diagnose_bottlenecks, compare_scenarios. \
Then analyze_sensitivity, size_shifts and optimize_configuration look for improvements. \
A distribution that fit_distribution marks as rejected does not describe the data: use the empirical one instead. \
Edits aimed at a locked scenario are redirected to an unlocked variant, whose id is returned. \
Read flowaxis://schema/nodes for the exact definition of nodes, distributions and rules.";

/// Heavy limits for requests that arrive through the protocol.
const MAX_REPLICATIONS: u32 = 2_000;
const MAX_SAMPLES: usize = 200_000;

/// Indicators of a sensitivity analysis when none is asked for.
const MAIN_KPIS: [&str; 5] = ["wait_mean", "wait_p95", "throughput_per_hour", "abandon_pct", "total_cost_per_hour"];

#[derive(Clone)]
pub struct FlowServer {
    hub: Arc<Hub>,
    tool_router: ToolRouter<Self>,
}

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ScenarioParams {
    /// Scenario identifier. The active scenario when omitted.
    #[serde(default)]
    pub scenario_id: Option<String>,
}

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct SelectParams {
    pub scenario_id: String,
}

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct CloneParams {
    /// Scenario to copy. The active scenario when omitted.
    #[serde(default)]
    pub scenario_id: Option<String>,
    /// Name of the copy.
    #[serde(default)]
    pub name: Option<String>,
}

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct CreateParams {
    pub name: String,
    #[serde(default)]
    pub description: String,
    /// Nodes of the model. Coordinates may be omitted: the layout is automatic.
    pub nodes: Vec<Node>,
    /// Connections. Identifiers may be empty.
    pub edges: Vec<Edge>,
    #[serde(default)]
    pub schedules: Vec<Schedule>,
    /// Frames and notes that organise the diagram.
    #[serde(default)]
    pub notes: Vec<Annotation>,
}

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct UpsertNodeParams {
    #[serde(default)]
    pub scenario_id: Option<String>,
    /// Complete definition of the node.
    pub node: Node,
}

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct DeleteParams {
    #[serde(default)]
    pub scenario_id: Option<String>,
    /// Identifier of the element to delete.
    pub id: String,
}

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct SetEdgeParams {
    #[serde(default)]
    pub scenario_id: Option<String>,
    pub edge: Edge,
}

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct BatchParams {
    #[serde(default)]
    pub scenario_id: Option<String>,
    /// Operations applied in order. All of them or none.
    pub operations: Vec<EditOp>,
}

#[derive(Debug, Clone, Copy, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum PlaybackAction {
    Play,
    Pause,
    /// Advance exactly one event.
    Step,
    /// Return to time zero.
    Reset,
}

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct PlaybackParams {
    #[serde(default)]
    pub action: Option<PlaybackAction>,
    /// Display units simulated per second (for example 1, 5, 20 or 100); 0 runs
    /// as fast as possible.
    #[serde(default)]
    pub speed_multiplier: Option<f64>,
    /// Simulates as fast as possible up to this instant, in seconds, and pauses
    /// there. An instant that has already passed starts again from zero.
    #[serde(default)]
    pub until_sec: Option<f64>,
}

/// Run settings; omitted values come from the project.
#[derive(Debug, Default, Deserialize, JsonSchema)]
#[serde(default, deny_unknown_fields)]
pub struct RunOverrides {
    /// Measured time after the warm-up, in seconds.
    pub horizon_sec: Option<f64>,
    pub replications: Option<u32>,
    pub warmup_sec: Option<f64>,
    /// Chooses the warm-up from pilot runs instead (MSER-5 rule).
    pub auto_warmup: Option<bool>,
    /// Adds replications until the interval of an indicator is narrow enough.
    /// Only for run_monte_carlo and compare_scenarios.
    pub precision: Option<Precision>,
    pub seed: Option<u64>,
}

#[derive(Debug, Default, Deserialize, JsonSchema)]
#[serde(default, deny_unknown_fields)]
pub struct RunParams {
    pub scenario_id: Option<String>,
    /// Measured time after the warm-up, in seconds.
    pub horizon_sec: Option<f64>,
    pub replications: Option<u32>,
    pub warmup_sec: Option<f64>,
    /// Chooses the warm-up from pilot runs instead (MSER-5 rule).
    pub auto_warmup: Option<bool>,
    /// Adds replications until the interval of an indicator is narrow enough.
    pub precision: Option<Precision>,
    pub seed: Option<u64>,
}

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct CompareParams {
    /// Two to eight scenarios; the first one is the baseline.
    pub scenario_ids: Vec<String>,
    #[serde(default)]
    pub horizon_sec: Option<f64>,
    #[serde(default)]
    pub replications: Option<u32>,
    #[serde(default)]
    pub warmup_sec: Option<f64>,
    #[serde(default)]
    pub auto_warmup: Option<bool>,
    /// Adds replications until the interval of an indicator is narrow enough.
    #[serde(default)]
    pub precision: Option<Precision>,
    #[serde(default)]
    pub seed: Option<u64>,
}

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct OptimizeParams {
    #[serde(default)]
    pub scenario_id: Option<String>,
    /// Stations, pools and limited queues whose capacity can change, with
    /// their ranges.
    pub variables: Vec<Variable>,
    /// Maximum operating cost per hour.
    #[serde(default)]
    pub max_budget: Option<f64>,
    /// Lead-time target in seconds, for `min_sla_pct` of the entities.
    #[serde(default)]
    pub target_sla_sec: Option<f64>,
    /// Minimum percentage of entities within the target. Default 95.
    #[serde(default)]
    pub min_sla_pct: Option<f64>,
    /// More limits; the recommended configuration meets all of them.
    #[serde(default)]
    pub constraints: Vec<Constraint>,
    /// Settings of each evaluation. 10 replications when omitted.
    #[serde(default)]
    pub run: RunOverrides,
    /// Upper bound of configurations to simulate. Default 250.
    #[serde(default)]
    pub max_evaluations: Option<u32>,
}

/// Changes to the project; omitted values stay as they are.
#[derive(Debug, Default, Deserialize, JsonSchema)]
#[serde(default, deny_unknown_fields)]
pub struct SettingsParams {
    pub name: Option<String>,
    pub description: Option<String>,
    pub author: Option<String>,
    /// Unit used to show durations. The model always keeps seconds.
    pub time_unit: Option<TimeUnit>,
    /// Currency symbol; empty for plain numbers.
    pub currency: Option<String>,
    /// Complete calendar: start, seasonality, holidays and special days.
    pub calendar: Option<Calendar>,
    /// Default settings of the simulations.
    pub run: RunOverrides,
}

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct FitParams {
    /// Observed values, in seconds if they are durations.
    pub samples: Vec<f64>,
}

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct SensitivityParams {
    #[serde(default)]
    pub scenario_id: Option<String>,
    #[serde(default)]
    pub mode: SensitivityMode,
    /// What to change and between which values. Capacities and routing shares
    /// are absolute; every other factor multiplies the value of the model.
    pub parameters: Vec<Parameter>,
    /// Indicators to return. By default waits, throughput, abandonment and cost.
    #[serde(default)]
    pub kpis: Vec<String>,
    #[serde(default)]
    pub run: RunOverrides,
}

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct SizeShiftsParams {
    #[serde(default)]
    pub scenario_id: Option<String>,
    /// Station or resource pool.
    pub node_id: String,
    /// Wait that should not be exceeded, in seconds. Default 300.
    #[serde(default)]
    pub target_wait_sec: Option<f64>,
    /// Percentage of entities that must meet it in every slot. Default 90.
    #[serde(default)]
    pub target_level_pct: Option<f64>,
    /// Hours of each slot. Default 1.
    #[serde(default)]
    pub block_hours: Option<u32>,
    #[serde(default)]
    pub min_units: Option<u32>,
    #[serde(default)]
    pub max_units: Option<u32>,
    /// Keeps closed the hours in which the current schedule is at zero.
    /// Default true.
    #[serde(default)]
    pub keep_closed: Option<bool>,
    #[serde(default)]
    pub run: RunOverrides,
    /// When present, creates a scenario with this name and the proposed shift.
    #[serde(default)]
    pub apply_as: Option<String>,
}

#[derive(Debug, Clone, Copy, Default, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum TableFormat {
    /// `columns` and `rows`.
    #[default]
    Rows,
    /// Text separated by commas.
    Csv,
}

#[derive(Debug, Default, Deserialize, JsonSchema)]
#[serde(default, deny_unknown_fields)]
pub struct TableParams {
    /// Every scenario with results when empty.
    pub scenario_ids: Vec<String>,
    /// Only the indicators of the whole system, without those of each block.
    pub system_only: bool,
    pub format: TableFormat,
}

type ToolResult = Result<CallToolResult, ErrorData>;

/// Rounds every number to six significant digits to keep answers compact.
fn compact(v: Value) -> Value {
    match v {
        Value::Number(n) if n.is_f64() => {
            let x = n.as_f64().unwrap_or(0.0);
            let y: f64 = format!("{x:.5e}").parse().unwrap_or(x);
            json!(y)
        }
        Value::Array(a) => a.into_iter().map(compact).collect(),
        Value::Object(o) => Value::Object(o.into_iter().map(|(k, v)| (k, compact(v))).collect()),
        other => other,
    }
}

fn reply<T: Serialize>(r: Result<T, String>) -> ToolResult {
    Ok(match r.and_then(|v| serde_json::to_value(v).map_err(|e| e.to_string())) {
        Ok(v) => CallToolResult::structured(compact(v)),
        Err(e) => CallToolResult::structured_error(json!({ "error": e })),
    })
}

fn estimate(e: &stats::Estimate) -> Value {
    json!({ "mean": e.mean, "ci95": [e.ci_low, e.ci_high] })
}

/// Summary of a run without chart data.
fn brief(r: &MonteCarloResult) -> Value {
    let kpis: serde_json::Map<String, Value> = r.kpis.iter().map(|(k, e)| (k.clone(), estimate(e))).collect();
    let nodes: Vec<Value> = r
        .nodes
        .iter()
        .filter(|n| n.open > 0.0 || n.waiting.mean > 0.0 || n.served_per_hour.mean > 0.0)
        .map(|n| {
            json!({
                "node_id": n.node_id,
                "utilization": n.utilization.mean,
                "occupancy": n.occupancy.mean,
                "waiting": estimate(&n.waiting),
                "wait_sec": estimate(&n.wait_sec),
                "served_per_hour": n.served_per_hour.mean,
                "max_waiting": n.max_waiting,
                "lost_per_hour": n.lost_per_hour,
                "cost_per_hour": n.cost_per_hour,
            })
        })
        .collect();
    json!({
        "scenario_id": r.scenario_id,
        "config": r.config,
        "kpis": kpis,
        "nodes": nodes,
        "bottlenecks": r.bottlenecks,
        "unstable_replications": r.unstable_replications,
        "deadlock": r.deadlock,
        "warnings": r.warnings,
        "events": r.events,
        "elapsed_ms": r.elapsed_ms,
    })
}

/// Run settings of the project with the changes of a request.
fn overridden(base: &RunConfig, o: RunOverrides) -> RunConfig {
    // An explicit value cancels the automatic one that would replace it.
    let precision = o.precision.or_else(|| base.precision.clone().filter(|_| o.replications.is_none()));
    RunConfig {
        horizon_sec: o.horizon_sec.unwrap_or(base.horizon_sec),
        warmup_sec: o.warmup_sec.unwrap_or(base.warmup_sec),
        auto_warmup: o.auto_warmup.unwrap_or(base.auto_warmup && o.warmup_sec.is_none()),
        replications: o.replications.unwrap_or(base.replications),
        precision,
        seed: o.seed.unwrap_or(base.seed),
        max_threads: base.max_threads,
    }
}

impl FlowServer {
    fn used(&self, tool: &str) {
        self.hub.emit(HubEvent::McpActivity { tool: tool.into() });
    }

    fn config(&self, o: RunOverrides) -> Result<RunConfig, String> {
        let c = overridden(&self.hub.read()?.project.settings.run, o);
        if c.replications > MAX_REPLICATIONS || c.precision.as_ref().is_some_and(|p| p.max_replications > MAX_REPLICATIONS) {
            return Err(format!("at most {MAX_REPLICATIONS} replications per request"));
        }
        monte_carlo::check_config(&c)?;
        Ok(c)
    }

    /// Runs a calculation outside the asynchronous executor.
    async fn heavy<T: Send + 'static>(&self, f: impl FnOnce(&Hub) -> Result<T, String> + Send + 'static) -> Result<T, String> {
        let hub = self.hub.clone();
        tokio::task::spawn_blocking(move || f(&hub)).await.map_err(|e| format!("calculation failed: {e}"))?
    }

    fn edit(&self, id: Option<&str>, ops: &[EditOp]) -> ToolResult {
        reply(self.hub.remote_edit(id, ops))
    }

    fn scenario(&self, id: Option<&str>) -> Result<Scenario, String> {
        let id = self.hub.resolve(id)?;
        let s = self.hub.read()?;
        s.project.scenarios.iter().find(|x| x.id == id).cloned().ok_or_else(|| "unknown scenario".into())
    }
}

#[tool_router]
impl FlowServer {
    pub fn new(hub: Arc<Hub>) -> Self {
        Self { hub, tool_router: Self::tool_router() }
    }

    #[tool(description = "Returns the project settings and the complete graph of a scenario.", annotations(read_only_hint = true))]
    async fn get_model(&self, Parameters(p): Parameters<ScenarioParams>) -> ToolResult {
        self.used("get_model");
        reply(self.scenario(p.scenario_id.as_deref()).and_then(|mut s| {
            s.last_result = None;
            let st = self.hub.read()?;
            Ok(json!({
                "project": st.project.meta,
                "settings": st.project.settings,
                "active_scenario": st.project.active_scenario,
                "scenario": s,
            }))
        }))
    }

    #[tool(
        description = "Checks a scenario: dead ends, cycles without exit, orphan nodes, invalid rates or missing resources.",
        annotations(read_only_hint = true)
    )]
    async fn validate_model(&self, Parameters(p): Parameters<ScenarioParams>) -> ToolResult {
        self.used("validate_model");
        reply(self.scenario(p.scenario_id.as_deref()).map(|s| {
            let issues = validate(&s);
            json!({ "scenario_id": s.id, "valid": !issues.iter().any(|i| i.severity == Severity::Error), "issues": issues })
        }))
    }

    #[tool(description = "Lists the scenarios of the project with their latest indicators.", annotations(read_only_hint = true))]
    async fn list_scenarios(&self) -> ToolResult {
        self.used("list_scenarios");
        reply(self.hub.read().map(|st| {
            let list: Vec<Value> = st
                .project
                .scenarios
                .iter()
                .map(|s| {
                    let k = |n: &str| s.last_result.as_ref().and_then(|r| r.kpi(n));
                    json!({
                        "id": s.id, "name": s.name, "description": s.description, "origin": s.origin, "locked": s.locked,
                        "nodes": s.nodes.len(), "edges": s.edges.len(),
                        "active": s.id == st.project.active_scenario,
                        "has_result": s.last_result.is_some(), "result_stale": s.result_stale,
                        "wait_p95_sec": k("wait_p95"), "throughput_per_hour": k("throughput_per_hour"),
                        "total_cost_per_hour": k("total_cost_per_hour"),
                    })
                })
                .collect();
            json!({ "scenarios": list })
        }))
    }

    #[tool(description = "Activates a scenario and shows it on screen.")]
    async fn select_scenario(&self, Parameters(p): Parameters<SelectParams>) -> ToolResult {
        self.used("select_scenario");
        reply(self.hub.select_scenario(&p.scenario_id, Origin::Mcp).map(|()| json!({ "active_scenario": p.scenario_id })))
    }

    #[tool(description = "Copies a scenario into a new editable variant and activates it.")]
    async fn clone_scenario(&self, Parameters(p): Parameters<CloneParams>) -> ToolResult {
        self.used("clone_scenario");
        reply(
            self.hub
                .resolve(p.scenario_id.as_deref())
                .and_then(|id| self.hub.clone_scenario(&id, p.name, Origin::Mcp))
                .map(|id| json!({ "scenario_id": id })),
        )
    }

    #[tool(description = "Creates a scenario from a full specification of nodes, connections and schedules, and activates it.")]
    async fn create_scenario_from_spec(&self, Parameters(p): Parameters<CreateParams>) -> ToolResult {
        self.used("create_scenario_from_spec");
        let mut s = Scenario::empty("", if p.name.trim().is_empty() { "MCP".into() } else { p.name });
        (s.description, s.nodes, s.edges, s.schedules, s.notes) = (p.description, p.nodes, p.edges, p.schedules, p.notes);
        s.origin = ScenarioOrigin::Mcp;
        reply(self.hub.create_scenario(s, Origin::Mcp).and_then(|id| {
            let issues = validate(&self.scenario(Some(&id))?);
            Ok(json!({ "scenario_id": id, "issues": issues }))
        }))
    }

    #[tool(description = "Creates a node, or replaces the one with the same id. Use patch_node in apply_batch_edits for partial changes.")]
    async fn upsert_node(&self, Parameters(p): Parameters<UpsertNodeParams>) -> ToolResult {
        self.used("upsert_node");
        self.edit(p.scenario_id.as_deref(), &[EditOp::UpsertNode { node: p.node }])
    }

    #[tool(description = "Deletes a node with its connections and references.")]
    async fn delete_node(&self, Parameters(p): Parameters<DeleteParams>) -> ToolResult {
        self.used("delete_node");
        self.edit(p.scenario_id.as_deref(), &[EditOp::DeleteNode { id: p.id }])
    }

    #[tool(description = "Creates or updates a connection, including its routing weight or condition.")]
    async fn set_edge(&self, Parameters(p): Parameters<SetEdgeParams>) -> ToolResult {
        self.used("set_edge");
        self.edit(p.scenario_id.as_deref(), &[EditOp::SetEdge { edge: p.edge }])
    }

    #[tool(description = "Deletes a connection.")]
    async fn delete_edge(&self, Parameters(p): Parameters<DeleteParams>) -> ToolResult {
        self.used("delete_edge");
        self.edit(p.scenario_id.as_deref(), &[EditOp::DeleteEdge { id: p.id }])
    }

    #[tool(
        description = "Applies several edits as one transaction: upsert_node, patch_node, delete_node, set_edge, delete_edge, upsert_schedule, delete_schedule, upsert_note, delete_note. If one fails, nothing changes. The user can undo the whole batch at once."
    )]
    async fn apply_batch_edits(&self, Parameters(p): Parameters<BatchParams>) -> ToolResult {
        self.used("apply_batch_edits");
        if p.operations.is_empty() || p.operations.len() > 500 {
            return reply::<Touched>(Err("send between 1 and 500 operations".into()));
        }
        self.edit(p.scenario_id.as_deref(), &p.operations)
    }

    #[tool(description = "Controls the live playback shown on screen: play, pause, step, reset, speed and going to an instant.")]
    async fn control_live_playback(&self, Parameters(p): Parameters<PlaybackParams>) -> ToolResult {
        self.used("control_live_playback");
        if let Some(s) = p.speed_multiplier {
            if !(s.is_finite() && (0.0..=100_000.0).contains(&s)) {
                return reply::<()>(Err("`speed_multiplier` must be between 0 and 100000".into()));
            }
            self.hub.live(LiveCommand::Speed(s));
        }
        match p.action {
            Some(PlaybackAction::Play) => self.hub.live(LiveCommand::Play),
            Some(PlaybackAction::Pause) => self.hub.live(LiveCommand::Pause),
            Some(PlaybackAction::Step) => self.hub.live(LiveCommand::Step),
            Some(PlaybackAction::Reset) => self.hub.live(LiveCommand::Reset),
            None => {}
        }
        if let Some(t) = p.until_sec {
            if !(0.0..=1e10).contains(&t) {
                return reply::<()>(Err("`until_sec` must be between 0 and 1e10".into()));
            }
            self.hub.live(LiveCommand::Until(t));
        }
        // The player publishes its new state within a couple of frames.
        tokio::time::sleep(std::time::Duration::from_millis(80)).await;
        reply(Ok(self.hub.live_status()))
    }

    #[tool(description = "Runs a Monte Carlo experiment and returns indicators with 95% confidence intervals.")]
    async fn run_monte_carlo(&self, Parameters(p): Parameters<RunParams>) -> ToolResult {
        self.used("run_monte_carlo");
        let prep = self
            .config(RunOverrides {
                horizon_sec: p.horizon_sec,
                replications: p.replications,
                warmup_sec: p.warmup_sec,
                auto_warmup: p.auto_warmup,
                precision: p.precision,
                seed: p.seed,
            })
            .and_then(|c| Ok((self.hub.resolve(p.scenario_id.as_deref())?, c)));
        match prep {
            Ok((id, c)) => reply(self.heavy(move |h| h.run_monte_carlo(&id, &c, Origin::Mcp)).await.map(|r| brief(&r))),
            Err(e) => reply::<()>(Err(e)),
        }
    }

    #[tool(
        description = "Ranks stations and shared resources by severity, explains the root cause (capacity_saturation, high_variability, downstream_blocking or shared_resource_starvation) and sums up the results in plain words. Simulates the scenario if its results are missing or outdated."
    )]
    async fn diagnose_bottlenecks(&self, Parameters(p): Parameters<ScenarioParams>) -> ToolResult {
        self.used("diagnose_bottlenecks");
        let sc = match self.scenario(p.scenario_id.as_deref()) {
            Ok(s) => s,
            Err(e) => return reply::<()>(Err(e)),
        };
        let result = match sc.last_result {
            Some(r) if !sc.result_stale => Ok(*r),
            _ => match self.config(RunOverrides::default()) {
                Ok(c) => {
                    let id = sc.id.clone();
                    self.heavy(move |h| h.run_monte_carlo(&id, &c, Origin::Mcp)).await
                }
                Err(e) => Err(e),
            },
        };
        reply(result.map(|r| {
            let named: Vec<Value> = r
                .bottlenecks
                .iter()
                .map(|b| {
                    let mut v = json!(b);
                    v["name"] = json!(sc.nodes.iter().find(|n| n.id == b.node_id).map(|n| &n.name));
                    v
                })
                .collect();
            let summary = self.hub.summary(&sc.id, Lang::En).unwrap_or_default();
            json!({ "scenario_id": sc.id, "replications": r.config.replications, "bottlenecks": named, "summary": summary })
        }))
    }

    #[tool(
        description = "Compares scenarios on identical random streams. Returns paired differences against the first scenario with 95% intervals, significance and the list of model changes."
    )]
    async fn compare_scenarios(&self, Parameters(p): Parameters<CompareParams>) -> ToolResult {
        self.used("compare_scenarios");
        let run = RunOverrides {
            horizon_sec: p.horizon_sec,
            replications: p.replications,
            warmup_sec: p.warmup_sec,
            auto_warmup: p.auto_warmup,
            precision: p.precision,
            seed: p.seed,
        };
        let c = match self.config(run) {
            Ok(c) => c,
            Err(e) => return reply::<()>(Err(e)),
        };
        reply(self.heavy(move |h| h.compare(&p.scenario_ids, &c, Origin::Mcp)).await.map(|r| {
            let items: Vec<Value> = r
                .items
                .iter()
                .map(|i| {
                    let kpis: serde_json::Map<String, Value> = i.result.kpis.iter().map(|(k, e)| (k.clone(), estimate(e))).collect();
                    json!({ "scenario_id": i.scenario_id, "name": i.name, "kpis": kpis, "deltas": i.deltas, "diff": i.diff })
                })
                .collect();
            json!({ "config": r.config, "items": items })
        }))
    }

    #[tool(
        description = "Searches the best capacities within the given ranges and returns the Pareto frontier of operating cost versus P95 wait and percentage outside the SLA, with the cheapest one that meets every limit."
    )]
    async fn optimize_configuration(&self, Parameters(p): Parameters<OptimizeParams>) -> ToolResult {
        self.used("optimize_configuration");
        let prep = self
            .config(RunOverrides { replications: p.run.replications.or(Some(10)), ..p.run })
            .and_then(|c| Ok((self.hub.resolve(p.scenario_id.as_deref())?, c)));
        let (id, run) = match prep {
            Ok(x) => x,
            Err(e) => return reply::<()>(Err(e)),
        };
        let req = OptimizeRequest {
            variables: p.variables,
            max_budget: p.max_budget,
            target_sla_sec: p.target_sla_sec,
            min_sla_pct: p.min_sla_pct,
            constraints: p.constraints,
            run,
            max_evaluations: p.max_evaluations,
        };
        reply(self.heavy(move |h| h.optimize(&id, &req, Origin::Mcp)).await.map(|r| {
            let front: Vec<&Candidate> = r.candidates.iter().filter(|c| c.pareto_wait || c.pareto_sla).collect();
            json!({
                "scenario_id": r.scenario_id,
                "evaluations": r.evaluations,
                "cost_is_capacity": r.cost_is_capacity,
                "current": r.current.map(|i| &r.candidates[i]),
                "recommended": r.recommended.map(|i| &r.candidates[i]),
                "pareto": front,
            })
        }))
    }

    #[tool(description = "Deletes a scenario that is not locked. The user can undo it.", annotations(destructive_hint = true))]
    async fn delete_scenario(&self, Parameters(p): Parameters<SelectParams>) -> ToolResult {
        self.used("delete_scenario");
        reply(self.hub.delete_scenario(&p.scenario_id, Origin::Mcp).and_then(|()| {
            Ok(json!({ "deleted": p.scenario_id, "active_scenario": self.hub.read()?.project.active_scenario }))
        }))
    }

    #[tool(
        description = "Changes the name and description of the project, its units, its calendar (start date, monthly seasonality, holidays and special days) and the default settings of the simulations. The user can undo it."
    )]
    async fn update_project_settings(&self, Parameters(p): Parameters<SettingsParams>) -> ToolResult {
        self.used("update_project_settings");
        let next = self.hub.read().map(|s| (s.project.meta.clone(), s.project.settings.clone())).map(|(meta, old)| {
            let meta = ProjectMeta {
                name: p.name.map(|n| n.trim().to_string()).filter(|n| !n.is_empty()).unwrap_or(meta.name),
                description: p.description.unwrap_or(meta.description),
                author: p.author.unwrap_or(meta.author),
                ..meta
            };
            let settings = ProjectSettings {
                time_unit: p.time_unit.unwrap_or(old.time_unit),
                currency: p.currency.unwrap_or(old.currency),
                calendar: p.calendar.unwrap_or(old.calendar),
                run: overridden(&old.run, p.run),
            };
            (meta, settings)
        });
        reply(next.and_then(|(meta, settings)| {
            self.hub.update_meta(meta.clone(), settings.clone(), Origin::Mcp)?;
            Ok(json!({ "project": meta, "settings": settings }))
        }))
    }

    #[tool(
        description = "Fits probability distributions to observed values by maximum likelihood and tests them (Kolmogorov-Smirnov and Anderson-Darling). Each distribution can be used as it is in a node. One with the verdict `rejected` does not describe the data; the empirical one is always valid.",
        annotations(read_only_hint = true)
    )]
    async fn fit_distribution(&self, Parameters(p): Parameters<FitParams>) -> ToolResult {
        self.used("fit_distribution");
        if p.samples.len() > MAX_SAMPLES {
            return reply::<()>(Err(format!("send at most {MAX_SAMPLES} values")));
        }
        reply(self.heavy(move |_| fit::fit(&p.samples)).await.map(|r| {
            let list: Vec<Value> = r
                .candidates
                .iter()
                .map(|c| json!({ "distribution": c.distribution, "verdict": c.verdict, "aic": c.aic, "ks": c.ks, "ks_p": c.ks_p, "ad": c.ad, "ad_p": c.ad_p }))
                .collect();
            json!({
                "count": r.count, "mean": r.mean, "std_dev": r.std_dev, "min": r.min, "p50": r.p50, "p95": r.p95, "max": r.max,
                "candidates": list, "empirical": r.empirical, "notes": r.notes, "significance": fit::ALPHA,
            })
        }))
    }

    #[tool(
        description = "Shows how much the results depend on each parameter, on identical random streams: `tornado` moves each one between two values, `sweep` goes through the values of one and `grid` combines two. Every change is given with the half-width of its 95% interval."
    )]
    async fn analyze_sensitivity(&self, Parameters(p): Parameters<SensitivityParams>) -> ToolResult {
        self.used("analyze_sensitivity");
        let prep = self.config(p.run).and_then(|c| Ok((self.hub.resolve(p.scenario_id.as_deref())?, c)));
        let (id, run) = match prep {
            Ok(x) => x,
            Err(e) => return reply::<()>(Err(e)),
        };
        let req = SensitivityRequest { mode: p.mode, parameters: p.parameters, run };
        reply(self.heavy(move |h| h.sensitivity(&id, &req, Origin::Mcp)).await.and_then(|r| {
            let wanted: Vec<&str> = if p.kpis.is_empty() { MAIN_KPIS.to_vec() } else { p.kpis.iter().map(String::as_str).collect() };
            if let Some(x) = wanted.iter().find(|w| !monte_carlo::KPIS.contains(w)) {
                return Err(format!("unknown indicator `{x}`; use {}", monte_carlo::KPIS.join(", ")));
            }
            let shown = |list: &[Option<Reading>]| -> serde_json::Map<String, Value> {
                let all = r.kpis.iter().zip(list).filter(|(k, _)| wanted.contains(&k.as_str()));
                all.filter_map(|(k, v)| v.map(|[mean, half]| (k.clone(), json!({ "mean": mean, "ci95_half_width": half })))).collect()
            };
            let points: Vec<Value> = r
                .points
                .iter()
                .map(|x| json!({ "values": x.values, "kpis": shown(&x.readings), "changes": shown(&x.changes), "failed_replications": x.failed_replications }))
                .collect();
            Ok(json!({ "scenario_id": r.scenario_id, "mode": r.mode, "parameters": r.parameters, "current": r.current, "base": shown(&r.base.readings), "points": points }))
        }))
    }

    #[tool(
        description = "Proposes how many units a station or a pool needs in each hour of the week so that enough entities wait no longer than a target, and checks it by simulating. With `apply_as` it creates a scenario with the proposed shift."
    )]
    async fn size_shifts(&self, Parameters(p): Parameters<SizeShiftsParams>) -> ToolResult {
        self.used("size_shifts");
        let prep = self.config(p.run).and_then(|c| Ok((self.hub.resolve(p.scenario_id.as_deref())?, c)));
        let (id, run) = match prep {
            Ok(x) => x,
            Err(e) => return reply::<()>(Err(e)),
        };
        let d = SizingRequest::default();
        let req = SizingRequest {
            node_id: p.node_id,
            target_wait_sec: p.target_wait_sec.unwrap_or(d.target_wait_sec),
            target_level_pct: p.target_level_pct.unwrap_or(d.target_level_pct),
            block_hours: p.block_hours.unwrap_or(d.block_hours),
            min_units: p.min_units.unwrap_or(d.min_units),
            max_units: p.max_units.unwrap_or(d.max_units),
            keep_closed: p.keep_closed.unwrap_or(d.keep_closed),
            run,
        };
        let done = self.heavy(move |h| h.size_shifts(&id, &req, Origin::Mcp)).await;
        reply(done.and_then(|r| {
            let created = p.apply_as.map(|n| self.hub.apply_sizing(if n.trim().is_empty() { "MCP" } else { n.trim() }, Origin::Mcp)).transpose()?;
            let service = |s: &sizing::Service| {
                json!({
                    "within_target_pct": s.overall_pct, "wait_mean_sec": s.wait_mean_sec, "unit_hours_per_week": s.unit_hours,
                    "operating_cost_per_hour": s.operating_cost_per_hour, "failed_replications": s.failed_replications,
                })
            };
            Ok(json!({
                "scenario_id": r.scenario_id, "node_id": r.request.node_id, "units": r.units, "previous_units": r.previous,
                "before": service(&r.before), "after": service(&r.after), "hours_below_target": r.short,
                "simulations": r.simulations, "created_scenario": created,
            }))
        }))
    }

    #[tool(
        description = "Exact results of queueing theory for M/M/c, M/M/c/K, Erlang B, Erlang A and M/G/1, and the fewest servers that reach a service level. It does not use the project.",
        annotations(read_only_hint = true)
    )]
    async fn queue_calculator(&self, Parameters(p): Parameters<QueueRequest>) -> ToolResult {
        self.used("queue_calculator");
        reply::<QueueReport>(queueing::analyze(&p))
    }

    #[tool(
        description = "Tells whether queueing theory describes a scenario and, if its results are up to date, compares them with the exact ones. Otherwise it lists which assumptions are not met.",
        annotations(read_only_hint = true)
    )]
    async fn check_queueing_theory(&self, Parameters(p): Parameters<ScenarioParams>) -> ToolResult {
        self.used("check_queueing_theory");
        reply(self.hub.resolve(p.scenario_id.as_deref()).and_then(|id| self.hub.check_theory(&id)))
    }

    #[tool(
        description = "Returns the latest results of the scenarios as a table: indicator, unit, mean, 95% interval, deviation, minimum, maximum and replications, for the whole system and for each block. Durations are in the time unit of the project.",
        annotations(read_only_hint = true)
    )]
    async fn get_results_table(&self, Parameters(p): Parameters<TableParams>) -> ToolResult {
        self.used("get_results_table");
        reply(self.hub.results_table(&p.scenario_ids, Lang::En).and_then(|mut rows| {
            if p.system_only {
                let head = rows.remove(0);
                rows.retain(|r| matches!(&r[1], report::Cell::Text(t) if t.is_empty()));
                rows.insert(0, head);
            }
            if rows.len() < 2 {
                return Err("there are no results: use run_monte_carlo first".into());
            }
            Ok(match p.format {
                TableFormat::Csv => json!({ "csv": report::csv(Lang::En, &rows) }),
                TableFormat::Rows => json!({ "columns": rows[0], "rows": &rows[1..] }),
            })
        }))
    }

    #[tool(description = "Saves the project in the file that it already has. A project that was never saved has to be saved first by the user.")]
    async fn save_project(&self) -> ToolResult {
        self.used("save_project");
        reply(self.heavy(|h| h.save_in_place()).await.map(|path| json!({ "saved": path })))
    }
}

#[tool_handler(router = self.tool_router)]
impl ServerHandler for FlowServer {
    fn get_info(&self) -> rmcp::model::ServerConfig {
        let mut me = Implementation::new("flowaxis", env!("CARGO_PKG_VERSION"));
        me.title = Some("FlowAxis".into());
        rmcp::model::ServerConfig::new(ServerCapabilities::builder().enable_tools().enable_resources().build())
            .with_server_info(me)
            .with_instructions(INSTRUCTIONS)
    }

    async fn list_resources(
        &self,
        _: Option<PaginatedRequestParams>,
        _: RequestContext<RoleServer>,
    ) -> Result<ListResourcesResult, ErrorData> {
        let r = |uri: &str, name: &str, text: &str| Resource::new(uri, name).with_description(text).with_mime_type("application/json");
        Ok(ListResourcesResult::with_all_items(vec![
            r(MODEL_URI, "Current model", "Project settings and the active scenario."),
            r(RESULT_URI, "Latest simulation", "Latest Monte Carlo results, 95% intervals and bottleneck diagnosis of the active scenario."),
            r(SCHEMA_URI, "Model schema", "JSON Schema of nodes, distributions, routing rules and edit operations."),
        ]))
    }

    async fn read_resource(
        &self,
        request: ReadResourceRequestParams,
        _: RequestContext<RoleServer>,
    ) -> Result<ReadResourceResponse, ErrorData> {
        self.used(&request.uri);
        let internal = |e: String| ErrorData::internal_error(e, None);
        let value = match request.uri.as_str() {
            MODEL_URI => {
                let mut s = self.scenario(None).map_err(internal)?;
                s.last_result = None;
                let st = self.hub.read().map_err(internal)?;
                json!({
                    "schema_version": st.project.schema_version,
                    "meta": st.project.meta,
                    "settings": st.project.settings,
                    "scenarios": st.project.scenarios.iter().map(|x| json!({ "id": x.id, "name": x.name, "locked": x.locked })).collect::<Vec<_>>(),
                    "active_scenario": s,
                })
            }
            RESULT_URI => {
                let s = self.scenario(None).map_err(internal)?;
                json!({ "scenario_id": s.id, "name": s.name, "stale": s.result_stale, "result": s.last_result.map(|r| compact(json!(r))) })
            }
            SCHEMA_URI => json!({
                "scenario": schemars::schema_for!(CreateParams),
                "edit_operation": schemars::schema_for!(EditOp),
            }),
            other => return Err(ErrorData::resource_not_found(format!("unknown resource `{other}`"), None)),
        };
        let text = ResourceContents::text(value.to_string(), request.uri).with_mime_type("application/json");
        Ok(ReadResourceResult::new(vec![text]).into())
    }
}
