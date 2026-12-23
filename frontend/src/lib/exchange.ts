// Importing data and exporting documents. The core reads and writes the
// files: here are the choices of the user and what they do to the model.

import { chartPicture } from "../charts/picture";
import { UNIT_SECONDS } from "./format";
import { translate, type Key } from "./i18n";
import { ipc } from "./ipc";
import { keep } from "./kept";
import { createSchedule, patchNode } from "./model";
import { activeOf, edit, flush, openAnalysis, refresh, store, toast, updateSettings } from "./store";
import type { ArrivalLog, CsvPreview, CsvReading, Demand, Graph, ReadRequest, Samples, TableCell, TimeUnit } from "./types";

const t = (key: Key, params?: Record<string, string | number>) => translate(store.get().prefs.lang, key, params);

async function attempt(f: () => Promise<void>) {
  try {
    await flush();
    await f();
  } catch (e) {
    toast(e instanceof Error ? e.message : String(e), "error");
  }
}

// ------------------------------------------------------------------- choices

export type ImportKind = "demand" | "samples" | "arrivals";
/** Column of each role; -1 when the file does not have it. */
export interface Roles {
  value: number;
  day: number;
  hour: number;
  date: number;
  time: number;
  category: number;
  grid: boolean;
}

const NAMES: Record<Exclude<keyof Roles, "grid">, RegExp> = {
  value: /llegad|arriv|demand|cantidad|count|total|tiempo|time|duraci|duration|valor|value|min|seg|sec/i,
  day: /d[ií]a|day|fecha|date/i,
  hour: /hora|hour/i,
  date: /fecha|date|d[ií]a|day|timestamp|llegada|arrival/i,
  time: /hora|hour|time/i,
  category: /categ|tipo|type|clase|class|prioridad|priority/i,
};
const isNumber = (s: string) => /^[+-]?[\d.,\s]+$/.test(s.trim()) && /\d/.test(s);

/** Columns that most likely have each role, from their names and contents. */
export function guessRoles(p: CsvPreview, kind: ImportKind): Roles {
  const all = Array.from({ length: p.columns }, (_, i) => i);
  const cells = (i: number) => p.rows.map((r) => r.cells[i] ?? "").filter(Boolean);
  const numeric = (i: number) => cells(i).length > 0 && cells(i).filter(isNumber).length > cells(i).length * 0.6;
  const dated = (i: number) => cells(i).some((c) => /\d+[-/.]\d+[-/.]\d+/.test(c));
  const used = new Set<number>();
  const find = (role: keyof typeof NAMES, fits: (i: number) => boolean = () => true) => {
    const i = all.find((c) => !used.has(c) && NAMES[role].test(p.header[c] ?? "") && fits(c)) ?? -1;
    if (i >= 0) used.add(i);
    return i;
  };
  const take = (fits: (i: number) => boolean) => {
    const i = all.find((c) => !used.has(c) && fits(c)) ?? -1;
    if (i >= 0) used.add(i);
    return i;
  };
  const none: Roles = { value: 0, day: -1, hour: -1, date: 0, time: -1, category: -1, grid: false };
  if (kind === "samples") {
    const named = all.filter((i) => numeric(i) || cells(i).some((c) => c.includes(":")));
    return { ...none, value: named.find((i) => NAMES.value.test(p.header[i] ?? "")) ?? named.at(-1) ?? 0 };
  }
  if (kind === "demand") {
    const grid = (p.total === 24 && (p.columns === 7 || p.columns === 8)) || (p.total === 7 && (p.columns === 24 || p.columns === 25));
    const day = find("day");
    const hour = find("hour");
    const value = find("value", numeric);
    // The quantity is usually the last column.
    return { ...none, grid, day, hour, value: value >= 0 ? value : Math.max(0, all.filter((i) => !used.has(i) && numeric(i)).at(-1) ?? p.columns - 1) };
  }
  const date = find("date", dated);
  const at = date >= 0 ? date : Math.max(0, take(dated));
  used.add(at);
  const inside = cells(at).some((c) => c.includes(":"));
  return { ...none, date: at, time: inside ? -1 : find("time"), category: find("category") };
}

export type DateOrder = "day_first" | "month_first";
export function readRequest(kind: ImportKind, r: Roles, unit: TimeUnit, order: DateOrder | null): ReadRequest {
  const optional = (i: number) => (i < 0 ? null : i);
  if (kind === "samples") return { kind, column: r.value, unit };
  if (kind === "demand") return { kind, layout: r.grid ? { layout: "grid" } : { layout: "rows", day: optional(r.day), hour: optional(r.hour), value: r.value, order } };
  return { kind, columns: { date: r.date, time: optional(r.time), category: optional(r.category), order } };
}

// ------------------------------------------------------------------- effects

/** Adds a weekly rate and gives it to a source, if there is one. */
export function withDemand(g: Graph, week: number[], name: string, source: string): Graph {
  const schedule = { ...createSchedule(g, "rate", name), values: week };
  const next = { ...g, schedules: [...g.schedules, schedule] };
  return patchNode(next, source, (n) => (n.type === "source" ? { ...n, config: { ...n.config, arrivals: { type: "nhpp", schedule_id: schedule.id, multiplier: 1 } } } : n));
}
/** Repeats the recorded arrivals one by one in a source. */
export function withLog(g: Graph, log: ArrivalLog, source: string, repeat: boolean): Graph {
  return patchNode(g, source, (n) =>
    n.type === "source"
      ? {
          ...n,
          config: {
            ...n.config,
            arrivals: {
              type: "trace",
              times_sec: log.times_sec,
              ...(log.categories.length > 0 && { categories: log.categories }),
              ...(repeat && { repeat_every_sec: log.repeat_sec }),
            },
          },
        }
      : n,
  );
}

export const MAX_SAMPLES = 100_000;
/** Text of the samples, one per line, as the form of the fit reads them. */
export function samplesText(values: number[], unit: TimeUnit, comma: boolean): string {
  const text = values.slice(0, MAX_SAMPLES).map((v) => String(Number((v / UNIT_SECONDS[unit]).toPrecision(10))));
  return (comma ? text.map((s) => s.replace(".", ",")) : text).join("\n");
}

const done = (key: Key, params?: Record<string, string | number>) => () => toast(t(key, params));
const finish = () => {
  store.set({ dialog: null });
  void ipc.forgetImport().catch(() => undefined);
};

export function applySamples(s: Samples, unit: TimeUnit) {
  finish();
  keep("fit:text", samplesText(s.values, unit, store.get().prefs.number_format === "es"));
  keep("fit:unit", unit);
  keep("fit:report", null);
  openAnalysis("fit");
}
export function applyDemand(week: Demand["week"], name: string, source: string) {
  finish();
  edit((g) => withDemand(g, week, name, source), { after: done("import.demand_done", { name }) });
}
export function applyLog(log: ArrivalLog, source: string, options: { repeat: boolean; calendar: boolean }) {
  finish();
  edit((g) => withLog(g, log, source, options.repeat), {
    after: () => {
      const { project } = store.get();
      if (options.calendar && project) updateSettings({ calendar: { ...project.settings.calendar, enabled: true, start_date: log.start_date, start_hour: 0 } });
      toast(t("import.arrivals_done", { n: log.count }));
    },
  });
}

// ------------------------------------------------------------------- actions

export const importCsv = (kind: ImportKind) =>
  attempt(async () => {
    const preview = await ipc.pickCsv();
    if (!preview) return;
    if (!preview.total) throw new Error(t("import.no_rows", { name: preview.name }));
    store.set({ dialog: { type: "import_csv", kind, preview } });
  });
export const importScenarios = () =>
  attempt(async () => {
    const offers = await ipc.pickScenarios();
    if (offers) store.set({ dialog: { type: "import_scenarios", offers } });
  });
export const applyScenarios = (ids: string[]) =>
  attempt(async () => {
    const n = await ipc.importScenarios(ids);
    finish();
    await refresh();
    toast(t(n === 1 ? "import.scenario_done" : "import.scenarios_done", { n }));
  });
export const cancelImport = finish;
export const readCsv = (r: ReadRequest): Promise<CsvReading> => ipc.readCsv(r);

const saved = (path: string | null) => path && toast(t("export.done", { name: path.split(/[\\/]/).pop() ?? path }));

export const exportReport = () =>
  attempt(async () => {
    const { project, prefs } = store.get();
    if (!project) return;
    const date = new Date().toLocaleDateString(prefs.lang === "es" ? "es-ES" : "en-US", { dateStyle: "long" });
    const path = await ipc.exportReport(project.active_scenario, date);
    const open = () => void ipc.openReport().catch((e) => toast(String(e), "error"));
    if (path) toast(t("export.report_done"), "info", { label: t("export.open"), run: open });
  });
export const exportResults = () => attempt(async () => void saved(await ipc.exportResults()));

const name = () => {
  const { project } = store.get();
  return [project?.meta.name, activeOf(project)?.name].filter(Boolean).join(" - ");
};
export const exportDiagram = (kind: "svg" | "png") =>
  attempt(async () => {
    const id = store.get().project?.active_scenario;
    if (id) await savePicture(name(), await ipc.diagramSvg(id), kind);
  });

/** Widest side that every browser engine can draw. */
const MAX_SIDE = 8000;
/** Draws a picture at twice its size, or less if it is huge. */
export async function rasterize(svg: string): Promise<Uint8Array> {
  const image = new Image();
  image.src = `data:image/svg+xml;charset=utf-8,${encodeURIComponent(svg)}`;
  await image.decode();
  const scale = Math.min(2, MAX_SIDE / Math.max(image.naturalWidth, image.naturalHeight, 1));
  const canvas = document.createElement("canvas");
  canvas.width = Math.round(image.naturalWidth * scale);
  canvas.height = Math.round(image.naturalHeight * scale);
  canvas.getContext("2d")!.drawImage(image, 0, 0, canvas.width, canvas.height);
  const blob = await new Promise<Blob | null>((ready) => canvas.toBlob(ready, "image/png"));
  if (!blob) throw new Error(t("export.no_picture"));
  return new Uint8Array(await blob.arrayBuffer());
}
async function savePicture(title: string, svg: string, kind: "svg" | "png") {
  saved(await ipc.exportImage(title, kind === "svg" ? { svg } : { png: Array.from(await rasterize(svg)) }));
}
export const exportChart = (card: HTMLElement, title: string, kind: "svg" | "png") =>
  attempt(async () => {
    const svg = chartPicture(card);
    if (!svg) throw new Error(t("export.no_picture"));
    await savePicture(title, svg, kind);
  });
export const exportTable = (title: string, rows: TableCell[][]) => attempt(async () => void saved(await ipc.exportTable(title, rows)));
