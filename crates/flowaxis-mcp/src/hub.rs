//! Single source of truth for the open project.
//!
//! The interface and the protocol server call the same methods; every mutation
//! is validated, increments the revision and is announced through the sink.

use crate::history::{ChangeKind, History};
use crate::live::{LiveCommand, LiveModel, LivePlayer, LiveStatus};
use flowaxis_core::edit::{apply_edits, fresh_id, set_capacity, EditOp, Touched};
use flowaxis_core::layout::{auto_layout, needs_layout};
use flowaxis_core::live::{LiveIndex, StateFrame};
use flowaxis_core::queueing::{self, Contrast, Obstacle, Recognized};
use flowaxis_core::sensitivity::{self, SensitivityRequest, SensitivityResult};
use flowaxis_core::sizing::{self, SizingRequest, SizingResult};
use flowaxis_core::study::{fingerprint, refresh_stale, slim_comparison, slim_optimization, Study};
use flowaxis_core::summary::{summarize, Finding};
use flowaxis_core::templates::{build, Lang, Template};
use flowaxis_core::text::Text;
use flowaxis_core::validate::validate_structure;
use flowaxis_core::*;
use schemars::JsonSchema;
use serde::Serialize;
use std::path::PathBuf;
use std::sync::{Arc, Mutex, RwLock, RwLockReadGuard, RwLockWriteGuard};
use std::time::Duration;

/// Who requested a change.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Origin {
    Ui,
    Mcp,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum JobKind {
    MonteCarlo,
    Compare,
    Optimize,
    Sensitivity,
    Sizing,
}

/// Notifications for the interface.
#[derive(Debug, Clone, Serialize)]
#[serde(tag = "type", content = "data", rename_all = "snake_case")]
pub enum HubEvent {
    ProjectChanged { revision: u64, origin: Origin, scenario_id: String, touched: Touched, status: DocumentStatus },
    JobProgress { kind: JobKind, origin: Origin, progress: f64 },
    JobDone { kind: JobKind, origin: Origin, error: Option<String> },
    MonteCarlo { origin: Origin, scenario_id: String },
    Comparison { origin: Origin, result: Box<Study<Comparison>> },
    Optimization { origin: Origin, result: Box<Study<OptimizeResult>> },
    /// The document has a new sensitivity analysis or a new shift proposal.
    Analysis { origin: Origin, kind: JobKind },
    LiveIndex(LiveIndex),
    LiveFrame(Box<StateFrame>),
    LiveUnavailable { reason: String },
    /// A protocol client used the server.
    McpActivity { tool: String },
}

pub trait EventSink: Send + Sync + 'static {
    fn emit(&self, event: HubEvent);
    /// Writes the document to the path it already has.
    fn save(&self) -> Result<String, String> {
        Err("this session cannot write files".into())
    }
}

/// Answer to any request while there is nothing open.
pub const NO_PROJECT: &str = "no project is open in FlowAxis";

/// Sink used without a window.
pub struct NullSink;

impl EventSink for NullSink {
    fn emit(&self, _: HubEvent) {}
}

pub struct ProjectState {
    pub project: Project,
    pub path: Option<PathBuf>,
    pub revision: u64,
    /// False on the start screen, when there is nothing to work on.
    pub open: bool,
    /// Distinguishes each opened document from the previous ones.
    pub document: u64,
    history: History,
    /// Content identity when the document was last saved; `None` if never.
    saved: Option<u64>,
    /// Results were added after saving.
    new_results: bool,
    /// Locked scenario and the variant that receives remote edits aimed at it.
    sandbox: Option<(String, String)>,
}

/// Copy of the state sent to the interface.
#[derive(Debug, Clone, Serialize)]
pub struct ProjectView {
    pub project: Project,
    pub path: Option<String>,
    pub revision: u64,
    pub status: DocumentStatus,
    pub open: bool,
    pub document: u64,
}

/// Unsaved changes and what can be undone.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize)]
pub struct DocumentStatus {
    pub dirty: bool,
    pub undo: Option<ChangeKind>,
    pub redo: Option<ChangeKind>,
    /// Remote changes that can be reverted on their own.
    pub mcp_undo: usize,
}

impl ProjectState {
    fn new(project: Project, path: Option<PathBuf>, revision: u64) -> Self {
        Self { project, path, revision, open: true, document: revision, history: History::default(), saved: Some(0), new_results: false, sandbox: None }
    }
    pub fn status(&self) -> DocumentStatus {
        DocumentStatus {
            dirty: self.new_results || self.saved != Some(self.history.content()),
            undo: self.history.undo_kind(),
            redo: self.history.redo_kind(),
            mcp_undo: self.history.remote_count(),
        }
    }
}

/// Outcome of an edit requested by a protocol client.
#[derive(Debug, Clone, Serialize)]
pub struct EditOutcome {
    pub scenario_id: String,
    pub scenario_name: String,
    /// Locked scenario that was protected by redirecting the edit.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub redirected_from: Option<String>,
    pub touched: Touched,
    pub issues: Vec<Issue>,
}

pub struct Hub {
    state: RwLock<ProjectState>,
    sink: Arc<dyn EventSink>,
    live: LivePlayer,
    job: Mutex<Option<Arc<Control>>>,
    lang: RwLock<Lang>,
    max_threads: RwLock<u32>,
}

type Res<T> = Result<T, String>;

fn find<'a>(p: &'a Project, id: &str) -> Res<&'a Scenario> {
    p.scenarios.iter().find(|s| s.id == id).ok_or_else(|| format!("unknown scenario `{id}`"))
}
fn find_mut<'a>(p: &'a mut Project, id: &str) -> Res<&'a mut Scenario> {
    p.scenarios.iter_mut().find(|s| s.id == id).ok_or_else(|| format!("unknown scenario `{id}`"))
}
fn new_scenario_id(p: &Project) -> String {
    (1..).map(|i| format!("variant-{i}")).find(|id| find(p, id).is_err()).unwrap_or_default()
}
fn unique_name(p: &Project, name: &str) -> String {
    let taken = |n: &str| p.scenarios.iter().any(|s| s.name == n);
    if !taken(name) {
        return name.to_string();
    }
    (2..).map(|i| format!("{name} {i}")).find(|n| !taken(n)).unwrap_or_default()
}
fn poisoned<T>(_: T) -> String {
    "internal state unavailable".into()
}

/// Ends the job even if the work panics or returns early.
struct JobGuard<'a> {
    hub: &'a Hub,
    control: Arc<Control>,
}

impl Drop for JobGuard<'_> {
    fn drop(&mut self) {
        self.control.cancel();
        if let Ok(mut j) = self.hub.job.lock() {
            *j = None;
        }
    }
}

impl Hub {
    pub fn new(project: Project, sink: Arc<dyn EventSink>) -> Arc<Self> {
        let hub = Arc::new(Self {
            state: RwLock::new(ProjectState::new(project, None, 1)),
            live: LivePlayer::spawn(sink.clone()),
            sink,
            job: Mutex::new(None),
            lang: RwLock::new(Lang::Es),
            max_threads: RwLock::new(0),
        });
        hub.load_live(true);
        hub
    }

    /// Access to the open project; an error when there is none.
    pub fn read(&self) -> Res<RwLockReadGuard<'_, ProjectState>> {
        self.state.read().map_err(poisoned).and_then(|s| if s.open { Ok(s) } else { Err(NO_PROJECT.into()) })
    }
    fn write(&self) -> Res<RwLockWriteGuard<'_, ProjectState>> {
        self.state.write().map_err(poisoned).and_then(|s| if s.open { Ok(s) } else { Err(NO_PROJECT.into()) })
    }
    pub fn emit(&self, e: HubEvent) {
        self.sink.emit(e);
    }
    pub fn set_lang(&self, l: Lang) {
        if let Ok(mut g) = self.lang.write() {
            *g = l;
        }
    }
    /// Upper bound of worker threads for every job; zero uses all cores.
    pub fn set_max_threads(&self, n: u32) {
        if let Ok(mut g) = self.max_threads.write() {
            *g = n;
        }
    }
    fn threads(&self) -> u32 {
        self.max_threads.read().map(|n| *n).unwrap_or(0)
    }

    // ----------------------------------------------------------------- project

    pub fn view(&self) -> Res<ProjectView> {
        let s = self.state.read().map_err(poisoned)?;
        Ok(ProjectView {
            open: s.open,
            document: s.document,
            project: s.project.clone(),
            path: s.path.as_ref().map(|p| p.display().to_string()),
            revision: s.revision,
            status: s.status(),
        })
    }

    /// Replaces the open project.
    pub fn open(&self, project: Project, path: Option<PathBuf>) -> Res<ProjectView> {
        self.cancel_job();
        {
            let mut s = self.state.write().map_err(poisoned)?;
            let revision = s.revision + 1;
            *s = ProjectState::new(project, path, revision);
        }
        self.load_live(true);
        self.view()
    }

    /// Leaves nothing open. Unsaved changes are the responsibility of whoever
    /// calls it.
    pub fn close(&self) -> Res<()> {
        self.cancel_job();
        {
            let mut s = self.state.write().map_err(poisoned)?;
            let revision = s.revision + 1;
            let empty = build(Template::Blank, Lang::En);
            *s = ProjectState { open: false, ..ProjectState::new(empty, None, revision) };
        }
        self.live(LiveCommand::Unload);
        Ok(())
    }

    /// Replaces the content of the document with another version of it.
    pub fn restore(&self, version: Project) -> Res<()> {
        self.change(Change::new(ChangeKind::Restore, Origin::Ui), |p| {
            for s in &version.scenarios {
                check_structure(s)?;
            }
            p.meta = ProjectMeta { created: p.meta.created, modified: p.meta.modified, ..version.meta };
            let mut old = std::mem::take(&mut p.scenarios);
            p.scenarios = version.scenarios;
            for s in &mut p.scenarios {
                // Results of an identical model are still valid.
                s.last_result = old.iter_mut().find(|o| o.id == s.id).and_then(|o| o.last_result.take());
            }
            (p.settings, p.active_scenario) = (version.settings, version.active_scenario);
            Ok(())
        })
    }

    /// Sets the dates of the document before writing it to disk.
    pub fn stamp(&self) -> Res<ProjectView> {
        {
            let mut s = self.write()?;
            let now = now();
            let meta = &mut s.project.meta;
            meta.modified = now;
            if meta.created == 0 {
                meta.created = now;
            }
        }
        self.view()
    }

    /// Writes the document to the path it already has, for remote clients.
    pub fn save_in_place(&self) -> Res<String> {
        if self.read()?.path.is_none() {
            return Err("the project has never been saved: the user has to choose where from the application".into());
        }
        self.sink.save()
    }

    /// Records that a view of the document was written to disk.
    pub fn mark_saved(&self, revision: u64, path: PathBuf) -> Res<()> {
        let mut s = self.write()?;
        s.path = Some(path);
        // Changes made while writing are still unsaved.
        if s.revision == revision {
            s.saved = Some(s.history.content());
            s.new_results = false;
        } else {
            s.saved = None;
        }
        Ok(())
    }
    /// Recovers a document whose changes had not been saved.
    pub fn mark_unsaved(&self, path: Option<PathBuf>) -> Res<()> {
        let mut s = self.write()?;
        (s.path, s.saved) = (path, None);
        Ok(())
    }

    /// Applies a change to a copy of the project. If it is accepted, stores it
    /// together with its undo step and announces it.
    fn change<T>(&self, c: Change, f: impl FnOnce(&mut Project) -> Res<T>) -> Res<T> {
        self.change_touching(c, |p| f(p).map(|x| (x, Touched::default())))
    }
    /// Same, with the elements that the interface has to highlight.
    fn change_touching<T>(&self, c: Change, f: impl FnOnce(&mut Project) -> Res<(T, Touched)>) -> Res<T> {
        let ((out, touched), live) = {
            let mut s = self.write()?;
            let mut next = s.project.clone();
            let out = f(&mut next)?;
            refresh_stale(&mut next);
            let live = live_effect(&s.project, &next);
            let before = std::mem::replace(&mut s.project, next);
            let state = &mut *s;
            state.history.record(&before, &state.project, c.kind, c.origin, c.merge);
            s.revision += 1;
            (out, live)
        };
        self.announce(c.origin, touched, live);
        Ok(out)
    }

    /// Announces a finished mutation and refreshes the live view if needed.
    fn announce(&self, origin: Origin, touched: Touched, live: Option<bool>) {
        let Ok((revision, scenario_id, status)) = self.read().map(|s| (s.revision, s.project.active_scenario.clone(), s.status())) else {
            return;
        };
        self.emit(HubEvent::ProjectChanged { revision, origin, scenario_id, touched, status });
        if let Some(restart) = live {
            self.load_live(restart);
        }
    }

    fn travel(&self, go: fn(&mut History, &mut Project) -> Option<ChangeKind>) -> Res<Option<ChangeKind>> {
        let (done, live) = {
            let mut s = self.write()?;
            let before = s.project.clone();
            let state = &mut *s;
            let done = go(&mut state.history, &mut state.project);
            refresh_stale(&mut state.project);
            s.revision += u64::from(done.is_some());
            (done, live_effect(&before, &s.project))
        };
        if done.is_some() {
            self.announce(Origin::Ui, Touched::default(), live);
        }
        Ok(done)
    }
    /// Undoes the latest change, whoever made it.
    pub fn undo(&self) -> Res<Option<ChangeKind>> {
        self.travel(History::undo)
    }
    pub fn redo(&self) -> Res<Option<ChangeKind>> {
        self.travel(History::redo)
    }

    pub fn update_meta(&self, meta: ProjectMeta, settings: ProjectSettings, origin: Origin) -> Res<()> {
        monte_carlo::check_config(&settings.run)?;
        let mut c = Change::new(ChangeKind::Settings, origin);
        if origin == Origin::Ui {
            // Typing in a form is one step, and it may be halfway.
            c = c.merged("settings");
        } else {
            settings.calendar.check()?;
        }
        self.change(c, |p| {
            // The dates belong to the file, not to whoever edits the form.
            p.meta = ProjectMeta { created: p.meta.created, modified: p.meta.modified, ..meta };
            p.settings = settings;
            Ok(())
        })
    }

    // --------------------------------------------------------------- scenarios

    /// Shows another scenario. It is navigation, not a change to undo.
    pub fn select_scenario(&self, id: &str, origin: Origin) -> Res<()> {
        let was = {
            let mut s = self.write()?;
            find(&s.project, id)?;
            s.revision += 1;
            std::mem::replace(&mut s.project.active_scenario, id.into())
        };
        self.announce(origin, Touched::default(), (was != id).then_some(true));
        Ok(())
    }

    /// Copies a scenario into a new unlocked variant and activates it.
    pub fn clone_scenario(&self, id: &str, name: Option<String>, origin: Origin) -> Res<String> {
        let es = self.lang.read().map(|l| *l == Lang::Es).unwrap_or(true);
        self.change(Change::new(ChangeKind::CreateScenario, origin), |p| {
            let mut c = find(p, id)?.clone();
            let default = if es { format!("{} (copia)", c.name) } else { format!("{} (copy)", c.name) };
            c.name = name.map(|n| n.trim().to_string()).filter(|n| !n.is_empty()).unwrap_or(default);
            c.locked = false;
            c.origin = if origin == Origin::Mcp { ScenarioOrigin::Mcp } else { ScenarioOrigin::User };
            Ok(insert(p, c))
        })
    }

    /// Adds a complete scenario. Missing coordinates are computed.
    pub fn create_scenario(&self, mut sc: Scenario, origin: Origin) -> Res<String> {
        sc.schedules.iter_mut().for_each(Schedule::normalize);
        for i in 0..sc.edges.len() {
            if sc.edges[i].id.is_empty() {
                sc.edges[i].id = fresh_id(&sc, "e");
            }
        }
        check_structure(&sc)?;
        if needs_layout(&sc) {
            auto_layout(&mut sc);
        }
        sc.last_result = None;
        self.change(Change::new(ChangeKind::CreateScenario, origin), |p| Ok(insert(p, sc)))
    }

    /// Adds scenarios of another document as a single change. Their results
    /// come along, marked as old when they were made with another calendar.
    pub fn import_scenarios(&self, list: Vec<Scenario>, origin: Origin) -> Res<usize> {
        if list.is_empty() {
            return Err("no scenario was chosen".into());
        }
        list.iter().try_for_each(check_structure)?;
        self.change(Change::new(ChangeKind::CreateScenario, origin), |p| {
            let n = list.len();
            for mut sc in list {
                if let Some(r) = &sc.last_result {
                    sc.result_stale |= r.model != fingerprint(&sc, &p.settings.calendar);
                }
                sc.locked = false;
                sc.origin = ScenarioOrigin::User;
                insert(p, sc);
            }
            Ok(n)
        })
    }

    pub fn delete_scenario(&self, id: &str, origin: Origin) -> Res<()> {
        self.change(Change::new(ChangeKind::DeleteScenario, origin), |p| {
            if find(p, id)?.locked {
                return Err("the scenario is locked".into());
            }
            if p.scenarios.len() == 1 {
                return Err("a project needs at least one scenario".into());
            }
            p.scenarios.retain(|x| x.id != id);
            if p.active_scenario == id {
                p.active_scenario = p.scenarios[0].id.clone();
            }
            Ok(())
        })
    }

    pub fn set_scenario_info(&self, id: &str, name: Option<String>, locked: Option<bool>) -> Res<()> {
        self.change(Change::new(ChangeKind::ScenarioInfo, Origin::Ui), |p| {
            let name = name.map(|n| n.trim().to_string()).filter(|n| !n.is_empty());
            if let Some(n) = &name {
                if p.scenarios.iter().any(|x| x.id != id && &x.name == n) {
                    return Err("another scenario already has that name".into());
                }
            }
            let sc = find_mut(p, id)?;
            if let Some(n) = name {
                sc.name = n;
            }
            if let Some(l) = locked {
                sc.locked = l;
            }
            Ok(())
        })
    }

    /// Stores the graph edited in the interface. Consecutive edits with the
    /// same `merge` are undone together.
    pub fn update_scenario(&self, id: &str, nodes: Vec<Node>, edges: Vec<Edge>, schedules: Vec<Schedule>, notes: Vec<Annotation>, merge: Option<String>) -> Res<DocumentStatus> {
        let layout = merge.as_deref() == Some("layout");
        let mut c = Change::new(if layout { ChangeKind::Layout } else { ChangeKind::Model }, Origin::Ui);
        c.merge = merge;
        self.change(c, |p| {
            let sc = find_mut(p, id)?;
            if sc.locked {
                return Err("the scenario is locked".into());
            }
            (sc.nodes, sc.edges, sc.schedules, sc.notes) = (nodes, edges, schedules, notes);
            check_structure(sc)
        })?;
        Ok(self.read()?.status())
    }

    /// Clones a scenario with different capacities, e.g. to test "+1 server".
    pub fn clone_with_capacity(&self, id: &str, values: &[(String, u32)], name: String, origin: ScenarioOrigin) -> Res<String> {
        let mut c = find(&self.read()?.project, id)?.clone();
        for (node, v) in values {
            set_capacity(&mut c, node, *v)?;
        }
        c.name = name;
        c.locked = false;
        c.origin = origin;
        self.create_scenario(c, Origin::Ui)
    }

    // ------------------------------------------------------------ remote edits

    /// Resolves an optional scenario identifier to an existing one.
    pub fn resolve(&self, id: Option<&str>) -> Res<String> {
        let s = self.read()?;
        let id = id.unwrap_or(&s.project.active_scenario);
        find(&s.project, id).map(|x| x.id.clone())
    }

    /// Applies a transactional batch coming from a protocol client. Locked
    /// scenarios are never modified: the edit goes to a variant instead.
    pub fn remote_edit(&self, id: Option<&str>, ops: &[EditOp]) -> Res<EditOutcome> {
        let es = self.lang.read().map(|l| *l == Lang::Es).unwrap_or(true);
        let source = self.resolve(id)?;
        let sandbox = self.read()?.sandbox.clone();
        // Nothing is stored until the whole batch has been accepted.
        let (outcome, created) = self.change_touching(Change::new(ChangeKind::Mcp, Origin::Mcp), |p| {
            let mut base = find(p, &source)?.clone();
            let mut redirected = None;
            let mut created = false;
            if base.locked {
                redirected = Some(source.clone());
                let reusable = sandbox
                    .as_ref()
                    .filter(|x| x.0 == source)
                    .and_then(|x| find(p, &x.1).ok())
                    .filter(|x| !x.locked)
                    .cloned();
                if let Some(r) = reusable {
                    base = r;
                } else {
                    created = true;
                    base.name = if es { "Propuesta MCP" } else { "MCP proposal" }.into();
                    base.locked = false;
                    base.origin = ScenarioOrigin::Mcp;
                }
            }
            let (next, changed) = apply_edits(&base, ops)?;
            let issues = validate(&next);
            let id = if created {
                insert(p, next)
            } else {
                let id = next.id.clone();
                *find_mut(p, &id)? = next;
                p.active_scenario.clone_from(&id);
                id
            };
            let scenario_name = find(p, &id)?.name.clone();
            let outcome = EditOutcome { scenario_id: id, scenario_name, redirected_from: redirected, touched: changed.clone(), issues };
            Ok(((outcome, created), changed))
        })?;
        if created {
            self.write()?.sandbox = Some((source.clone(), outcome.scenario_id.clone()));
        }
        Ok(outcome)
    }

    /// Reverts the latest change made by a protocol client. Node positions
    /// moved by the user afterwards are kept.
    pub fn undo_remote(&self) -> Res<String> {
        let live = {
            let mut s = self.write()?;
            let before = s.project.clone();
            let state = &mut *s;
            state.history.revert_remote(&mut state.project)?;
            refresh_stale(&mut state.project);
            s.revision += 1;
            live_effect(&before, &s.project)
        };
        self.announce(Origin::Ui, Touched::default(), live);
        Ok(self.read()?.project.active_scenario.clone())
    }

    // -------------------------------------------------------------------- jobs

    fn job<T>(&self, kind: JobKind, origin: Origin, work: impl FnOnce(&Control) -> Res<T>) -> Res<T> {
        let control = Arc::new(Control::default());
        {
            let mut j = self.job.lock().map_err(poisoned)?;
            if j.is_some() {
                return Err("another calculation is running; wait for it or cancel it".into());
            }
            *j = Some(control.clone());
        }
        let guard = JobGuard { hub: self, control: control.clone() };
        let sink = self.sink.clone();
        let (stop, stopped) = std::sync::mpsc::channel::<()>();
        let watched = control.clone();
        let ticker = std::thread::spawn(move || {
            while stopped.recv_timeout(Duration::from_millis(100)) == Err(std::sync::mpsc::RecvTimeoutError::Timeout) {
                sink.emit(HubEvent::JobProgress { kind, origin, progress: watched.progress() });
            }
        });
        self.emit(HubEvent::JobProgress { kind, origin, progress: 0.0 });
        let res = work(&control);
        drop(stop);
        let _ = ticker.join();
        drop(guard);
        self.emit(HubEvent::JobDone { kind, origin, error: res.as_ref().err().cloned() });
        res
    }

    pub fn cancel_job(&self) {
        if let Ok(j) = self.job.lock() {
            if let Some(c) = j.as_ref() {
                c.cancel();
            }
        }
    }

    fn bounded(&self, cfg: &RunConfig) -> RunConfig {
        let limit = self.threads();
        let max_threads = match (cfg.max_threads, limit) {
            (0, l) => l,
            (n, 0) => n,
            (n, l) => n.min(l),
        };
        RunConfig { max_threads, ..cfg.clone() }
    }

    /// Runs a Monte Carlo experiment and stores its summary in the scenario.
    pub fn run_monte_carlo(&self, id: &str, cfg: &RunConfig, origin: Origin) -> Res<MonteCarloResult> {
        let (sc, cal) = self.model(id)?;
        let cfg = self.bounded(cfg);
        let r = self.job(JobKind::MonteCarlo, origin, |c| run_monte_carlo(&sc, &cal, &cfg, c))?;
        self.store_result(&sc, &r)?;
        self.emit(HubEvent::MonteCarlo { origin, scenario_id: id.into() });
        Ok(r)
    }

    fn store_result(&self, simulated: &Scenario, r: &MonteCarloResult) -> Res<()> {
        let mut s = self.write()?;
        if let Ok(now) = find_mut(&mut s.project, &simulated.id) {
            now.last_result = Some(Box::new(r.clone()));
            refresh_stale(&mut s.project);
            s.new_results = true;
            s.revision += 1;
        }
        Ok(())
    }

    pub fn compare(&self, ids: &[String], cfg: &RunConfig, origin: Origin) -> Res<Comparison> {
        let (list, cal) = {
            let s = self.read()?;
            let list = ids.iter().map(|i| find(&s.project, i).cloned()).collect::<Res<Vec<_>>>()?;
            (list, s.project.settings.calendar.clone())
        };
        let cfg = self.bounded(cfg);
        let r = self.job(JobKind::Compare, origin, |c| compare_scenarios(&list.iter().collect::<Vec<_>>(), &cal, &cfg, c))?;
        for (sc, item) in list.iter().zip(&r.items) {
            self.store_result(sc, &item.result)?;
        }
        let study = Study::new(now(), &list, &cal, slim_comparison(r.clone()));
        let study = self.store_study(study, |p| &mut p.studies.comparison)?;
        self.emit(HubEvent::Comparison { origin, result: Box::new(study) });
        Ok(r)
    }

    pub fn optimize(&self, id: &str, req: &OptimizeRequest, origin: Origin) -> Res<OptimizeResult> {
        let (sc, cal) = self.model(id)?;
        let req = OptimizeRequest { run: self.bounded(&req.run), ..req.clone() };
        let r = self.job(JobKind::Optimize, origin, |c| optimize(&sc, &cal, &req, c))?;
        let study = Study::new(now(), [&sc], &cal, slim_optimization(r.clone()));
        let study = self.store_study(study, |p| &mut p.studies.optimization)?;
        self.emit(HubEvent::Optimization { origin, result: Box::new(study) });
        Ok(r)
    }

    pub fn sensitivity(&self, id: &str, req: &SensitivityRequest, origin: Origin) -> Res<SensitivityResult> {
        let (sc, cal) = self.model(id)?;
        let req = SensitivityRequest { run: self.bounded(&req.run), ..req.clone() };
        let r = self.job(JobKind::Sensitivity, origin, |c| sensitivity::analyze(&sc, &cal, &req, c))?;
        self.store_study(Study::new(now(), [&sc], &cal, r.clone()), |p| &mut p.studies.sensitivity)?;
        self.emit(HubEvent::Analysis { origin, kind: JobKind::Sensitivity });
        Ok(r)
    }

    /// Proposes a weekly shift for a station or a pool of resources.
    pub fn size_shifts(&self, id: &str, req: &SizingRequest, origin: Origin) -> Res<SizingResult> {
        let (sc, cal) = self.model(id)?;
        let req = SizingRequest { run: self.bounded(&req.run), ..req.clone() };
        let r = self.job(JobKind::Sizing, origin, |c| sizing::size(&sc, &cal, &req, c))?;
        self.store_study(Study::new(now(), [&sc], &cal, r.clone()), |p| &mut p.studies.sizing)?;
        self.emit(HubEvent::Analysis { origin, kind: JobKind::Sizing });
        Ok(r)
    }

    /// Creates a scenario with the last proposed shift.
    pub fn apply_sizing(&self, name: &str, origin: Origin) -> Res<String> {
        let sc = {
            let s = self.read()?;
            let r = &s.project.studies.sizing.as_ref().ok_or("there is no shift proposal to apply")?.result;
            let mut sc = sizing::with_profile(find(&s.project, &r.scenario_id)?, &r.request.node_id, &r.units, name)?;
            sc.name = name.into();
            sc.locked = false;
            sc.origin = if origin == Origin::Mcp { ScenarioOrigin::Mcp } else { ScenarioOrigin::Optimizer };
            sc
        };
        self.create_scenario(sc, origin)
    }

    fn model(&self, id: &str) -> Res<(Scenario, Calendar)> {
        let s = self.read()?;
        Ok((find(&s.project, id)?.clone(), s.project.settings.calendar.clone()))
    }

    /// Whether queueing theory describes a scenario and, if its results are
    /// up to date, how close both answers are.
    pub fn check_theory(&self, id: &str) -> Res<TheoryCheck> {
        let s = self.read()?;
        let sc = find(&s.project, id)?;
        let mut check = TheoryCheck::default();
        match queueing::recognize(sc, &s.project.settings.calendar) {
            Err(obstacles) => check.obstacles = obstacles,
            Ok(found) => {
                if let Some(r) = sc.last_result.as_ref().filter(|_| !sc.result_stale) {
                    match queueing::contrast(&found, r) {
                        Ok(c) => check.contrast = c,
                        Err(e) => check.error = Some(e),
                    }
                }
                check.found = Some(found);
            }
        }
        Ok(check)
    }

    /// The last results as a table, with a heading in its first row. Without
    /// identifiers, those of every scenario.
    pub fn results_table(&self, ids: &[String], lang: Lang) -> Res<Vec<Vec<report::Cell>>> {
        let mut p = {
            let s = self.read()?;
            ids.iter().try_for_each(|i| find(&s.project, i).map(|_| ()))?;
            s.project.clone()
        };
        p.scenarios.retain(|s| ids.is_empty() || ids.contains(&s.id));
        Ok(report::results(&p, lang))
    }

    /// Main conclusions of the last results of a scenario, in plain words.
    pub fn summary(&self, id: &str, lang: Lang) -> Res<Vec<Finding>> {
        let s = self.read()?;
        let sc = find(&s.project, id)?;
        Ok(sc.last_result.as_ref().map(|r| summarize(sc, &s.project.settings, r, lang)).unwrap_or_default())
    }

    /// The diagram as a standalone picture.
    pub fn diagram(&self, id: &str, lang: Lang) -> Res<String> {
        let s = self.read()?;
        Ok(flowaxis_core::diagram::svg(find(&s.project, id)?, &Text { lang, currency: &s.project.settings.currency }))
    }

    /// Keeps an outcome in the document; it may already be out of date if the
    /// model was edited during the calculation.
    fn store_study<T: Clone>(&self, study: Study<T>, slot: fn(&mut Project) -> &mut Option<Study<T>>) -> Res<Study<T>> {
        let mut s = self.write()?;
        *slot(&mut s.project) = Some(study.clone());
        refresh_stale(&mut s.project);
        s.new_results = true;
        s.revision += 1;
        Ok(slot(&mut s.project).clone().unwrap_or(study))
    }

    // -------------------------------------------------------------------- live

    pub fn live(&self, c: LiveCommand) {
        self.live.send(c);
    }
    pub fn live_status(&self) -> LiveStatus {
        self.live.status()
    }
    /// Sends the active scenario to the playback thread.
    pub fn load_live(&self, restart: bool) {
        let Ok(s) = self.read() else { return };
        let Ok(sc) = find(&s.project, &s.project.active_scenario) else { return };
        let set = &s.project.settings;
        let model = LiveModel {
            scenario: Scenario { last_result: None, ..sc.clone() },
            calendar: set.calendar.clone(),
            seed: set.run.seed,
            warmup_sec: set.run.warmup_sec,
            unit_sec: set.time_unit.seconds(),
        };
        self.live(LiveCommand::Load { model: Box::new(model), restart });
    }
}

/// Comparison of a scenario with queueing theory.
#[derive(Debug, Clone, Default, Serialize, JsonSchema)]
pub struct TheoryCheck {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub found: Option<Recognized>,
    /// Why no formula describes the model.
    pub obstacles: Vec<Obstacle>,
    /// Empty without up-to-date results.
    pub contrast: Vec<Contrast>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
}

/// Description of a change for the history and the interface.
struct Change {
    kind: ChangeKind,
    origin: Origin,
    merge: Option<String>,
}

impl Change {
    fn new(kind: ChangeKind, origin: Origin) -> Self {
        Self { kind, origin, merge: None }
    }
    fn merged(mut self, key: &str) -> Self {
        self.merge = Some(key.into());
        self
    }
}

fn check_structure(sc: &Scenario) -> Res<()> {
    let issues = validate_structure(sc);
    if issues.is_empty() {
        return Ok(());
    }
    Err(issues.into_iter().map(|i| i.message).collect::<Vec<_>>().join("; "))
}

/// Adds a scenario with a free identifier and name, and shows it.
fn insert(p: &mut Project, mut sc: Scenario) -> String {
    sc.id = new_scenario_id(p);
    sc.name = unique_name(p, sc.name.trim());
    let id = sc.id.clone();
    p.scenarios.push(sc);
    p.active_scenario.clone_from(&id);
    id
}

/// What the live view needs after a change: `Some(true)` starts again,
/// `Some(false)` replays the new model up to the current instant.
fn live_effect(old: &Project, new: &Project) -> Option<bool> {
    let (a, b) = (&old.settings, &new.settings);
    let restart = old.active_scenario != new.active_scenario
        || a.calendar != b.calendar
        || a.time_unit != b.time_unit
        || a.run.seed != b.run.seed
        || a.run.warmup_sec != b.run.warmup_sec;
    if restart {
        return Some(true);
    }
    match (find(old, &old.active_scenario), find(new, &new.active_scenario)) {
        (Ok(x), Ok(y)) if x.same_dynamics(y) => None,
        _ => Some(false),
    }
}

/// Seconds since 1970-01-01.
fn now() -> i64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs() as i64)
}
