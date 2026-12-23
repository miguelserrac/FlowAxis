//! Life of the open document: opening, saving and its recovery copy.

use crate::library::{keep_old_format, read_document, recovery_key};
use crate::store::{write_atomic, Store};
use flowaxis_core::templates::Lang;
use flowaxis_core::{persist, Project};
use flowaxis_mcp::Hub;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

type Res<T> = Result<T, String>;

pub fn lang_of(code: &str) -> Lang {
    if code == "en" {
        Lang::En
    } else {
        Lang::Es
    }
}

/// What the recovery copy of the open document contains.
#[derive(Default)]
struct Kept {
    document: u64,
    key: String,
    revision: u64,
    dirty: bool,
    /// There is a copy on disk made or adopted by this session.
    written: bool,
}

/// Opens and saves documents, and keeps a recovery copy of the unsaved work.
pub struct Session {
    store: Arc<Store>,
    /// Distinguishes the untitled documents of each execution.
    boot: u64,
    kept: Mutex<Kept>,
}

impl Session {
    pub fn new(store: Arc<Store>) -> Self {
        let boot = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_millis() as u64);
        Self { store, boot, kept: Mutex::default() }
    }

    /// Replaces the open document. The previous one must be saved or given up.
    pub fn open(&self, hub: &Hub, project: Project, path: Option<&Path>) -> Res<()> {
        self.forget()?;
        let v = hub.open(project, path.map(Path::to_path_buf))?;
        if let Some(p) = &v.path {
            self.store.touch_recent(p, &v.project)?;
        }
        self.store.set("last", &v.path)
    }

    pub fn open_file(&self, hub: &Hub, path: &Path) -> Res<()> {
        self.open(hub, read_document(path)?, Some(path))
    }

    /// Continues with the work found in a recovery copy.
    pub fn recover(&self, hub: &Hub, key: &str) -> Res<()> {
        let (project, path) = self.store.read_recovery(key)?;
        self.forget()?;
        let v = hub.open(project, path.as_ref().map(PathBuf::from))?;
        hub.mark_unsaved(path.as_ref().map(PathBuf::from))?;
        if let Ok(mut k) = self.kept.lock() {
            *k = Kept { document: v.document, key: key.into(), revision: v.revision, dirty: true, written: true };
        }
        self.store.set("last", &path)
    }

    pub fn close(&self, hub: &Hub) -> Res<()> {
        self.forget()?;
        self.store.set("last", &None::<String>)?;
        hub.close()
    }

    /// Path of the document that was open when the application ended.
    pub fn last(&self) -> Option<PathBuf> {
        self.store.get::<Option<String>>("last").map(PathBuf::from).filter(|p| p.is_file())
    }

    /// Writes the document and records the version.
    pub fn save(&self, hub: &Hub, path: &Path) -> Res<String> {
        keep_old_format(path)?;
        let v = hub.stamp()?;
        write_atomic(path, &persist::to_json(&v.project)?)?;
        hub.mark_saved(v.revision, path.to_path_buf())?;
        let shown = path.display().to_string();
        // The document is already safe: a failure here only affects the lists.
        let _ = self.store.touch_recent(&shown, &v.project);
        let _ = self.store.add_version(&shown, "", &v.project);
        let _ = self.store.set("last", &Some(&shown));
        self.keep(hub)?;
        Ok(shown)
    }

    /// Updates the recovery copy, only when something changed.
    pub fn keep(&self, hub: &Hub) -> Res<()> {
        let Ok((document, revision, dirty, path)) = hub.read().map(|s| (s.document, s.revision, s.status().dirty, s.path.clone())) else {
            return Ok(());
        };
        let mut k = self.kept.lock().map_err(|e| e.to_string())?;
        if k.document != document {
            // The copy of another document, if any, stays available.
            *k = Kept { document, ..Kept::default() };
        }
        let path = path.map(|p| p.display().to_string());
        let key = match &path {
            Some(p) => recovery_key(p),
            // A recovered document without a path keeps its copy.
            None if !k.key.is_empty() => k.key.clone(),
            None => format!("new-{}-{document}", self.boot),
        };
        if (k.revision, k.dirty) == (revision, dirty) && k.key == key {
            return Ok(());
        }
        if k.written && (!dirty || k.key != key) {
            self.store.drop_recovery(&k.key)?;
            k.written = false;
        }
        if dirty {
            let v = hub.view()?;
            self.store.write_recovery(&key, path.as_deref(), &v.project)?;
            k.written = true;
        }
        (k.revision, k.dirty, k.key) = (revision, dirty, key);
        Ok(())
    }

    /// Key of the copy that belongs to the open document.
    pub fn current_copy(&self) -> Option<String> {
        self.kept.lock().ok().filter(|k| k.written).map(|k| k.key.clone())
    }

    /// Discards the copy of the open document: its changes were given up.
    pub fn forget(&self) -> Res<()> {
        let kept = std::mem::take(&mut *self.kept.lock().map_err(|e| e.to_string())?);
        if kept.written {
            self.store.drop_recovery(&kept.key)?;
        }
        Ok(())
    }
}
