// Stand-in for the native core: a small document with history, so that the
// interface can be tested without a window.

import { vi } from "vitest";
import type { Library, Project, ProjectView, Scenario } from "../src/lib/types";

export const scenario = (id: string, name = id, locked = false): Scenario =>
  ({ id, name, locked, origin: "user", nodes: [], edges: [], schedules: [], notes: [], last_result: null, result_stale: false }) as unknown as Scenario;

const blank = (name: string): Project =>
  ({
    meta: { name, description: "", author: "", created: 0, modified: 0 },
    settings: { time_unit: "minutes", currency: "€", run: { replications: 5 } },
    scenarios: [scenario("base", "Base")],
    active_scenario: "base",
  }) as unknown as Project;

const clone = <T>(x: T): T => structuredClone(x);
type Args = Record<string, never>;

export class Native {
  project: Project | null = null;
  path: string | null = null;
  saved = "";
  past: Project[] = [];
  future: Project[] = [];
  calls: string[] = [];
  /** Path the next file dialog answers with; null when it is cancelled. */
  pick: string | null = null;
  library: Library = { recents: [], recoveries: [], templates: [] };
  fail: Record<string, string> = {};

  status() {
    return {
      dirty: this.project !== null && JSON.stringify(this.project) !== this.saved,
      undo: this.past.length ? ("model" as const) : null,
      redo: this.future.length ? ("model" as const) : null,
      mcp_undo: 0,
    };
  }
  view(): ProjectView {
    return clone({ open: this.project !== null, project: this.project ?? blank(""), path: this.path, status: this.status() }) as ProjectView;
  }
  load(name: string, path: string | null) {
    this.project = blank(name);
    this.saved = JSON.stringify(this.project);
    this.path = path;
    this.past = [];
    this.future = [];
    return this.view();
  }
  change(f: (p: Project) => void) {
    if (!this.project) throw "nothing open";
    this.past.push(clone(this.project));
    this.future = [];
    f(this.project);
    return this.status();
  }
  travel(from: Project[], to: Project[]) {
    const p = from.pop();
    if (!p || !this.project) return null;
    to.push(this.project);
    this.project = p;
    return "model";
  }

  invoke = vi.fn(async (command: string, args: Args = {} as Args): Promise<unknown> => {
    this.calls.push(command);
    if (this.fail[command]) throw this.fail[command];
    const a = args as Record<string, unknown>;
    const at = (id: unknown) => this.project!.scenarios.find((s) => s.id === id)!;
    switch (command) {
      case "get_project":
        return this.view();
      case "validate_scenario":
        return [];
      case "library":
        return clone(this.library);
      case "update_scenario":
        return this.change(() => Object.assign(at(a.id), clone({ nodes: a.nodes, edges: a.edges, schedules: a.schedules, notes: a.notes })));
      case "update_settings":
        return void this.change((p) => Object.assign(p, clone({ meta: a.meta, settings: a.settings })));
      case "set_scenario_info":
        return void this.change(() => Object.assign(at(a.id), JSON.parse(JSON.stringify({ name: a.name, locked: a.locked }))));
      case "select_scenario":
        this.project!.active_scenario = a.id as string;
        return undefined;
      case "clone_scenario": {
        const id = `copy${this.project!.scenarios.length}`;
        this.change((p) => {
          p.scenarios.push({ ...clone(at(a.id)), id, name: id, locked: false });
          p.active_scenario = id;
        });
        return id;
      }
      case "delete_scenario":
        return void this.change((p) => {
          p.scenarios = p.scenarios.filter((s) => s.id !== a.id);
          p.active_scenario = p.scenarios[0].id;
        });
      case "undo":
        return this.travel(this.past, this.future);
      case "redo":
        return this.travel(this.future, this.past);
      case "new_project":
        return this.load(a.template as string, null);
      case "open_project": {
        const path = (a.path as string | undefined) ?? this.pick;
        if (!path) return { view: null, recovery: null };
        const recovery = this.library.recoveries.find((r) => r.path === path);
        if (recovery && !a.ignoreRecovery) return { view: null, recovery };
        return { view: this.load(path, path), recovery: null };
      }
      case "recover_project":
        return this.load(`recovered ${a.key as string}`, null);
      case "save_project": {
        const path = a.saveAs || !this.path ? this.pick : this.path;
        if (!path) return null;
        this.path = path;
        this.saved = JSON.stringify(this.project);
        return path;
      }
      case "close_project":
        this.project = null;
        this.path = null;
        return undefined;
      case "pin_recent":
        this.library.recents = this.library.recents.map((r) => (r.path === a.path ? { ...r, pinned: a.pinned as boolean } : r));
        return undefined;
      case "forget_recent":
        this.library.recents = this.library.recents.filter((r) => r.path !== a.path);
        return undefined;
      default:
        return undefined;
    }
  });
}

/** One core for each test file: `vi.mock` needs it before the modules load. */
export const native = new Native();
