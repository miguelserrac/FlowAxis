//! FlowAxis desktop shell: window, commands, files and the MCP endpoint.

mod commands;
mod exchange;
mod library;
mod session;
mod store;

use flowaxis_mcp::bridge::Bridge;
use flowaxis_mcp::http::Endpoint;
use flowaxis_core::templates::{build, Template};
use flowaxis_mcp::{EventSink, Hub, HubEvent};
use exchange::Exchange;
use session::Session;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, OnceLock, Weak};
use std::time::Duration;
use store::{data_dir, HistoryEntry, Store};
use tauri::{AppHandle, Emitter, Manager, RunEvent, WindowEvent};

/// State managed by Tauri.
pub struct App {
    pub hub: Arc<Hub>,
    pub store: Arc<Store>,
    pub session: Arc<Session>,
    pub endpoint: Mutex<McpState>,
    pub exchange: Exchange,
    /// The interface was asked whether the window can be closed.
    pub closing: AtomicBool,
}

#[derive(Default)]
pub struct McpState {
    pub endpoint: Option<Endpoint>,
    pub error: Option<String>,
}

/// Forwards hub notifications to the web view.
struct WindowSink {
    app: AppHandle,
    store: Arc<Store>,
    session: Arc<Session>,
    hub: OnceLock<Weak<Hub>>,
}

/// Saves the document of a hub to the path it already has.
fn save_in_place(hub: &OnceLock<Weak<Hub>>, session: &Session) -> Result<String, String> {
    let h = hub.get().and_then(Weak::upgrade).ok_or("no document")?;
    let path = h.read()?.path.clone().ok_or("the document has no path")?;
    session.save(&h, &path)
}

impl EventSink for WindowSink {
    fn save(&self) -> Result<String, String> {
        save_in_place(&self.hub, &self.session)
    }

    fn emit(&self, event: HubEvent) {
        match &event {
            HubEvent::LiveFrame(f) => {
                let _ = self.app.emit("live-frame", f);
                return;
            }
            HubEvent::MonteCarlo { scenario_id, .. } => {
                if let Some(h) = self.hub.get().and_then(Weak::upgrade) {
                    let _ = record(&h, &self.store, scenario_id);
                }
            }
            _ => {}
        }
        let _ = self.app.emit("hub", &event);
    }
}

fn record(hub: &Hub, store: &Store, scenario_id: &str) -> Result<(), String> {
    let entry = {
        let s = hub.read()?;
        let Some(sc) = s.project.scenarios.iter().find(|x| x.id == scenario_id) else { return Ok(()) };
        let Some(r) = &sc.last_result else { return Ok(()) };
        HistoryEntry {
            at: 0,
            project: s.project.meta.name.clone(),
            scenario: sc.name.clone(),
            replications: r.config.replications,
            horizon_sec: r.config.horizon_sec,
            seed: r.config.seed,
            wait_p95: r.kpi("wait_p95"),
            throughput_per_hour: r.kpi("throughput_per_hour"),
            sla_pct: r.kpi("sla_pct"),
            total_cost_per_hour: r.kpi("total_cost_per_hour"),
        }
    };
    store.add_history(&entry)
}

impl App {
    /// Starts, moves or stops the MCP endpoint according to the preferences.
    pub async fn apply_mcp(&self, enabled: bool, port: u16) {
        let current = self.endpoint.lock().ok().and_then(|e| e.endpoint.as_ref().map(|x| x.address.port()));
        if enabled && current == Some(port) {
            return;
        }
        if let Ok(mut e) = self.endpoint.lock() {
            *e = McpState::default();
        }
        if !enabled {
            return;
        }
        // The previous listener may need a moment to release the same port.
        let mut result = Endpoint::start(self.hub.clone(), port).await;
        for _ in 0..5 {
            if result.is_ok() {
                break;
            }
            tokio::time::sleep(Duration::from_millis(60)).await;
            result = Endpoint::start(self.hub.clone(), port).await;
        }
        if let Ok(mut e) = self.endpoint.lock() {
            match result {
                Ok(x) => e.endpoint = Some(x),
                Err(err) => e.error = Some(err.to_string()),
            }
        }
    }
}

/// First `.flowaxis` file among the command-line arguments.
fn file_argument<S: AsRef<str>>(args: &[S]) -> Option<PathBuf> {
    args.iter().map(|a| Path::new(a.as_ref())).find(|p| library::has_extension(p) && p.is_file()).map(Path::to_path_buf)
}

/// Starts the desktop application.
pub fn run() {
    let result = tauri::Builder::default()
        .plugin(tauri_plugin_single_instance::init(|app, args, _| {
            if let Some(w) = app.get_webview_window("main") {
                let _ = w.unminimize();
                let _ = w.set_focus();
            }
            // Opening is confirmed by the interface if there are unsaved changes.
            if let Some(p) = file_argument(&args) {
                let _ = app.emit("open-request", p.display().to_string());
            }
        }))
        .plugin(tauri_plugin_dialog::init())
        .setup(|app| {
            let store = Arc::new(Store::open(data_dir())?);
            let prefs = store.preferences();
            let session = Arc::new(Session::new(store.clone()));
            let _ = store.adopt_old_session();
            let sink = Arc::new(WindowSink { app: app.handle().clone(), store: store.clone(), session: session.clone(), hub: OnceLock::new() });
            let hub = Hub::new(build(Template::Blank, session::lang_of(&prefs.lang)), sink.clone());
            let _ = sink.hub.set(Arc::downgrade(&hub));
            hub.close()?;
            hub.set_lang(session::lang_of(&prefs.lang));
            hub.set_max_threads(prefs.max_threads);
            // Work to recover is always offered on the start screen first.
            let args: Vec<String> = std::env::args().skip(1).collect();
            let wanted = file_argument(&args)
                .or_else(|| (prefs.startup == "last" && store.recoveries().is_ok_and(|r| r.is_empty())).then(|| session.last()).flatten());
            if let Some(p) = wanted {
                // An unreadable file leaves the start screen, where it is listed.
                let _ = session.open_file(&hub, &p);
            }
            autosave(Arc::downgrade(&hub), session.clone());
            app.manage(App { hub, store, session, endpoint: Mutex::default(), exchange: Exchange::default(), closing: AtomicBool::new(false) });
            let handle = app.handle().clone();
            tauri::async_runtime::block_on(async move {
                handle.state::<App>().apply_mcp(prefs.mcp_enabled, prefs.mcp_port).await;
            });
            Ok(())
        })
        .on_window_event(|window, event| {
            if let WindowEvent::CloseRequested { api, .. } = event {
                let Some(app) = window.try_state::<App>() else { return };
                // The interface sends pending edits and asks about unsaved
                // work. If it does not answer, closing again always works and
                // the recovery copy keeps the changes.
                if !app.closing.swap(true, Ordering::Relaxed) {
                    api.prevent_close();
                    let _ = window.emit("close-request", ());
                }
            }
        })
        .invoke_handler(tauri::generate_handler![
            commands::get_state,
            commands::get_project,
            commands::update_scenario,
            commands::select_scenario,
            commands::clone_scenario,
            commands::clone_with_capacity,
            commands::delete_scenario,
            commands::set_scenario_info,
            commands::update_settings,
            commands::undo,
            commands::redo,
            commands::undo_mcp,
            commands::validate_scenario,
            commands::diff,
            commands::layout,
            commands::preview_distribution,
            commands::run_monte_carlo,
            commands::compare,
            commands::optimize,
            commands::sensitivity,
            commands::size_shifts,
            commands::apply_sizing,
            commands::fit_samples,
            commands::queue_calculator,
            commands::check_theory,
            commands::summary,
            commands::cancel_job,
            commands::live_control,
            commands::library,
            commands::new_project,
            commands::open_project,
            commands::recover_project,
            commands::discard_recovery,
            commands::save_project,
            commands::save_copy,
            commands::close_project,
            commands::stay,
            commands::quit,
            commands::pin_recent,
            commands::forget_recent,
            commands::duplicate_recent,
            commands::reveal_recent,
            commands::versions,
            commands::add_version,
            commands::note_version,
            commands::delete_version,
            commands::compare_version,
            commands::restore_version,
            commands::save_template,
            commands::rename_template,
            commands::delete_template,
            commands::export_template,
            commands::import_template,
            commands::open_releases,
            commands::pick_csv,
            commands::split_csv,
            commands::read_csv,
            commands::pick_scenarios,
            commands::import_scenarios,
            commands::forget_import,
            commands::export_report,
            commands::open_report,
            commands::export_results,
            commands::diagram_svg,
            commands::export_table,
            commands::export_image,
            commands::set_preferences,
            commands::history,
            commands::clear_history,
        ])
        .build(tauri::generate_context!());
    match result {
        Ok(app) => app.run(|handle, event| {
            if let RunEvent::Exit = event {
                if let Some(a) = handle.try_state::<App>() {
                    let _ = a.session.keep(&a.hub);
                }
            }
        }),
        Err(e) => {
            eprintln!("FlowAxis could not start: {e}");
            std::process::exit(1);
        }
    }
}

/// Keeps the recovery copy every few seconds, only when something changed.
fn autosave(hub: Weak<Hub>, session: Arc<Session>) {
    std::thread::spawn(move || loop {
        std::thread::sleep(Duration::from_secs(3));
        let Some(h) = hub.upgrade() else { return };
        let _ = session.keep(&h);
    });
}

/// Keeps a recovery copy after every change made without a window.
struct HeadlessSink {
    session: Arc<Session>,
    hub: OnceLock<Weak<Hub>>,
}

impl EventSink for HeadlessSink {
    fn emit(&self, event: HubEvent) {
        if matches!(event, HubEvent::ProjectChanged { .. } | HubEvent::MonteCarlo { .. } | HubEvent::Comparison { .. } | HubEvent::Optimization { .. } | HubEvent::Analysis { .. }) {
            if let Some(h) = self.hub.get().and_then(Weak::upgrade) {
                let _ = self.session.keep(&h);
            }
        }
    }
    fn save(&self) -> Result<String, String> {
        save_in_place(&self.hub, &self.session)
    }
}

/// Runs the stdio bridge: `FlowAxis.exe --mcp-bridge [--port N]`.
pub fn run_bridge(args: &[String]) -> i32 {
    let Ok(store) = Store::open(data_dir()) else { return 1 };
    let store = Arc::new(store);
    let port = args
        .iter()
        .position(|a| a == "--port")
        .and_then(|i| args.get(i + 1))
        .and_then(|p| p.parse().ok())
        .unwrap_or_else(|| store.preferences().mcp_port);
    let factory = Box::new(move || {
        let prefs = store.preferences();
        let session = Arc::new(Session::new(store.clone()));
        let sink = Arc::new(HeadlessSink { session: session.clone(), hub: OnceLock::new() });
        let hub = Hub::new(build(Template::Blank, session::lang_of(&prefs.lang)), sink.clone());
        // Continues where the latest session ended: unsaved work first.
        let pending = store.recoveries().ok().and_then(|r| r.into_iter().next());
        let resumed = pending.is_some_and(|r| session.recover(&hub, &r.key).is_ok());
        if let Some(p) = session.last().filter(|_| !resumed) {
            let _ = session.open_file(&hub, &p);
        }
        let _ = sink.hub.set(Arc::downgrade(&hub));
        hub.set_lang(session::lang_of(&prefs.lang));
        hub.set_max_threads(prefs.max_threads);
        hub
    });
    let Ok(rt) = tokio::runtime::Runtime::new() else { return 1 };
    let done = rt.block_on(async {
        let input = tokio::io::BufReader::new(tokio::io::stdin());
        Bridge::new(port, factory).run(input, tokio::io::stdout()).await
    });
    // Reading stdin uses a thread that cannot be interrupted.
    rt.shutdown_background();
    i32::from(done.is_err())
}
