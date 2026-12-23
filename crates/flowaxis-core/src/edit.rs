//! Validated, transactional edits of a scenario.

use crate::layout::place_new_node;
use crate::model::*;
use crate::validate::validate_structure;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::Value;

/// Atomic operation on a scenario.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(tag = "op", rename_all = "snake_case")]
#[allow(clippy::large_enum_variant)] // short-lived values, one per user action
pub enum EditOp {
    /// Creates a node or replaces the one with the same `id`. Without
    /// coordinates, a new node is placed automatically.
    UpsertNode { node: Node },
    /// Merges a partial JSON object into an existing node (JSON Merge Patch):
    /// `{"config": {"capacity": 3}}` changes only the capacity.
    PatchNode { id: String, patch: serde_json::Map<String, Value> },
    /// Deletes a node, its connections and the references to it.
    DeleteNode { id: String },
    /// Creates a connection or replaces the one with the same `id`, or with the
    /// same endpoints. `id` may be empty.
    SetEdge { edge: Edge },
    DeleteEdge { id: String },
    /// Creates or replaces a weekly schedule (168 or 24 hourly values).
    UpsertSchedule { schedule: Schedule },
    DeleteSchedule { id: String },
    /// Creates or replaces a frame or a note. `id` may be empty.
    UpsertNote { note: Annotation },
    DeleteNote { id: String },
}

/// Identifiers changed by a batch, used to highlight them on screen.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Touched {
    pub nodes: Vec<String>,
    pub edges: Vec<String>,
}

/// Returns an identifier that no element of the scenario uses yet.
pub fn fresh_id(sc: &Scenario, prefix: &str) -> String {
    (1..)
        .map(|i| format!("{prefix}{i}"))
        .find(|id| sc.node(id).is_none() && sc.schedule(id).is_none() && !sc.edges.iter().any(|e| &e.id == id) && !sc.notes.iter().any(|n| &n.id == id))
        .unwrap_or_else(|| prefix.to_string())
}

fn merge(target: &mut Value, patch: &Value) {
    match (target, patch) {
        (Value::Object(t), Value::Object(p)) => {
            for (k, v) in p {
                if v.is_null() {
                    t.remove(k);
                } else if v.get("type").is_some() && t.get(k).and_then(|o| o.get("type")) != v.get("type") {
                    // A different variant (e.g. another distribution) replaces
                    // the old one instead of inheriting its parameters.
                    t.insert(k.clone(), v.clone());
                } else {
                    merge(t.entry(k.clone()).or_insert(Value::Null), v);
                }
            }
        }
        (t, p) => *t = p.clone(),
    }
}

/// Applies every operation or none. The result is structurally valid.
pub fn apply_edits(sc: &Scenario, ops: &[EditOp]) -> Result<(Scenario, Touched), String> {
    let mut s = sc.clone();
    let mut touched = Touched::default();
    for (i, op) in ops.iter().enumerate() {
        apply(&mut s, op, &mut touched).map_err(|e| format!("operation {}: {e}", i + 1))?;
    }
    let issues = validate_structure(&s);
    if !issues.is_empty() {
        return Err(issues.into_iter().map(|i| i.message).collect::<Vec<_>>().join("; "));
    }
    touched.nodes.retain(|n| s.node(n).is_some());
    touched.nodes.sort();
    touched.nodes.dedup();
    touched.edges.retain(|e| s.edges.iter().any(|x| &x.id == e));
    if s.last_result.is_some() && !s.same_dynamics(sc) {
        s.result_stale = true;
    }
    Ok((s, touched))
}

fn apply(s: &mut Scenario, op: &EditOp, touched: &mut Touched) -> Result<(), String> {
    match op {
        EditOp::UpsertNode { node } => {
            touched.nodes.push(node.id.clone());
            if let Some(old) = s.node_mut(&node.id) {
                let (x, y) = (old.x, old.y);
                *old = node.clone();
                if node.x == 0.0 && node.y == 0.0 {
                    (old.x, old.y) = (x, y);
                }
            } else {
                let mut n = node.clone();
                if n.x == 0.0 && n.y == 0.0 {
                    (n.x, n.y) = place_new_node(s);
                }
                s.nodes.push(n);
            }
        }
        EditOp::PatchNode { id, patch } => {
            let node = s.node_mut(id).ok_or_else(|| format!("unknown node `{id}`"))?;
            if patch.get("id").is_some_and(|v| v.as_str() != Some(id)) {
                return Err("the identifier of a node cannot be changed".into());
            }
            let mut v = serde_json::to_value(&*node).map_err(|e| e.to_string())?;
            merge(&mut v, &Value::Object(patch.clone()));
            *node = serde_json::from_value(v).map_err(|e| format!("invalid patch for `{id}`: {e}"))?;
            touched.nodes.push(id.clone());
        }
        EditOp::DeleteNode { id } => {
            if s.node(id).is_none() {
                return Err(format!("unknown node `{id}`"));
            }
            s.nodes.retain(|n| &n.id != id);
            s.edges.retain(|e| &e.from != id && &e.to != id);
            for n in &mut s.nodes {
                n.kind.forget(id);
            }
        }
        EditOp::SetEdge { edge } => {
            let mut e = edge.clone();
            let at = s
                .edges
                .iter()
                .position(|x| !e.id.is_empty() && x.id == e.id)
                .or_else(|| s.edges.iter().position(|x| x.from == e.from && x.to == e.to));
            if e.id.is_empty() {
                e.id = at.map_or_else(|| fresh_id(s, "e"), |i| s.edges[i].id.clone());
            }
            touched.edges.push(e.id.clone());
            touched.nodes.extend([e.from.clone(), e.to.clone()]);
            match at {
                Some(i) => s.edges[i] = e,
                None => s.edges.push(e),
            }
        }
        EditOp::DeleteEdge { id } => {
            let i = s.edges.iter().position(|e| &e.id == id).ok_or_else(|| format!("unknown edge `{id}`"))?;
            let e = s.edges.remove(i);
            touched.nodes.extend([e.from, e.to]);
        }
        EditOp::UpsertSchedule { schedule } => {
            let mut d = schedule.clone();
            d.normalize();
            let users = s.nodes.iter().filter(|n| n.kind.schedule_id() == Some(&d.id)).map(|n| n.id.clone());
            touched.nodes.extend(users);
            match s.schedules.iter_mut().find(|x| x.id == d.id) {
                Some(o) => *o = d,
                None => s.schedules.push(d),
            }
        }
        EditOp::DeleteSchedule { id } => {
            if s.schedule(id).is_none() {
                return Err(format!("unknown schedule `{id}`"));
            }
            s.schedules.retain(|x| &x.id != id);
        }
        EditOp::UpsertNote { note } => {
            let mut n = note.clone();
            if n.id.is_empty() {
                n.id = fresh_id(s, "note");
            }
            match s.notes.iter_mut().find(|x| x.id == n.id) {
                Some(o) => *o = n,
                None => s.notes.push(n),
            }
        }
        EditOp::DeleteNote { id } => {
            if !s.notes.iter().any(|n| &n.id == id) {
                return Err(format!("unknown note `{id}`"));
            }
            s.notes.retain(|n| &n.id != id);
        }
    }
    Ok(())
}

/// Capacity of a station or pool, which is its peak when it follows a
/// schedule, or places of a limited queue.
pub fn capacity_of(sc: &Scenario, node_id: &str) -> Option<u32> {
    let (cap, sched) = match &sc.node(node_id)?.kind {
        NodeKind::Server(c) => (c.capacity, &c.schedule_id),
        NodeKind::ResourcePool(c) => (c.capacity, &c.schedule_id),
        NodeKind::Queue(c) => return c.capacity,
        _ => return None,
    };
    Some(sched.as_deref().and_then(|s| sc.schedule(s)).map_or(cap, |s| s.peak().round() as u32))
}

/// Changes the capacity of a station, pool or queue. When it follows a schedule, a
/// private copy of the profile is scaled to the new peak; open hours always
/// keep at least one unit.
pub fn set_capacity(sc: &mut Scenario, node_id: &str, value: u32) -> Result<(), String> {
    if let Some(NodeKind::Queue(c)) = sc.node_mut(node_id).map(|n| &mut n.kind) {
        c.capacity = Some(value);
        sc.result_stale = sc.last_result.is_some();
        return Ok(());
    }
    let old = capacity_of(sc, node_id).ok_or_else(|| format!("`{node_id}` has no capacity"))?;
    let sched = sc.node(node_id).and_then(|n| n.kind.schedule_id()).and_then(|s| sc.schedule(s)).cloned();
    let mut new_id = None;
    if let Some(mut d) = sched {
        if value == old || old == 0 {
            return Ok(());
        }
        let shared = sc.nodes.iter().filter(|n| n.kind.schedule_id() == Some(&d.id)).count() > 1;
        let factor = f64::from(value) / f64::from(old);
        d.values.iter_mut().filter(|v| **v >= 0.5).for_each(|v| *v = (*v * factor).round().max(1.0));
        if shared {
            d.name = format!("{} ({node_id})", d.name);
            d.id = fresh_id(sc, "sched");
            sc.schedules.push(d.clone());
        } else if let Some(s) = sc.schedules.iter_mut().find(|s| s.id == d.id) {
            *s = d.clone();
        }
        new_id = Some(d.id);
    }
    if let Some(n) = sc.node_mut(node_id) {
        match &mut n.kind {
            NodeKind::Server(ServerConfig { capacity, schedule_id, .. }) | NodeKind::ResourcePool(PoolConfig { capacity, schedule_id }) => {
                *capacity = value;
                if new_id.is_some() {
                    *schedule_id = new_id;
                }
            }
            _ => {}
        }
    }
    if sc.last_result.is_some() {
        sc.result_stale = true;
    }
    Ok(())
}
