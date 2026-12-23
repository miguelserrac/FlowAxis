// Interface state. The native core owns the document: edits are applied here
// first for immediate feedback and then sent, validated and confirmed.

import { listen } from "@tauri-apps/api/event";
import { getCurrentWebview } from "@tauri-apps/api/webview";
import { getCurrentWindow } from "@tauri-apps/api/window";
import { camera } from "../studio/camera";
import { createStore, useStore } from "./create";
import { errorText } from "./errors";
import { translate, type Key } from "./i18n";
import { ipc } from "./ipc";
import { forgetForms } from "./kept";
import { hud, live, onFrame, setLiveIndex } from "./live";
import { pruneGraph } from "./model";
import type {
  ChangeKind,
  CsvPreview,
  DocumentStatus,
  Graph,
  HubEvent,
  Issue,
  JobKind,
  Library,
  LiveIndex,
  McpStatus,
  Meta,
  Origin,
  Preferences,
  Project,
  ProjectView,
  Recovery,
  Scenario,
  ScenarioOffer,
  Settings,
  StateFrame,
  TemplateInfo,
} from "./types";

export type View = "studio" | "monte_carlo" | "compare" | "optimize" | "analysis" | "resources" | "settings";
export type AnalysisTab = "sensitivity" | "shifts" | "fit" | "queues";
export interface Selection {
  nodes: string[];
  edges: string[];
  /** Frames and notes. */
  notes?: string[];
}
export interface Toast {
  id: number;
  tone: "info" | "error" | "mcp";
  text: string;
  /** What can be done next. */
  action?: { label: string; run: () => void };
}
export type Dialog =
  | { type: "locked"; edit: Edit; after?: () => void }
  | { type: "import_csv"; kind: "demand" | "samples" | "arrivals"; preview: CsvPreview }
  | { type: "import_scenarios"; offers: ScenarioOffer[] }
  | { type: "discard"; proceed: () => void }
  | { type: "recovery"; recovery: Recovery }
  | { type: "properties" | "versions" | "shortcuts" | "about" | "guide" | "goto" }
  | { type: "template"; template?: TemplateInfo };

/** Section of the start screen. */
export type HomeSection = "start" | "new" | "open" | "settings";

export type Edit = (g: Graph) => Graph;

export interface State {
  ready: boolean;
  fatal: string | null;
  project: Project | null;
  path: string | null;
  /** Unsaved changes and what can be undone, as told by the core. */
  status: DocumentStatus;
  view: View;
  analysis: AnalysisTab;
  /** Start screen shown over the open project; always there without one. */
  home: HomeSection | null;
  library: Library;
  /** Search box open over the workspace. */
  finder: "blocks" | "commands" | null;
  /** A file is being dragged over the window. */
  dropping: boolean;
  selection: Selection;
  issues: Issue[];
  prefs: Preferences;
  mcp: McpStatus;
  /** Timestamp of the last protocol activity, for the indicator pulse. */
  mcpPulse: number;
  liveError: string | null;
  job: { kind: JobKind; origin: Origin; progress: number } | null;
  toasts: Toast[];
  dialog: Dialog | null;
  leftOpen: boolean;
  rightOpen: boolean;
  heatMap: boolean;
  /** Step of the tour, while it is shown. */
  tour: number | null;
  /** Schedule open in the resources view. */
  scheduleId: string | null;
  version: string;
  cores: number;
}

export const NO_SELECTION: Selection = { nodes: [], edges: [] };

export const store = createStore<State>({
  ready: false,
  fatal: null,
  project: null,
  path: null,
  status: { dirty: false, undo: null, redo: null, mcp_undo: 0 },
  view: "studio",
  analysis: "sensitivity",
  home: null,
  library: { recents: [], recoveries: [], templates: [] },
  finder: null,
  dropping: false,
  selection: NO_SELECTION,
  issues: [],
  prefs: {
    lang: "es",
    theme: "dark",
    accent: "steel",
    number_format: "es",
    decimals: 1,
    max_threads: 0,
    mcp_enabled: true,
    mcp_port: 7420,
    left_width: 215,
    right_width: 290,
    startup: "home",
    minimap: true,
    sparklines: true,
    tour_done: true,
  },
  mcp: { enabled: false, running: false, port: 7420, error: null, executable: "FlowAxis.exe" },
  mcpPulse: 0,
  liveError: null,
  job: null,
  toasts: [],
  dialog: null,
  leftOpen: true,
  rightOpen: true,
  heatMap: false,
  tour: null,
  scheduleId: null,
  version: "",
  cores: 1,
});

export const useApp = <T>(select: (s: State) => T): T => useStore(store, select);

export const activeOf = (p: Project | null): Scenario | null =>
  p ? (p.scenarios.find((s) => s.id === p.active_scenario) ?? null) : null;
export const useScenario = (): Scenario | null => useApp((s) => activeOf(s.project));
export const useSettings = (): Settings | null => useApp((s) => s.project?.settings ?? null);

// ------------------------------------------------------------- notifications

/** Name of the document as shown to the user. */
export const fileName = (path: string | null, project: Project) => path?.split(/[\\/]/).pop() ?? untitled(project.meta.name);
/** "Untitled · Clinic"; a blank project is already called untitled. */
export const untitled = (name: string) => (name.toLowerCase().includes(t("file.untitled").toLowerCase()) ? name : `${t("file.untitled")} · ${name}`);

let toastId = 0;
export function toast(text: string, tone: Toast["tone"] = "info", action?: Toast["action"]) {
  const id = ++toastId;
  if (tone === "error") text = errorText(text, store.get().prefs.lang);
  store.set((s) => ({ toasts: [...s.toasts.filter((t) => t.text !== text).slice(-3), { id, tone, text, action }] }));
  setTimeout(() => dismissToast(id), tone === "error" || action ? 9000 : 4500);
}
export const dismissToast = (id: number) => store.set((s) => ({ toasts: s.toasts.filter((t) => t.id !== id) }));

const t = (key: Key, params?: Record<string, string | number>) => translate(store.get().prefs.lang, key, params);
const fail = (e: unknown) => toast(e instanceof Error ? e.message : String(e), "error");

/** Runs an action after sending pending edits; failures become a notice. */
async function run<T>(f: () => Promise<T>): Promise<T | undefined> {
  try {
    await flush();
    return await f();
  } catch (e) {
    fail(e);
    return undefined;
  }
}

// ------------------------------------------------------------------ document

function applyView(v: ProjectView, keepSelection = true) {
  if (!v.open) {
    store.set((s) => ({ project: null, path: null, status: v.status, selection: NO_SELECTION, issues: [], home: s.home ?? "start", liveError: null }));
    void refreshLibrary();
    return;
  }
  const active = activeOf(v.project);
  const nodes = new Set(active?.nodes.map((n) => n.id));
  const edges = new Set(active?.edges.map((e) => e.id));
  const notes = new Set(active?.notes.map((n) => n.id));
  store.set((s) => ({
    project: v.project,
    path: v.path,
    status: v.status,
    selection: keepSelection
      ? { nodes: s.selection.nodes.filter((id) => nodes.has(id)), edges: s.selection.edges.filter((id) => edges.has(id)), notes: s.selection.notes?.filter((id) => notes.has(id)) }
      : NO_SELECTION,
  }));
  refreshIssues();
}

let refreshing: Promise<void> | null = null;
/** Reads the document again; concurrent requests share one read. */
export function refresh(): Promise<void> {
  refreshing ??= ipc
    .project()
    .then((v) => {
      refreshing = null;
      // Edits made while reading are newer than the copy just received.
      if (pending || inFlight > 0) return void flush().then(refresh, () => undefined);
      applyView(v);
    })
    .catch(fail)
    .finally(() => {
      refreshing = null;
    });
  return refreshing;
}

async function refreshIssues() {
  const id = store.get().project?.active_scenario;
  if (!id) return;
  try {
    const issues = await ipc.validate(id);
    if (store.get().project?.active_scenario === id) store.set({ issues });
  } catch {
    // The scenario disappeared meanwhile; the next refresh reads it again.
  }
}

// ------------------------------------------------------------------- editing

const graphOf = (s: Scenario): Graph => ({ nodes: s.nodes, edges: s.edges, schedules: s.schedules, notes: s.notes });

let pending: { id: string; timer: number; merge?: string } | null = null;
let sending: Promise<void> = Promise.resolve();
let inFlight = 0;

function replaceGraph(id: string, g: Graph, dynamics: boolean, merge?: string) {
  const { project } = store.get();
  if (!project) return;
  store.set((s) => ({
    status: { ...s.status, dirty: true, undo: dynamics ? "model" : "layout", redo: null },
    project: {
      ...project,
      scenarios: project.scenarios.map((x) =>
        x.id === id ? { ...x, ...g, result_stale: x.result_stale || (dynamics && !!x.last_result) } : x,
      ),
    },
  }));
  if (pending) clearTimeout(pending.timer);
  pending = { id, merge, timer: window.setTimeout(() => void flush().catch(fail), 140) };
}

/** Sends the pending edit, if any. */
export function flush(): Promise<void> {
  if (!pending) return sending;
  const { id, timer, merge } = pending;
  clearTimeout(timer);
  pending = null;
  const sc = store.get().project?.scenarios.find((s) => s.id === id);
  if (!sc) return sending;
  const g = graphOf(sc);
  inFlight++;
  sending = sending
    .catch(() => undefined)
    .then(async () => {
      try {
        const status = await ipc.updateScenario(id, g, merge);
        inFlight--;
        // The core knows whether the edit was undoing itself, for example.
        if (!pending && inFlight === 0) store.set({ status });
      } catch (e) {
        inFlight--;
        // The core rejected the edit: go back to the last accepted document.
        await refresh();
        throw e;
      }
      await refreshIssues();
    });
  return sending;
}

/**
 * Applies an edit to the active scenario. Consecutive edits with the same
 * `merge` key are a single undo step. `after` runs once the edit is made, which
 * for a locked scenario depends on the answer of the user.
 */
export function edit(change: Edit, opts: { merge?: string; layout?: boolean; after?: () => void } = {}) {
  const sc = activeOf(store.get().project);
  if (!sc) return;
  if (sc.locked) {
    store.set({ dialog: { type: "locked", edit: change, after: opts.after } });
    return;
  }
  const merge = opts.merge ?? (opts.layout ? "layout" : undefined);
  // Each step of the history reaches the core on its own.
  if (pending && (!merge || pending.merge !== merge)) void flush().catch(fail);
  replaceGraph(sc.id, pruneGraph(change(graphOf(sc))), !opts.layout, merge);
  opts.after?.();
}

async function travel(go: () => Promise<ChangeKind | null>) {
  await run(async () => {
    if (await go()) await refresh();
  });
}
/** Whether playback, steps and speeds make sense now. */
export const canPlay = () => hud.get().ready && store.get().project !== null;

/** Undoes the latest change of the project, whatever view it was made in. */
export const undo = () => travel(ipc.undo);
export const redo = () => travel(ipc.redo);

export const select = (selection: Selection) => store.set({ selection });
export const setView = (view: View) => store.set({ view });
export const openAnalysis = (analysis: AnalysisTab) => store.set({ analysis, view: "analysis", home: null });

// ----------------------------------------------------------------- scenarios

export const selectScenario = (id: string) =>
  run(async () => {
    if (store.get().project?.active_scenario === id) return;
    await ipc.selectScenario(id);
    await refresh();
  });
export const cloneScenario = (id: string, name?: string) =>
  run(async () => {
    const created = await ipc.cloneScenario(id, name);
    await refresh();
    return created;
  });
export const cloneWithCapacity = (id: string, values: [string, number][], name: string, optimizer: boolean) =>
  run(async () => {
    const created = await ipc.cloneWithCapacity(id, values, name, optimizer);
    await refresh();
    return created;
  });
export const deleteScenario = (id: string) =>
  run(async () => {
    const name = store.get().project?.scenarios.find((s) => s.id === id)?.name ?? "";
    await ipc.deleteScenario(id);
    toast(t("toast.scenario_deleted", { name }));
    await refresh();
  });
export const setScenarioInfo = (id: string, info: { name?: string; locked?: boolean }) =>
  run(async () => {
    await ipc.setScenarioInfo(id, info);
    await refresh();
  });
export const undoMcp = () =>
  run(async () => {
    await ipc.undoMcp();
    await refresh();
  });

/** Resolves the dialog shown when a locked scenario is edited. */
export async function resolveLocked(how: "clone" | "unlock") {
  const { dialog, project } = store.get();
  if (dialog?.type !== "locked" || !project) return;
  store.set({ dialog: null });
  const id = project.active_scenario;
  if (how === "clone") await cloneScenario(id);
  else await setScenarioInfo(id, { locked: false });
  if (!activeOf(store.get().project)?.locked) edit(dialog.edit, { after: dialog.after });
}

export function updateSettings(change: Partial<Settings>, meta?: Partial<Meta>) {
  const { project } = store.get();
  if (!project) return;
  const settings = { ...project.settings, ...change };
  const next = { ...project.meta, ...meta };
  store.set((s) => ({ status: { ...s.status, dirty: true, undo: "settings", redo: null }, project: { ...project, settings, meta: next } }));
  void run(() => ipc.updateSettings(next, settings));
}

export async function setPreferences(change: Partial<Preferences>) {
  const prefs = { ...store.get().prefs, ...change };
  store.set({ prefs });
  try {
    store.set({ mcp: await ipc.setPreferences(prefs) });
  } catch (e) {
    fail(e);
  }
}

// --------------------------------------------------------------------- files

/** Reads recent files, recovered work and templates again. */
export const refreshLibrary = () => ipc.library().then((library) => store.set({ library }), fail);

/** Asks before losing unsaved work. */
async function guarded(proceed: () => void) {
  // The latest keystrokes also count as unsaved work.
  await flush().catch(fail);
  if (store.get().project && store.get().status.dirty) store.set({ dialog: { type: "discard", proceed } });
  else proceed();
}
function opened(v: ProjectView) {
  camera.fit = true;
  camera.whole = false;
  forgetForms();
  store.set((s) => ({ scheduleId: null, home: null, dialog: null, view: "studio", tour: s.prefs.tour_done ? null : 0 }));
  applyView(v, false);
  void refreshLibrary();
}
async function openNow(path: string | undefined, ignoreRecovery: boolean) {
  await run(async () => {
    const r = await ipc.open(path, ignoreRecovery);
    if (r.recovery) store.set({ dialog: { type: "recovery", recovery: r.recovery } });
    else if (r.view) opened(r.view);
  });
  // A file that failed to open may no longer exist.
  if (path && store.get().home) void refreshLibrary();
}
export const openProject = (path?: string) => guarded(() => void openNow(path, false));

/** Answers whether to continue with the unsaved work or with the file. */
export function resolveRecovery(how: "recover" | "file") {
  const { dialog } = store.get();
  if (dialog?.type !== "recovery") return;
  store.set({ dialog: null });
  if (how === "recover") recoverProject(dialog.recovery.key);
  else if (dialog.recovery.path) void openNow(dialog.recovery.path, true);
}
export const recoverProject = (key: string) => guarded(() => void run(async () => opened(await ipc.recover(key))));
export const newProject = (template = "blank", own = false) => guarded(() => void run(async () => opened(await ipc.newProject(template, own))));

export const saveProject = (saveAs = false) =>
  run(async () => {
    if (!store.get().project) return false;
    const path = await ipc.save(saveAs);
    if (!path) return false;
    await refresh();
    void refreshLibrary();
    toast(t("toast.saved"));
    return true;
  });
export const saveCopy = () =>
  run(async () => {
    const path = await ipc.saveCopy();
    if (path) toast(t("toast.copy_saved", { path }));
  });
export const closeProject = () =>
  guarded(
    () =>
      void run(async () => {
        await ipc.close();
        store.set({ home: "start" });
        await refresh();
      }),
  );
/** Leaves the application, after asking about unsaved changes. */
export const quit = () => guarded(() => void ipc.quit().catch(fail));

/** Closes the open dialog; the window was perhaps waiting for the answer. */
export function closeDialog() {
  store.set({ dialog: null });
  void ipc.stay().catch(fail);
}

/** Runs an action over the lists of the start screen and reads them again. */
export const manage = <T>(f: () => Promise<T>) =>
  run(async () => {
    const r = await f();
    await refreshLibrary();
    return r;
  });
export const restoreVersion = (id: number) =>
  run(async () => {
    await ipc.restoreVersion(id);
    await refresh();
    toast(t("toast.restored"));
  });

// -------------------------------------------------------------- calculations

async function job(f: () => Promise<void>) {
  try {
    await flush();
    await f();
  } catch {
    // The `job_done` event carries the reason.
  }
}
export const runMonteCarlo = (...a: Parameters<typeof ipc.monteCarlo>) => job(() => ipc.monteCarlo(...a));
export const runCompare = (...a: Parameters<typeof ipc.compare>) => job(() => ipc.compare(...a));
export const runOptimize = (...a: Parameters<typeof ipc.optimize>) => job(() => ipc.optimize(...a));
export const runSensitivity = (...a: Parameters<typeof ipc.sensitivity>) => job(() => ipc.sensitivity(...a));
export const runSizing = (...a: Parameters<typeof ipc.sizeShifts>) => job(() => ipc.sizeShifts(...a));
/** Creates a scenario with the proposed shifts and opens it. */
export const applySizing = (name: string) =>
  run(async () => {
    const id = await ipc.applySizing(name);
    await refresh();
    return id;
  });
export const cancelJob = () => void ipc.cancelJob().catch(fail);

/** Shows the tour of the window from its first step. */
export const startTour = () => store.set({ tour: 0, view: "studio", home: null, leftOpen: true, rightOpen: true, dialog: null });

/** Leaves the tour and does not offer it again. */
export function endTour() {
  store.set({ tour: null });
  if (!store.get().prefs.tour_done) void setPreferences({ tour_done: true });
}

export const liveControl = (a: Parameters<typeof ipc.live>[0]) => void run(() => ipc.live(a));

// ------------------------------------------------------------- native events

/** Elements changed by a protocol client, highlighted for a moment. */
export const remoteTouch = { nodes: new Set<string>(), edges: new Set<string>(), at: -1e9 };

function onHub(e: HubEvent) {
  switch (e.type) {
    case "project_changed": {
      const { origin, touched, status } = e.data;
      if (origin === "ui") {
        if (!pending && inFlight === 0) store.set({ status });
        return;
      }
      remoteTouch.nodes = new Set(touched.nodes);
      remoteTouch.edges = new Set(touched.edges);
      remoteTouch.at = performance.now();
      if (pending) {
        clearTimeout(pending.timer);
        pending = null;
      }
      void refresh();
      if (touched.nodes.length + touched.edges.length > 0) toast(t("toast.mcp_edit"), "mcp");
      return;
    }
    case "job_progress":
      store.set({ job: e.data });
      return;
    case "job_done":
      store.set({ job: null });
      if (e.data.error) toast(errorText(e.data.error, store.get().prefs.lang), e.data.error === "cancelled" ? "info" : "error");
      return;
    case "monte_carlo":
      void refresh();
      return;
    case "comparison":
    case "optimization":
    case "analysis":
      // The outcome is part of the document.
      void refresh();
      return;
    case "live_index":
      setLiveIndex(e.data as LiveIndex);
      store.set({ liveError: null });
      return;
    case "live_unavailable":
      setLiveIndex(null);
      store.set({ liveError: e.data.reason });
      return;
    case "mcp_activity":
      store.set({ mcpPulse: Date.now() });
  }
}

let started = false;
export async function start() {
  if (started) return;
  started = true;
  try {
    await Promise.all([
      listen<HubEvent>("hub", (e) => onHub(e.payload)),
      listen<StateFrame>("live-frame", (e) => onFrame(e.payload)),
      listen<string>("open-request", (e) => void openProject(e.payload)),
      listen("close-request", () => void quit()),
      getCurrentWebview().onDragDropEvent((e) => {
        const p = e.payload;
        if (p.type === "enter") store.set({ dropping: true });
        else if (p.type === "leave") store.set({ dropping: false });
        else if (p.type === "drop") {
          store.set({ dropping: false });
          const file = p.paths.find((x) => x.toLowerCase().endsWith(".flowaxis"));
          if (file) void openProject(file);
          else if (p.paths.length) toast(t("toast.drop_unknown"), "error");
        }
      }),
    ]);
    const s = await ipc.state();
    live.speed = s.live.speed;
    live.playing = s.live.playing;
    store.set({ prefs: s.preferences, mcp: s.mcp, version: s.version, cores: s.cores });
    applyView(s.view, false);
    store.set({ ready: true });
  } catch (e) {
    store.set((s) => ({ fatal: errorText(e instanceof Error ? e.message : String(e), s.prefs.lang) }));
  }
  let title = "";
  const retitle = () => {
    const { project, path, status } = store.get();
    const next = `${status.dirty ? "● " : ""}${project ? `${fileName(path, project)} — ` : ""}FlowAxis`;
    if (next !== title) {
      title = next;
      document.title = next;
      void getCurrentWindow().setTitle(next).catch(() => undefined);
    }
  };
  store.subscribe(retitle);
  retitle();
}
