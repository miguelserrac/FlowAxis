//! Data that enters from other files and documents that leave for them. The
//! files are chosen in the dialogs of the system and read here; the interface
//! only receives what it shows.

use crate::library::read_document;
use flowaxis_core::import::{self, arrivals, decode, demand, read_table, samples, ArrivalLog, Demand, DemandLayout, LogColumns, Row, Samples, Table};
use flowaxis_core::{Scenario, TimeUnit};
use flowaxis_mcp::{Hub, Origin};
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};
use std::sync::Mutex;

type Res<T> = Result<T, String>;
const PREVIEW_ROWS: usize = 60;

/// What was chosen last, until it is used.
#[derive(Default)]
pub struct Exchange {
    csv: Mutex<Option<Csv>>,
    scenarios: Mutex<Vec<Scenario>>,
    /// Last report written, the only file that can be opened from here.
    pub report: Mutex<Option<PathBuf>>,
}

struct Csv {
    name: String,
    text: String,
    table: Table,
}

/// Start of a table, to choose its columns.
#[derive(Debug, Serialize)]
pub struct Preview {
    pub name: String,
    pub delimiter: char,
    pub decimal: char,
    pub header: Vec<String>,
    pub columns: usize,
    pub rows: Vec<Row>,
    pub total: usize,
}

#[derive(Debug, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum ReadRequest {
    Samples { column: usize, unit: TimeUnit },
    Demand { layout: DemandLayout },
    Arrivals { columns: LogColumns },
}

#[derive(Debug, Serialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum Reading {
    Samples(Samples),
    Demand(Demand),
    Arrivals(ArrivalLog),
}

/// A scenario of another document.
#[derive(Debug, Serialize)]
pub struct Offer {
    pub id: String,
    pub name: String,
    pub blocks: usize,
    pub simulated: bool,
}

fn lock<T>(m: &Mutex<T>) -> Res<std::sync::MutexGuard<'_, T>> {
    m.lock().map_err(|e| e.to_string())
}

impl Csv {
    fn preview(&self) -> Preview {
        let t = &self.table;
        Preview {
            name: self.name.clone(),
            delimiter: t.delimiter,
            decimal: t.decimal,
            header: t.header.clone(),
            columns: t.columns,
            rows: t.rows.iter().take(PREVIEW_ROWS).cloned().collect(),
            total: t.rows.len(),
        }
    }
}

impl Exchange {
    pub fn load_csv(&self, path: &Path) -> Res<Preview> {
        let fail = |e: std::io::Error| format!("{}: {e}", path.display());
        let size = std::fs::metadata(path).map_err(fail)?.len();
        if size > import::MAX_BYTES as u64 {
            return Err(format!("the file is larger than {} MB", import::MAX_BYTES / (1024 * 1024)));
        }
        let text = decode(&std::fs::read(path).map_err(fail)?);
        let table = read_table(&text, None);
        let csv = Csv { name: path.file_name().unwrap_or_default().to_string_lossy().into(), text, table };
        let preview = csv.preview();
        *lock(&self.csv)? = Some(csv);
        Ok(preview)
    }

    /// Splits the same file with another separator.
    pub fn split_csv(&self, delimiter: char) -> Res<Preview> {
        let mut slot = lock(&self.csv)?;
        let csv = slot.as_mut().ok_or("no file was chosen")?;
        csv.table = read_table(&csv.text, Some(delimiter));
        Ok(csv.preview())
    }

    pub fn read_csv(&self, request: &ReadRequest) -> Res<Reading> {
        let slot = lock(&self.csv)?;
        let t = &slot.as_ref().ok_or("no file was chosen")?.table;
        Ok(match request {
            ReadRequest::Samples { column, unit } => Reading::Samples(samples(t, *column, *unit)),
            ReadRequest::Demand { layout } => Reading::Demand(demand(t, layout)),
            ReadRequest::Arrivals { columns } => Reading::Arrivals(arrivals(t, columns)),
        })
    }

    /// Reads another document and says what can be taken from it.
    pub fn load_scenarios(&self, path: &Path) -> Res<Vec<Offer>> {
        let p = read_document(path)?;
        let offers = p.scenarios.iter().map(|s| Offer { id: s.id.clone(), name: s.name.clone(), blocks: s.nodes.len(), simulated: s.last_result.is_some() }).collect();
        *lock(&self.scenarios)? = p.scenarios;
        Ok(offers)
    }

    pub fn import_scenarios(&self, hub: &Hub, ids: &[String]) -> Res<usize> {
        let chosen: Vec<Scenario> = lock(&self.scenarios)?.iter().filter(|s| ids.contains(&s.id)).cloned().collect();
        let n = hub.import_scenarios(chosen, Origin::Ui)?;
        self.forget()?;
        Ok(n)
    }

    /// Frees what was read.
    pub fn forget(&self) -> Res<()> {
        *lock(&self.csv)? = None;
        lock(&self.scenarios)?.clear();
        Ok(())
    }
}
