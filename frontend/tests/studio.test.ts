import { describe, expect, it } from "vitest";
import { errorText } from "../src/lib/errors";
import { between, clockText, dayAndHour, instantOf } from "../src/lib/format";
import { DICTIONARIES, translate } from "../src/lib/i18n";
import { createNode, duplicate, removeItems } from "../src/lib/model";
import type { Calendar, Graph, KpiName, Note } from "../src/lib/types";
import { movable } from "../src/studio/actions";
import { bounds, hides, hitTest, SIZE } from "../src/studio/geometry";
import { align, contents, createNote, distribute, frameAround, guides, refit, resized } from "../src/studio/organize";
import { kpiHelp } from "../src/ui/Explain";

const [W, H] = SIZE;
const at = (...places: [number, number][]) =>
  places.reduce<Graph>((g, [x, y]) => ({ ...g, nodes: [...g.nodes, createNode(g, "queue", "Queue", x, y)] }), { nodes: [], edges: [], schedules: [], notes: [] });
const xs = (g: Graph) => g.nodes.map((n) => n.x);
const ys = (g: Graph) => g.nodes.map((n) => n.y);

describe("organising the diagram", () => {
  const g = at([0, 0], [300, 40], [410, 200]);
  const ids = g.nodes.map((n) => n.id);

  it("lines blocks up by a side or by the centre", () => {
    expect(xs(align(g, ids, "left"))).toEqual([0, 0, 0]);
    expect(xs(align(g, ids, "right"))).toEqual([410, 410, 410]);
    expect(ys(align(g, ids, "middle"))).toEqual([100, 100, 100]);
    // Only the chosen ones move, and a single one has nothing to follow.
    expect(ys(align(g, ids.slice(0, 2), "bottom"))).toEqual([40, 40, 200]);
    expect(align(g, ids.slice(0, 1), "left")).toBe(g);
  });

  it("leaves the same distance between blocks", () => {
    expect(xs(distribute(g, ids, "horizontal"))).toEqual([0, 205, 410]);
    expect(ys(distribute(g, ids, "vertical"))).toEqual([0, 100, 200]);
    expect(distribute(g, ids.slice(0, 2), "vertical")).toBe(g);
  });

  it("snaps to blocks that are almost in line", () => {
    const other = { x: 0, y: 0, w: W, h: H };
    const near = guides({ x: 400, y: 4, w: W, h: H }, [other], 6);
    expect([near.dx, near.dy]).toEqual([null, -4]);
    expect(near.lines.map((l) => l.at)).toEqual([0, H]);
    expect(near.lines[0]).toMatchObject({ axis: "y", from: 0, to: 400 + W });
    expect(guides({ x: 400, y: 20, w: W, h: H }, [other], 6)).toEqual({ dx: null, dy: null, lines: [] });
  });

  it("surrounds blocks with a frame that moves them", () => {
    const frame = frameAround(g, ids.slice(0, 2), "Entry") as Note;
    const framed = { ...g, notes: [frame] };
    expect(contents(framed, frame).nodes).toEqual(ids.slice(0, 2));
    expect([...movable(framed, { nodes: [], edges: [], notes: [frame.id] })].sort()).toEqual([frame.id, ...ids.slice(0, 2)].sort());
    expect(frameAround(g, [], "Nothing")).toBeNull();
    // After tidying up the diagram it surrounds the same blocks.
    const moved = { ...framed, nodes: framed.nodes.map((n) => ({ ...n, x: n.x * 2, y: n.y + 500 })) };
    const fitted = refit(moved, new Map([[frame.id, ids.slice(0, 2)]]));
    expect(contents(fitted, fitted.notes[0]).nodes).toEqual(ids.slice(0, 2));
  });

  it("copies and deletes notes with the blocks", () => {
    const note = createNote(g, "note", "Text", 0, 300);
    const r = duplicate({ ...g, notes: [note] }, [ids[0]], [note.id]);
    expect(r.notes).toHaveLength(1);
    expect(r.graph.notes.map((n) => n.text)).toEqual(["Text", "Text"]);
    expect(new Set(r.graph.notes.map((n) => n.id)).size).toBe(2);
    expect(removeItems(r.graph, [], [], r.notes).notes).toEqual([note]);
  });

  it("grabs a frame by its title and lets the inside through", () => {
    const frame = { ...createNote(g, "frame", "F", 1000, 1000) };
    const all = { ...g, notes: [frame] };
    const hit = (x: number, y: number) => hitTest(all, new Map(), { x, y }, 1);
    expect(hit(1050, 1012)).toEqual({ type: "note", id: frame.id });
    expect(hit(1100, 1110)).toBeNull();
    expect(hit(1000 + frame.w - 2, 1110)).toEqual({ type: "note", id: frame.id });
    expect(hit(10, 10)?.type).toBe("node");
  });

  it("resizes from a corner without turning over", () => {
    const r = { x: 0, y: 0, w: 200, h: 100 };
    expect(resized(r, "se", { x: 300, y: 150 })).toEqual({ x: 0, y: 0, w: 300, h: 150 });
    expect(resized(r, "nw", { x: 900, y: 900 })).toEqual({ x: 160, y: 60, w: 40, h: 40 });
  });

  it("needs a map only when something is out of sight", () => {
    const all = bounds(g.nodes);
    expect(hides(all, { x: -10, y: -10, w: 900, h: 500 })).toBe(false);
    expect(hides(all, { x: 50, y: -10, w: 900, h: 500 })).toBe(true);
    expect(hides(null, { x: 0, y: 0, w: 1, h: 1 })).toBe(false);
  });
});

describe("instants", () => {
  const calendar = (c: Partial<Calendar>) => ({ enabled: true, start_day: 2, start_hour: 8, ...c }) as Calendar;
  it("turns a day and an hour into seconds and back", () => {
    for (const cal of [calendar({}), calendar({ enabled: false }), calendar({ start_date: "2026-03-28" })]) {
      const sec = instantOf(3, 14.5, cal);
      expect(dayAndHour(sec, cal)).toEqual([3, 14.5]);
      expect(clockText(sec, cal, "en")).toContain("14:30:00");
    }
    expect(clockText(instantOf(3, 0, calendar({})), calendar({}), "en")).toContain("Day 03");
    // Before the start there is nothing.
    expect(instantOf(1, 2, calendar({}))).toBe(0);
  });
});

describe("texts", () => {
  it("names the unit of an interval once", () => {
    expect(between("4,4 min", "6,9 min")).toBe("4,4 – 6,9 min");
    expect(between("€41.06/h", "€41.69/h")).toBe("€41.06 – €41.69/h");
    expect(between("0.5", "0.6")).toBe("0.5 – 0.6");
  });

  it("explains every indicator in both languages", () => {
    const kpis = Object.keys(DICTIONARIES.en).filter((k) => k.startsWith("kpi.") && !["kpi.lead", "kpi.wait", "kpi.throughput"].includes(k));
    for (const k of kpis) for (const lang of ["es", "en"] as const) expect(kpiHelp(k.slice(4) as KpiName, (key, p) => translate(lang, key, p))).not.toMatch(/^help\.|\{/);
  });

  it("says what an error means and what to do", () => {
    expect(errorText("C:\\Users\\Ana\\a.flowaxis: El sistema no puede encontrar el archivo especificado. (os error 2)", "es")).toBe("No se encuentra «a.flowaxis». Puede que se haya movido o borrado.");
    expect(errorText("b.flowaxis: the document uses format 9; this version reads up to 2", "en")).toContain("newer version of FlowAxis (format 9)");
    expect(errorText("c.flowaxis: not a valid FlowAxis document: expected value at line 1", "en")).toContain("c.flowaxis");
    expect(errorText("`service_mean_sec` must be a positive number", "en")).toBe("The mean service time: write a number greater than zero.");
    expect(errorText("something else", "es")).toBe("something else");
  });
});
