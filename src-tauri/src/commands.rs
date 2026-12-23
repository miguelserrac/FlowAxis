//! Commands available to the interface. Each one validates its input through
//! the hub; the web view never touches files, sockets or processes itself.

use crate::session::lang_of;
use crate::store::{write_atomic, HistoryEntry, Preferences};
use crate::App;
use flowaxis_core::compare::{diff_scenarios, DiffEntry};
use flowaxis_core::dist::{density_preview, DensityPreview};
use flowaxis_core::templates::{build, Template};
use flowaxis_core::*;
use flowaxis_mcp::history::ChangeKind;
use flowaxis_mcp::hub::{DocumentStatus, ProjectView};
use flowaxis_mcp::live::{LiveCommand, LiveStatus};
use flowaxis_mcp::{Hub, Origin};
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};
use tauri::{AppHandle, Manager, State};
use tauri_plugin_dialog::DialogExt;

type Res<T> = Result<T, String>;

#[derive(Serialize)]
pub struct McpStatus {
    pub enabled: bool,
    pub running: bool,
    pub port: u16,
    pub error: Option<String>,
    /// Path of this executable, for the stdio configuration.
    pub executable: String,
}

#[derive(Serialize)]
pub struct AppState {
    pub view: ProjectView,
    pub preferences: Preferences,
    pub mcp: McpStatus,
    pub live: LiveStatus,
    pub version: String,
    pub cores: usize,
}

fn mcp_status(app: &App, p: &Preferences) -> McpStatus {
    let (running, error) = app.endpoint.lock().map(|e| (e.endpoint.is_some(), e.error.clone())).unwrap_or((false, None));
    McpStatus {
        enabled: p.mcp_enabled,
        running,
        port: p.mcp_port,
        error,
        executable: std::env::current_exe().map(|p| p.display().to_string()).unwrap_or_else(|_| "FlowAxis.exe".into()),
    }
}

#[tauri::command]
pub fn get_state(app: State<'_, App>) -> Res<AppState> {
    let preferences = app.store.preferences();
    // A reloaded window needs the identifiers of the frames it will receive.
    app.hub.load_live(false);
    Ok(AppState {
        view: app.hub.view()?,
        mcp: mcp_status(&app, &preferences),
        live: app.hub.live_status(),
        version: env!("CARGO_PKG_VERSION").into(),
        cores: std::thread::available_parallelism().map_or(1, usize::from),
        preferences,
    })
}

#[tauri::command]
pub fn get_project(app: State<'_, App>) -> Res<ProjectView> {
    app.hub.view()
}

// ------------------------------------------------------------------ scenarios

#[tauri::command]
pub fn update_scenario(app: State<'_, App>, id: String, nodes: Vec<Node>, edges: Vec<Edge>, schedules: Vec<Schedule>, merge: Option<String>) -> Res<DocumentStatus> {
    app.hub.update_scenario(&id, nodes, edges, schedules, merge)
}

#[tauri::command]
pub fn select_scenario(app: State<'_, App>, id: String) -> Res<()> {
    app.hub.select_scenario(&id, Origin::Ui)
}

#[tauri::command]
pub fn clone_scenario(app: State<'_, App>, id: String, name: Option<String>) -> Res<String> {
    app.hub.clone_scenario(&id, name, Origin::Ui)
}

#[tauri::command]
pub fn clone_with_capacity(app: State<'_, App>, id: String, values: Vec<(String, u32)>, name: String, optimizer: bool) -> Res<String> {
    app.hub.clone_with_capacity(&id, &values, name, if optimizer { ScenarioOrigin::Optimizer } else { ScenarioOrigin::User })
}

#[tauri::command]
pub fn delete_scenario(app: State<'_, App>, id: String) -> Res<()> {
    app.hub.delete_scenario(&id, Origin::Ui)
}

#[tauri::command]
pub fn set_scenario_info(app: State<'_, App>, id: String, name: Option<String>, locked: Option<bool>) -> Res<()> {
    app.hub.set_scenario_info(&id, name, locked)
}

#[tauri::command]
pub fn update_settings(app: State<'_, App>, meta: ProjectMeta, settings: ProjectSettings) -> Res<()> {
    app.hub.update_meta(meta, settings)
}

/// Undoes the latest change of the project; `None` when there is nothing left.
#[tauri::command]
pub fn undo(app: State<'_, App>) -> Res<Option<ChangeKind>> {
    app.hub.undo()
}

#[tauri::command]
pub fn redo(app: State<'_, App>) -> Res<Option<ChangeKind>> {
    app.hub.redo()
}

#[tauri::command]
pub fn undo_mcp(app: State<'_, App>) -> Res<String> {
    app.hub.undo_remote()
}

#[tauri::command]
pub fn validate_scenario(app: State<'_, App>, id: String) -> Res<Vec<Issue>> {
    let s = app.hub.read()?;
    s.project.scenarios.iter().find(|x| x.id == id).map(validate).ok_or_else(|| "unknown scenario".into())
}

#[tauri::command]
pub fn diff(app: State<'_, App>, a: String, b: String) -> Res<Vec<DiffEntry>> {
    let s = app.hub.read()?;
    let get = |id: &str| s.project.scenarios.iter().find(|x| x.id == id).ok_or("unknown scenario");
    Ok(diff_scenarios(get(&a)?, get(&b)?))
}

/// Tidy positions for a graph, without changing the document.
#[tauri::command]
pub fn layout(nodes: Vec<Node>, edges: Vec<Edge>) -> Vec<(String, (f64, f64))> {
    let mut sc = Scenario { nodes, edges, ..Scenario::empty("layout", "") };
    flowaxis_core::layout::auto_layout(&mut sc);
    sc.nodes.into_iter().map(|n| (n.id, (n.x, n.y))).collect()
}

#[tauri::command]
pub fn preview_distribution(distribution: Distribution) -> Res<DensityPreview> {
    density_preview(&distribution, 120)
}

// --------------------------------------------------------------- calculations

/// Runs a long calculation outside the interface thread.
async fn heavy<T: Send + 'static>(app: &AppHandle, f: impl FnOnce(&Hub) -> Res<T> + Send + 'static) -> Res<T> {
    let hub = app.state::<App>().hub.clone();
    tauri::async_runtime::spawn_blocking(move || f(&hub)).await.map_err(|e| e.to_string())?
}

#[tauri::command]
pub async fn run_monte_carlo(app: AppHandle, id: String, config: RunConfig) -> Res<()> {
    // The interface reads the result from the project after the event.
    heavy(&app, move |h| h.run_monte_carlo(&id, &config, Origin::Ui).map(|_| ())).await
}

#[tauri::command]
pub async fn compare(app: AppHandle, ids: Vec<String>, config: RunConfig) -> Res<()> {
    heavy(&app, move |h| h.compare(&ids, &config, Origin::Ui).map(|_| ())).await
}

#[tauri::command]
pub async fn optimize(app: AppHandle, id: String, request: OptimizeRequest) -> Res<()> {
    heavy(&app, move |h| h.optimize(&id, &request, Origin::Ui).map(|_| ())).await
}

#[tauri::command]
pub fn cancel_job(app: State<'_, App>) {
    app.hub.cancel_job();
}

#[derive(Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum LiveAction {
    Play,
    Pause,
    Step,
    Reset,
    Speed(f64),
}

#[tauri::command]
pub fn live_control(app: State<'_, App>, action: LiveAction) {
    app.hub.live(match action {
        LiveAction::Play => LiveCommand::Play,
        LiveAction::Pause => LiveCommand::Pause,
        LiveAction::Step => LiveCommand::Step,
        LiveAction::Reset => LiveCommand::Reset,
        LiveAction::Speed(s) => LiveCommand::Speed(if s.is_finite() { s.clamp(0.0, 100_000.0) } else { 1.0 }),
    });
}

// ---------------------------------------------------------------------- files

pub fn open_path(hub: &Hub, path: &Path) -> Res<ProjectView> {
    let text = std::fs::read_to_string(path).map_err(|e| format!("{}: {e}", path.display()))?;
    hub.open(persist::from_json(&text)?, Some(path.to_path_buf()))
}

#[tauri::command]
pub fn load_template(app: State<'_, App>, template: Template) -> Res<ProjectView> {
    app.hub.open(build(template, lang_of(&app.store.preferences().lang)), None)
}

/// Opens a document. Without a path, asks for it; `None` means cancelled.
#[tauri::command]
pub async fn open_project(app: AppHandle, path: Option<String>) -> Res<Option<ProjectView>> {
    let chosen = match path {
        // Paths only come from the operating system (double click on a file).
        Some(p) if p.ends_with(".flowaxis") => Some(PathBuf::from(p)),
        Some(_) => return Err("only .flowaxis files can be opened".into()),
        None => {
            let a = app.clone();
            tauri::async_runtime::spawn_blocking(move || {
                a.dialog().file().add_filter("FlowAxis", &["flowaxis"]).blocking_pick_file()
            })
            .await
            .map_err(|e| e.to_string())?
            .and_then(|f| f.into_path().ok())
        }
    };
    chosen.map(|p| open_path(&app.state::<App>().hub, &p)).transpose()
}

/// Saves the document and returns its path; `None` means cancelled.
#[tauri::command]
pub async fn save_project(app: AppHandle, save_as: bool) -> Res<Option<String>> {
    let view = app.state::<App>().hub.view()?;
    let mut path = view.path.as_ref().filter(|_| !save_as).map(PathBuf::from);
    if path.is_none() {
        let a = app.clone();
        let name: String =
            view.project.meta.name.chars().map(|c| if c.is_alphanumeric() || " -_".contains(c) { c } else { '-' }).collect();
        path = tauri::async_runtime::spawn_blocking(move || {
            a.dialog().file().add_filter("FlowAxis", &["flowaxis"]).set_file_name(format!("{}.flowaxis", name.trim())).blocking_save_file()
        })
        .await
        .map_err(|e| e.to_string())?
        .and_then(|f| f.into_path().ok())
        .map(|p| if p.extension().is_some_and(|e| e == "flowaxis") { p } else { p.with_extension("flowaxis") });
    }
    let Some(path) = path else { return Ok(None) };
    write_atomic(&path, &persist::to_json(&view.project)?)?;
    app.state::<App>().hub.mark_saved(view.revision, path.clone())?;
    Ok(Some(path.display().to_string()))
}

// ---------------------------------------------------------------- preferences

#[tauri::command]
pub async fn set_preferences(app: AppHandle, preferences: Preferences) -> Res<McpStatus> {
    let state = app.state::<App>();
    let p = preferences.sanitized();
    state.store.set_preferences(&p)?;
    state.hub.set_lang(lang_of(&p.lang));
    state.hub.set_max_threads(p.max_threads);
    state.apply_mcp(p.mcp_enabled, p.mcp_port).await;
    Ok(mcp_status(&state, &p))
}

#[tauri::command]
pub fn history(app: State<'_, App>) -> Res<Vec<HistoryEntry>> {
    app.store.history(100)
}

#[tauri::command]
pub fn clear_history(app: State<'_, App>) -> Res<()> {
    app.store.clear_history()
}
