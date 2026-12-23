//! Documents known by the application: recent files, unsaved work to recover,
//! earlier versions and the templates of the user.

use crate::store::{write_atomic, Store};
use flowaxis_core::compare::{diff_scenarios, DiffEntry};
use flowaxis_core::diagram::{thumbnail, Thumbnail};
use flowaxis_core::{persist, Project, Scenario};
use rusqlite::{params, OptionalExtension};
use serde::Serialize;
use std::path::{Path, PathBuf};

pub const EXTENSION: &str = "flowaxis";
const MAX_RECENTS: u32 = 60;
/// Versions without a note kept for each document.
pub const MAX_VERSIONS: u32 = 60;
/// Space for the versions of every document together.
pub const MAX_VERSION_BYTES: u64 = 48 * 1024 * 1024;

type Res<T> = Result<T, String>;

#[derive(Debug, Clone, Serialize)]
pub struct Recent {
    pub path: String,
    pub name: String,
    pub at: i64,
    pub pinned: bool,
    /// The file is still where it was.
    pub exists: bool,
    pub thumb: Thumbnail,
}

/// Work that was not saved before the application ended.
#[derive(Debug, Clone, Serialize)]
pub struct Recovery {
    pub key: String,
    pub path: Option<String>,
    pub name: String,
    pub at: i64,
    pub thumb: Thumbnail,
}

#[derive(Debug, Clone, Serialize)]
pub struct Version {
    pub id: i64,
    pub at: i64,
    pub note: String,
    pub bytes: u64,
}

#[derive(Debug, Clone, Serialize)]
pub struct OwnTemplate {
    pub id: String,
    pub name: String,
    pub description: String,
    pub thumb: Thumbnail,
}

/// Difference of one scenario between an earlier version and the current one.
#[derive(Debug, Clone, Serialize)]
pub struct ScenarioChange {
    pub name: String,
    /// `added`, `removed`, `changed` or `same`.
    pub state: &'static str,
    pub changes: Vec<DiffEntry>,
}

pub fn has_extension(p: &Path) -> bool {
    p.extension().is_some_and(|e| e.eq_ignore_ascii_case(EXTENSION))
}

/// Identity of a file: Windows paths do not distinguish upper and lower case.
fn identity(path: &str) -> String {
    if cfg!(windows) { path.to_lowercase() } else { path.into() }
}

/// Name of the recovery copy of a document stored at `path`.
pub fn recovery_key(path: &str) -> String {
    let hash = identity(path).bytes().fold(0xcbf2_9ce4_8422_2325u64, |h, b| (h ^ u64::from(b)).wrapping_mul(0x0100_0000_01b3));
    format!("file-{hash:016x}")
}

fn thumb_of(p: &Project) -> String {
    let sc = p.scenarios.iter().find(|s| s.id == p.active_scenario).or(p.scenarios.first());
    serde_json::to_string(&sc.map(thumbnail).unwrap_or_default()).unwrap_or_default()
}
fn read_thumb(t: &str) -> Thumbnail {
    serde_json::from_str(t).unwrap_or_default()
}

/// Document without anything that can be computed again.
fn without_results(p: &Project) -> Project {
    let mut p = p.clone();
    p.studies = Default::default();
    for s in &mut p.scenarios {
        (s.last_result, s.result_stale) = (None, false);
    }
    p
}

pub fn read_document(path: &Path) -> Res<Project> {
    let text = std::fs::read_to_string(path).map_err(|e| format!("{}: {e}", path.display()))?;
    persist::from_json(&text).map_err(|e| format!("{}: {e}", path.file_name().unwrap_or_default().to_string_lossy()))
}

/// Keeps a copy of a document written by 0.1 before replacing it, because that
/// version cannot read the new format.
pub fn keep_old_format(path: &Path) -> Res<Option<PathBuf>> {
    let Ok(text) = std::fs::read_to_string(path) else { return Ok(None) };
    if persist::format_of(&text) != Some(1) {
        return Ok(None);
    }
    let base = path.display().to_string();
    let names = std::iter::once(format!("{base}.v1.bak")).chain((2..100).map(|i| format!("{base}.v1-{i}.bak")));
    for copy in names.map(PathBuf::from) {
        match std::fs::read_to_string(&copy) {
            Ok(old) if old == text => return Ok(Some(copy)),
            Ok(_) => {}
            Err(_) => return std::fs::copy(path, &copy).map(|_| Some(copy.clone())).map_err(|e| format!("{}: {e}", copy.display())),
        }
    }
    Err("the copy of the previous format could not be kept".into())
}

impl Store {
    // ----------------------------------------------------------------- recents

    pub fn touch_recent(&self, path: &str, p: &Project) -> Res<()> {
        self.with(|db| {
            // The same file may have been opened with another spelling.
            db.execute("DELETE FROM recents WHERE path <> ?1 AND ?2 = CASE ?3 WHEN 1 THEN lower(path) ELSE path END", params![path, identity(path), cfg!(windows)])?;
            db.execute(
                "INSERT INTO recents (path, name, at, thumb) VALUES (?1, ?2, unixepoch(), ?3)
                 ON CONFLICT (path) DO UPDATE SET name = ?2, at = unixepoch(), thumb = ?3",
                params![path, p.meta.name, thumb_of(p)],
            )?;
            db.execute(
                "DELETE FROM recents WHERE pinned = 0 AND path NOT IN (SELECT path FROM recents WHERE pinned = 0 ORDER BY at DESC, rowid DESC LIMIT ?1)",
                [MAX_RECENTS],
            )?;
            Ok(())
        })
    }

    /// Pinned files first, then the latest ones.
    pub fn recents(&self) -> Res<Vec<Recent>> {
        self.with(|db| {
            let mut q = db.prepare("SELECT path, name, at, pinned, thumb FROM recents ORDER BY pinned DESC, at DESC, rowid DESC")?;
            let rows = q.query_map([], |r| {
                let path: String = r.get(0)?;
                Ok(Recent {
                    exists: Path::new(&path).is_file(),
                    path,
                    name: r.get(1)?,
                    at: r.get(2)?,
                    pinned: r.get(3)?,
                    thumb: read_thumb(&r.get::<_, String>(4)?),
                })
            })?;
            rows.collect()
        })
    }
    pub fn is_recent(&self, path: &str) -> bool {
        self.with(|db| db.query_row("SELECT 1 FROM recents WHERE path = ?1", [path], |_| Ok(())).optional()).is_ok_and(|x| x.is_some())
    }
    pub fn pin_recent(&self, path: &str, pinned: bool) -> Res<()> {
        self.with(|db| db.execute("UPDATE recents SET pinned = ?2 WHERE path = ?1", params![path, pinned]).map(|_| ()))
    }
    pub fn forget_recent(&self, path: &str) -> Res<()> {
        self.with(|db| db.execute("DELETE FROM recents WHERE path = ?1", [path]).map(|_| ()))
    }

    /// Copies a file next to the original and returns the new path.
    pub fn duplicate_file(&self, path: &str, suffix: &str) -> Res<String> {
        let from = Path::new(path);
        let p = read_document(from)?;
        let stem = from.file_stem().unwrap_or_default().to_string_lossy();
        let to = std::iter::once(format!("{stem} - {suffix}.{EXTENSION}"))
            .chain((2..1000).map(|i| format!("{stem} - {suffix} {i}.{EXTENSION}")))
            .map(|n| from.with_file_name(n))
            .find(|t| !t.exists())
            .ok_or("too many copies in the folder")?;
        std::fs::copy(from, &to).map_err(|e| format!("{}: {e}", to.display()))?;
        let to = to.display().to_string();
        self.touch_recent(&to, &p)?;
        Ok(to)
    }

    // ---------------------------------------------------------------- recovery

    fn recovery_file(&self, key: &str) -> PathBuf {
        self.dir.join("recovery").join(format!("{key}.{EXTENSION}"))
    }

    pub fn write_recovery(&self, key: &str, path: Option<&str>, p: &Project) -> Res<()> {
        let file = self.recovery_file(key);
        if let Some(d) = file.parent() {
            std::fs::create_dir_all(d).map_err(|e| format!("{}: {e}", d.display()))?;
        }
        write_atomic(&file, &persist::to_json(p)?)?;
        self.with(|db| {
            db.execute(
                "INSERT INTO recovery (key, path, name, at, thumb) VALUES (?1, ?2, ?3, unixepoch(), ?4)
                 ON CONFLICT (key) DO UPDATE SET path = ?2, name = ?3, at = unixepoch(), thumb = ?4",
                params![key, path, p.meta.name, thumb_of(p)],
            )
            .map(|_| ())
        })
    }

    pub fn recoveries(&self) -> Res<Vec<Recovery>> {
        let all: Vec<Recovery> = self.with(|db| {
            let mut q = db.prepare("SELECT key, path, name, at, thumb FROM recovery ORDER BY at DESC, rowid DESC")?;
            let rows = q.query_map([], |r| {
                Ok(Recovery { key: r.get(0)?, path: r.get(1)?, name: r.get(2)?, at: r.get(3)?, thumb: read_thumb(&r.get::<_, String>(4)?) })
            })?;
            rows.collect()
        })?;
        Ok(all.into_iter().filter(|r| self.recovery_file(&r.key).is_file()).collect())
    }

    pub fn read_recovery(&self, key: &str) -> Res<(Project, Option<String>)> {
        let r = self.recoveries()?.into_iter().find(|r| r.key == key).ok_or("the recovered copy no longer exists")?;
        Ok((read_document(&self.recovery_file(key))?, r.path))
    }

    pub fn drop_recovery(&self, key: &str) -> Res<()> {
        let known = self.with(|db| db.execute("DELETE FROM recovery WHERE key = ?1", [key]))?;
        if known > 0 {
            let _ = std::fs::remove_file(self.recovery_file(key));
        }
        Ok(())
    }

    /// Turns the single session of 0.1 into a recovery copy.
    pub fn adopt_old_session(&self) -> Res<()> {
        #[derive(Default, serde::Deserialize)]
        #[serde(default)]
        struct OldSession {
            path: Option<String>,
            dirty: bool,
        }
        let file = self.dir.join("session.flowaxis");
        let Ok(text) = std::fs::read_to_string(&file) else { return Ok(()) };
        let old: OldSession = self.get("session");
        if let Ok(p) = persist::from_json(&text) {
            match &old.path {
                Some(path) if !old.dirty => self.touch_recent(path, &p)?,
                path if old.dirty => {
                    let key = path.as_deref().map_or_else(|| "session-0.1".into(), recovery_key);
                    self.write_recovery(&key, path.as_deref(), &p)?;
                }
                _ => {}
            }
        }
        std::fs::rename(&file, self.dir.join("session.flowaxis.old")).map_err(|e| e.to_string())
    }

    // ---------------------------------------------------------------- versions

    /// Records the content of a document. Identical consecutive versions are
    /// stored once, unless they have a note.
    pub fn add_version(&self, path: &str, note: &str, p: &Project) -> Res<()> {
        let mut slim = without_results(p);
        (slim.meta.created, slim.meta.modified) = (0, 0);
        let content = serde_json::to_string(&slim).map_err(|e| e.to_string())?;
        let doc = identity(path);
        self.with(|db| {
            let last: Option<(i64, String)> =
                db.query_row("SELECT id, content FROM versions WHERE doc = ?1 ORDER BY id DESC LIMIT 1", [&doc], |r| Ok((r.get(0)?, r.get(1)?))).optional()?;
            if let Some((id, _)) = last.filter(|(_, c)| *c == content) {
                if !note.is_empty() {
                    db.execute("UPDATE versions SET note = ?2, at = unixepoch() WHERE id = ?1", params![id, note])?;
                }
                return Ok(());
            }
            db.execute("INSERT INTO versions (doc, at, note, content) VALUES (?1, unixepoch(), ?2, ?3)", params![doc, note, content])?;
            db.execute(
                "DELETE FROM versions WHERE doc = ?1 AND note = '' AND id NOT IN (SELECT id FROM versions WHERE doc = ?1 AND note = '' ORDER BY id DESC LIMIT ?2)",
                params![doc, MAX_VERSIONS],
            )?;
            // The oldest ones go first when all together take too much space;
            // those with a note are the last to go.
            db.execute(
                "DELETE FROM versions WHERE id IN (SELECT id FROM
                   (SELECT id, sum(length(content)) OVER (ORDER BY (note <> '') DESC, id DESC) AS total FROM versions)
                 WHERE total > ?1)",
                [MAX_VERSION_BYTES as i64],
            )?;
            Ok(())
        })
    }

    pub fn versions(&self, path: &str) -> Res<Vec<Version>> {
        self.with(|db| {
            let mut q = db.prepare("SELECT id, at, note, length(content) FROM versions WHERE doc = ?1 ORDER BY at DESC, id DESC")?;
            let rows = q.query_map([identity(path)], |r| {
                Ok(Version { id: r.get(0)?, at: r.get(1)?, note: r.get(2)?, bytes: r.get::<_, i64>(3)?.unsigned_abs() })
            })?;
            rows.collect()
        })
    }
    pub fn read_version(&self, path: &str, id: i64) -> Res<Project> {
        let text: String =
            self.with(|db| db.query_row("SELECT content FROM versions WHERE id = ?1 AND doc = ?2", params![id, identity(path)], |r| r.get(0)))?;
        persist::from_json(&text)
    }
    pub fn note_version(&self, path: &str, id: i64, note: &str) -> Res<()> {
        self.with(|db| db.execute("UPDATE versions SET note = ?3 WHERE id = ?1 AND doc = ?2", params![id, identity(path), note]).map(|_| ()))
    }
    pub fn delete_version(&self, path: &str, id: i64) -> Res<()> {
        self.with(|db| db.execute("DELETE FROM versions WHERE id = ?1 AND doc = ?2", params![id, identity(path)]).map(|_| ()))
    }

    // --------------------------------------------------------------- templates

    fn templates_dir(&self) -> PathBuf {
        self.dir.join("templates")
    }

    pub fn own_templates(&self) -> Vec<OwnTemplate> {
        let Ok(dir) = std::fs::read_dir(self.templates_dir()) else { return Vec::new() };
        let mut out: Vec<OwnTemplate> = dir
            .filter_map(Result::ok)
            .map(|e| e.path())
            .filter(|p| has_extension(p))
            .filter_map(|p| {
                let doc = read_document(&p).ok()?;
                Some(OwnTemplate {
                    id: p.file_stem()?.to_string_lossy().into_owned(),
                    name: doc.meta.name.clone(),
                    description: doc.meta.description.clone(),
                    thumb: doc.scenarios.first().map(thumbnail).unwrap_or_default(),
                })
            })
            .collect();
        out.sort_by_key(|t| t.name.to_lowercase());
        out
    }

    /// File of an existing template: unknown identifiers never become paths.
    pub fn template_file(&self, id: &str) -> Res<PathBuf> {
        let dir = std::fs::read_dir(self.templates_dir()).map_err(|_| "unknown template")?;
        dir.filter_map(Result::ok)
            .map(|e| e.path())
            .find(|p| has_extension(p) && p.file_stem().is_some_and(|s| s.to_string_lossy() == id))
            .ok_or_else(|| "unknown template".into())
    }

    pub fn save_template(&self, name: &str, description: &str, p: &Project) -> Res<String> {
        let dir = self.templates_dir();
        std::fs::create_dir_all(&dir).map_err(|e| format!("{}: {e}", dir.display()))?;
        let id = (1..).map(|i| format!("template-{i}")).find(|id| !dir.join(format!("{id}.{EXTENSION}")).exists()).unwrap_or_default();
        let mut p = without_results(p);
        p.meta.name = if name.trim().is_empty() { p.meta.name } else { name.trim().into() };
        p.meta.description = description.trim().into();
        (p.meta.created, p.meta.modified) = (0, 0);
        write_atomic(&dir.join(format!("{id}.{EXTENSION}")), &persist::to_json(&p)?)?;
        Ok(id)
    }
    pub fn rename_template(&self, id: &str, name: &str, description: &str) -> Res<()> {
        let file = self.template_file(id)?;
        let mut p = read_document(&file)?;
        if !name.trim().is_empty() {
            p.meta.name = name.trim().into();
        }
        p.meta.description = description.trim().into();
        write_atomic(&file, &persist::to_json(&p)?)
    }
    pub fn delete_template(&self, id: &str) -> Res<()> {
        std::fs::remove_file(self.template_file(id)?).map_err(|e| e.to_string())
    }
}

/// What changed in each scenario from `old` to `new`.
pub fn compare_versions(old: &Project, new: &Project) -> Vec<ScenarioChange> {
    let find = |p: &Project, id: &str| -> Option<Scenario> { p.scenarios.iter().find(|s| s.id == id).cloned() };
    let mut out = Vec::new();
    for o in &old.scenarios {
        out.push(match find(new, &o.id) {
            None => ScenarioChange { name: o.name.clone(), state: "removed", changes: vec![] },
            Some(n) => {
                let changes = diff_scenarios(o, &n);
                ScenarioChange { state: if changes.is_empty() { "same" } else { "changed" }, name: n.name, changes }
            }
        });
    }
    for n in &new.scenarios {
        if find(old, &n.id).is_none() {
            out.push(ScenarioChange { name: n.name.clone(), state: "added", changes: vec![] });
        }
    }
    out
}
