//! FlowAxis desktop shell: window, commands, files and the MCP endpoint.

mod commands;
mod session;
mod store;

use flowaxis_mcp::bridge::Bridge;
use flowaxis_mcp::http::Endpoint;
use flowaxis_mcp::{EventSink, Hub, HubEvent};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, OnceLock, Weak};
use std::time::Duration;
use store::{data_dir, HistoryEntry, Store};
use tauri::{AppHandle, Emitter, Manager, RunEvent};

/// State managed by Tauri.
pub struct App {
    pub hub: Arc<Hub>,
    pub store: Arc<Store>,
    pub endpoint: Mutex<McpState>,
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
    hub: OnceLock<Weak<Hub>>,
}

impl EventSink for WindowSink {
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
    args.iter().map(|a| Path::new(a.as_ref())).find(|p| p.extension().is_some_and(|e| e == "flowaxis") && p.is_file()).map(Path::to_path_buf)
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
            let sink = Arc::new(WindowSink { app: app.handle().clone(), store: store.clone(), hub: OnceLock::new() });
            let (project, info) = session::load(&store);
            let hub = Hub::new(project, sink.clone());
            let _ = sink.hub.set(Arc::downgrade(&hub));
            session::restore(&hub, &info);
            hub.set_lang(session::lang_of(&prefs.lang));
            hub.set_max_threads(prefs.max_threads);
            let args: Vec<String> = std::env::args().skip(1).collect();
            if let Some(p) = file_argument(&args) {
                // An invalid file leaves the previous session untouched.
                let _ = commands::open_path(&hub, &p);
            }
            autosave(Arc::downgrade(&hub), store.clone());
            app.manage(App { hub, store, endpoint: Mutex::default() });
            let handle = app.handle().clone();
            tauri::async_runtime::block_on(async move {
                handle.state::<App>().apply_mcp(prefs.mcp_enabled, prefs.mcp_port).await;
            });
            Ok(())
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
            commands::cancel_job,
            commands::live_control,
            commands::load_template,
            commands::open_project,
            commands::save_project,
            commands::set_preferences,
            commands::history,
            commands::clear_history,
        ])
        .build(tauri::generate_context!());
    match result {
        Ok(app) => app.run(|handle, event| {
            if let RunEvent::Exit = event {
                if let Some(a) = handle.try_state::<App>() {
                    let _ = session::save(&a.hub, &a.store);
                }
            }
        }),
        Err(e) => {
            eprintln!("FlowAxis could not start: {e}");
            std::process::exit(1);
        }
    }
}

/// Saves the session every few seconds, only when something changed.
fn autosave(hub: Weak<Hub>, store: Arc<Store>) {
    std::thread::spawn(move || {
        let mut last = 0;
        loop {
            std::thread::sleep(Duration::from_secs(3));
            let Some(h) = hub.upgrade() else { return };
            let revision = h.read().map(|s| s.revision).unwrap_or(last);
            if revision != last {
                if let Ok(r) = session::save(&h, &store) {
                    last = r;
                }
            }
        }
    });
}

/// Saves the session after every change made without a window.
struct HeadlessSink {
    store: Arc<Store>,
    hub: OnceLock<Weak<Hub>>,
}

impl EventSink for HeadlessSink {
    fn emit(&self, event: HubEvent) {
        if matches!(event, HubEvent::ProjectChanged { .. } | HubEvent::MonteCarlo { .. }) {
            if let Some(h) = self.hub.get().and_then(Weak::upgrade) {
                let _ = session::save(&h, &self.store);
            }
        }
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
        let (project, info) = session::load(&store);
        let sink = Arc::new(HeadlessSink { store: store.clone(), hub: OnceLock::new() });
        let hub = Hub::new(project, sink.clone());
        session::restore(&hub, &info);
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
