//! Reading and writing `.flowaxis` documents.

use crate::model::{Project, SCHEMA_VERSION};
use crate::validate::validate_structure;

/// Parses a document and checks that it can be edited safely.
pub fn from_json(text: &str) -> Result<Project, String> {
    let head: serde_json::Value = serde_json::from_str(text).map_err(|e| format!("not a valid FlowAxis document: {e}"))?;
    match head.get("schema_version").and_then(serde_json::Value::as_u64) {
        Some(v) if v == u64::from(SCHEMA_VERSION) => {}
        Some(v) if v > u64::from(SCHEMA_VERSION) => {
            return Err(format!("the document uses format {v}; this version reads up to {SCHEMA_VERSION}"));
        }
        _ => return Err("not a valid FlowAxis document: missing schema_version".into()),
    }
    let mut p: Project = serde_json::from_value(head).map_err(|e| format!("not a valid FlowAxis document: {e}"))?;
    if p.scenarios.is_empty() {
        return Err("the document has no scenarios".into());
    }
    for (i, s) in p.scenarios.iter().enumerate() {
        if s.id.is_empty() || p.scenarios[..i].iter().any(|o| o.id == s.id) {
            return Err(format!("scenario `{}`: repeated or empty identifier", s.name));
        }
        if let Some(e) = validate_structure(s).first() {
            return Err(format!("scenario `{}`: {}", s.name, e.message));
        }
    }
    if !p.scenarios.iter().any(|s| s.id == p.active_scenario) {
        p.active_scenario = p.scenarios[0].id.clone();
    }
    Ok(p)
}

pub fn to_json(p: &Project) -> Result<String, String> {
    serde_json::to_string_pretty(p).map_err(|e| e.to_string())
}
