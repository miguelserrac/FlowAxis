import { invoke } from "@tauri-apps/api/core";
import type * as T from "./types";

/** Typed access to the native commands. */
export const ipc = {
  state: () => invoke<T.AppState>("get_state"),
  project: () => invoke<T.ProjectView>("get_project"),
  updateScenario: (id: string, g: T.Graph, merge?: string) =>
    invoke<T.DocumentStatus>("update_scenario", { id, nodes: g.nodes, edges: g.edges, schedules: g.schedules, merge }),
  selectScenario: (id: string) => invoke<void>("select_scenario", { id }),
  cloneScenario: (id: string, name?: string) => invoke<string>("clone_scenario", { id, name }),
  cloneWithCapacity: (id: string, values: [string, number][], name: string, optimizer: boolean) =>
    invoke<string>("clone_with_capacity", { id, values, name, optimizer }),
  deleteScenario: (id: string) => invoke<void>("delete_scenario", { id }),
  setScenarioInfo: (id: string, info: { name?: string; locked?: boolean }) =>
    invoke<void>("set_scenario_info", { id, ...info }),
  updateSettings: (meta: T.Meta, settings: T.Settings) => invoke<void>("update_settings", { meta, settings }),
  undo: () => invoke<T.ChangeKind | null>("undo"),
  redo: () => invoke<T.ChangeKind | null>("redo"),
  undoMcp: () => invoke<string>("undo_mcp"),
  validate: (id: string) => invoke<T.Issue[]>("validate_scenario", { id }),
  diff: (a: string, b: string) => invoke<T.DiffEntry[]>("diff", { a, b }),
  layout: (g: T.Graph) => invoke<[string, [number, number]][]>("layout", { nodes: g.nodes, edges: g.edges }),
  preview: (distribution: T.Distribution) => invoke<T.DensityPreview>("preview_distribution", { distribution }),
  monteCarlo: (id: string, config: T.RunConfig) => invoke<void>("run_monte_carlo", { id, config }),
  compare: (ids: string[], config: T.RunConfig) => invoke<void>("compare", { ids, config }),
  optimize: (id: string, request: T.OptimizeRequest) => invoke<void>("optimize", { id, request }),
  cancelJob: () => invoke<void>("cancel_job"),
  live: (action: "play" | "pause" | "step" | "reset" | { speed: number }) => invoke<void>("live_control", { action }),
  loadTemplate: (template: T.TemplateId) => invoke<T.ProjectView>("load_template", { template }),
  open: (path?: string) => invoke<T.ProjectView | null>("open_project", { path }),
  save: (saveAs: boolean) => invoke<string | null>("save_project", { saveAs }),
  setPreferences: (preferences: T.Preferences) => invoke<T.McpStatus>("set_preferences", { preferences }),
  history: () => invoke<T.HistoryEntry[]>("history"),
  clearHistory: () => invoke<void>("clear_history"),
};
