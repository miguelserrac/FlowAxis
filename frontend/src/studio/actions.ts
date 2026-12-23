// Editing actions of the diagram, shared by the canvas, the menus and the
// command palette. They work on the active scenario of the store.

import { ipc } from "../lib/ipc";
import { repaint } from "../lib/live";
import { duplicate, patchNode, removeItems } from "../lib/model";
import { activeOf, cloneWithCapacity, edit, select, setView, store, toast } from "../lib/store";
import type { Graph, Scenario } from "../lib/types";
import { camera, centerOn, zoomAt } from "./camera";
import { rectOf } from "./geometry";

/** Copied blocks, with the graph they came from. */
let clipboard: { graph: Graph; ids: string[] } | null = null;
export const canPaste = () => clipboard !== null;

const active = () => activeOf(store.get().project);
const graphOf = (sc: Scenario): Graph => ({ nodes: sc.nodes, edges: sc.edges, schedules: sc.schedules });

export function removeSelection() {
  const { selection } = store.get();
  if (selection.nodes.length + selection.edges.length) edit((g) => removeItems(g, selection.nodes, selection.edges));
  if (!active()?.locked) select({ nodes: [], edges: [] });
}

function mergeById<T extends { id: string }>(a: T[], b: T[]): T[] {
  const ids = new Set(a.map((x) => x.id));
  return [...a, ...b.filter((x) => !ids.has(x.id))];
}

function copyOf(source: { graph: Graph; ids: string[] }) {
  let created: string[] = [];
  edit((g) => {
    const r = duplicate(
      { ...g, nodes: mergeById(g.nodes, source.graph.nodes), edges: mergeById(g.edges, source.graph.edges), schedules: mergeById(g.schedules, source.graph.schedules) },
      source.ids,
    );
    created = r.created;
    const keep = new Set(g.nodes.map((n) => n.id).concat(created));
    const known = new Set(g.edges.map((e) => e.id));
    const nodes = r.graph.nodes.filter((n) => keep.has(n.id));
    const used = JSON.stringify(nodes.filter((n) => created.includes(n.id)));
    return {
      nodes,
      edges: r.graph.edges.filter((e) => known.has(e.id) || (created.includes(e.from) && created.includes(e.to))),
      // Blocks pasted into another scenario bring the schedules they use.
      schedules: r.graph.schedules.filter((s) => g.schedules.includes(s) || used.includes(JSON.stringify(s.id))),
    };
  });
  if (created.length) select({ nodes: created, edges: [] });
}

export function copySelection() {
  const sc = active();
  const { nodes } = store.get().selection;
  if (sc && nodes.length) clipboard = { graph: graphOf(sc), ids: [...nodes] };
}
export function cutSelection() {
  copySelection();
  if (store.get().selection.nodes.length) removeSelection();
}
export function paste() {
  if (clipboard) copyOf(clipboard);
}
export function duplicateSelection() {
  const sc = active();
  const { nodes } = store.get().selection;
  if (sc && nodes.length) copyOf({ graph: graphOf(sc), ids: nodes });
}
export const selectAll = () => select({ nodes: active()?.nodes.map((n) => n.id) ?? [], edges: [] });

export function move(ids: Set<string>, dx: number, dy: number, merge?: string) {
  edit((g) => [...ids].reduce((acc, id) => patchNode(acc, id, (n) => ({ ...n, x: n.x + dx, y: n.y + dy })), g), { layout: true, merge });
}

/** Tidies the whole diagram. */
export async function arrange() {
  const sc = active();
  if (!sc) return;
  try {
    const at = new Map(await ipc.layout(graphOf(sc)));
    edit((g) => ({ ...g, nodes: g.nodes.map((n) => ({ ...n, x: at.get(n.id)?.[0] ?? n.x, y: at.get(n.id)?.[1] ?? n.y })) }), { layout: true });
    fit();
  } catch (e) {
    toast(String(e), "error");
  }
}

export function fit() {
  camera.fit = true;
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

export function clonePlusOne(sc: Scenario, nodeId: string, name: string) {
  const n = sc.nodes.find((x) => x.id === nodeId);
  if (!n || (n.type !== "server" && n.type !== "resource_pool")) return Promise.resolve(undefined);
  const s = n.config.schedule_id ? sc.schedules.find((x) => x.id === n.config.schedule_id) : undefined;
  const now = s ? Math.max(1, ...s.values) : n.config.capacity;
  return cloneWithCapacity(sc.id, [[nodeId, Math.round(now) + 1]], name, false);
}
