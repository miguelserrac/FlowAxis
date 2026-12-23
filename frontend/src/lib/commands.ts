// Every action of the application, once. The menus, the shortcuts and the
// command palette read this table, so they can never disagree.

import { getCurrentWindow } from "@tauri-apps/api/window";
import type { IconName } from "../ui/icons";
import { alignSelection, arrange, canPaste, copySelection, cutSelection, distributeSelection, duplicateSelection, fit, frameSelection, paste, removeSelection, selectAll, sizeOf, zoomBy } from "../studio/actions";
import { exportDiagram, exportReport, exportResults, importCsv, importScenarios } from "./exchange";
import type { Alignment, Axis } from "../studio/organize";
import { translate, type Key } from "./i18n";
import { ipc } from "./ipc";
import { hud } from "./live";
import { viewport } from "../studio/camera";
import { bounds, hides } from "../studio/geometry";
import {
  activeOf,
  canPlay,
  closeProject,
  liveControl,
  newProject,
  openAnalysis,
  openProject,
  quit,
  redo,
  runMonteCarlo,
  saveCopy,
  saveProject,
  setPreferences,
  setView,
  startTour,
  store,
  toast,
  undo,
  type AnalysisTab,
  type Dialog,
  type HomeSection,
  type State,
  type View,
} from "./store";

export interface Command {
  label: Key;
  icon?: IconName;
  /** Shortcut, as shown: `Ctrl+Shift+S`. */
  keys?: string;
  /** Other shortcuts that do the same. */
  also?: string[];
  enabled?: (s: State) => boolean;
  checked?: (s: State) => boolean;
  /** The shortcut also works while a text field has the focus. */
  typing?: boolean;
  /** Only shown in menus: the system handles the shortcut. */
  native?: boolean;
  run: () => void;
}

const project = (s: State) => s.project !== null && s.home === null;
const studio = (s: State) => project(s) && s.view === "studio";
const selected = (s: State) => studio(s) && s.selection.nodes.length + (s.selection.notes?.length ?? 0) > 0;
const editable = (s: State) => studio(s) && !activeOf(s.project)?.locked;
const several = (n: number) => (s: State) => studio(s) && s.selection.nodes.length >= n;
const idle = (s: State) => project(s) && !s.job;

const home = (section: HomeSection) => () => store.set({ home: section });
const dialog = (type: "properties" | "versions" | "shortcuts" | "about" | "guide" | "goto") => () => store.set({ dialog: { type } as Dialog });
const analysis = (tab: AnalysisTab): Pick<Command, "enabled" | "run"> => ({ enabled: project, run: () => openAnalysis(tab) });
const show = (view: View, n: number): Command => ({
  label: `view.${view}`,
  icon: view,
  keys: `Ctrl+${n}`,
  enabled: project,
  checked: (s) => project(s) && s.view === view,
  run: () => setView(view),
});

const aligned = (how: Alignment): Command => ({ label: `align.${how}`, icon: `align_${how}`, enabled: several(2), run: () => alignSelection(how) });
const spread = (axis: Axis): Command => ({ label: `align.${axis}`, icon: `spread_${axis}`, enabled: several(3), run: () => distributeSelection(axis) });

async function toggleFullscreen() {
  try {
    const w = getCurrentWindow();
    await w.setFullscreen(!(await w.isFullscreen()));
  } catch (e) {
    toast(String(e), "error");
  }
}

/** The map is only on screen when the diagram does not fit in it. */
function toggleMinimap() {
  const minimap = !store.get().prefs.minimap;
  void setPreferences({ minimap });
  const sc = activeOf(store.get().project);
  if (minimap && sc && !hides(bounds(sc.nodes, sc.notes), viewport())) toast(translate(store.get().prefs.lang, "toast.minimap"));
}

const table = {
  // ------------------------------------------------------------------- file
  "file.new": { label: "cmd.new", icon: "file", keys: "Ctrl+N", typing: true, run: () => void newProject() },
  "file.new_template": { label: "cmd.new_template", icon: "layout", keys: "Ctrl+Shift+N", typing: true, run: home("new") },
  "file.open": { label: "cmd.open", icon: "open", keys: "Ctrl+O", typing: true, run: () => void openProject() },
  "file.home": { label: "cmd.home", icon: "home", run: home("start") },
  "file.save": { label: "cmd.save", icon: "save", keys: "Ctrl+S", typing: true, enabled: (s) => s.project !== null, run: () => void saveProject() },
  "file.save_as": { label: "cmd.save_as", icon: "save_as", keys: "Ctrl+Shift+S", typing: true, enabled: (s) => s.project !== null, run: () => void saveProject(true) },
  "file.save_copy": { label: "cmd.save_copy", enabled: project, run: () => void saveCopy() },
  "file.save_template": { label: "cmd.save_template", enabled: project, run: () => store.set({ dialog: { type: "template" } }) },
  "import.scenarios": { label: "import.scenarios", icon: "clone", enabled: project, run: () => void importScenarios() },
  "import.demand": { label: "import.demand", icon: "resources", enabled: project, run: () => void importCsv("demand") },
  "import.samples": { label: "import.samples", icon: "fit_curve", enabled: project, run: () => void importCsv("samples") },
  "import.arrivals": { label: "import.arrivals", icon: "source", enabled: project, run: () => void importCsv("arrivals") },
  "export.report": { label: "export.report", icon: "file", keys: "Ctrl+E", enabled: project, run: () => void exportReport() },
  "export.results": { label: "export.results", icon: "table", enabled: (s) => project(s) && !!s.project?.scenarios.some((x) => x.last_result), run: () => void exportResults() },
  "export.svg": { label: "export.diagram_svg", icon: "layout", enabled: project, run: () => void exportDiagram("svg") },
  "export.png": { label: "export.diagram_png", enabled: project, run: () => void exportDiagram("png") },
  "file.versions": { label: "cmd.versions", icon: "history", enabled: project, run: dialog("versions") },
  "file.properties": { label: "cmd.properties", icon: "info", enabled: project, run: dialog("properties") },
  "file.close": { label: "cmd.close", keys: "Ctrl+W", typing: true, enabled: (s) => s.project !== null, run: () => void closeProject() },
  "file.quit": { label: "cmd.quit", keys: "Alt+F4", native: true, run: () => void quit() },

  // ------------------------------------------------------------------- edit
  "edit.undo": { label: "action.undo", icon: "undo", keys: "Ctrl+Z", enabled: (s) => project(s) && s.status.undo !== null, run: () => void undo() },
  "edit.redo": { label: "action.redo", icon: "redo", keys: "Ctrl+Y", also: ["Ctrl+Shift+Z"], enabled: (s) => project(s) && s.status.redo !== null, run: () => void redo() },
  "edit.cut": { label: "cmd.cut", keys: "Ctrl+X", enabled: (s) => selected(s) && editable(s), run: cutSelection },
  "edit.copy": { label: "cmd.copy", icon: "copy", keys: "Ctrl+C", enabled: selected, run: copySelection },
  "edit.paste": { label: "cmd.paste", keys: "Ctrl+V", enabled: (s) => studio(s) && canPaste(), run: paste },
  "edit.duplicate": { label: "action.duplicate", icon: "clone", keys: "Ctrl+D", enabled: selected, run: duplicateSelection },
  "edit.delete": {
    label: "action.delete",
    icon: "trash",
    keys: "Del",
    also: ["Backspace"],
    enabled: (s) => studio(s) && sizeOf(s.selection) > 0,
    run: removeSelection,
  },
  "edit.select_all": { label: "cmd.select_all", keys: "Ctrl+A", enabled: studio, run: selectAll },
  "edit.frame": { label: "cmd.frame", icon: "frame", keys: "Ctrl+Shift+G", enabled: several(1), run: () => frameSelection(translate(store.get().prefs.lang, "note.new_frame")) },
  "edit.align_left": aligned("left"),
  "edit.align_center": aligned("center"),
  "edit.align_right": aligned("right"),
  "edit.align_top": aligned("top"),
  "edit.align_middle": aligned("middle"),
  "edit.align_bottom": aligned("bottom"),
  "edit.spread_horizontal": spread("horizontal"),
  "edit.spread_vertical": spread("vertical"),
  "edit.find": { label: "cmd.find", icon: "search", keys: "Ctrl+F", typing: true, enabled: project, run: () => store.set({ finder: "blocks" }) },
  "edit.preferences": { label: "cmd.preferences", icon: "settings", keys: "Ctrl+,", typing: true, run: () => (store.get().project ? store.set({ home: null, view: "settings" }) : store.set({ home: "settings" })) },

  // ------------------------------------------------------------------- view
  "view.studio": show("studio", 1),
  "view.monte_carlo": show("monte_carlo", 2),
  "view.compare": show("compare", 3),
  "view.optimize": show("optimize", 4),
  "view.analysis": show("analysis", 5),
  "view.resources": show("resources", 6),
  "view.palette": { label: "cmd.palette", icon: "search", keys: "Ctrl+K", typing: true, run: () => store.set({ finder: "commands" }) },
  "view.left": { label: "cmd.left", keys: "Ctrl+B", enabled: project, checked: (s) => s.leftOpen, run: () => store.set((s) => ({ leftOpen: !s.leftOpen })) },
  "view.right": { label: "cmd.right", keys: "Ctrl+I", enabled: studio, checked: (s) => s.rightOpen, run: () => store.set((s) => ({ rightOpen: !s.rightOpen })) },
  "view.heat": { label: "studio.heat_map", icon: "heat", keys: "H", enabled: studio, checked: (s) => s.heatMap, run: () => store.set((s) => ({ heatMap: !s.heatMap })) },
  "view.minimap": { label: "cmd.minimap", keys: "M", enabled: studio, checked: (s) => s.prefs.minimap, run: toggleMinimap },
  "view.sparklines": { label: "cmd.sparklines", enabled: studio, checked: (s) => s.prefs.sparklines, run: () => void setPreferences({ sparklines: !store.get().prefs.sparklines }) },
  "view.fit": { label: "studio.fit", icon: "fit", keys: "F", enabled: studio, run: fit },
  "view.zoom_in": { label: "studio.zoom_in", icon: "plus", keys: "Ctrl++", also: ["Ctrl+="], enabled: studio, run: () => zoomBy(1.25) },
  "view.zoom_out": { label: "studio.zoom_out", icon: "minus", keys: "Ctrl+-", enabled: studio, run: () => zoomBy(1 / 1.25) },
  "view.arrange": { label: "studio.arrange", icon: "layout", enabled: editable, run: () => void arrange() },
  "view.fullscreen": { label: "cmd.fullscreen", keys: "F11", typing: true, run: () => void toggleFullscreen() },
  "view.dark": { label: "settings.dark", checked: (s) => s.prefs.theme === "dark", run: () => void setPreferences({ theme: "dark" }) },
  "view.light": { label: "settings.light", checked: (s) => s.prefs.theme === "light", run: () => void setPreferences({ theme: "light" }) },

  // ------------------------------------------------------------- simulation
  "sim.play": { label: "cmd.play", icon: "play", keys: "F5", typing: true, enabled: (s) => project(s) && canPlay(), run: () => liveControl(hud.get().playing ? "pause" : "play") },
  "sim.step": { label: "cmd.step", icon: "step", keys: "F10", typing: true, enabled: (s) => project(s) && canPlay(), run: () => liveControl("step") },
  "sim.reset": { label: "cmd.reset", icon: "reset", keys: "Shift+F5", typing: true, enabled: (s) => project(s) && canPlay(), run: () => liveControl("reset") },
  "sim.goto": { label: "cmd.goto", icon: "clock", keys: "Ctrl+G", typing: true, enabled: (s) => project(s) && canPlay(), run: dialog("goto") },
  "sim.monte_carlo": {
    label: "cmd.run_monte_carlo",
    icon: "monte_carlo",
    keys: "Ctrl+Enter",
    typing: true,
    enabled: idle,
    run: () => {
      const p = store.get().project;
      if (!p) return;
      setView("monte_carlo");
      void runMonteCarlo(p.active_scenario, p.settings.run);
    },
  },
  "sim.compare": { label: "cmd.compare", icon: "compare", enabled: project, run: () => setView("compare") },
  "sim.optimize": { label: "cmd.optimize", icon: "optimize", enabled: project, run: () => setView("optimize") },

  // ------------------------------------------------------------------ tools
  "tools.fit": { label: "cmd.fit", icon: "fit_curve", ...analysis("fit") },
  "tools.queues": { label: "cmd.queues", icon: "queue", ...analysis("queues") },
  "tools.shifts": { label: "cmd.shifts", icon: "resources", ...analysis("shifts") },
  "tools.sensitivity": { label: "cmd.sensitivity", icon: "analysis", ...analysis("sensitivity") },
  "tools.mcp": { label: "cmd.mcp", icon: "mcp", run: () => (store.get().project ? store.set({ home: null, view: "settings" }) : store.set({ home: "settings" })) },

  // ------------------------------------------------------------------- help
  "help.guide": { label: "cmd.guide", icon: "guide", run: dialog("guide") },
  "help.tour": { label: "cmd.tour", enabled: project, run: startTour },
  "help.shortcuts": { label: "cmd.shortcuts", icon: "keyboard", keys: "F1", typing: true, run: dialog("shortcuts") },
  "help.updates": { label: "cmd.updates", icon: "external", run: () => void ipc.openReleases().catch((e) => toast(String(e), "error")) },
  "help.about": { label: "cmd.about", icon: "info", run: dialog("about") },
} satisfies Record<string, Command>;

export type CommandId = keyof typeof table;
export const COMMANDS: Record<CommandId, Command> = table;
export const COMMAND_IDS = Object.keys(table) as CommandId[];

export const isEnabled = (id: CommandId, s: State = store.get()) => COMMANDS[id].enabled?.(s) ?? true;

/** Runs a command if it makes sense now. */
export function execute(id: CommandId): boolean {
  if (!isEnabled(id)) return false;
  COMMANDS[id].run();
  return true;
}

// -------------------------------------------------------------------- menus

/** `recents` and `speeds` are lists that depend on the state. */
export type MenuItemSpec = CommandId | "-" | { label: Key; items: MenuItemSpec[] } | { label: Key; list: "recents" | "speeds" };
export interface MenuSpec {
  /** The letter after `&` opens the menu with Alt. */
  label: Key;
  items: MenuItemSpec[];
}

export const MENUS: MenuSpec[] = [
  {
    label: "menu.file",
    items: [
      "file.new",
      "file.new_template",
      "file.open",
      { label: "menu.recent", list: "recents" },
      "-",
      "file.save",
      "file.save_as",
      "file.save_copy",
      "file.save_template",
      "-",
      { label: "menu.import", items: ["import.scenarios", "-", "import.demand", "import.samples", "import.arrivals"] },
      { label: "menu.export", items: ["export.report", "export.results", "-", "export.svg", "export.png"] },
      "-",
      "file.versions",
      "file.properties",
      "-",
      "file.home",
      "file.close",
      "file.quit",
    ],
  },
  {
    label: "menu.edit",
    items: ["edit.undo", "edit.redo", "-", "edit.cut", "edit.copy", "edit.paste", "edit.duplicate", "edit.delete", "edit.select_all", "-", "edit.frame", { label: "menu.align", items: ["edit.align_left", "edit.align_center", "edit.align_right", "edit.align_top", "edit.align_middle", "edit.align_bottom", "-", "edit.spread_horizontal", "edit.spread_vertical"] }, "-", "edit.find", "edit.preferences"],
  },
  {
    label: "menu.view",
    items: [
      "view.studio",
      "view.monte_carlo",
      "view.compare",
      "view.optimize",
      "view.analysis",
      "view.resources",
      "-",
      "view.palette",
      "view.left",
      "view.right",
      "view.heat",
      "view.minimap",
      "view.sparklines",
      "-",
      "view.fit",
      "view.zoom_in",
      "view.zoom_out",
      "view.arrange",
      "-",
      "view.fullscreen",
      { label: "settings.theme", items: ["view.dark", "view.light"] },
    ],
  },
  {
    label: "menu.simulation",
    items: ["sim.play", "sim.step", "sim.reset", "sim.goto", { label: "live.speed", list: "speeds" }, "-", "sim.monte_carlo", "sim.compare", "sim.optimize"],
  },
  { label: "menu.tools", items: ["tools.fit", "tools.queues", "tools.shifts", "tools.sensitivity", "-", "tools.mcp"] },
  { label: "menu.help", items: ["help.guide", "help.tour", "help.shortcuts", "-", "help.updates", "help.about"] },
];

// ---------------------------------------------------------------- shortcuts

type KeyLike = Pick<KeyboardEvent, "key" | "ctrlKey" | "metaKey" | "shiftKey" | "altKey">;

/** Text of a key press with the same form as the table: `Ctrl+Shift+S`. */
export function chordOf(e: KeyLike): string {
  const names: Record<string, string> = { Delete: "Del", " ": "Space" };
  const key = names[e.key] ?? (e.key.length === 1 ? e.key.toUpperCase() : e.key);
  // On many keyboards + and = are typed with Shift: the symbol is enough.
  const shift = e.shiftKey && (e.key.length > 1 || /[a-z]/i.test(e.key));
  return `${e.ctrlKey || e.metaKey ? "Ctrl+" : ""}${e.altKey ? "Alt+" : ""}${shift ? "Shift+" : ""}${key}`;
}

const BY_CHORD = new Map<string, CommandId>();
for (const id of COMMAND_IDS) {
  const c = COMMANDS[id];
  if (!c.native) for (const k of [c.keys, ...(c.also ?? [])]) if (k) BY_CHORD.set(k, id);
}

/** Command of a key press, or undefined if it must reach the element. */
export function commandFor(e: KeyLike, typing: boolean): CommandId | undefined {
  // AltGr writes symbols: it arrives as Ctrl+Alt.
  if (e.altKey && (e.ctrlKey || e.metaKey)) return undefined;
  const id = BY_CHORD.get(chordOf(e));
  return id && (!typing || COMMANDS[id].typing) ? id : undefined;
}
