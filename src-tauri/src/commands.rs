//! Commands available to the interface. Each one validates its input through
//! the hub; the web view never touches files, sockets or processes itself.

use crate::library::{compare_versions, has_extension, read_document, recovery_key, Recent, Recovery, ScenarioChange, Version, EXTENSION};
use crate::exchange::{Offer, Preview, ReadRequest, Reading};
use crate::session::lang_of;
use crate::store::{write_atomic, HistoryEntry, Preferences};
use crate::App;
use flowaxis_core::compare::{diff_scenarios, DiffEntry};
use flowaxis_core::dist::{density_preview, DensityPreview};
use flowaxis_core::diagram::{thumbnail, Thumbnail};
use flowaxis_core::fit::{fit, FitReport};
use flowaxis_core::queueing::{self, QueueReport, QueueRequest};
use flowaxis_core::sensitivity::SensitivityRequest;
use flowaxis_core::sizing::SizingRequest;
use flowaxis_core::summary::Finding;
use flowaxis_core::templates::{build, Lang, Sector, Template};
use flowaxis_core::report::{self, Cell};
use flowaxis_core::*;
use flowaxis_mcp::history::ChangeKind;
use flowaxis_mcp::hub::{DocumentStatus, ProjectView, TheoryCheck};
use flowaxis_mcp::live::{LiveCommand, LiveStatus};
use flowaxis_mcp::{Hub, Origin};
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};
use std::sync::atomic::Ordering;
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
pub fn update_scenario(app: State<'_, App>, id: String, nodes: Vec<Node>, edges: Vec<Edge>, schedules: Vec<Schedule>, notes: Vec<Annotation>, merge: Option<String>) -> Res<DocumentStatus> {
    app.hub.update_scenario(&id, nodes, edges, schedules, notes, merge)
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
    app.hub.update_meta(meta, settings, Origin::Ui)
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
pub async fn sensitivity(app: AppHandle, id: String, request: SensitivityRequest) -> Res<()> {
    heavy(&app, move |h| h.sensitivity(&id, &request, Origin::Ui).map(|_| ())).await
}

#[tauri::command]
pub async fn size_shifts(app: AppHandle, id: String, request: SizingRequest) -> Res<()> {
    heavy(&app, move |h| h.size_shifts(&id, &request, Origin::Ui).map(|_| ())).await
}

#[tauri::command]
pub fn apply_sizing(app: State<'_, App>, name: String) -> Res<String> {
    app.hub.apply_sizing(&name, Origin::Ui)
}

/// Fits every family to a list of durations in seconds.
#[tauri::command]
pub async fn fit_samples(app: AppHandle, samples: Vec<f64>) -> Res<FitReport> {
    heavy(&app, move |_| fit(&samples)).await
}

#[tauri::command]
pub fn queue_calculator(request: QueueRequest) -> Res<QueueReport> {
    queueing::analyze(&request)
}

#[tauri::command]
pub fn check_theory(app: State<'_, App>, id: String) -> Res<TheoryCheck> {
    app.hub.check_theory(&id)
}

#[tauri::command]
pub fn summary(app: State<'_, App>, id: String, lang: Lang) -> Res<Vec<Finding>> {
    app.hub.summary(&id, lang)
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
    /// Goes to an instant, in seconds, and pauses there.
    Until(f64),
    Follow(Option<u32>),
}

#[tauri::command]
pub fn live_control(app: State<'_, App>, action: LiveAction) {
    app.hub.live(match action {
        LiveAction::Play => LiveCommand::Play,
        LiveAction::Pause => LiveCommand::Pause,
        LiveAction::Step => LiveCommand::Step,
        LiveAction::Reset => LiveCommand::Reset,
        LiveAction::Speed(s) => LiveCommand::Speed(if s.is_finite() { s.clamp(0.0, 100_000.0) } else { 1.0 }),
        LiveAction::Until(t) => LiveCommand::Until(if t.is_finite() { t.max(0.0) } else { 0.0 }),
        LiveAction::Follow(id) => LiveCommand::Follow(id),
    });
}

// ---------------------------------------------------------------------- files

/// Page with the published versions, opened only when the user asks for it.
const RELEASES: &str = "https://github.com/miguelserrac/FlowAxis/releases";

#[derive(Serialize)]
pub struct TemplateInfo {
    pub id: String,
    /// Made by the user, instead of included with the application.
    pub own: bool,
    pub name: String,
    pub description: String,
    pub sector: Option<Sector>,
    pub thumb: Thumbnail,
}

/// Everything the start screen shows.
#[derive(Serialize)]
pub struct Library {
    pub recents: Vec<Recent>,
    pub recoveries: Vec<Recovery>,
    pub templates: Vec<TemplateInfo>,
}

#[tauri::command]
pub async fn library(app: AppHandle) -> Res<Library> {
    let state = app.state::<App>();
    let lang = lang_of(&state.store.preferences().lang);
    let mut templates: Vec<TemplateInfo> = Template::ALL
        .iter()
        .map(|t| {
            let p = build(*t, lang);
            TemplateInfo {
                id: serde_json::to_value(t).ok().and_then(|v| v.as_str().map(Into::into)).unwrap_or_default(),
                own: false,
                name: p.meta.name.clone(),
                description: p.meta.description.clone(),
                sector: t.sector(),
                thumb: p.scenarios.first().map(thumbnail).unwrap_or_default(),
            }
        })
        .collect();
    templates.extend(state.store.own_templates().into_iter().map(|t| TemplateInfo {
        id: t.id,
        own: true,
        name: t.name,
        description: t.description,
        sector: None,
        thumb: t.thumb,
    }));
    // The copy of the document that is open now is not something to recover.
    let current = state.session.current_copy();
    let recoveries = state.store.recoveries()?.into_iter().filter(|r| Some(&r.key) != current.as_ref()).collect();
    Ok(Library { recents: state.store.recents()?, recoveries, templates })
}

/// Starts an untitled project from a template, included or own.
#[tauri::command]
pub fn new_project(app: State<'_, App>, template: String, own: bool) -> Res<ProjectView> {
    let project = if own {
        read_document(&app.store.template_file(&template)?)?
    } else {
        let t: Template = serde_json::from_value(template.into()).map_err(|_| "unknown template")?;
        build(t, lang_of(&app.store.preferences().lang))
    };
    app.session.open(&app.hub, project, None)?;
    app.hub.view()
}

#[derive(Default, Serialize)]
pub struct OpenOutcome {
    pub view: Option<ProjectView>,
    /// The file has newer unsaved work: the user decides which one to open.
    pub recovery: Option<Recovery>,
}

type Filter = (&'static str, &'static [&'static str]);
const DOCUMENT: Filter = ("FlowAxis", &[EXTENSION]);

/// Shows the system dialog without blocking the interface.
async fn pick_file(app: &AppHandle, (name, extensions): Filter) -> Res<Option<PathBuf>> {
    let a = app.clone();
    tauri::async_runtime::spawn_blocking(move || a.dialog().file().add_filter(name, extensions).blocking_pick_file())
        .await
        .map(|f| f.and_then(|f| f.into_path().ok()))
        .map_err(|e| e.to_string())
}

/// Asks where to save; the path always has the extension of the filter.
async fn pick_target(app: &AppHandle, name: &str, (filter, extensions): Filter) -> Res<Option<PathBuf>> {
    let a = app.clone();
    let clean: String = name.chars().map(|c| if c.is_alphanumeric() || " -_".contains(c) { c } else { '-' }).collect();
    let extension = extensions[0];
    let file = format!("{}.{extension}", clean.trim());
    tauri::async_runtime::spawn_blocking(move || a.dialog().file().add_filter(filter, extensions).set_file_name(file).blocking_save_file())
        .await
        .map(|f| {
            f.and_then(|f| f.into_path().ok()).map(|p| match p.extension() {
                Some(e) if e.eq_ignore_ascii_case(extension) => p,
                _ => PathBuf::from(format!("{}.{extension}", p.display())),
            })
        })
        .map_err(|e| e.to_string())
}

/// Opens a document. Without a path, asks for it; an empty answer means
/// cancelled.
#[tauri::command]
pub async fn open_project(app: AppHandle, path: Option<String>, ignore_recovery: bool) -> Res<OpenOutcome> {
    let chosen = match path {
        // Paths come from the recent files or from the operating system.
        Some(p) if has_extension(Path::new(&p)) => Some(PathBuf::from(p)),
        Some(_) => return Err("only .flowaxis files can be opened".into()),
        None => pick_file(&app, DOCUMENT).await?,
    };
    let Some(path) = chosen else { return Ok(OpenOutcome::default()) };
    let state = app.state::<App>();
    if !ignore_recovery {
        let key = recovery_key(&path.display().to_string());
        let current = state.session.current_copy();
        if let Some(r) = state.store.recoveries()?.into_iter().find(|r| r.key == key && Some(&r.key) != current.as_ref()) {
            return Ok(OpenOutcome { view: None, recovery: Some(r) });
        }
    }
    state.session.open_file(&state.hub, &path)?;
    Ok(OpenOutcome { view: Some(state.hub.view()?), recovery: None })
}

#[tauri::command]
pub fn recover_project(app: State<'_, App>, key: String) -> Res<ProjectView> {
    app.session.recover(&app.hub, &key)?;
    app.hub.view()
}

#[tauri::command]
pub fn discard_recovery(app: State<'_, App>, key: String) -> Res<()> {
    app.store.drop_recovery(&key)
}

/// Saves the document and returns its path; `None` means cancelled.
#[tauri::command]
pub async fn save_project(app: AppHandle, save_as: bool) -> Res<Option<String>> {
    let (path, name) = {
        let state = app.state::<App>();
        let s = state.hub.read()?;
        (s.path.clone().filter(|_| !save_as), s.project.meta.name.clone())
    };
    let path = match path {
        Some(p) => Some(p),
        None => pick_target(&app, &name, DOCUMENT).await?,
    };
    let Some(path) = path else { return Ok(None) };
    let state = app.state::<App>();
    state.session.save(&state.hub, &path).map(Some)
}

/// Writes a copy elsewhere and keeps working on the original.
#[tauri::command]
pub async fn save_copy(app: AppHandle) -> Res<Option<String>> {
    let view = app.state::<App>().hub.view()?;
    let Some(path) = pick_target(&app, &view.project.meta.name, DOCUMENT).await? else { return Ok(None) };
    if view.path.as_ref().is_some_and(|p| recovery_key(p) == recovery_key(&path.display().to_string())) {
        return Err("choose another name: that is the file you are working on".into());
    }
    crate::library::keep_old_format(&path)?;
    write_atomic(&path, persist::to_json(&view.project)?)?;
    Ok(Some(path.display().to_string()))
}

/// Closes the project; the interface already asked about unsaved changes.
#[tauri::command]
pub fn close_project(app: State<'_, App>) -> Res<()> {
    app.session.close(&app.hub)
}

/// The user preferred to keep the window open.
#[tauri::command]
pub fn stay(app: State<'_, App>) {
    app.closing.store(false, Ordering::Relaxed);
}

/// Ends the application after giving up any unsaved change.
#[tauri::command]
pub fn quit(app: AppHandle) -> Res<()> {
    let state = app.state::<App>();
    state.session.forget()?;
    state.hub.close()?;
    app.exit(0);
    Ok(())
}

// -------------------------------------------------------------- recent files

#[tauri::command]
pub fn pin_recent(app: State<'_, App>, path: String, pinned: bool) -> Res<()> {
    app.store.pin_recent(&path, pinned)
}

#[tauri::command]
pub fn forget_recent(app: State<'_, App>, path: String) -> Res<()> {
    app.store.forget_recent(&path)
}

#[tauri::command]
pub fn duplicate_recent(app: State<'_, App>, path: String) -> Res<String> {
    if !app.store.is_recent(&path) {
        return Err("unknown file".into());
    }
    app.store.duplicate_file(&path, if app.store.preferences().lang == "en" { "copy" } else { "copia" })
}

/// Shows a recent file in the file explorer.
#[tauri::command]
pub fn reveal_recent(app: State<'_, App>, path: String) -> Res<()> {
    if !app.store.is_recent(&path) {
        return Err("unknown file".into());
    }
    let p = Path::new(&path);
    let folder = p.parent().unwrap_or(p);
    #[cfg(windows)]
    let command = {
        use std::os::windows::process::CommandExt;
        let mut c = std::process::Command::new("explorer.exe");
        if p.is_file() {
            // Explorer needs its own quoting. A path cannot contain quotes.
            c.raw_arg(format!("/select,\"{path}\""));
        } else {
            c.arg(folder);
        }
        c
    };
    #[cfg(not(windows))]
    let command = {
        let mut c = std::process::Command::new(if cfg!(target_os = "macos") { "open" } else { "xdg-open" });
        c.arg(folder);
        c
    };
    launch(command)
}

fn launch(mut c: std::process::Command) -> Res<()> {
    c.spawn().map(|_| ()).map_err(|e| e.to_string())
}

/// Opens an address or a document with the program that the system has for it.
fn open_outside(target: impl AsRef<std::ffi::OsStr>) -> Res<()> {
    let mut c = if cfg!(windows) {
        let mut c = std::process::Command::new("rundll32.exe");
        c.arg("url.dll,FileProtocolHandler");
        c
    } else {
        std::process::Command::new(if cfg!(target_os = "macos") { "open" } else { "xdg-open" })
    };
    c.arg(target);
    launch(c)
}

/// Opens the page of published versions in the browser of the user.
#[tauri::command]
pub fn open_releases() -> Res<()> {
    open_outside(RELEASES)
}

// ---------------------------------------------------------- import and export

const TABLE: Filter = ("CSV", &["csv", "txt", "tsv"]);

/// Asks for a table and shows its start; nothing when cancelled.
#[tauri::command]
pub async fn pick_csv(app: AppHandle) -> Res<Option<Preview>> {
    let Some(path) = pick_file(&app, TABLE).await? else { return Ok(None) };
    tauri::async_runtime::spawn_blocking(move || app.state::<App>().exchange.load_csv(&path).map(Some)).await.map_err(|e| e.to_string())?
}

#[tauri::command]
pub async fn split_csv(app: AppHandle, delimiter: char) -> Res<Preview> {
    tauri::async_runtime::spawn_blocking(move || app.state::<App>().exchange.split_csv(delimiter)).await.map_err(|e| e.to_string())?
}

#[tauri::command]
pub async fn read_csv(app: AppHandle, request: ReadRequest) -> Res<Reading> {
    tauri::async_runtime::spawn_blocking(move || app.state::<App>().exchange.read_csv(&request)).await.map_err(|e| e.to_string())?
}

/// Asks for another document and lists its scenarios.
#[tauri::command]
pub async fn pick_scenarios(app: AppHandle) -> Res<Option<Vec<Offer>>> {
    let Some(path) = pick_file(&app, DOCUMENT).await? else { return Ok(None) };
    app.state::<App>().exchange.load_scenarios(&path).map(Some)
}

#[tauri::command]
pub fn import_scenarios(app: State<'_, App>, ids: Vec<String>) -> Res<usize> {
    app.exchange.import_scenarios(&app.hub, &ids)
}

#[tauri::command]
pub fn forget_import(app: State<'_, App>) -> Res<()> {
    app.exchange.forget()
}

fn shown(path: &Path) -> Option<String> {
    Some(path.display().to_string())
}

/// Writes the report of a scenario. `date` is the day as the user reads it.
#[tauri::command]
pub async fn export_report(app: AppHandle, id: String, date: String) -> Res<Option<String>> {
    let state = app.state::<App>();
    let view = state.hub.view()?;
    let text = report::html(&view.project, &id, lang_of(&state.store.preferences().lang), &date)?;
    let Some(path) = pick_target(&app, &view.project.meta.name, ("HTML", &["html"])).await? else { return Ok(None) };
    write_atomic(&path, text)?;
    let name = shown(&path);
    *state.exchange.report.lock().map_err(|e| e.to_string())? = Some(path);
    Ok(name)
}

/// Opens the last report in the browser, where it can be printed.
#[tauri::command]
pub fn open_report(app: State<'_, App>) -> Res<()> {
    let path = app.exchange.report.lock().map_err(|e| e.to_string())?.clone().ok_or("no report has been written")?;
    if !path.is_file() {
        return Err(format!("{}: the file is no longer there", path.display()));
    }
    open_outside(path)
}

#[tauri::command]
pub async fn export_results(app: AppHandle) -> Res<Option<String>> {
    let state = app.state::<App>();
    let (view, prefs) = (state.hub.view()?, state.store.preferences());
    let rows = report::results(&view.project, lang_of(&prefs.lang));
    if rows.len() < 2 {
        return Err("there are no results yet: run Monte Carlo first".into());
    }
    let Some(path) = pick_target(&app, &view.project.meta.name, TABLE).await? else { return Ok(None) };
    write_atomic(&path, report::csv(lang_of(&prefs.number_format), &rows))?;
    Ok(shown(&path))
}

#[tauri::command]
pub fn diagram_svg(app: State<'_, App>, id: String) -> Res<String> {
    let lang = lang_of(&app.store.preferences().lang);
    app.hub.diagram(&id, lang)
}

/// Writes the table of a chart.
#[tauri::command]
pub async fn export_table(app: AppHandle, name: String, rows: Vec<Vec<Cell>>) -> Res<Option<String>> {
    let Some(path) = pick_target(&app, &name, TABLE).await? else { return Ok(None) };
    let format = lang_of(&app.state::<App>().store.preferences().number_format);
    write_atomic(&path, report::csv(format, &rows))?;
    Ok(shown(&path))
}

/// Picture drawn by the interface.
#[derive(Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Image {
    Svg(String),
    Png(Vec<u8>),
}

#[tauri::command]
pub async fn export_image(app: AppHandle, name: String, image: Image) -> Res<Option<String>> {
    let (content, filter): (Vec<u8>, Filter) = match image {
        Image::Svg(s) if s.trim_start().starts_with("<svg") => (s.into_bytes(), ("SVG", &["svg"])),
        Image::Png(b) if b.starts_with(b"\x89PNG") => (b, ("PNG", &["png"])),
        _ => return Err("the picture is not valid".into()),
    };
    let Some(path) = pick_target(&app, &name, filter).await? else { return Ok(None) };
    write_atomic(&path, content)?;
    Ok(shown(&path))
}

// ------------------------------------------------------------------ versions

fn saved_path(app: &App) -> Res<String> {
    app.hub.read()?.path.as_ref().map(|p| p.display().to_string()).ok_or_else(|| "save the project first".into())
}

#[tauri::command]
pub fn versions(app: State<'_, App>) -> Res<Vec<Version>> {
    app.store.versions(&saved_path(&app)?)
}

/// Records the current content, saved or not, with a note.
#[tauri::command]
pub fn add_version(app: State<'_, App>, note: String) -> Res<()> {
    app.store.add_version(&saved_path(&app)?, note.trim(), &app.hub.view()?.project)
}

#[tauri::command]
pub fn note_version(app: State<'_, App>, id: i64, note: String) -> Res<()> {
    app.store.note_version(&saved_path(&app)?, id, note.trim())
}

#[tauri::command]
pub fn delete_version(app: State<'_, App>, id: i64) -> Res<()> {
    app.store.delete_version(&saved_path(&app)?, id)
}

#[tauri::command]
pub fn compare_version(app: State<'_, App>, id: i64) -> Res<Vec<ScenarioChange>> {
    let old = app.store.read_version(&saved_path(&app)?, id)?;
    Ok(compare_versions(&old, &app.hub.view()?.project))
}

/// Brings back an earlier version as one more change, which can be undone.
#[tauri::command]
pub fn restore_version(app: State<'_, App>, id: i64) -> Res<()> {
    let old = app.store.read_version(&saved_path(&app)?, id)?;
    app.hub.restore(old)
}

// ----------------------------------------------------------------- templates

#[tauri::command]
pub fn save_template(app: State<'_, App>, name: String, description: String) -> Res<()> {
    app.store.save_template(&name, &description, &app.hub.view()?.project).map(|_| ())
}

#[tauri::command]
pub fn rename_template(app: State<'_, App>, id: String, name: String, description: String) -> Res<()> {
    app.store.rename_template(&id, &name, &description)
}

#[tauri::command]
pub fn delete_template(app: State<'_, App>, id: String) -> Res<()> {
    app.store.delete_template(&id)
}

#[tauri::command]
pub async fn export_template(app: AppHandle, id: String) -> Res<Option<String>> {
    let file = app.state::<App>().store.template_file(&id)?;
    let name = read_document(&file)?.meta.name;
    let Some(to) = pick_target(&app, &name, DOCUMENT).await? else { return Ok(None) };
    std::fs::copy(&file, &to).map_err(|e| format!("{}: {e}", to.display()))?;
    Ok(Some(to.display().to_string()))
}

#[tauri::command]
pub async fn import_template(app: AppHandle) -> Res<bool> {
    let Some(from) = pick_file(&app, DOCUMENT).await? else { return Ok(false) };
    let p = read_document(&from)?;
    app.state::<App>().store.save_template(&p.meta.name, &p.meta.description, &p)?;
    Ok(true)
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
