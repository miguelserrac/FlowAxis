//! Loading and autosaving the working session.

use crate::store::{write_atomic, SessionInfo, Store};
use flowaxis_core::templates::{build, Lang, Template};
use flowaxis_core::{persist, Project};
use flowaxis_mcp::Hub;
use std::path::PathBuf;

pub fn lang_of(code: &str) -> Lang {
    if code == "en" {
        Lang::En
    } else {
        Lang::Es
    }
}

/// Previous session, or the first template on a fresh installation.
pub fn load(store: &Store) -> (Project, SessionInfo) {
    std::fs::read_to_string(store.session_file())
        .ok()
        .and_then(|t| persist::from_json(&t).ok())
        .map_or_else(
            || (build(Template::Clinic, lang_of(&store.preferences().lang)), SessionInfo::default()),
            |p| (p, store.session()),
        )
}

/// Applies the restored file name and unsaved state to a new hub.
pub fn restore(hub: &Hub, info: &SessionInfo) {
    if let Some(p) = &info.path {
        let saved = hub.view().map(|v| v.revision).unwrap_or(1);
        // Revision zero never matches, which keeps the document marked as modified.
        let _ = hub.mark_saved(if info.dirty { 0 } else { saved }, PathBuf::from(p));
    }
}

pub fn save(hub: &Hub, store: &Store) -> Result<u64, String> {
    let v = hub.view()?;
    write_atomic(&store.session_file(), &persist::to_json(&v.project)?)?;
    store.set_session(&SessionInfo { path: v.path, dirty: v.dirty })?;
    Ok(v.revision)
}
