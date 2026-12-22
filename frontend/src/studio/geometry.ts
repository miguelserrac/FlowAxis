import { hasInput, hasOutput } from "../lib/model";
import type { Edge, Graph, Node, NodeType } from "../lib/types";

export interface Point {
  x: number;
  y: number;
}
export interface Rect extends Point {
  w: number;
  h: number;
}
export type Bezier = [Point, Point, Point, Point];

/** Every block has the same size so that rows of the diagram stay straight. */
const W = 162;
const H = 72;
export const SIZES: Record<NodeType, [number, number]> = {
  source: [W, H],
  queue: [W, H],
  server: [W, H],
  router: [W, H],
  resource_pool: [W, H],
  sink: [W, H],
};
export const GRID = 10;
export const snap = (v: number) => Math.round(v / GRID) * GRID;

export const rectOf = (n: Node, offset?: Point): Rect => {
  const [w, h] = SIZES[n.type];
  return { x: n.x + (offset?.x ?? 0), y: n.y + (offset?.y ?? 0), w, h };
};
export const outPort = (r: Rect): Point => ({ x: r.x + r.w, y: r.y + r.h / 2 });
export const inPort = (r: Rect): Point => ({ x: r.x, y: r.y + r.h / 2 });

export function curve(a: Point, b: Point): Bezier {
  const dx = b.x - a.x;
  // Backward connections need wide loops to leave and enter sideways.
  const reach = dx > 0 ? Math.max(36, dx * 0.5) : Math.min(220, 70 - dx * 0.35);
  const lift = dx > 0 || Math.abs(b.y - a.y) > 60 ? 0 : 110;
  return [a, { x: a.x + reach, y: a.y + lift }, { x: b.x - reach, y: b.y + lift }, b];
}
export function pointAt([a, b, c, d]: Bezier, t: number): Point {
  const u = 1 - t;
  const [k0, k1, k2, k3] = [u * u * u, 3 * u * u * t, 3 * u * t * t, t * t * t];
  return { x: k0 * a.x + k1 * b.x + k2 * c.x + k3 * d.x, y: k0 * a.y + k1 * b.y + k2 * c.y + k3 * d.y };
}
export function distanceTo(c: Bezier, p: Point): number {
  let best = Infinity;
  let prev = c[0];
  for (let i = 1; i <= 24; i++) {
    const q = pointAt(c, i / 24);
    const [vx, vy] = [q.x - prev.x, q.y - prev.y];
    const len = vx * vx + vy * vy || 1;
    const t = Math.max(0, Math.min(1, ((p.x - prev.x) * vx + (p.y - prev.y) * vy) / len));
    best = Math.min(best, Math.hypot(p.x - prev.x - vx * t, p.y - prev.y - vy * t));
    prev = q;
  }
  return best;
}
export const inside = (r: Rect, p: Point, pad = 0) => p.x >= r.x - pad && p.x <= r.x + r.w + pad && p.y >= r.y - pad && p.y <= r.y + r.h + pad;
export const overlaps = (a: Rect, b: Rect) => a.x < b.x + b.w && b.x < a.x + a.w && a.y < b.y + b.h && b.y < a.y + a.h;

export function bounds(nodes: Node[]): Rect | null {
  if (!nodes.length) return null;
  const rs = nodes.map((n) => rectOf(n));
  const x = Math.min(...rs.map((r) => r.x));
  const y = Math.min(...rs.map((r) => r.y));
  return { x, y, w: Math.max(...rs.map((r) => r.x + r.w)) - x, h: Math.max(...rs.map((r) => r.y + r.h)) - y };
}

export type Hit = { type: "port"; id: string } | { type: "node"; id: string } | { type: "edge"; id: string } | null;
export function hitTest(g: Graph, curves: Map<string, Bezier>, p: Point, zoom: number): Hit {
  for (let i = g.nodes.length - 1; i >= 0; i--) {
    const n = g.nodes[i];
    const r = rectOf(n);
    if (hasOutput(n)) {
      const q = outPort(r);
      if (Math.hypot(q.x - p.x, q.y - p.y) <= Math.max(9, 9 / zoom)) return { type: "port", id: n.id };
    }
    if (inside(r, p)) return { type: "node", id: n.id };
  }
  let best: Edge | null = null;
  let dist = 7 / zoom;
  for (const e of g.edges) {
    const c = curves.get(e.id);
    const d = c ? distanceTo(c, p) : Infinity;
    if (d < dist) [best, dist] = [e, d];
  }
  return best ? { type: "edge", id: best.id } : null;
}
/** Node that would receive a connection dropped at `p`. */
export function dropTarget(g: Graph, p: Point, from: string): Node | null {
  for (let i = g.nodes.length - 1; i >= 0; i--) {
    const n = g.nodes[i];
    if (n.id !== from && hasInput(n) && inside(rectOf(n), p, 12)) return n;
  }
  return null;
}

