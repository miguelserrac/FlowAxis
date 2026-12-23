// Pure operations that keep large diagrams tidy: alignment, guides, frames.

import { freshId } from "../lib/model";
import type { Graph, Note } from "../lib/types";
import { bounds, rectOf, SIZE, type Point, type Rect } from "./geometry";

export type Alignment = "left" | "center" | "right" | "top" | "middle" | "bottom";
export const ALIGNMENTS: Alignment[] = ["left", "center", "right", "top", "middle", "bottom"];
export type Axis = "horizontal" | "vertical";

/** Room around the blocks of a frame; its title takes the top. */
const PAD = 24;
const TITLE = 44;
export const NOTE_SIZE = { frame: [360, 220], note: [200, 100] } as const;
export const MIN_NOTE = 40;

export const noteRect = (n: Note, offset?: Point): Rect => ({ x: n.x + (offset?.x ?? 0), y: n.y + (offset?.y ?? 0), w: n.w, h: n.h });

/** Lines up blocks by one of their sides or by their centre. */
export function align(g: Graph, ids: string[], how: Alignment): Graph {
  const chosen = new Set(ids);
  const box = bounds(g.nodes.filter((n) => chosen.has(n.id)));
  if (!box || chosen.size < 2) return g;
  const [w, h] = SIZE;
  const at = {
    left: { x: box.x },
    center: { x: Math.round(box.x + box.w / 2 - w / 2) },
    right: { x: box.x + box.w - w },
    top: { y: box.y },
    middle: { y: Math.round(box.y + box.h / 2 - h / 2) },
    bottom: { y: box.y + box.h - h },
  }[how];
  return { ...g, nodes: g.nodes.map((n) => (chosen.has(n.id) ? { ...n, ...at } : n)) };
}

/** Leaves the same distance between blocks; the outer ones stay. */
export function distribute(g: Graph, ids: string[], axis: Axis): Graph {
  const chosen = new Set(ids);
  const key = axis === "horizontal" ? "x" : "y";
  const list = g.nodes.filter((n) => chosen.has(n.id)).sort((a, b) => a[key] - b[key]);
  if (list.length < 3) return g;
  const [from, to] = [list[0][key], list[list.length - 1][key]];
  const at = new Map(list.map((n, i) => [n.id, Math.round(from + ((to - from) * i) / (list.length - 1))]));
  return { ...g, nodes: g.nodes.map((n) => (at.has(n.id) ? { ...n, [key]: at.get(n.id) } : n)) };
}

export interface Guide {
  axis: "x" | "y";
  at: number;
  from: number;
  to: number;
}

/**
 * Lines up a moving rectangle with others that are close to being aligned.
 * Returns the correction and the lines to show.
 */
export function guides(moving: Rect, others: Rect[], reach: number): { dx: number | null; dy: number | null; lines: Guide[] } {
  const stops = (r: Rect, axis: "x" | "y") => (axis === "x" ? [r.x, r.x + r.w / 2, r.x + r.w] : [r.y, r.y + r.h / 2, r.y + r.h]);
  const nearest = (axis: "x" | "y"): number | null => {
    let best: number | null = null;
    for (const o of others) {
      const [mine, theirs] = [stops(moving, axis), stops(o, axis)];
      // A side is compared with a side, and a centre with a centre.
      for (const [i, j] of [[0, 0], [1, 1], [2, 2], [0, 2], [2, 0]]) {
        const d = theirs[j] - mine[i];
        if (Math.abs(d) <= reach && (best === null || Math.abs(d) < Math.abs(best))) best = d;
      }
    }
    return best;
  };
  const [dx, dy] = [nearest("x"), nearest("y")];
  const placed = { ...moving, x: moving.x + (dx ?? 0), y: moving.y + (dy ?? 0) };
  const lines: Guide[] = [];
  for (const axis of ["x", "y"] as const) {
    if ((axis === "x" ? dx : dy) === null) continue;
    const matches = stops(placed, axis).map((at) => ({ at, same: others.filter((o) => stops(o, axis).some((s) => Math.abs(s - at) < 0.5)) }));
    // The line of the centres would cross the names; the sides are enough.
    if (matches[0].same.length && matches[2].same.length) matches.splice(1, 1);
    for (const { at, same } of matches) {
      if (!same.length) continue;
      const spans = [placed, ...same].map((r) => (axis === "x" ? [r.y, r.y + r.h] : [r.x, r.x + r.w]));
      lines.push({ axis, at, from: Math.min(...spans.map((s) => s[0])), to: Math.max(...spans.map((s) => s[1])) });
    }
  }
  return { dx, dy, lines };
}

export const within = (a: Rect, b: Rect) => a.x >= b.x && a.y >= b.y && a.x + a.w <= b.x + b.w && a.y + a.h <= b.y + b.h;

/** Blocks and notes completely inside a frame: they move with it. */
export function contents(g: Graph, frame: Note): { nodes: string[]; notes: string[] } {
  const box = noteRect(frame);
  return {
    nodes: g.nodes.filter((n) => within(rectOf(n), box)).map((n) => n.id),
    notes: g.notes.filter((n) => n.id !== frame.id && within(noteRect(n), box)).map((n) => n.id),
  };
}

export function createNote(g: Graph, kind: Note["kind"], text: string, x: number, y: number): Note {
  const [w, h] = NOTE_SIZE[kind];
  return { id: freshId(kind, g.notes.map((n) => n.id)), kind, x, y, w, h, text, color: kind === "note" ? 4 : 0 };
}

const around = (r: Rect): Rect => ({ x: r.x - PAD, y: r.y - TITLE, w: r.w + 2 * PAD, h: r.h + TITLE + PAD });
/** Frame around some blocks, or nothing without blocks. */
export function frameAround(g: Graph, ids: string[], text: string): Note | null {
  const box = bounds(g.nodes.filter((n) => ids.includes(n.id)));
  return box && { ...createNote(g, "frame", text, 0, 0), ...around(box) };
}
/** Adjusts frames to the blocks that they had in another state of the diagram. */
export function refit(g: Graph, members: Map<string, string[]>): Graph {
  return {
    ...g,
    notes: g.notes.map((n) => {
      const box = bounds(g.nodes.filter((x) => members.get(n.id)?.includes(x.id)));
      return box ? { ...n, ...around(box) } : n;
    }),
  };
}

export const patchNote = (g: Graph, id: string, change: Partial<Note>): Graph => ({ ...g, notes: g.notes.map((n) => (n.id === id ? { ...n, ...change } : n)) });

export type Corner = "nw" | "ne" | "sw" | "se";
/** Rectangle after dragging one of its corners. */
export function resized(r: Rect, corner: Corner, to: Point): Rect {
  const [left, top] = [corner[1] === "w", corner[0] === "n"];
  const x = left ? Math.min(to.x, r.x + r.w - MIN_NOTE) : r.x;
  const y = top ? Math.min(to.y, r.y + r.h - MIN_NOTE) : r.y;
  return {
    x,
    y,
    w: left ? r.x + r.w - x : Math.max(MIN_NOTE, to.x - r.x),
    h: top ? r.y + r.h - y : Math.max(MIN_NOTE, to.y - r.y),
  };
}
export const corners = (r: Rect): [Corner, Point][] => [
  ["nw", { x: r.x, y: r.y }],
  ["ne", { x: r.x + r.w, y: r.y }],
  ["sw", { x: r.x, y: r.y + r.h }],
  ["se", { x: r.x + r.w, y: r.y + r.h }],
];
