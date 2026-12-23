import { beforeEach, describe, expect, it, vi } from "vitest";
import type { ArrivalLog, CsvPreview, Graph } from "../src/lib/types";
import { native } from "./native";

vi.mock("@tauri-apps/api/core", () => ({ invoke: native.invoke }));
const { plainColor, chartPicture } = await import("../src/charts/picture");
const x = await import("../src/lib/exchange");
const { parseSamples } = await import("../src/lib/analysis");
const { createNode } = await import("../src/lib/model");
const { activeOf, resolveLocked, start, store } = await import("../src/lib/store");
void start;

const preview = (header: string[], ...rows: string[][]): CsvPreview => ({
  name: "datos.csv",
  delimiter: ";",
  decimal: ",",
  header,
  columns: (rows[0] ?? header).length,
  rows: rows.map((cells, i) => ({ line: i + 2, cells })),
  total: rows.length,
});
const log: ArrivalLog = {
  start_date: "2026-03-02",
  last_date: "2026-03-03",
  times_sec: [0, 60],
  categories: [],
  count: 2,
  too_many: false,
  week: Array<number>(168).fill(1),
  repeat_sec: 604800,
  order: null,
  ambiguous: false,
  issues: { list: [], total: 0 },
  problem: null,
};
const empty: Graph = { nodes: [], edges: [], schedules: [], notes: [] };
const withSource = (): Graph => ({ ...empty, nodes: [createNode(empty, "source", "Entrada", 0, 0)] });

describe("columns of a file", () => {
  it("recognises them by name and content", () => {
    const demand = x.guessRoles(preview(["Fecha", "Hora", "Tienda", "Llegadas"], ["02/03/2026", "8", "A", "12"]), "demand");
    expect(demand).toMatchObject({ day: 0, hour: 1, value: 3, grid: false });
    const arrivals = x.guessRoles(preview(["id", "Fecha", "Hora", "Tipo"], ["1", "02/03/2026", "08:15", "Urgente"]), "arrivals");
    expect(arrivals).toMatchObject({ date: 1, time: 2, category: 3 });
    expect(x.guessRoles(preview(["paciente", "min"], ["A", "3,5"]), "samples").value).toBe(1);
  });
  it("does without names", () => {
    expect(x.guessRoles(preview([], ["2026-03-02 08:15:00"]), "arrivals")).toMatchObject({ date: 0, time: -1, category: -1 });
    expect(x.guessRoles(preview([], ["x", "4"]), "samples").value).toBe(1);
    const grid = preview([], ...Array.from({ length: 24 }, () => Array<string>(7).fill("1")));
    expect(x.guessRoles(grid, "demand").grid).toBe(true);
  });
  it("asks the core with the names it expects", () => {
    const r = x.guessRoles(preview(["dia", "total"], ["lunes", "4"]), "demand");
    expect(x.readRequest("demand", r, "minutes", null)).toEqual({ kind: "demand", layout: { layout: "rows", day: 0, hour: null, value: 1, order: null } });
    expect(x.readRequest("demand", { ...r, grid: true }, "minutes", null)).toEqual({ kind: "demand", layout: { layout: "grid" } });
  });
});

describe("imported data in the model", () => {
  beforeEach(() => {
    native.load("Clinic", null);
    const g = withSource();
    native.project!.scenarios[0] = { ...native.project!.scenarios[0], ...g };
    store.set({ project: structuredClone(native.project), dialog: null, toasts: [] });
  });
  const active = () => activeOf(store.get().project)!;

  it("gives the demand to the source", () => {
    const week = Array.from({ length: 168 }, (_, i) => i);
    x.applyDemand(week, "Marzo", active().nodes[0].id);
    expect(active().schedules).toMatchObject([{ name: "Marzo", kind: "rate", values: week }]);
    expect(active().nodes[0]).toMatchObject({ config: { arrivals: { type: "nhpp", schedule_id: active().schedules[0].id } } });
  });
  it("creates only the schedule without a source", () => {
    const g = x.withDemand(empty, log.week, "Marzo", "");
    expect(g.schedules).toHaveLength(1);
  });
  it("repeats a log and moves the calendar in the same action", () => {
    store.set((s) => ({ project: { ...s.project!, settings: { ...s.project!.settings, calendar: { start_day: 0, start_hour: 7 } as never } } }));
    x.applyLog(log, active().nodes[0].id, { repeat: true, calendar: true });
    expect(active().nodes[0]).toMatchObject({ config: { arrivals: { type: "trace", times_sec: [0, 60], repeat_every_sec: 604800 } } });
    expect(store.get().project!.settings.calendar).toMatchObject({ enabled: true, start_date: "2026-03-02", start_hour: 0 });
  });
  it("does nothing to a locked scenario until the user decides", async () => {
    native.project!.scenarios[0].locked = true;
    store.set({ project: structuredClone(native.project) });
    x.applyLog(log, active().nodes[0].id, { repeat: false, calendar: true });
    expect(store.get().dialog?.type).toBe("locked");
    expect(store.get().project!.settings.calendar?.start_date).toBeUndefined();
    await resolveLocked("clone");
    expect(active().id).not.toBe("base");
    expect(active().nodes[0]).toMatchObject({ config: { arrivals: { type: "trace" } } });
    expect(store.get().project!.settings.calendar.start_date).toBe("2026-03-02");
  });
  it("writes samples that the form reads back", () => {
    const text = x.samplesText([90, 210.5], "minutes", true);
    expect(text).toBe("1,5\n3,508333333");
    store.set((s) => ({ prefs: { ...s.prefs, number_format: "es" } }));
    expect(parseSamples(text).values).toEqual([1.5, 3.508333333]);
  });
});

describe("pictures", () => {
  it("writes colours that any program reads", () => {
    expect(plainColor("color(srgb 0.5 0 1)")).toBe("rgb(128, 0, 255)");
    expect(plainColor("color(srgb 1 1 1 / 0.25)")).toBe("rgba(255, 255, 255, 0.25)");
    expect(plainColor("rgb(1, 2, 3)")).toBe("rgb(1, 2, 3)");
  });
  it("needs a drawing and leaves the page as it was", () => {
    const card = document.createElement("section");
    card.innerHTML = `<header><h3>Espera & coste</h3></header><div class="card-actions"><svg class="icon"></svg></div>`;
    document.body.append(card);
    expect(chartPicture(card)).toBeNull();
    card.insertAdjacentHTML("beforeend", `<svg width="300" height="100"><rect class="bar" width="10" height="5"></rect></svg>`);
    document.documentElement.dataset.theme = "dark";
    const svg = chartPicture(card)!;
    expect(svg).toContain("Espera &amp; coste");
    expect(svg).not.toContain("class=");
    expect(document.documentElement.dataset.theme).toBe("dark");
    expect(document.documentElement.classList.contains("still")).toBe(false);
  });
});
