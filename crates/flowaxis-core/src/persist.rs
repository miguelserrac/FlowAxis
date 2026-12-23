//! Reading and writing `.flowaxis` documents.

use crate::model::{Project, SCHEMA_VERSION};
use crate::study::refresh_stale;
use crate::validate::validate_structure;

/// Parses a document of any known format and checks that it can be edited
/// safely.
pub fn from_json(text: &str) -> Result<Project, String> {
    // Some editors add a byte-order mark when saving text.
    let text = text.strip_prefix('\u{feff}').unwrap_or(text);
    let mut doc: serde_json::Value = serde_json::from_str(text).map_err(|e| format!("not a valid FlowAxis document: {e}"))?;
    match version(&doc) {
        None => return Err("not a valid FlowAxis document: missing schema_version".into()),
        Some(v) if v > u64::from(SCHEMA_VERSION) => {
            return Err(format!("the document uses format {v}; this version reads up to {SCHEMA_VERSION}"));
        }
        Some(_) => doc["schema_version"] = SCHEMA_VERSION.into(),
    }
    // Everything added by format 2 has a default value that keeps the meaning
    // of a format 1 document, so raising the number is the whole migration.
    let mut p: Project = serde_json::from_value(doc).map_err(|e| format!("not a valid FlowAxis document: {e}"))?;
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
    refresh_stale(&mut p);
    Ok(p)
}

fn version(doc: &serde_json::Value) -> Option<u64> {
    doc.get("schema_version")?.as_u64().filter(|v| *v > 0)
}

/// Format of a document, without reading the rest of it.
pub fn format_of(text: &str) -> Option<u64> {
    #[derive(serde::Deserialize)]
    struct Head {
        schema_version: u64,
    }
    serde_json::from_str::<Head>(text.strip_prefix('\u{feff}').unwrap_or(text)).ok().map(|h| h.schema_version)
}

pub fn to_json(p: &Project) -> Result<String, String> {
    serde_json::to_string_pretty(p).map_err(|e| e.to_string())
}
