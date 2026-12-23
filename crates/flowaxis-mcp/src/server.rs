//! Model Context Protocol server: typed tools and resources over the hub.
//!
//! Every tool validates its arguments before touching the project, and none of
//! them executes code or reaches the network or the file system.

use crate::hub::{Hub, HubEvent, Origin};
use crate::live::LiveCommand;
use flowaxis_core::edit::{EditOp, Touched};
use flowaxis_core::optimize::{Candidate, Variable};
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
Edits aimed at a locked scenario are redirected to an unlocked variant, whose id is returned. \
Read flowaxis://schema/nodes for the exact definition of nodes, distributions and rules.";

/// Heavy limits for requests that arrive through the protocol.
const MAX_REPLICATIONS: u32 = 2_000;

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
}

/// Run settings; omitted values come from the project.
#[derive(Debug, Default, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct RunParams {
    #[serde(default)]
    pub scenario_id: Option<String>,
    /// Measured time after the warm-up, in seconds.
    #[serde(default)]
    pub horizon_sec: Option<f64>,
    #[serde(default)]
    pub replications: Option<u32>,
    #[serde(default)]
    pub warmup_sec: Option<f64>,
    #[serde(default)]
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
    pub seed: Option<u64>,
}

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct OptimizeParams {
    #[serde(default)]
    pub scenario_id: Option<String>,
    /// Stations and pools whose capacity can change, with their ranges.
    pub variables: Vec<Variable>,
    /// Maximum operating cost per hour.
    #[serde(default)]
    pub max_budget: Option<f64>,
    /// Lead-time target in seconds that at least 95% of entities must meet.
    #[serde(default)]
    pub target_sla_sec: Option<f64>,
    /// Replications per configuration. Default 10.
    #[serde(default)]
    pub replications: Option<u32>,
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

impl FlowServer {
    fn used(&self, tool: &str) {
        self.hub.emit(HubEvent::McpActivity { tool: tool.into() });
    }

    fn config(&self, h: Option<f64>, n: Option<u32>, w: Option<f64>, seed: Option<u64>) -> Result<RunConfig, String> {
        let base = self.hub.read()?.project.settings.run.clone();
        let c = RunConfig {
            horizon_sec: h.unwrap_or(base.horizon_sec),
            warmup_sec: w.unwrap_or(base.warmup_sec),
            auto_warmup: base.auto_warmup && w.is_none(),
            replications: n.unwrap_or(base.replications),
            precision: base.precision.clone().filter(|_| n.is_none()),
            seed: seed.unwrap_or(base.seed),
            max_threads: base.max_threads,
        };
        if c.replications > MAX_REPLICATIONS {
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
        (s.description, s.nodes, s.edges, s.schedules) = (p.description, p.nodes, p.edges, p.schedules);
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
        description = "Applies several edits as one transaction: upsert_node, patch_node, delete_node, set_edge, delete_edge, upsert_schedule, delete_schedule. If one fails, nothing changes. The user can undo the whole batch at once."
    )]
    async fn apply_batch_edits(&self, Parameters(p): Parameters<BatchParams>) -> ToolResult {
        self.used("apply_batch_edits");
        if p.operations.is_empty() || p.operations.len() > 500 {
            return reply::<Touched>(Err("send between 1 and 500 operations".into()));
        }
        self.edit(p.scenario_id.as_deref(), &p.operations)
    }

    #[tool(description = "Controls the live playback shown on screen: play, pause, step, reset and speed.")]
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
        // The player publishes its new state within a couple of frames.
        tokio::time::sleep(std::time::Duration::from_millis(80)).await;
        reply(Ok(self.hub.live_status()))
    }

    #[tool(description = "Runs a Monte Carlo experiment and returns indicators with 95% confidence intervals.")]
    async fn run_monte_carlo(&self, Parameters(p): Parameters<RunParams>) -> ToolResult {
        self.used("run_monte_carlo");
        let prep = self
            .config(p.horizon_sec, p.replications, p.warmup_sec, p.seed)
            .and_then(|c| Ok((self.hub.resolve(p.scenario_id.as_deref())?, c)));
        match prep {
            Ok((id, c)) => reply(self.heavy(move |h| h.run_monte_carlo(&id, &c, Origin::Mcp)).await.map(|r| brief(&r))),
            Err(e) => reply::<()>(Err(e)),
        }
    }

    #[tool(
        description = "Ranks stations and shared resources by severity and explains the root cause: capacity_saturation, high_variability, downstream_blocking or shared_resource_starvation. Simulates the scenario if its results are missing or outdated."
    )]
    async fn diagnose_bottlenecks(&self, Parameters(p): Parameters<ScenarioParams>) -> ToolResult {
        self.used("diagnose_bottlenecks");
        let sc = match self.scenario(p.scenario_id.as_deref()) {
            Ok(s) => s,
            Err(e) => return reply::<()>(Err(e)),
        };
        let result = match sc.last_result {
            Some(r) if !sc.result_stale => Ok(*r),
            _ => match self.config(None, None, None, None) {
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
            json!({ "scenario_id": sc.id, "replications": r.config.replications, "bottlenecks": named })
        }))
    }

    #[tool(
        description = "Compares scenarios on identical random streams. Returns paired differences against the first scenario with 95% intervals, significance and the list of model changes."
    )]
    async fn compare_scenarios(&self, Parameters(p): Parameters<CompareParams>) -> ToolResult {
        self.used("compare_scenarios");
        let c = match self.config(p.horizon_sec, p.replications, p.warmup_sec, p.seed) {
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
        description = "Searches the best capacities within the given ranges and returns the Pareto frontier of operating cost versus P95 wait and percentage outside the SLA."
    )]
    async fn optimize_configuration(&self, Parameters(p): Parameters<OptimizeParams>) -> ToolResult {
        self.used("optimize_configuration");
        let prep = self
            .config(None, Some(p.replications.unwrap_or(10)), None, None)
            .and_then(|c| Ok((self.hub.resolve(p.scenario_id.as_deref())?, c)));
        let (id, run) = match prep {
            Ok(x) => x,
            Err(e) => return reply::<()>(Err(e)),
        };
        let req = OptimizeRequest {
            variables: p.variables,
            max_budget: p.max_budget,
            target_sla_sec: p.target_sla_sec,
            min_sla_pct: None,
            constraints: vec![],
            run,
            max_evaluations: None,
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
