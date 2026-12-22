// Interface state. The native core owns the document: edits are applied here
// first for immediate feedback and then sent, validated and confirmed.

import { listen } from "@tauri-apps/api/event";
import { getCurrentWindow } from "@tauri-apps/api/window";
import { camera } from "../studio/camera";
import { createStore, useStore } from "./create";
import { translate, type Key } from "./i18n";
import { ipc } from "./ipc";
import { live, onFrame, setLiveIndex } from "./live";
import { pruneGraph } from "./model";
import type {
  Comparison,
  Graph,
  HubEvent,
  Issue,
  JobKind,
  LiveIndex,
  McpStatus,
  Meta,
  OptimizeResult,
  Origin,
  Preferences,
  Project,
  ProjectView,
  Scenario,
  Settings,
  StateFrame,
  TemplateId,
} from "./types";

export type View = "studio" | "monte_carlo" | "compare" | "optimize" | "resources" | "settings";
export interface Selection {
  nodes: string[];
  edges: string[];
}
export interface Toast {
  id: number;
  tone: "info" | "error" | "mcp";
  text: string;
}
export type Dialog =
  | { type: "locked"; edit: Edit }
  | { type: "discard"; proceed: () => void }
  | { type: "delete_scenario"; id: string };

export type Edit = (g: Graph) => Graph;

interface State {
  ready: boolean;
  fatal: string | null;
  project: Project | null;
  path: string | null;
  dirty: boolean;
  mcpUndo: number;
  view: View;
  selection: Selection;
  issues: Issue[];
  canUndo: boolean;
  canRedo: boolean;
  prefs: Preferences;
  mcp: McpStatus;
  /** Timestamp of the last protocol activity, for the indicator pulse. */
  mcpPulse: number;
  liveError: string | null;
  job: { kind: JobKind; origin: Origin; progress: number } | null;
  comparison: Comparison | null;
  optimization: OptimizeResult | null;
  toasts: Toast[];
  dialog: Dialog | null;
  leftOpen: boolean;
  rightOpen: boolean;
  heatMap: boolean;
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
  dirty: false,
  mcpUndo: 0,
  view: "studio",
  selection: NO_SELECTION,
  issues: [],
  canUndo: false,
  canRedo: false,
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
  },
  mcp: { enabled: false, running: false, port: 7420, error: null, executable: "FlowAxis.exe" },
  mcpPulse: 0,
  liveError: null,
  job: null,
  comparison: null,
  optimization: null,
  toasts: [],
  dialog: null,
  leftOpen: true,
  rightOpen: true,
  heatMap: false,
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

let toastId = 0;
export function toast(text: string, tone: Toast["tone"] = "info") {
  const id = ++toastId;
  store.set((s) => ({ toasts: [...s.toasts.filter((t) => t.text !== text).slice(-3), { id, tone, text }] }));
  setTimeout(() => dismissToast(id), tone === "error" ? 9000 : 4500);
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
  const active = activeOf(v.project);
  const nodes = new Set(active?.nodes.map((n) => n.id));
  const edges = new Set(active?.edges.map((e) => e.id));
  store.set((s) => ({
    project: v.project,
    path: v.path,
    dirty: v.dirty,
    mcpUndo: v.mcp_undo,
    selection: keepSelection
      ? { nodes: s.selection.nodes.filter((id) => nodes.has(id)), edges: s.selection.edges.filter((id) => edges.has(id)) }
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

interface History {
  past: Graph[];
  future: Graph[];
}
const histories = new Map<string, History>();
const historyOf = (id: string): History => {
  let h = histories.get(id);
  if (!h) histories.set(id, (h = { past: [], future: [] }));
  return h;
};
const graphOf = (s: Scenario): Graph => ({ nodes: s.nodes, edges: s.edges, schedules: s.schedules });

let pending: { id: string; timer: number } | null = null;
let sending: Promise<void> = Promise.resolve();
let inFlight = 0;
let mergeKey = "";
let mergeAt = 0;

function replaceGraph(id: string, g: Graph, dynamics = true) {
  const { project } = store.get();
  if (!project) return;
  const h = historyOf(id);
  store.set({
    dirty: true,
    canUndo: h.past.length > 0,
    canRedo: h.future.length > 0,
    project: {
      ...project,
      scenarios: project.scenarios.map((s) =>
        s.id === id ? { ...s, ...g, result_stale: s.result_stale || (dynamics && !!s.last_result) } : s,
      ),
    },
  });
  if (pending) clearTimeout(pending.timer);
  pending = { id, timer: window.setTimeout(() => void flush().catch(fail), 140) };
}

/** Sends the pending edit, if any. */
export function flush(): Promise<void> {
  if (!pending) return sending;
  const { id, timer } = pending;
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
        await ipc.updateScenario(id, g);
        inFlight--;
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
 * `merge` key are a single undo step.
 */
export function edit(change: Edit, opts: { merge?: string; layout?: boolean } = {}) {
  const sc = activeOf(store.get().project);
  if (!sc) return;
  if (sc.locked) {
    store.set({ dialog: { type: "locked", edit: change } });
    return;
  }
  const before = graphOf(sc);
  const after = pruneGraph(change(before));
  const h = historyOf(sc.id);
  const now = performance.now();
  if (!opts.merge || opts.merge !== mergeKey || now - mergeAt > 1200) {
    h.past = [...h.past.slice(-99), before];
  }
  h.future = [];
  mergeKey = opts.merge ?? "";
  mergeAt = now;
  replaceGraph(sc.id, after, !opts.layout);
}

function travel(from: "past" | "future", to: "past" | "future") {
  const sc = activeOf(store.get().project);
  if (!sc || sc.locked) return;
  const h = historyOf(sc.id);
  const g = h[from].pop();
  if (!g) return;
  h[to].push(graphOf(sc));
  mergeKey = "";
  replaceGraph(sc.id, g);
  const nodes = new Set(g.nodes.map((n) => n.id));
  const edges = new Set(g.edges.map((e) => e.id));
  store.set((s) => ({
    selection: { nodes: s.selection.nodes.filter((i) => nodes.has(i)), edges: s.selection.edges.filter((i) => edges.has(i)) },
  }));
}
export const undo = () => travel("past", "future");
export const redo = () => travel("future", "past");

function syncHistoryFlags() {
  const id = store.get().project?.active_scenario;
  const h = id ? historyOf(id) : null;
  store.set({ canUndo: !!h?.past.length, canRedo: !!h?.future.length });
}

export const select = (selection: Selection) => store.set({ selection });
export const setView = (view: View) => store.set({ view });

// ----------------------------------------------------------------- scenarios

async function afterScenarioChange() {
  await refresh();
  syncHistoryFlags();
}
export const selectScenario = (id: string) =>
  run(async () => {
    if (store.get().project?.active_scenario === id) return;
    await ipc.selectScenario(id);
    await afterScenarioChange();
  });
export const cloneScenario = (id: string, name?: string) =>
  run(async () => {
    const created = await ipc.cloneScenario(id, name);
    await afterScenarioChange();
    return created;
  });
export const cloneWithCapacity = (id: string, values: [string, number][], name: string, optimizer: boolean) =>
  run(async () => {
    const created = await ipc.cloneWithCapacity(id, values, name, optimizer);
    await afterScenarioChange();
    return created;
  });
export const deleteScenario = (id: string) =>
  run(async () => {
    await ipc.deleteScenario(id);
    histories.delete(id);
    await afterScenarioChange();
  });
export const setScenarioInfo = (id: string, info: { name?: string; locked?: boolean }) =>
  run(async () => {
    await ipc.setScenarioInfo(id, info);
    await refresh();
  });
export const undoMcp = () =>
  run(async () => {
    await ipc.undoMcp();
    await afterScenarioChange();
  });

/** Resolves the dialog shown when a locked scenario is edited. */
export async function resolveLocked(how: "clone" | "unlock") {
  const { dialog, project } = store.get();
  if (dialog?.type !== "locked" || !project) return;
  store.set({ dialog: null });
  const id = project.active_scenario;
  if (how === "clone") await cloneScenario(id);
  else await setScenarioInfo(id, { locked: false });
  if (!activeOf(store.get().project)?.locked) edit(dialog.edit);
}

export function updateSettings(change: Partial<Settings>, meta?: Partial<Meta>) {
  const { project } = store.get();
  if (!project) return;
  const settings = { ...project.settings, ...change };
  const next = { ...project.meta, ...meta };
  store.set({ dirty: true, project: { ...project, settings, meta: next } });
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

/** Asks before losing unsaved work. */
function guarded(proceed: () => void) {
  if (store.get().dirty) store.set({ dialog: { type: "discard", proceed } });
  else proceed();
}
function opened(v: ProjectView) {
  histories.clear();
  camera.fit = true;
  store.set({ comparison: null, optimization: null, scheduleId: null, canUndo: false, canRedo: false });
  applyView(v, false);
}
export const openProject = (path?: string) =>
  guarded(
    () =>
      void run(async () => {
        const v = await ipc.open(path);
        if (v) opened(v);
      }),
  );
export const loadTemplate = (id: TemplateId) =>
  guarded(
    () =>
      void run(async () => {
        opened(await ipc.loadTemplate(id));
        store.set({ view: "studio" });
      }),
  );
export const saveProject = (saveAs = false) =>
  run(async () => {
    const path = await ipc.save(saveAs);
    if (!path) return false;
    store.set({ path, dirty: false });
    toast(t("toast.saved"));
    return true;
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
export const cancelJob = () => void ipc.cancelJob().catch(fail);

export const liveControl = (a: Parameters<typeof ipc.live>[0]) => void run(() => ipc.live(a));

// ------------------------------------------------------------- native events

/** Elements changed by a protocol client, highlighted for a moment. */
export const remoteTouch = { nodes: new Set<string>(), edges: new Set<string>(), at: -1e9 };

function onHub(e: HubEvent) {
  switch (e.type) {
    case "project_changed": {
      const { origin, touched, mcp_undo } = e.data;
      if (origin === "ui") {
        store.set({ mcpUndo: mcp_undo });
        return;
      }
      remoteTouch.nodes = new Set(touched.nodes);
      remoteTouch.edges = new Set(touched.edges);
      remoteTouch.at = performance.now();
      if (pending) {
        clearTimeout(pending.timer);
        pending = null;
      }
      void afterScenarioChange();
      if (touched.nodes.length + touched.edges.length > 0) toast(t("toast.mcp_edit"), "mcp");
      return;
    }
    case "job_progress":
      store.set({ job: e.data });
      return;
    case "job_done":
      store.set({ job: null });
      if (e.data.error) toast(e.data.error, e.data.error === "cancelled" ? "info" : "error");
      return;
    case "monte_carlo":
      void refresh();
      return;
    case "comparison":
      store.set({ comparison: e.data.result });
      return;
    case "optimization":
      store.set({ optimization: e.data.result });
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
      listen<string>("open-request", (e) => openProject(e.payload)),
    ]);
    const s = await ipc.state();
    live.speed = s.live.speed;
    live.playing = s.live.playing;
    store.set({ prefs: s.preferences, mcp: s.mcp, version: s.version, cores: s.cores });
    applyView(s.view, false);
    store.set({ ready: true });
  } catch (e) {
    store.set({ fatal: e instanceof Error ? e.message : String(e) });
  }
  let title = "";
  const retitle = () => {
    const { project, path, dirty } = store.get();
    const file = path?.split(/[\\/]/).pop() ?? project?.meta.name ?? "";
    const next = `${dirty ? "● " : ""}${file ? `${file} — ` : ""}FlowAxis`;
    if (next !== title) {
      title = next;
      document.title = next;
      void getCurrentWindow().setTitle(next).catch(() => undefined);
    }
  };
  store.subscribe(retitle);
  retitle();
}
