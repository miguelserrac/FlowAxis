//! Local preferences and run history in a small SQLite database. The lists of
//! documents live in `library`, over the same database.

use rusqlite::{params, Connection, OptionalExtension};
use serde::{Deserialize, Serialize};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::Mutex;

pub const IDENTIFIER: &str = "com.miguelserrac.flowaxis";
pub const HISTORY_LIMIT: u32 = 500;

/// Per-user data directory, shared by the window and the stdio bridge.
pub fn data_dir() -> PathBuf {
    let base = if cfg!(windows) {
        std::env::var_os("APPDATA").map(PathBuf::from)
    } else {
        std::env::var_os("XDG_DATA_HOME")
            .map(PathBuf::from)
            .or_else(|| std::env::var_os("HOME").map(|h| Path::new(&h).join(".local/share")))
    };
    base.unwrap_or_else(std::env::temp_dir).join(IDENTIFIER)
}

/// Application preferences. Project settings live in the document instead.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Preferences {
    pub lang: String,
    pub theme: String,
    pub accent: String,
    /// `es` for 1.234,5 and `en` for 1,234.5.
    pub number_format: String,
    pub decimals: u8,
    /// Zero uses every logical core.
    pub max_threads: u32,
    pub mcp_enabled: bool,
    pub mcp_port: u16,
    pub left_width: u32,
    pub right_width: u32,
    /// `home` shows the start screen; `last` opens the latest project.
    pub startup: String,
    pub minimap: bool,
    /// Evolution of each block drawn behind its figures.
    pub sparklines: bool,
    /// The tour of the first project was seen or skipped.
    pub tour_done: bool,
}

impl Default for Preferences {
    fn default() -> Self {
        Self {
            lang: "es".into(),
            theme: "dark".into(),
            accent: "steel".into(),
            number_format: "es".into(),
            decimals: 1,
            max_threads: 0,
            mcp_enabled: true,
            mcp_port: flowaxis_mcp::DEFAULT_PORT,
            left_width: 215,
            right_width: 290,
            startup: "home".into(),
            minimap: true,
            sparklines: true,
            tour_done: false,
        }
    }
}

impl Preferences {
    pub fn sanitized(mut self) -> Self {
        let pick = |v: &mut String, allowed: &[&str]| {
            if !allowed.contains(&v.as_str()) {
                *v = allowed[0].to_string();
            }
        };
        pick(&mut self.lang, &["es", "en"]);
        pick(&mut self.theme, &["dark", "light"]);
        pick(&mut self.accent, &["steel", "forest", "crimson", "graphite"]);
        pick(&mut self.number_format, &["es", "en"]);
        pick(&mut self.startup, &["home", "last"]);
        self.decimals = self.decimals.min(4);
        self.max_threads = self.max_threads.min(256);
        if self.mcp_port < 1024 {
            self.mcp_port = flowaxis_mcp::DEFAULT_PORT;
        }
        self.left_width = self.left_width.clamp(180, 420);
        self.right_width = self.right_width.clamp(240, 520);
        self
    }
}

/// One line of the local run history.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct HistoryEntry {
    #[serde(default)]
    pub at: i64,
    pub project: String,
    pub scenario: String,
    pub replications: u32,
    pub horizon_sec: f64,
    pub seed: u64,
    pub wait_p95: Option<f64>,
    pub throughput_per_hour: Option<f64>,
    pub sla_pct: Option<f64>,
    pub total_cost_per_hour: Option<f64>,
}

pub struct Store {
    db: Mutex<Connection>,
    pub(crate) dir: PathBuf,
}

impl Store {
    /// Opens the database, falling back to memory if the disk is not writable.
    pub fn open(dir: PathBuf) -> Result<Self, String> {
        let _ = std::fs::create_dir_all(&dir);
        let db = Connection::open(dir.join("flowaxis.db")).or_else(|_| Connection::open_in_memory()).map_err(|e| e.to_string())?;
        let schema = "PRAGMA journal_mode = WAL;
             PRAGMA cache_size = -512;
             CREATE TABLE IF NOT EXISTS kv (key TEXT PRIMARY KEY, value TEXT NOT NULL);
             CREATE TABLE IF NOT EXISTS history (id INTEGER PRIMARY KEY, at INTEGER NOT NULL, entry TEXT NOT NULL);
             CREATE TABLE IF NOT EXISTS recents (path TEXT PRIMARY KEY, name TEXT NOT NULL, at INTEGER NOT NULL,
                 pinned INTEGER NOT NULL DEFAULT 0, thumb TEXT NOT NULL);
             CREATE TABLE IF NOT EXISTS recovery (key TEXT PRIMARY KEY, path TEXT, name TEXT NOT NULL, at INTEGER NOT NULL,
                 thumb TEXT NOT NULL);
             CREATE TABLE IF NOT EXISTS versions (id INTEGER PRIMARY KEY, doc TEXT NOT NULL, at INTEGER NOT NULL,
                 note TEXT NOT NULL, content TEXT NOT NULL);
             CREATE INDEX IF NOT EXISTS versions_doc ON versions (doc, id);";
        db.execute_batch(schema).map_err(|e| e.to_string())?;
        let _ = db.busy_timeout(std::time::Duration::from_secs(2));
        Ok(Self { db: Mutex::new(db), dir })
    }

    /// Runs a query on the database.
    pub(crate) fn with<T>(&self, f: impl FnOnce(&Connection) -> rusqlite::Result<T>) -> Result<T, String> {
        let db = self.db.lock().map_err(|e| e.to_string())?;
        f(&db).map_err(|e| e.to_string())
    }

    pub(crate) fn get<T: for<'a> Deserialize<'a> + Default>(&self, key: &str) -> T {
        let text: Option<String> = self.db.lock().ok().and_then(|db| {
            db.query_row("SELECT value FROM kv WHERE key = ?1", [key], |r| r.get(0)).optional().ok().flatten()
        });
        text.and_then(|t| serde_json::from_str(&t).ok()).unwrap_or_default()
    }
    pub(crate) fn set<T: Serialize>(&self, key: &str, value: &T) -> Result<(), String> {
        let text = serde_json::to_string(value).map_err(|e| e.to_string())?;
        let db = self.db.lock().map_err(|e| e.to_string())?;
        db.execute("INSERT INTO kv (key, value) VALUES (?1, ?2) ON CONFLICT (key) DO UPDATE SET value = ?2", params![key, text])
            .map(|_| ())
            .map_err(|e| e.to_string())
    }

    pub fn preferences(&self) -> Preferences {
        self.get::<Preferences>("preferences").sanitized()
    }
    pub fn set_preferences(&self, p: &Preferences) -> Result<(), String> {
        self.set("preferences", p)
    }

    pub fn add_history(&self, e: &HistoryEntry) -> Result<(), String> {
        let text = serde_json::to_string(e).map_err(|e| e.to_string())?;
        let db = self.db.lock().map_err(|e| e.to_string())?;
        db.execute("INSERT INTO history (at, entry) VALUES (unixepoch(), ?1)", [text])
            .and_then(|_| db.execute("DELETE FROM history WHERE id <= (SELECT MAX(id) FROM history) - ?1", [HISTORY_LIMIT]))
            .map(|_| ())
            .map_err(|e| e.to_string())
    }
    pub fn history(&self, limit: u32) -> Result<Vec<HistoryEntry>, String> {
        let db = self.db.lock().map_err(|e| e.to_string())?;
        let mut q = db.prepare("SELECT at, entry FROM history ORDER BY id DESC LIMIT ?1").map_err(|e| e.to_string())?;
        let rows = q.query_map([limit], |r| Ok((r.get::<_, i64>(0)?, r.get::<_, String>(1)?))).map_err(|e| e.to_string())?;
        Ok(rows
            .filter_map(Result::ok)
            .filter_map(|(at, t)| serde_json::from_str::<HistoryEntry>(&t).ok().map(|e| HistoryEntry { at, ..e }))
            .collect())
    }
    pub fn clear_history(&self) -> Result<(), String> {
        let db = self.db.lock().map_err(|e| e.to_string())?;
        db.execute("DELETE FROM history", []).map(|_| ()).map_err(|e| e.to_string())
    }
}

/// Writes a file through a temporary one, so a crash never truncates it.
pub fn write_atomic(path: &Path, content: impl AsRef<[u8]>) -> Result<(), String> {
    let tmp = path.with_extension("flowaxis.tmp");
    let write = || {
        let mut f = std::fs::File::create(&tmp)?;
        f.write_all(content.as_ref())?;
        f.sync_all()?;
        drop(f);
        std::fs::rename(&tmp, path)
    };
    write().map_err(|e| {
        let _ = std::fs::remove_file(&tmp);
        format!("{}: {e}", path.display())
    })
}
