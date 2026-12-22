//! Single source of truth for the open project.
//!
//! The interface and the protocol server call the same methods; every mutation
//! is validated, increments the revision and is announced through the sink.

use crate::live::{LiveCommand, LiveModel, LivePlayer, LiveStatus};
use flowaxis_core::edit::{apply_edits, fresh_id, set_capacity, EditOp, Touched};
use flowaxis_core::layout::{auto_layout, needs_layout};
use flowaxis_core::live::{LiveIndex, StateFrame};
use flowaxis_core::templates::Lang;
use flowaxis_core::validate::validate_structure;
use flowaxis_core::*;
use serde::Serialize;
use std::path::PathBuf;
use std::sync::{Arc, Mutex, RwLock, RwLockReadGuard, RwLockWriteGuard};
use std::time::Duration;

const MAX_UNDO: usize = 30;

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
}

/// Notifications for the interface.
#[derive(Debug, Clone, Serialize)]
#[serde(tag = "type", content = "data", rename_all = "snake_case")]
pub enum HubEvent {
    ProjectChanged { revision: u64, origin: Origin, scenario_id: String, touched: Touched, mcp_undo: usize },
    JobProgress { kind: JobKind, origin: Origin, progress: f64 },
    JobDone { kind: JobKind, origin: Origin, error: Option<String> },
    MonteCarlo { origin: Origin, scenario_id: String },
    Comparison { origin: Origin, result: Box<Comparison> },
    Optimization { origin: Origin, result: Box<OptimizeResult> },
    LiveIndex(LiveIndex),
    LiveFrame(Box<StateFrame>),
    LiveUnavailable { reason: String },
    /// A protocol client used the server.
    McpActivity { tool: String },
}

pub trait EventSink: Send + Sync + 'static {
    fn emit(&self, event: HubEvent);
}

/// Sink used without a window.
pub struct NullSink;

impl EventSink for NullSink {
    fn emit(&self, _: HubEvent) {}
}

#[derive(Clone)]
struct UndoEntry {
    scenario_id: String,
    /// Content before the change; `None` when the change created the scenario.
    before: Option<Scenario>,
    previous_active: String,
}

pub struct ProjectState {
    pub project: Project,
    pub path: Option<PathBuf>,
    pub revision: u64,
    saved_revision: u64,
    undo: Vec<UndoEntry>,
    /// Locked scenario and the variant that receives remote edits aimed at it.
    sandbox: Option<(String, String)>,
}

/// Copy of the state sent to the interface.
#[derive(Debug, Clone, Serialize)]
pub struct ProjectView {
    pub project: Project,
    pub path: Option<String>,
    pub revision: u64,
    pub dirty: bool,
    pub mcp_undo: usize,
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
    /// Latest comparison and optimisation, for late readers.
    latest: Mutex<(Option<Comparison>, Option<OptimizeResult>)>,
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
            state: RwLock::new(ProjectState { project, path: None, revision: 1, saved_revision: 1, undo: vec![], sandbox: None }),
            live: LivePlayer::spawn(sink.clone()),
            sink,
            job: Mutex::new(None),
            lang: RwLock::new(Lang::Es),
            max_threads: RwLock::new(0),
            latest: Mutex::new((None, None)),
        });
        hub.load_live(true);
        hub
    }

    pub fn read(&self) -> Res<RwLockReadGuard<'_, ProjectState>> {
        self.state.read().map_err(poisoned)
    }
    fn write(&self) -> Res<RwLockWriteGuard<'_, ProjectState>> {
        self.state.write().map_err(poisoned)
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
        let s = self.read()?;
        Ok(ProjectView {
            project: s.project.clone(),
            path: s.path.as_ref().map(|p| p.display().to_string()),
            revision: s.revision,
            dirty: s.revision != s.saved_revision,
            mcp_undo: s.undo.len(),
        })
    }

    /// Replaces the open project.
    pub fn open(&self, project: Project, path: Option<PathBuf>) -> Res<ProjectView> {
        {
            let mut s = self.write()?;
            let revision = s.revision + 1;
            *s = ProjectState { project, path, revision, saved_revision: revision, undo: vec![], sandbox: None };
        }
        self.load_live(true);
        self.view()
    }

    /// Records that a revision was written to disk.
    pub fn mark_saved(&self, revision: u64, path: PathBuf) -> Res<()> {
        let mut s = self.write()?;
        s.saved_revision = revision;
        s.path = Some(path);
        Ok(())
    }

    /// Announces a finished mutation and refreshes the live view if needed.
    fn changed(&self, origin: Origin, scenario_id: &str, touched: Touched, live: Option<bool>) {
        let (revision, mcp_undo) = self.read().map(|s| (s.revision, s.undo.len())).unwrap_or_default();
        self.emit(HubEvent::ProjectChanged { revision, origin, scenario_id: scenario_id.into(), touched, mcp_undo });
        if let Some(restart) = live {
            self.load_live(restart);
        }
    }

    pub fn update_meta(&self, meta: ProjectMeta, settings: ProjectSettings) -> Res<()> {
        monte_carlo::check_config(&settings.run)?;
        let relevant = {
            let mut s = self.write()?;
            let old = &s.project.settings;
            let relevant = old.calendar != settings.calendar
                || old.time_unit != settings.time_unit
                || old.run.seed != settings.run.seed
                || old.run.warmup_sec != settings.run.warmup_sec;
            s.project.meta = meta;
            s.project.settings = settings;
            s.revision += 1;
            relevant
        };
        let id = self.read()?.project.active_scenario.clone();
        self.changed(Origin::Ui, &id, Touched::default(), relevant.then_some(true));
        Ok(())
    }

    // --------------------------------------------------------------- scenarios

    pub fn select_scenario(&self, id: &str, origin: Origin) -> Res<()> {
        let was = {
            let mut s = self.write()?;
            find(&s.project, id)?;
            s.revision += 1;
            std::mem::replace(&mut s.project.active_scenario, id.into())
        };
        self.changed(origin, id, Touched::default(), (was != id).then_some(true));
        Ok(())
    }

    /// Copies a scenario into a new unlocked variant and activates it.
    pub fn clone_scenario(&self, id: &str, name: Option<String>, origin: Origin) -> Res<String> {
        let es = self.lang.read().map(|l| *l == Lang::Es).unwrap_or(true);
        let new = {
            let mut s = self.write()?;
            let mut c = find(&s.project, id)?.clone();
            c.id = new_scenario_id(&s.project);
            let default = if es { format!("{} (copia)", c.name) } else { format!("{} (copy)", c.name) };
            let wanted = name.map(|n| n.trim().to_string()).filter(|n| !n.is_empty()).unwrap_or(default);
            c.name = unique_name(&s.project, &wanted);
            c.locked = false;
            c.origin = if origin == Origin::Mcp { ScenarioOrigin::Mcp } else { ScenarioOrigin::User };
            self.insert(&mut s, c, origin)
        };
        self.changed(origin, &new, Touched::default(), Some(true));
        Ok(new)
    }

    fn insert(&self, s: &mut ProjectState, c: Scenario, origin: Origin) -> String {
        let id = c.id.clone();
        s.project.scenarios.push(c);
        let previous_active = std::mem::replace(&mut s.project.active_scenario, id.clone());
        if origin == Origin::Mcp {
            push_undo(s, UndoEntry { scenario_id: id.clone(), before: None, previous_active });
        }
        s.revision += 1;
        id
    }

    /// Adds a complete scenario. Missing coordinates are computed.
    pub fn create_scenario(&self, mut sc: Scenario, origin: Origin) -> Res<String> {
        sc.schedules.iter_mut().for_each(Schedule::normalize);
        for i in 0..sc.edges.len() {
            if sc.edges[i].id.is_empty() {
                sc.edges[i].id = fresh_id(&sc, "e");
            }
        }
        let issues = validate_structure(&sc);
        if !issues.is_empty() {
            return Err(issues.into_iter().map(|i| i.message).collect::<Vec<_>>().join("; "));
        }
        if needs_layout(&sc) {
            auto_layout(&mut sc);
        }
        sc.last_result = None;
        sc.result_stale = false;
        let id = {
            let mut s = self.write()?;
            sc.id = new_scenario_id(&s.project);
            sc.name = unique_name(&s.project, sc.name.trim());
            self.insert(&mut s, sc, origin)
        };
        self.changed(origin, &id, Touched::default(), Some(true));
        Ok(id)
    }

    pub fn delete_scenario(&self, id: &str) -> Res<()> {
        let active = {
            let mut s = self.write()?;
            if find(&s.project, id)?.locked {
                return Err("the scenario is locked".into());
            }
            if s.project.scenarios.len() == 1 {
                return Err("a project needs at least one scenario".into());
            }
            s.project.scenarios.retain(|x| x.id != id);
            s.undo.retain(|u| u.scenario_id != id);
            if s.project.active_scenario == id {
                s.project.active_scenario = s.project.scenarios[0].id.clone();
            }
            s.revision += 1;
            s.project.active_scenario.clone()
        };
        self.changed(Origin::Ui, &active, Touched::default(), Some(true));
        Ok(())
    }

    pub fn set_scenario_info(&self, id: &str, name: Option<String>, locked: Option<bool>) -> Res<()> {
        {
            let mut s = self.write()?;
            let name = name.map(|n| n.trim().to_string()).filter(|n| !n.is_empty());
            if let Some(n) = &name {
                if s.project.scenarios.iter().any(|x| x.id != id && &x.name == n) {
                    return Err("another scenario already has that name".into());
                }
            }
            let sc = find_mut(&mut s.project, id)?;
            if let Some(n) = name {
                sc.name = n;
            }
            if let Some(l) = locked {
                sc.locked = l;
            }
            s.revision += 1;
        }
        self.changed(Origin::Ui, id, Touched::default(), None);
        Ok(())
    }

    /// Stores the graph edited in the interface.
    pub fn update_scenario(&self, id: &str, nodes: Vec<Node>, edges: Vec<Edge>, schedules: Vec<Schedule>) -> Res<u64> {
        let (revision, live) = {
            let mut s = self.write()?;
            let active = s.project.active_scenario == id;
            let sc = find_mut(&mut s.project, id)?;
            if sc.locked {
                return Err("the scenario is locked".into());
            }
            let mut next = Scenario { nodes, edges, schedules, ..sc.clone() };
            let issues = validate_structure(&next);
            if !issues.is_empty() {
                return Err(issues.into_iter().map(|i| i.message).collect::<Vec<_>>().join("; "));
            }
            let same = next.same_dynamics(sc);
            next.result_stale |= !same && next.last_result.is_some();
            *sc = next;
            if !same {
                // Undoing a remote change now would also discard this edit.
                s.undo.retain(|u| u.scenario_id != id);
            }
            s.revision += 1;
            (s.revision, active && !same)
        };
        self.changed(Origin::Ui, id, Touched::default(), live.then_some(false));
        Ok(revision)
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
        let mut s = self.write()?;
        let previous_active = s.project.active_scenario.clone();
        let mut redirected = None;
        let mut target = source.clone();
        let mut base = find(&s.project, &source)?.clone();
        let mut created = false;
        if base.locked {
            redirected = Some(source.clone());
            let reusable = s
                .sandbox
                .as_ref()
                .filter(|x| x.0 == source)
                .and_then(|x| find(&s.project, &x.1).ok())
                .filter(|x| !x.locked)
                .cloned();
            if let Some(r) = reusable {
                base = r;
            } else {
                created = true;
                base.id = new_scenario_id(&s.project);
                base.name = unique_name(&s.project, if es { "Propuesta MCP" } else { "MCP proposal" });
                base.locked = false;
                base.origin = ScenarioOrigin::Mcp;
            }
            target.clone_from(&base.id);
        }
        // Nothing is stored until the whole batch has been accepted.
        let (next, touched) = apply_edits(&base, ops)?;
        let name = next.name.clone();
        let issues = validate(&next);
        if created {
            s.project.scenarios.push(next);
            s.sandbox = Some((source, target.clone()));
        } else {
            *find_mut(&mut s.project, &target)? = next;
        }
        s.project.active_scenario.clone_from(&target);
        s.revision += 1;
        push_undo(&mut s, UndoEntry { scenario_id: target.clone(), before: (!created).then_some(base), previous_active: previous_active.clone() });
        drop(s);
        self.changed(Origin::Mcp, &target, touched.clone(), Some(previous_active != target));
        Ok(EditOutcome { scenario_id: target, scenario_name: name, redirected_from: redirected, touched, issues })
    }

    /// Reverts the latest change made by a protocol client. Node positions
    /// moved by the user afterwards are kept.
    pub fn undo_remote(&self) -> Res<String> {
        let active = {
            let mut s = self.write()?;
            let u = s.undo.pop().ok_or("there is no remote change to undo")?;
            if let Some(mut before) = u.before {
                let sc = find_mut(&mut s.project, &u.scenario_id)?;
                for n in &mut before.nodes {
                    if let Some(now) = sc.node(&n.id) {
                        (n.x, n.y) = (now.x, now.y);
                    }
                }
                before.name.clone_from(&sc.name);
                before.locked = sc.locked;
                *sc = before;
            } else if s.project.scenarios.len() > 1 {
                s.project.scenarios.retain(|x| x.id != u.scenario_id);
            }
            let fallback = s.project.scenarios[0].id.clone();
            s.project.active_scenario = find(&s.project, &u.previous_active).map_or(fallback, |x| x.id.clone());
            s.revision += 1;
            s.project.active_scenario.clone()
        };
        self.changed(Origin::Ui, &active, Touched::default(), Some(true));
        Ok(active)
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
        let (sc, cal) = {
            let s = self.read()?;
            (find(&s.project, id)?.clone(), s.project.settings.calendar.clone())
        };
        let cfg = self.bounded(cfg);
        let r = self.job(JobKind::MonteCarlo, origin, |c| run_monte_carlo(&sc, &cal, &cfg, c))?;
        self.store_result(&sc, &r)?;
        self.emit(HubEvent::MonteCarlo { origin, scenario_id: id.into() });
        Ok(r)
    }

    fn store_result(&self, simulated: &Scenario, r: &MonteCarloResult) -> Res<()> {
        let mut s = self.write()?;
        if let Ok(now) = find_mut(&mut s.project, &simulated.id) {
            now.result_stale = !now.same_dynamics(simulated);
            now.last_result = Some(Box::new(r.clone()));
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
        if let Ok(mut l) = self.latest.lock() {
            l.0 = Some(r.clone());
        }
        self.emit(HubEvent::Comparison { origin, result: Box::new(r.clone()) });
        Ok(r)
    }

    pub fn optimize(&self, id: &str, req: &OptimizeRequest, origin: Origin) -> Res<OptimizeResult> {
        let (sc, cal) = {
            let s = self.read()?;
            (find(&s.project, id)?.clone(), s.project.settings.calendar.clone())
        };
        let req = OptimizeRequest { run: self.bounded(&req.run), ..req.clone() };
        let r = self.job(JobKind::Optimize, origin, |c| optimize(&sc, &cal, &req, c))?;
        if let Ok(mut l) = self.latest.lock() {
            l.1 = Some(r.clone());
        }
        self.emit(HubEvent::Optimization { origin, result: Box::new(r.clone()) });
        Ok(r)
    }

    pub fn latest(&self) -> (Option<Comparison>, Option<OptimizeResult>) {
        self.latest.lock().map(|l| l.clone()).unwrap_or_default()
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

fn push_undo(s: &mut ProjectState, u: UndoEntry) {
    s.undo.push(u);
    if s.undo.len() > MAX_UNDO {
        s.undo.remove(0);
    }
}
