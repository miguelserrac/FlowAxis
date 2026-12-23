//! End-to-end tests of the protocol server over HTTP and over the stdio bridge.

use flowaxis_core::edit::capacity_of;
use flowaxis_core::templates::{build, Lang, Template};
use flowaxis_mcp::bridge::Bridge;
use flowaxis_mcp::http::Endpoint;
use flowaxis_mcp::{EventSink, Hub, HubEvent, Origin};
use serde_json::{json, Value};
use std::sync::{Arc, Mutex};
use tokio::io::{AsyncReadExt, AsyncWriteExt, BufReader};
use tokio::net::TcpStream;

#[derive(Default)]
struct Recorder(Mutex<Vec<String>>);

impl EventSink for Recorder {
    fn emit(&self, e: HubEvent) {
        let v = serde_json::to_value(&e).unwrap();
        let mut label = v["type"].as_str().unwrap().to_string();
        if let HubEvent::ProjectChanged { origin: Origin::Mcp, touched, .. } = &e {
            label = format!("mcp:{}", touched.nodes.join(","));
        }
        self.0.lock().unwrap().push(label);
    }
}

impl Recorder {
    fn has(&self, s: &str) -> bool {
        self.0.lock().unwrap().iter().any(|x| x == s)
    }
}

struct Client {
    hub: Arc<Hub>,
    events: Arc<Recorder>,
    endpoint: Endpoint,
}

impl Client {
    async fn new() -> Self {
        let events = Arc::new(Recorder::default());
        let hub = Hub::new(build(Template::Clinic, Lang::Es), events.clone());
        let endpoint = Endpoint::start(hub.clone(), 0).await.unwrap();
        Self { hub, events, endpoint }
    }

    /// Minimal HTTP/1.1 exchange: status code and body.
    async fn post(&self, body: &str, extra: &str) -> (u16, String) {
        let mut s = TcpStream::connect(self.endpoint.address).await.unwrap();
        let host = if extra.contains("Host:") { String::new() } else { format!("Host: {}\r\n", self.endpoint.address) };
        let head = format!(
            "POST /mcp HTTP/1.1\r\n{host}Content-Type: application/json\r\nAccept: application/json, text/event-stream\r\nMCP-Protocol-Version: 2025-06-18\r\n{extra}Connection: close\r\nContent-Length: {}\r\n\r\n",
            body.len()
        );
        s.write_all(head.as_bytes()).await.unwrap();
        s.write_all(body.as_bytes()).await.unwrap();
        let mut out = String::new();
        s.read_to_string(&mut out).await.unwrap();
        let status = out.split(' ').nth(1).unwrap().parse().unwrap();
        (status, out.split_once("\r\n\r\n").unwrap().1.to_string())
    }

    async fn rpc(&self, method: &str, params: Value) -> Value {
        let (status, body) = self.post(&json!({"jsonrpc": "2.0", "id": 1, "method": method, "params": params}).to_string(), "").await;
        assert_eq!(status, 200, "{body}");
        let start = body.find('{').unwrap();
        let end = body.rfind('}').unwrap();
        serde_json::from_str(&body[start..=end]).unwrap()
    }

    async fn call(&self, tool: &str, args: Value) -> Value {
        let r = self.rpc("tools/call", json!({"name": tool, "arguments": args})).await;
        assert!(r.get("error").is_none(), "{tool}: {r}");
        assert_ne!(r["result"]["isError"], json!(true), "{tool}: {r}");
        r["result"]["structuredContent"].clone()
    }

    async fn call_error(&self, tool: &str, args: Value) -> String {
        let r = self.rpc("tools/call", json!({"name": tool, "arguments": args})).await;
        if let Some(e) = r.get("error") {
            return e["message"].as_str().unwrap().to_string();
        }
        assert_eq!(r["result"]["isError"], json!(true), "{tool} should fail: {r}");
        // Malformed arguments are reported as text by the protocol layer.
        let own = &r["result"]["structuredContent"]["error"];
        own.as_str().or(r["result"]["content"][0]["text"].as_str()).unwrap_or_default().to_string()
    }

    fn base_unchanged(&self) -> bool {
        self.hub.read().unwrap().project.scenarios[0] == build(Template::Clinic, Lang::Es).scenarios[0]
    }
}

const SHORT: (f64, u32) = (172_800.0, 4);

#[tokio::test(flavor = "multi_thread")]
async fn handshake_lists_every_tool_and_resource() {
    let c = Client::new().await;
    let init = json!({"protocolVersion": "2025-06-18", "capabilities": {}, "clientInfo": {"name": "test", "version": "1"}});
    let r = c.rpc("initialize", init).await;
    assert_eq!(r["result"]["serverInfo"]["name"], "flowaxis");
    let tools = c.rpc("tools/list", json!({})).await;
    let mut names: Vec<String> =
        tools["result"]["tools"].as_array().unwrap().iter().map(|t| t["name"].as_str().unwrap().to_string()).collect();
    names.sort();
    assert_eq!(
        names,
        [
            "analyze_sensitivity", "apply_batch_edits", "check_queueing_theory", "clone_scenario", "compare_scenarios",
            "control_live_playback", "create_scenario_from_spec", "delete_edge", "delete_node", "delete_scenario",
            "diagnose_bottlenecks", "fit_distribution", "get_model", "get_results_table", "list_scenarios",
            "optimize_configuration", "queue_calculator", "run_monte_carlo", "save_project", "select_scenario", "set_edge",
            "size_shifts", "update_project_settings", "upsert_node", "validate_model",
        ]
    );
    for t in tools["result"]["tools"].as_array().unwrap() {
        assert_eq!(t["inputSchema"]["type"], "object", "{t}");
        assert!(t["description"].as_str().is_some_and(|d| d.len() > 10));
    }
    let res = c.rpc("resources/list", json!({})).await;
    for r in res["result"]["resources"].as_array().unwrap() {
        let read = c.rpc("resources/read", json!({"uri": r["uri"]})).await;
        let text = read["result"]["contents"][0]["text"].as_str().unwrap();
        assert!(serde_json::from_str::<Value>(text).unwrap().is_object());
    }
    let schema = c.rpc("resources/read", json!({"uri": "flowaxis://schema/nodes"})).await.to_string();
    for word in ["nhpp", "join_shortest_queue", "truncated_normal", "preempt_resume", "reneging", "mtbf", "seize", "alternatives", "assembly", "appointments", "priority_preemption", "max_wait_sec", "upsert_note", "frame"] {
        assert!(schema.contains(word), "schema without {word}");
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn only_local_non_browser_requests_are_served() {
    let c = Client::new().await;
    assert!(c.endpoint.address.ip().is_loopback());
    let body = json!({"jsonrpc": "2.0", "id": 1, "method": "tools/list", "params": {}}).to_string();
    assert_eq!(c.post(&body, "").await.0, 200);
    assert_eq!(c.post(&body, "Origin: https://example.com\r\n").await.0, 403);
    assert_eq!(c.post(&body, "Host: attacker.example\r\n").await.0, 403);
}

#[tokio::test(flavor = "multi_thread")]
async fn edits_on_the_locked_base_go_to_a_variant() {
    let c = Client::new().await;
    let ops = json!([
        {"op": "patch_node", "id": "triage", "patch": {"config": {"capacity": 3}}},
        {"op": "patch_node", "id": "boxes", "patch": {"config": {"capacity": 10}}}
    ]);
    let r = c.call("apply_batch_edits", json!({"operations": ops})).await;
    let variant = r["scenario_id"].as_str().unwrap().to_string();
    assert_eq!((r["redirected_from"].as_str(), r["scenario_name"].as_str()), (Some("base"), Some("Propuesta MCP")));
    assert!(c.base_unchanged());
    assert!(c.events.has("mcp:boxes,triage"));
    {
        let s = c.hub.read().unwrap();
        assert_eq!(s.project.active_scenario, variant);
        let v = s.project.scenarios.iter().find(|x| x.id == variant).unwrap();
        assert_eq!((capacity_of(v, "triage"), capacity_of(v, "boxes")), (Some(3), Some(10)));
    }
    // A second edit aimed at the base reuses the same variant.
    let r = c.call("delete_node", json!({"scenario_id": "base", "id": "doctors"})).await;
    assert_eq!(r["scenario_id"].as_str(), Some(variant.as_str()));
    let n = c.hub.read().unwrap().project.scenarios.len();

    // Undo restores the pool, and then removes the variant altogether.
    c.hub.undo_remote().unwrap();
    assert!(c.hub.read().unwrap().project.scenarios.iter().any(|s| s.id == variant && s.node("doctors").is_some()));
    c.hub.undo_remote().unwrap();
    let s = c.hub.read().unwrap();
    assert_eq!((s.project.scenarios.len(), s.project.active_scenario.as_str()), (n - 1, "base"));
    drop(s);
    assert!(c.hub.undo_remote().is_err() && c.base_unchanged());
}

#[tokio::test(flavor = "multi_thread")]
async fn rejected_batches_change_nothing() {
    let c = Client::new().await;
    let before = c.hub.view().unwrap();
    let ops = json!([
        {"op": "patch_node", "id": "triage", "patch": {"config": {"capacity": 3}}},
        {"op": "set_edge", "edge": {"id": "", "from": "discharge", "to": "triage"}}
    ]);
    assert!(c.call_error("apply_batch_edits", json!({"operations": ops})).await.contains("cannot be connected"));
    let bad = json!({"node": {"id": "x", "name": "x", "type": "server", "config": {"service": {"type": "exponential", "mean": 0}}}});
    assert!(c.call_error("upsert_node", bad).await.contains("mean"));
    let unknown = json!({"node": {"id": "x", "name": "x", "type": "server", "config": {"service": {"type": "script", "code": "1"}}}});
    assert!(!c.call_error("upsert_node", unknown).await.is_empty());
    assert!(!c.call_error("run_monte_carlo", json!({"replications": 1_000_000})).await.is_empty());
    assert!(!c.call_error("select_scenario", json!({"scenario_id": "nope"})).await.is_empty());
    let after = c.hub.view().unwrap();
    assert_eq!((before.revision, before.project), (after.revision, after.project));
}

#[tokio::test(flavor = "multi_thread")]
async fn simulation_results_reach_the_shared_state() {
    let c = Client::new().await;
    let args = json!({"scenario_id": "base", "horizon_sec": SHORT.0, "replications": SHORT.1, "warmup_sec": 3600.0, "seed": 5});
    let r = c.call("run_monte_carlo", args.clone()).await;
    assert!(r["kpis"]["wait_p95"]["mean"].as_f64().unwrap() > 0.0);
    assert!(c.events.has("monte_carlo") && c.events.has("job_done") && c.events.has("mcp_activity"));
    let stored = c.hub.read().unwrap().project.scenarios[0].last_result.clone().unwrap();
    assert_eq!((stored.config.replications, stored.config.seed), (SHORT.1, 5));
    assert_eq!(r, c.call("run_monte_carlo", args).await.as_object().map(|o| {
        let mut o = o.clone();
        o.insert("elapsed_ms".into(), r["elapsed_ms"].clone());
        Value::Object(o)
    }).unwrap());

    let d = c.call("diagnose_bottlenecks", json!({"scenario_id": "base"})).await;
    assert_eq!(d["bottlenecks"].as_array().unwrap().len(), 4);
    assert_eq!(d["replications"], SHORT.1);
    let latest = c.rpc("resources/read", json!({"uri": "flowaxis://simulation/latest"})).await.to_string();
    assert!(latest.contains("bottlenecks") && latest.contains("ci_low"));

    let r = c
        .call("compare_scenarios", json!({"scenario_ids": ["base", "variant-1"], "horizon_sec": SHORT.0, "replications": 6, "warmup_sec": 0.0}))
        .await;
    assert_eq!(r["items"][1]["deltas"]["arrivals_per_hour"]["absolute"], 0.0);
    assert!(!r["items"][1]["diff"].as_array().unwrap().is_empty());
}

#[tokio::test(flavor = "multi_thread")]
async fn scenarios_can_be_created_and_optimised() {
    let c = Client::new().await;
    let spec = json!({
        "name": "Taller",
        "nodes": [
            {"id": "in", "name": "Entrada", "type": "source", "config": {"arrivals": {"type": "nhpp", "schedule_id": "day"}}},
            {"id": "q", "name": "Cola", "type": "queue", "config": {}},
            {"id": "s", "name": "Taller", "type": "server", "config": {"capacity": 2, "service": {"type": "gamma", "shape": 2.0, "scale": 200.0}}, "cost": {"fixed_per_hour": 20.0}},
            {"id": "out", "name": "Salida", "type": "sink", "config": {"sla_target_sec": 1800.0}}
        ],
        "edges": [{"id": "", "from": "in", "to": "q"}, {"id": "", "from": "q", "to": "s"}, {"id": "", "from": "s", "to": "out"}],
        "schedules": [{"id": "day", "name": "Día", "kind": "rate", "values": vec![15.0; 24]}]
    });
    let r = c.call("create_scenario_from_spec", spec).await;
    assert_eq!(r["issues"], json!([]));
    let id = r["scenario_id"].clone();
    {
        let s = c.hub.read().unwrap();
        let sc = s.project.scenarios.iter().find(|x| id == x.id.as_str()).unwrap();
        assert!(sc.nodes[3].x > sc.nodes[0].x, "automatic layout");
        assert_eq!(sc.schedules[0].values.len(), 168);
    }
    let r = c
        .call("optimize_configuration", json!({"variables": [{"node_id": "s", "min": 2, "max": 6}], "target_sla_sec": 1200.0, "run": {"replications": 4}, "constraints": [{"metric": "utilization", "node_id": "s", "max": 0.9}]}))
        .await;
    assert!(!r["pareto"].as_array().unwrap().is_empty());
    assert!(r["recommended"]["values"]["s"].as_u64().unwrap() >= 2);
    let v = c.call("validate_model", json!({})).await;
    assert_eq!((v["valid"].clone(), v["scenario_id"].clone()), (json!(true), id));
    let list = c.call("list_scenarios", json!({})).await;
    assert_eq!(list["scenarios"].as_array().unwrap().len(), 3);
}

#[tokio::test(flavor = "multi_thread")]
async fn every_block_can_be_created_and_edited() {
    let c = Client::new().await;
    let fixed = |sec: f64| json!({"type": "deterministic", "value": sec});
    let node = |id: &str, kind: &str, config: Value| json!({"id": id, "name": id, "type": kind, "config": config});
    let path = ["in", "count", "copy", "q", "bed", "care", "rest", "free", "join", "pack", "gate", "open", "out"];
    let mut edges: Vec<Value> = path.windows(2).map(|w| json!({"id": "", "from": w[0], "to": w[1]})).collect();
    edges.push(json!({"id": "", "from": "copy", "to": "papers"}));
    edges.push(json!({"id": "", "from": "papers", "to": "join"}));
    let spec = json!({
        "name": "Todo",
        "nodes": [
            node("in", "source", json!({"arrivals": {"type": "appointments", "schedule_id": "agenda", "lateness_mean_sec": -120.0, "lateness_sd_sec": 300.0, "no_show_pct": 5.0}})),
            node("count", "assign", json!({"operations": [{"target": "visits", "op": "add", "value": 1}]})),
            node("copy", "separate", json!({"mode": "duplicate", "copies": 1})),
            node("papers", "delay", json!({"duration": fixed(60.0)})),
            node("q", "queue", json!({"discipline": "priority"})),
            node("bed", "seize", json!({"resources": [{"pool_id": "beds-a", "units": 1, "alternatives": ["beds-b"]}]})),
            node("care", "server", json!({"capacity": 3, "service": fixed(300.0), "priority_preemption": true})),
            node("rest", "delay", json!({"duration": fixed(900.0)})),
            node("free", "release", json!({})),
            node("join", "assembly", json!({"same_origin": true})),
            node("pack", "batch", json!({"size": 4, "max_wait_sec": 1800.0})),
            node("gate", "gate", json!({"schedule_id": "doors"})),
            node("open", "separate", json!({})),
            node("out", "sink", json!({})),
            node("beds-a", "resource_pool", json!({"capacity": 3})),
            node("beds-b", "resource_pool", json!({"capacity": 3})),
        ],
        "edges": edges,
        "schedules": [
            {"id": "agenda", "name": "Agenda", "kind": "rate", "values": vec![12.0; 24]},
            {"id": "doors", "name": "Puertas", "kind": "capacity", "values": vec![1.0; 24]}
        ]
    });
    let r = c.call("create_scenario_from_spec", spec).await;
    assert_eq!(r["issues"], json!([]), "{r}");
    let r = c.call("run_monte_carlo", json!({"horizon_sec": SHORT.0, "replications": SHORT.1, "warmup_sec": 0.0})).await;
    let done = r["kpis"]["throughput_per_hour"]["mean"].as_f64().unwrap_or_else(|| panic!("{r}"));
    assert!((9.0..13.0).contains(&done), "{done} per hour");
    // Without its pools, the block says what is missing.
    let ops = json!([{"op": "delete_node", "id": "beds-a"}, {"op": "delete_node", "id": "beds-b"}]);
    c.call("apply_batch_edits", json!({"operations": ops})).await;
    let v = c.call("validate_model", json!({})).await;
    assert_eq!(v["valid"], false);
    assert!(v["issues"].as_array().unwrap().iter().any(|i| i["code"] == "no_resources" && i["node_id"] == "bed"), "{v}");
}

#[tokio::test(flavor = "multi_thread")]
async fn playback_can_be_controlled() {
    let c = Client::new().await;
    let r = c.call("control_live_playback", json!({"action": "play", "speed_multiplier": 100.0})).await;
    assert_eq!((r["playing"].clone(), r["ready"].clone()), (json!(true), json!(true)));
    tokio::time::sleep(std::time::Duration::from_millis(300)).await;
    let r = c.call("control_live_playback", json!({"action": "pause"})).await;
    let t = r["time_sec"].as_f64().unwrap();
    assert!(r["playing"] == json!(false) && t > 0.0);
    let r = c.call("control_live_playback", json!({"action": "step"})).await;
    assert!(r["time_sec"].as_f64().unwrap() > t);
    let r = c.call("control_live_playback", json!({"action": "reset"})).await;
    assert_eq!(r["time_sec"], 0.0);
    assert!(c.events.has("live_frame") && c.events.has("live_index"));
}

#[tokio::test(flavor = "multi_thread")]
async fn playback_goes_to_an_instant_and_stops() {
    let c = Client::new().await;
    let wait = |c: &Client| {
        let hub = c.hub.clone();
        async move {
            for _ in 0..200 {
                tokio::time::sleep(std::time::Duration::from_millis(25)).await;
                if !hub.live_status().playing {
                    break;
                }
            }
            hub.live_status()
        }
    };
    c.call("control_live_playback", json!({"until_sec": 400_000.0})).await;
    let s = wait(&c).await;
    assert_eq!((s.time_sec, s.playing), (400_000.0, false));
    // An earlier instant starts again.
    c.call("control_live_playback", json!({"until_sec": 3_600.0})).await;
    assert_eq!(wait(&c).await.time_sec, 3_600.0);
    assert!(c.call_error("control_live_playback", json!({"until_sec": -1.0})).await.contains("until_sec"));
}

#[tokio::test(flavor = "multi_thread")]
async fn project_changes_can_be_undone() {
    let c = Client::new().await;
    let args = json!({"name": "Hospital", "currency": "$", "calendar": {"start_date": "2027-01-04", "special_days": [{"date": "2027-01-06", "name": "Reyes", "demand": 0.0}]}, "run": {"replications": 12, "auto_warmup": true}});
    let r = c.call("update_project_settings", args).await;
    assert_eq!((r["project"]["name"].clone(), r["settings"]["run"]["replications"].clone()), (json!("Hospital"), json!(12)));
    assert_eq!(r["settings"]["time_unit"], "minutes", "what is not sent does not change");
    assert!(!c.call_error("update_project_settings", json!({"calendar": {"start_date": "2027-02-30"}})).await.is_empty());
    assert!(!c.call_error("update_project_settings", json!({"run": {"replications": 0}})).await.is_empty());

    assert!(c.call_error("delete_scenario", json!({"scenario_id": "base"})).await.contains("locked"));
    c.call("delete_scenario", json!({"scenario_id": "variant-1"})).await;
    let list = |c: &Client| c.hub.read().unwrap().project.scenarios.len();
    assert_eq!(list(&c), 1);
    c.hub.undo_remote().unwrap();
    assert_eq!(list(&c), 2);
    c.hub.undo_remote().unwrap();
    let p = c.hub.read().unwrap().project.clone();
    let original = build(Template::Clinic, Lang::Es);
    assert_eq!((p.meta.name, p.settings), (original.meta.name, original.settings));
}

#[tokio::test(flavor = "multi_thread")]
async fn notes_organise_the_diagram_without_touching_the_results() {
    let c = Client::new().await;
    let short = json!({"scenario_id": "variant-1", "horizon_sec": SHORT.0, "replications": 2, "warmup_sec": 0.0});
    c.call("run_monte_carlo", short).await;
    let ops = json!([
        {"op": "upsert_note", "note": {"id": "", "kind": "frame", "x": 0.0, "y": 0.0, "w": 400.0, "h": 200.0, "text": "Admisión", "color": 2}},
        {"op": "upsert_note", "note": {"id": "aviso", "kind": "note", "x": 0.0, "y": 300.0, "w": 200.0, "h": 90.0, "text": "Revisar"}}
    ]);
    c.call("apply_batch_edits", json!({"scenario_id": "variant-1", "operations": ops})).await;
    let m = c.call("get_model", json!({"scenario_id": "variant-1"})).await;
    assert_eq!((m["scenario"]["notes"].as_array().unwrap().len(), m["scenario"]["result_stale"].clone()), (2, json!(false)));
    c.call("apply_batch_edits", json!({"scenario_id": "variant-1", "operations": [{"op": "delete_note", "id": "aviso"}]})).await;
    let e = c.call_error("apply_batch_edits", json!({"scenario_id": "variant-1", "operations": [{"op": "upsert_note", "note": {"id": "x", "x": 0.0, "y": 0.0, "w": 1.0, "h": 90.0}}]})).await;
    assert!(e.contains("size"), "{e}");
    c.hub.undo_remote().unwrap();
    assert_eq!(c.call("get_model", json!({"scenario_id": "variant-1"})).await["scenario"]["notes"].as_array().unwrap().len(), 2);
}

#[tokio::test(flavor = "multi_thread")]
async fn analyses_are_available() {
    let c = Client::new().await;
    // Exponential times: the quantiles of the distribution itself.
    let samples: Vec<f64> = (0..400).map(|i| -300.0 * (1.0 - (f64::from(i) + 0.5) / 400.0).ln()).collect();
    let r = c.call("fit_distribution", json!({"samples": samples})).await;
    let list = r["candidates"].as_array().unwrap();
    let of = |kind: &str| list.iter().find(|x| x["distribution"]["type"] == kind).unwrap()["verdict"].clone();
    assert_eq!((of("exponential"), of("uniform")), (json!("compatible"), json!("rejected")));
    assert!(list.iter().all(|x| x.get("density").is_none()), "without chart data");
    assert!(!c.call_error("fit_distribution", json!({"samples": [1.0]})).await.is_empty());

    let r = c.call("queue_calculator", json!({"model": "m_mc", "arrivals_per_hour": 50.0, "service_mean_sec": 60.0, "servers": 1, "target_wait_sec": 60.0, "target_level_pct": 90.0})).await;
    assert!((r["wait_mean_sec"].as_f64().unwrap() - 300.0).abs() < 0.1, "{r}");
    assert!(r["servers_needed"].as_u64().unwrap() >= 2, "{r}");
    let r = c.call("check_queueing_theory", json!({"scenario_id": "base"})).await;
    assert!(r["found"].is_null() && !r["obstacles"].as_array().unwrap().is_empty());

    let run = json!({"horizon_sec": SHORT.0, "replications": 4, "warmup_sec": 0.0});
    let args = json!({"scenario_id": "base", "parameters": [{"factor": "arrivals", "low": 0.8, "high": 1.2}], "kpis": ["wait_mean"], "run": run});
    let r = c.call("analyze_sensitivity", args).await;
    let points = r["points"].as_array().unwrap();
    let change = |i: usize| points[i]["changes"]["wait_mean"]["mean"].as_f64().unwrap();
    assert!(points.len() == 2 && change(0) < 0.0 && change(1) > 0.0, "{r}");
    assert!(c.call_error("analyze_sensitivity", json!({"parameters": [], "run": run})).await.contains("parameter"));

    let node = c.hub.read().unwrap().project.scenarios[0].nodes.iter().find(|n| matches!(n.kind, flowaxis_core::NodeKind::Server(_))).unwrap().id.clone();
    let args = json!({"scenario_id": "base", "node_id": node, "target_wait_sec": 900.0, "target_level_pct": 80.0, "block_hours": 4, "max_units": 12, "run": {"horizon_sec": 604_800.0, "replications": 3}, "apply_as": "Turnos"});
    let r = c.call("size_shifts", args).await;
    assert_eq!(r["units"].as_array().unwrap().len(), 168);
    let created = r["created_scenario"].as_str().unwrap().to_string();
    assert_eq!(c.hub.read().unwrap().project.active_scenario, created);
    assert!(c.base_unchanged());

    assert!(c.call_error("get_results_table", json!({})).await.contains("run_monte_carlo"));
    let mut args = run.clone();
    args["scenario_id"] = json!("base");
    args["precision"] = json!({"kpi": "throughput_per_hour", "relative_pct": 50.0, "max_replications": 8});
    c.call("run_monte_carlo", args).await;
    let all = c.call("get_results_table", json!({})).await;
    let system = c.call("get_results_table", json!({"scenario_ids": ["base"], "system_only": true})).await;
    let len = |v: &Value| v["rows"].as_array().unwrap().len();
    assert!(len(&all) > len(&system) && len(&system) > 10);
    assert_eq!(system["columns"].as_array().unwrap().len(), system["rows"][0].as_array().unwrap().len());
    let csv = c.call("get_results_table", json!({"format": "csv"})).await;
    assert_eq!(csv["csv"].as_str().unwrap().lines().count(), len(&all) + 1);
}

#[tokio::test(flavor = "multi_thread")]
async fn the_project_is_only_saved_where_the_user_chose() {
    let c = Client::new().await;
    assert!(c.call_error("save_project", json!({})).await.contains("never been saved"));
    // There is no way to give a path.
    let tools = c.rpc("tools/list", json!({})).await;
    let save = tools["result"]["tools"].as_array().unwrap().iter().find(|t| t["name"] == "save_project").unwrap();
    assert!(save["inputSchema"].get("properties").is_none_or(|p| p.as_object().unwrap().is_empty()), "{save}");
}

/// Sends messages through a bridge and returns the answers by id.
async fn through_bridge(port: u16, messages: &[Value]) -> Vec<Value> {
    let factory = Box::new(|| Hub::new(build(Template::Factory, Lang::En), Arc::new(Recorder::default())));
    let input: String = messages.iter().map(|m| format!("{m}\n")).collect();
    let (mut reader, writer) = tokio::io::duplex(1 << 20);
    let run = Bridge::new(port, factory).run(BufReader::new(std::io::Cursor::new(input.into_bytes())), writer);
    let mut out = String::new();
    let (r, _) = tokio::join!(run, reader.read_to_string(&mut out));
    r.unwrap();
    let mut v: Vec<Value> = out.lines().map(|l| serde_json::from_str(l).unwrap()).collect();
    v.sort_by_key(|m| m["id"].as_i64());
    v
}

fn session() -> Vec<Value> {
    vec![
        json!({"jsonrpc": "2.0", "id": 1, "method": "initialize", "params": {"protocolVersion": "2025-06-18", "capabilities": {}, "clientInfo": {"name": "t", "version": "1"}}}),
        json!({"jsonrpc": "2.0", "method": "notifications/initialized"}),
        json!({"jsonrpc": "2.0", "id": 2, "method": "tools/list"}),
        json!({"jsonrpc": "2.0", "id": 3, "method": "tools/call", "params": {"name": "get_model", "arguments": {}}}),
        json!({"jsonrpc": "2.0", "id": 4, "method": "does/not/exist"}),
    ]
}

#[tokio::test(flavor = "multi_thread")]
async fn bridge_reaches_the_open_window() {
    let c = Client::new().await;
    let r = through_bridge(c.endpoint.address.port(), &session()).await;
    assert_eq!(r.len(), 4, "{r:?}");
    assert_eq!(r[1]["result"]["tools"].as_array().unwrap().len(), 25);
    assert_eq!(r[2]["result"]["structuredContent"]["project"]["name"], "Clínica / Urgencias");
    assert!(r[3]["error"]["code"].is_i64());
}

#[tokio::test(flavor = "multi_thread")]
async fn bridge_works_without_a_window() {
    // A port that was just released: nobody listens there.
    let port = std::net::TcpListener::bind("127.0.0.1:0").unwrap().local_addr().unwrap().port();
    let mut m = session();
    m.push(json!({"jsonrpc": "2.0", "id": 5, "method": "tools/call", "params": {"name": "upsert_node", "arguments": {"node": {"id": "p", "name": "p", "type": "resource_pool", "config": {}}}}}));
    let r = through_bridge(port, &m).await;
    assert_eq!(r[2]["result"]["structuredContent"]["project"]["name"], "Industrial production line");
    assert_eq!(r[4]["result"]["structuredContent"]["scenario_name"], "Propuesta MCP");
}

/// Clients of the stateless revision send the version in every message.
#[tokio::test(flavor = "multi_thread")]
async fn bridge_supports_stateless_clients() {
    let c = Client::new().await;
    let meta = json!({
        "io.modelcontextprotocol/protocolVersion": "2026-07-28",
        "io.modelcontextprotocol/clientInfo": {"name": "t", "version": "1"},
        "io.modelcontextprotocol/clientCapabilities": {}
    });
    let r = through_bridge(
        c.endpoint.address.port(),
        &[
            json!({"jsonrpc": "2.0", "id": 1, "method": "server/discover", "params": {"_meta": meta}}),
            json!({"jsonrpc": "2.0", "id": 2, "method": "tools/call", "params": {"name": "list_scenarios", "arguments": {}, "_meta": meta}}),
            json!({"jsonrpc": "2.0", "id": 3, "method": "resources/read", "params": {"uri": "flowaxis://model/current", "_meta": meta}}),
        ],
    )
    .await;
    assert!(r.iter().all(|x| x.get("result").is_some()), "{r:#?}");
    assert_eq!(r[1]["result"]["structuredContent"]["scenarios"].as_array().unwrap().len(), 2);
}
