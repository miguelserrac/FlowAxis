// Editing actions of the diagram, shared by the canvas, the menus and the
// command palette. They work on the active scenario of the store.

import { ipc } from "../lib/ipc";
import { repaint } from "../lib/live";
import { duplicate, removeItems } from "../lib/model";
import { activeOf, cloneWithCapacity, edit, select, setView, store, toast, type Selection } from "../lib/store";
import type { Graph, Scenario } from "../lib/types";
import { camera, centerOn, zoomAt } from "./camera";
import { rectOf, type Rect } from "./geometry";
import { align, contents, distribute, frameAround, patchNote, refit, type Alignment, type Axis } from "./organize";

/** Copied blocks, with the graph they came from. */
let clipboard: { graph: Graph; ids: string[]; notes: string[] } | null = null;
export const canPaste = () => clipboard !== null;

const active = () => activeOf(store.get().project);
const graphOf = (sc: Scenario): Graph => ({ nodes: sc.nodes, edges: sc.edges, schedules: sc.schedules, notes: sc.notes });

/** Elements selected, of any kind. */
export const sizeOf = (s: Selection) => s.nodes.length + s.edges.length + (s.notes?.length ?? 0);

export function removeSelection() {
  const { selection } = store.get();
  if (sizeOf(selection)) edit((g) => removeItems(g, selection.nodes, selection.edges, selection.notes), { layout: sizeOf(selection) === selection.notes?.length });
  if (!active()?.locked) select({ nodes: [], edges: [] });
}

function mergeById<T extends { id: string }>(a: T[], b: T[]): T[] {
  const ids = new Set(a.map((x) => x.id));
  return [...a, ...b.filter((x) => !ids.has(x.id))];
}

function copyOf(source: { graph: Graph; ids: string[]; notes: string[] }) {
  let created: string[] = [];
  let notes: string[] = [];
  edit((g) => {
    const r = duplicate(
      { ...g, nodes: mergeById(g.nodes, source.graph.nodes), edges: mergeById(g.edges, source.graph.edges), schedules: mergeById(g.schedules, source.graph.schedules), notes: mergeById(g.notes, source.graph.notes) },
      source.ids,
      source.notes,
    );
    ({ created, notes } = r);
    const keep = new Set(g.nodes.map((n) => n.id).concat(created));
    const known = new Set(g.edges.map((e) => e.id));
    const nodes = r.graph.nodes.filter((n) => keep.has(n.id));
    const used = JSON.stringify(nodes.filter((n) => created.includes(n.id)));
    return {
      nodes,
      edges: r.graph.edges.filter((e) => known.has(e.id) || (created.includes(e.from) && created.includes(e.to))),
      // Blocks pasted into another scenario bring the schedules they use.
      schedules: r.graph.schedules.filter((s) => g.schedules.includes(s) || used.includes(JSON.stringify(s.id))),
      notes: r.graph.notes.filter((n) => g.notes.includes(n) || notes.includes(n.id)),
    };
  });
  if (created.length + notes.length) select({ nodes: created, edges: [], notes });
}

export function copySelection() {
  const sc = active();
  const { nodes, notes = [] } = store.get().selection;
  if (sc && nodes.length + notes.length) clipboard = { graph: graphOf(sc), ids: [...nodes], notes: [...notes] };
}
export function cutSelection() {
  const { nodes, notes = [] } = store.get().selection;
  copySelection();
  if (nodes.length + notes.length) removeSelection();
}
export function paste() {
  if (clipboard) copyOf(clipboard);
}
export function duplicateSelection() {
  const sc = active();
  const { nodes, notes = [] } = store.get().selection;
  if (sc && nodes.length + notes.length) copyOf({ graph: graphOf(sc), ids: nodes, notes });
}
export const selectAll = () => select({ nodes: active()?.nodes.map((n) => n.id) ?? [], edges: [], notes: active()?.notes.map((n) => n.id) ?? [] });

/** Moves blocks, frames and notes. */
export function move(ids: ReadonlySet<string>, dx: number, dy: number, merge?: string) {
  const shift = <T extends { id: string; x: number; y: number }>(n: T): T => (ids.has(n.id) ? { ...n, x: n.x + dx, y: n.y + dy } : n);
  edit((g) => ({ ...g, nodes: g.nodes.map(shift), notes: g.notes.map(shift) }), { layout: true, merge });
}
/** What moves with the selection: also what its frames contain. */
export function movable(g: Graph, s: Selection): Set<string> {
  const ids = new Set([...s.nodes, ...(s.notes ?? [])]);
  for (const f of g.notes) {
    if (f.kind !== "frame" || !ids.has(f.id)) continue;
    const c = contents(g, f);
    for (const id of [...c.nodes, ...c.notes]) ids.add(id);
  }
  return ids;
}

export const alignSelection = (how: Alignment) => edit((g) => align(g, store.get().selection.nodes, how), { layout: true });
export const distributeSelection = (axis: Axis) => edit((g) => distribute(g, store.get().selection.nodes, axis), { layout: true });
/** Surrounds the selected blocks with a frame, ready to be named. */
export function frameSelection(title: string) {
  let id = "";
  edit(
    (g) => {
      const f = frameAround(g, store.get().selection.nodes, title);
      if (!f) return g;
      id = f.id;
      return { ...g, notes: [...g.notes, f] };
    },
    { layout: true, after: () => editNote(id) },
  );
}
/** Selects a note and puts the cursor in its text. */
export function editNote(id: string) {
  if (!id) return;
  store.set({ selection: { nodes: [], edges: [], notes: [id] }, rightOpen: true });
  setTimeout(() => (document.querySelector(".note-text") as HTMLInputElement | null)?.select(), 60);
}

/** Tidies the whole diagram. */
export async function arrange() {
  const sc = active();
  if (!sc) return;
  try {
    const at = new Map(await ipc.layout(graphOf(sc)));
    edit(
      (g) => {
        const members = new Map(g.notes.filter((n) => n.kind === "frame").map((n) => [n.id, contents(g, n).nodes]));
        return refit({ ...g, nodes: g.nodes.map((n) => ({ ...n, x: at.get(n.id)?.[0] ?? n.x, y: at.get(n.id)?.[1] ?? n.y })) }, members);
      },
      { layout: true },
    );
    fit();
  } catch (e) {
    toast(String(e), "error");
  }
}

export function fit() {
  camera.fit = camera.whole = true;
  repaint.request();
}
export function zoomBy(factor: number) {
  zoomAt({ x: camera.width / 2, y: camera.height / 2 }, factor);
  repaint.request();
}

/** Selects a block and brings it into view. */
export function reveal(id: string) {
  const n = active()?.nodes.find((x) => x.id === id);
  if (!n) return;
  setView("studio");
  select({ nodes: [id], edges: [] });
  centerOn(rectOf(n));
  repaint.request();
}

/** Shows a frame or a note. */
export function revealNote(id: string) {
  const n = active()?.notes.find((x) => x.id === id);
  if (!n) return;
  setView("studio");
  select({ nodes: [], edges: [], notes: [id] });
  centerOn(n);
  repaint.request();
}
export const resizeNote = (id: string, r: Rect) => edit((g) => patchNote(g, id, r), { layout: true });

/** Follows an entity of the playback, or stops with null. */
export function followEntity(id: number | null) {
  void ipc.live({ follow: id }).catch((e) => toast(String(e), "error"));
}

export function clonePlusOne(sc: Scenario, nodeId: string, name: string) {
  const n = sc.nodes.find((x) => x.id === nodeId);
  if (!n || (n.type !== "server" && n.type !== "resource_pool")) return Promise.resolve(undefined);
  const s = n.config.schedule_id ? sc.schedules.find((x) => x.id === n.config.schedule_id) : undefined;
  const now = s ? Math.max(1, ...s.values) : n.config.capacity;
  return cloneWithCapacity(sc.id, [[nodeId, Math.round(now) + 1]], name, false);
}
