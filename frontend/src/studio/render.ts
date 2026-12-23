// Canvas 2D drawing of the diagram and its live state. Everything is read
// from plain objects; nothing here triggers a React render.

import { live, trendOf } from "../lib/live";
import { capacityOf, hasInput, hasOutput, hasUnits, HOLDS, needsOf, poolsOf } from "../lib/model";
import type { Edge, Issue, Node, NodeFrame, Note, Scenario } from "../lib/types";
import { iconPath, type IconName } from "../ui/icons";
import { camera } from "./camera";
import { curve, inPort, outPort, pointAt, rectOf, type Bezier, type Point, type Rect } from "./geometry";
import { corners, noteRect, type Guide } from "./organize";

export interface Palette {
  canvas: string;
  dot: string;
  card: string;
  raised: string;
  line: string;
  lineStrong: string;
  text: string;
  text2: string;
  text3: string;
  accent: string;
  accentHi: string;
  ok: string;
  warn: string;
  bad: string;
  mcp: string;
  series: string[];
  font: string;
  mono: string;
}
export function readPalette(): Palette {
  const css = getComputedStyle(document.documentElement);
  const v = (name: string) => css.getPropertyValue(name).trim();
  return {
    canvas: v("--canvas"),
    dot: v("--dot"),
    card: v("--card"),
    raised: v("--raised"),
    line: v("--line"),
    lineStrong: v("--line-strong"),
    text: v("--text"),
    text2: v("--text-2"),
    text3: v("--text-3"),
    accent: v("--accent"),
    accentHi: v("--accent-hi"),
    ok: v("--ok"),
    warn: v("--warn"),
    bad: v("--bad"),
    mcp: v("--mcp"),
    series: Array.from({ length: 8 }, (_, i) => v(`--s${i + 1}`)),
    font: v("--font"),
    mono: v("--mono"),
  };
}

export interface Scene {
  scenario: Scenario | null;
  selectedNodes: Set<string>;
  selectedEdges: Set<string>;
  selectedNotes: Set<string>;
  hover: string | null;
  issues: Map<string, Issue["severity"]>;
  heatMap: boolean;
  sparklines: boolean;
  /** Blocks and notes being dragged. */
  drag: { ids: Set<string>; offset: Point } | null;
  link: { from: string; to: Point; target: string | null } | null;
  /** Lines that show what the dragged blocks are aligned with. */
  guides: Guide[];
  /** New size of a note while a corner is dragged. */
  resize: { id: string; rect: Rect } | null;
  marquee: Rect | null;
  ghost: { rect: Rect; label: string } | null;
  remote: { nodes: Set<string>; edges: Set<string>; at: number };
  palette: Palette;
  text: {
    subtitle: (n: Node) => string;
    edge: (e: Edge, from: Node | undefined) => string;
    int: (v: number) => string;
  };
  /** Curves of the last repaint, for hit testing. */
  curves: Map<string, Bezier>;
  /** Entities of the last repaint that can be clicked. */
  entities: { id: number; at: Point }[];
}

const PULSE_MS = 2600;
const icons = new Map<IconName, Path2D>();
const icon = (name: IconName) => {
  let p = icons.get(name);
  if (!p) icons.set(name, (p = new Path2D(iconPath(name))));
  return p;
};

const widths = new Map<string, string>();
/** Shortens a text to the available width. */
function ellipsis(c: CanvasRenderingContext2D, text: string, max: number): string {
  const key = `${c.font}|${Math.round(max)}|${text}`;
  const hit = widths.get(key);
  if (hit !== undefined) return hit;
  let out = text;
  if (c.measureText(text).width > max) {
    let n = text.length - 1;
    while (n > 1 && c.measureText(`${text.slice(0, n)}…`).width > max) n--;
    out = `${text.slice(0, n).trimEnd()}…`;
  }
  if (widths.size > 2000) widths.clear();
  widths.set(key, out);
  return out;
}

export const heatColor = (p: Palette, h: number) => (h >= 0.85 ? p.bad : h >= 0.65 ? p.warn : p.ok);
export const categoryColor = (p: Palette, i: number) => p.series[i] ?? p.text3;

function roundRect(c: CanvasRenderingContext2D, r: Rect, radius: number, grow = 0) {
  c.beginPath();
  c.roundRect(r.x - grow, r.y - grow, r.w + 2 * grow, r.h + 2 * grow, radius + grow);
}

function background(c: CanvasRenderingContext2D, p: Palette) {
  c.fillStyle = p.canvas;
  c.fillRect(0, 0, camera.width, camera.height);
  let step = 20 * camera.zoom;
  while (step < 14) step *= 2;
  const ox = -((camera.x * camera.zoom) % step);
  const oy = -((camera.y * camera.zoom) % step);
  const s = Math.min(1.6, Math.max(1, camera.zoom * 1.2));
  c.fillStyle = p.dot;
  for (let x = ox - step; x < camera.width + step; x += step)
    for (let y = oy - step; y < camera.height + step; y += step) c.fillRect(x, y, s, s);
}

function arrow(c: CanvasRenderingContext2D, b: Bezier) {
  const tip = b[3];
  const back = pointAt(b, 0.93);
  const a = Math.atan2(tip.y - back.y, tip.x - back.x);
  c.beginPath();
  c.moveTo(tip.x - 1, tip.y);
  c.lineTo(tip.x - 9 * Math.cos(a - 0.42), tip.y - 9 * Math.sin(a - 0.42));
  c.lineTo(tip.x - 9 * Math.cos(a + 0.42), tip.y - 9 * Math.sin(a + 0.42));
  c.closePath();
  c.fill();
}
function trace(c: CanvasRenderingContext2D, [a, b, d, e]: Bezier) {
  c.beginPath();
  c.moveTo(a.x, a.y);
  c.bezierCurveTo(b.x, b.y, d.x, d.y, e.x, e.y);
}

/** Marks an entity as clickable and circles the one that is followed. */
function entity(c: CanvasRenderingContext2D, s: Scene, id: number | undefined, at: Point, r = 6) {
  if (id === undefined) return;
  s.entities.push({ id, at });
  if (live.frame?.follow?.id !== id) return;
  c.strokeStyle = s.palette.accentHi;
  c.lineWidth = 1.8;
  c.beginPath();
  c.arc(at.x, at.y, r + 1, 0, Math.PI * 2);
  c.stroke();
}

/** Colored pips: busy, blocked, waiting for resources, down and free channels. */
function channels(c: CanvasRenderingContext2D, s: Scene, r: Rect, y: number, f: NodeFrame, right: number, station: boolean) {
  const p = s.palette;
  const total = Math.max(f.o, f.b);
  const shown = Math.min(total, 10);
  const size = 8;
  const states: string[] = [];
  const add = (n: number, color: string) => {
    for (let i = 0; i < n; i++) states.push(color);
  };
  add(f.down, p.text3);
  add(f.blocked, p.bad);
  add(f.starved, p.warn);
  add(Math.max(0, f.b - f.blocked - f.starved), p.ok);
  // Only some of the channels that are down hold an entity.
  const held = Math.max(0, Math.min(f.down, f.t.length - (states.length - f.down)));
  const inside = (k: number) => (!station ? undefined : k < f.down ? (k < held ? f.t[k] : undefined) : f.t[k - f.down + held])?.[1];
  let x = r.x + 12;
  for (let i = 0; i < shown && x + size < right; i++, x += size + 3) {
    c.beginPath();
    c.roundRect(x, y, size, size, 2);
    // With more channels than pips, each pip stands for a share of them.
    const k = Math.floor((i * total) / shown);
    const color = states[k];
    if (color) {
      c.fillStyle = color;
      c.fill();
      entity(c, s, inside(k), { x: x + size / 2, y: y + size / 2 });
    } else {
      c.strokeStyle = p.lineStrong;
      c.lineWidth = 1;
      c.stroke();
    }
  }
}

function tokens(c: CanvasRenderingContext2D, s: Scene, r: Rect, y: number, f: NodeFrame, right: number) {
  const p = s.palette;
  let x = r.x + 12;
  let shown = 0;
  const badge = 30;
  for (const [cat, id] of f.t) {
    if (x + 8 > right - (f.q > f.t.length ? badge : 0)) break;
    c.fillStyle = categoryColor(p, cat);
    c.beginPath();
    c.arc(x + 3.5, y + 4, 3.5, 0, Math.PI * 2);
    c.fill();
    entity(c, s, id, { x: x + 3.5, y: y + 4 }, 4);
    x += 9;
    shown++;
  }
  if (f.q > shown) {
    c.font = `600 9.5px ${p.mono}`;
    c.fillStyle = p.text2;
    c.textAlign = "left";
    c.fillText(`+${f.q - shown}`, x + 1, y + 7.5);
  }
}

/** Splits a name in at most two lines at a word boundary. */
function twoLines(c: CanvasRenderingContext2D, text: string, w: number): [string, string?] {
  if (c.measureText(text).width <= w) return [text];
  const words = text.split(" ");
  let first = words.shift() ?? "";
  while (words.length && c.measureText(`${first} ${words[0]}`).width <= w) first += ` ${words.shift()}`;
  return words.length ? [ellipsis(c, first, w), ellipsis(c, words.join(" "), w)] : [ellipsis(c, first, w)];
}
/** Occupied share of a queue; unlimited queues saturate progressively. */
const queueFill = (n: Node, f: NodeFrame | null) => {
  if (!f || !HOLDS.has(n.type)) return 0;
  const cap = n.type === "queue" ? n.config.capacity : n.type === "batch" && !n.config.by_category ? n.config.size : undefined;
  return cap ? Math.min(1, f.q / cap) : f.q / (f.q + 6);
};
function loadBar(c: CanvasRenderingContext2D, p: Palette, r: Rect, share: number) {
  roundRect(c, r, r.h / 2);
  c.fillStyle = p.line;
  c.fill();
  if (share <= 0.005) return;
  roundRect(c, { ...r, w: Math.max(r.h, r.w * share) }, r.h / 2);
  c.fillStyle = heatColor(p, share);
  c.fill();
}

/** Entities inside a block in the last snapshots, behind its figures. */
function trend(c: CanvasRenderingContext2D, p: Palette, id: string, r: Rect) {
  const v = trendOf(id);
  if (v.length < 3) return;
  const max = Math.max(...v, 3);
  const [base, height] = [r.y + r.h - 1, 34];
  c.save();
  roundRect(c, r, 5, -1);
  c.clip();
  c.beginPath();
  c.moveTo(r.x, base);
  v.forEach((n, i) => c.lineTo(r.x + (i / (v.length - 1)) * r.w, base - (n / max) * height));
  c.lineTo(r.x + r.w, base);
  c.closePath();
  c.globalAlpha = 0.13;
  c.fillStyle = p.accentHi;
  c.fill();
  c.restore();
}

export const noteColor = (p: Palette, i: number) => (i ? (p.series[i - 1] ?? p.text3) : p.text3);

/** Lines of a text in a width, with an ellipsis when they do not fit. */
function lines(c: CanvasRenderingContext2D, text: string, width: number, max: number): string[] {
  const out: string[] = [];
  for (const paragraph of text.split("\n")) {
    let line = "";
    for (const word of paragraph.split(" ")) {
      const next = line ? `${line} ${word}` : word;
      if (line && c.measureText(next).width > width) {
        out.push(line);
        line = word;
      } else line = next;
    }
    out.push(line);
  }
  const shown = out.slice(0, Math.max(1, max)).map((l) => ellipsis(c, l, width));
  if (out.length > shown.length) shown[shown.length - 1] = ellipsis(c, `${shown[shown.length - 1]} ${out[shown.length]}…`, width);
  return shown;
}

function drawNote(c: CanvasRenderingContext2D, s: Scene, n: Note, r: Rect) {
  const p = s.palette;
  const color = noteColor(p, n.color);
  const selected = s.selectedNotes.has(n.id);
  const frame = n.kind === "frame";
  roundRect(c, r, frame ? 8 : 4);
  c.fillStyle = `color-mix(in srgb, ${color} ${frame ? 6 : 16}%, ${frame ? "transparent" : p.canvas})`;
  c.fill();
  c.strokeStyle = selected ? p.accentHi : s.hover === n.id ? color : `color-mix(in srgb, ${color} ${frame ? 55 : 40}%, transparent)`;
  c.lineWidth = selected ? 1.8 : 1.2;
  c.stroke();
  c.save();
  roundRect(c, r, 4);
  c.clip();
  c.fillStyle = p.text;
  c.textAlign = "left";
  if (frame) {
    // The title stays readable when the whole diagram is on screen.
    const size = Math.min(26, Math.max(13, 11 / camera.zoom));
    c.font = `600 ${size.toFixed(1)}px ${p.font}`;
    c.fillText(ellipsis(c, n.text, r.w - 24), r.x + 12, r.y + 9 + size * 0.85);
  } else {
    c.font = `12px ${p.font}`;
    lines(c, n.text, r.w - 20, Math.floor((r.h - 12) / 17)).forEach((l, i) => c.fillText(l, r.x + 10, r.y + 20 + i * 17));
  }
  c.restore();
}

function handles(c: CanvasRenderingContext2D, p: Palette, r: Rect) {
  const size = 7 / camera.zoom;
  for (const [, q] of corners(r)) {
    c.beginPath();
    c.rect(q.x - size / 2, q.y - size / 2, size, size);
    c.fillStyle = p.canvas;
    c.fill();
    c.strokeStyle = p.accentHi;
    c.lineWidth = 1.5 / camera.zoom;
    c.stroke();
  }
}

function drawNode(c: CanvasRenderingContext2D, s: Scene, sc: Scenario, n: Node, r: Rect, now: number) {
  const p = s.palette;
  const at = live.nodeAt.get(n.id);
  const f = live.index?.scenario_id === sc.id && at !== undefined ? (live.frame?.nodes[at] ?? null) : null;
  const heat = f && (hasUnits(n) || HOLDS.has(n.type)) ? f.h : 0;
  const selected = s.selectedNodes.has(n.id);
  const pulse = s.remote.nodes.has(n.id) ? Math.max(0, 1 - (now - s.remote.at) / PULSE_MS) : 0;
  const detail = camera.zoom >= 0.62;

  if (heat > 0.3 || s.heatMap) {
    const k = Math.min(1, s.heatMap ? 0.25 + heat : (heat - 0.3) / 0.7);
    c.strokeStyle = heatColor(p, heat);
    for (const [grow, alpha] of [
      [2, 0.34],
      [5, 0.18],
      [9, 0.08],
    ]) {
      c.globalAlpha = alpha * k;
      c.lineWidth = grow * 1.1;
      roundRect(c, r, 6, grow / 2);
      c.stroke();
    }
    c.globalAlpha = 1;
  }
  if (pulse > 0) {
    c.strokeStyle = p.mcp;
    c.globalAlpha = pulse;
    c.lineWidth = 2;
    roundRect(c, r, 6, 3 + (1 - pulse) * 8);
    c.stroke();
    c.globalAlpha = 1;
  }
  roundRect(c, r, 6);
  c.fillStyle = p.card;
  c.fill();
  if (s.heatMap && f) {
    c.globalAlpha = 0.12 + 0.2 * heat;
    c.fillStyle = heatColor(p, heat);
    c.fill();
    c.globalAlpha = 1;
  }
  if (s.sparklines && detail && f && (hasUnits(n) || HOLDS.has(n.type) || n.type === "delay")) trend(c, p, n.id, r);
  const followed = f !== null && live.frame?.follow?.now?.node === at;
  if (followed) {
    c.strokeStyle = p.accentHi;
    c.lineWidth = 1.6;
    c.setLineDash([4, 3]);
    roundRect(c, r, 6, 4);
    c.stroke();
    c.setLineDash([]);
  }
  roundRect(c, r, 6);
  c.lineWidth = selected ? 1.6 : 1;
  c.strokeStyle = selected ? p.accentHi : s.hover === n.id ? p.lineStrong : p.line;
  c.stroke();

  if (!detail) {
    // Far away only the name, the live figure and the load stay readable.
    c.textAlign = "left";
    c.fillStyle = p.text;
    c.font = `600 17px ${p.font}`;
    const [first, second] = twoLines(c, n.name, r.w - 18);
    c.fillText(first, r.x + 9, r.y + 21);
    if (second) c.fillText(second, r.x + 9, r.y + 40);
    c.font = `600 15px ${p.mono}`;
    c.fillStyle = p.text2;
    const station = hasUnits(n);
    const waits = HOLDS.has(n.type);
    const figure = station ? `${f?.b ?? 0}/${f?.o ?? capacityOf(sc, n) ?? 0}` : waits ? s.text.int(f?.q ?? 0) : n.type === "router" ? "" : s.text.int((n.type === "delay" ? f?.b : f?.n) ?? 0);
    c.fillText(figure, r.x + 9, r.y + 62);
    const after = r.x + 17 + (figure ? c.measureText(figure).width : 0);
    if (station || waits) {
      const load = station ? Math.min(1, f?.u ?? 0) : queueFill(n, f);
      loadBar(c, p, { x: after, y: r.y + 53, w: r.x + r.w - 10 - after, h: 7 }, load);
    }
    const issue = s.issues.get(n.id);
    if (issue) {
      c.fillStyle = issue === "error" ? p.bad : p.warn;
      c.beginPath();
      c.arc(r.x + r.w - 4, r.y + 4, 7, 0, Math.PI * 2);
      c.fill();
    }
  } else {
    // Heading: icon, name and type.
    c.save();
    c.translate(r.x + 10, r.y + 9);
    c.strokeStyle = selected ? p.accentHi : p.text2;
    c.lineWidth = 1.3;
    c.lineCap = "round";
    c.lineJoin = "round";
    c.stroke(icon(n.type));
    c.restore();
    c.textAlign = "left";
    c.fillStyle = p.text;
    c.font = `600 12px ${p.font}`;
    const issue = s.issues.get(n.id);
    c.fillText(ellipsis(c, n.name, r.w - 42 - (issue ? 14 : 0)), r.x + 32, r.y + 18);
    c.fillStyle = p.text3;
    c.font = `10px ${p.font}`;
    c.fillText(ellipsis(c, s.text.subtitle(n), r.w - 42), r.x + 32, r.y + 31);
    if (issue) {
      c.fillStyle = issue === "error" ? p.bad : p.warn;
      c.beginPath();
      c.arc(r.x + r.w - 12, r.y + 13, 5.5, 0, Math.PI * 2);
      c.fill();
      c.fillStyle = p.canvas;
      c.font = `700 9px ${p.font}`;
      c.textAlign = "center";
      c.fillText("!", r.x + r.w - 12, r.y + 16.2);
    }

    c.textAlign = "right";
    c.font = `600 11px ${p.mono}`;
    const right = r.x + r.w - 10;
    if (hasUnits(n)) {
      const y = r.y + 41;
      const label = f ? `${f.b}/${f.o}` : `0/${capacityOf(sc, n) ?? 0}`;
      const extra = f && f.q > 0 ? `${s.text.int(f.q)} · ` : "";
      c.fillStyle = p.text;
      c.fillText(extra + label, right, y + 8);
      channels(c, s, r, y, f ?? { q: 0, b: 0, o: Math.min(200, capacityOf(sc, n) ?? 0), blocked: 0, starved: 0, down: 0, h: 0, u: 0, n: 0, l: 0, w: 0, t: [] }, right - 12 - c.measureText(extra + label).width, n.type === "server");
      // Mean utilisation since the warm-up.
      const u = Math.min(1, f?.u ?? 0);
      loadBar(c, p, { x: r.x + 12, y: r.y + 59, w: r.w - 56, h: 4 }, u);
      c.font = `10px ${p.mono}`;
      c.textAlign = "right";
      c.fillStyle = p.text2;
      c.fillText(`${Math.round(u * 100)}%`, right, r.y + 64);
    } else if (HOLDS.has(n.type)) {
      c.fillStyle = p.text;
      const label = f ? s.text.int(f.q) : "0";
      const cap = n.type === "queue" ? n.config.capacity : n.type === "batch" && !n.config.by_category ? n.config.size : undefined;
      const text = cap !== undefined ? `${label}/${cap}` : label;
      c.fillText(text, right, r.y + 49);
      if (f) tokens(c, s, r, r.y + 41, f, right - 8 - c.measureText(text).width);
      loadBar(c, p, { x: r.x + 12, y: r.y + 59, w: r.w - 22, h: 4 }, queueFill(n, f));
    } else if (n.type === "delay") {
      // Everybody inside advances at the same time.
      const label = s.text.int(f?.b ?? 0);
      c.fillStyle = p.text;
      c.fillText(label, right, r.y + 51);
      if (f) tokens(c, s, r, r.y + 43, { ...f, q: f.b }, right - 8 - c.measureText(label).width);
    } else if (n.type !== "router") {
      c.fillStyle = p.text2;
      c.fillText(f ? s.text.int(f.n) : "0", right, r.y + 51);
    }
    c.textAlign = "left";
  }

  // Ports.
  c.lineWidth = 1.4;
  const port = (q: Point, hot: boolean) => {
    c.beginPath();
    c.arc(q.x, q.y, hot ? 5.5 : 3.8, 0, Math.PI * 2);
    c.fillStyle = hot ? p.accentHi : p.raised;
    c.fill();
    c.strokeStyle = hot ? p.accentHi : p.text3;
    c.stroke();
  };
  if (hasOutput(n)) port(outPort(r), s.link?.from === n.id || s.hover === `port:${n.id}`);
  if (hasInput(n)) port(inPort(r), s.link?.target === n.id);
}

/** Draws one frame; true when an animation needs another one. */
export function draw(c: CanvasRenderingContext2D, s: Scene, dpr: number, now: number): boolean {
  const p = s.palette;
  c.setTransform(dpr, 0, 0, dpr, 0, 0);
  background(c, p);
  s.curves.clear();
  s.entities = [];
  const sc = s.scenario;
  if (!sc) return false;
  const z = camera.zoom;
  c.setTransform(dpr * z, 0, 0, dpr * z, -camera.x * z * dpr, -camera.y * z * dpr);

  const rects = new Map<string, Rect>();
  const byId = new Map<string, Node>();
  for (const n of sc.nodes) {
    rects.set(n.id, rectOf(n, s.drag?.ids.has(n.id) ? s.drag.offset : undefined));
    byId.set(n.id, n);
  }
  const mine = live.index?.scenario_id === sc.id;
  const heatOf = (id: string) => {
    const i = mine ? live.nodeAt.get(id) : undefined;
    return i !== undefined ? (live.frame?.nodes[i]?.h ?? 0) : 0;
  };

  if (s.heatMap && mine) {
    for (const [id, r] of rects) {
      const h = heatOf(id);
      if (h < 0.15) continue;
      const [cx, cy] = [r.x + r.w / 2, r.y + r.h / 2];
      const g = c.createRadialGradient(cx, cy, 20, cx, cy, 90 + 110 * h);
      const color = heatColor(p, h);
      g.addColorStop(0, `color-mix(in srgb, ${color} ${Math.round(12 + 26 * h)}%, transparent)`);
      g.addColorStop(1, `color-mix(in srgb, ${color} 0%, transparent)`);
      c.fillStyle = g;
      c.fillRect(cx - 220, cy - 220, 440, 440);
    }
  }

  const placed = (n: Note) => (s.resize?.id === n.id ? s.resize.rect : noteRect(n, s.drag?.ids.has(n.id) ? s.drag.offset : undefined));
  for (const kind of ["frame", "note"] as const) for (const n of sc.notes) if (n.kind === kind) drawNote(c, s, n, placed(n));

  // Shared resources: dotted links to the blocks that take them.
  c.setLineDash([2, 4]);
  c.lineWidth = 1;
  c.strokeStyle = p.lineStrong;
  for (const n of sc.nodes) {
    const to = rects.get(n.id);
    for (const id of needsOf(n).flatMap(poolsOf)) {
      const from = rects.get(id);
      if (!from || !to) continue;
      const below = from.y > to.y;
      const a = { x: from.x + from.w / 2, y: below ? from.y : from.y + from.h };
      const b = { x: to.x + to.w / 2, y: below ? to.y + to.h : to.y };
      const m = (a.y + b.y) / 2;
      trace(c, [a, { x: a.x, y: m }, { x: b.x, y: m }, b]);
      c.stroke();
    }
  }
  c.setLineDash([]);

  let animating = false;
  const pulseEdges = Math.max(0, 1 - (now - s.remote.at) / PULSE_MS);
  if (pulseEdges > 0 && s.remote.nodes.size + s.remote.edges.size > 0) animating = true;
  for (const e of sc.edges) {
    const [a, b] = [rects.get(e.from), rects.get(e.to)];
    if (!a || !b) continue;
    const q = curve(outPort(a), inPort(b));
    s.curves.set(e.id, q);
    const selected = s.selectedEdges.has(e.id);
    const remote = pulseEdges > 0 && s.remote.edges.has(e.id);
    const h = s.heatMap ? heatOf(e.to) : 0;
    const color = remote ? p.mcp : selected ? p.accentHi : s.hover === e.id ? p.text2 : h > 0.3 ? heatColor(p, h) : p.lineStrong;
    c.strokeStyle = color;
    c.fillStyle = color;
    c.lineWidth = selected || remote ? 2.2 : 1.5;
    trace(c, q);
    c.stroke();
    arrow(c, q);
    if (z >= 0.4) {
      const text = s.text.edge(e, byId.get(e.from));
      if (text) {
        const m = pointAt(q, 0.5);
        const size = Math.max(10, 9 / z);
        c.font = `${size.toFixed(1)}px ${p.mono}`;
        const short = ellipsis(c, text, 120);
        const w = c.measureText(short).width + size;
        // A label wider than the gap between two blocks would cover their text.
        const gap = b.x - (a.x + a.w);
        if (!selected && Math.abs(b.y - a.y) < 60 && gap > 0 && gap < w) continue;
        roundRect(c, { x: m.x - w / 2, y: m.y - size * 0.8, w, h: size * 1.6 }, 4);
        c.fillStyle = p.canvas;
        c.fill();
        c.strokeStyle = selected ? p.accentHi : p.line;
        c.lineWidth = 1;
        c.stroke();
        c.fillStyle = p.text2;
        c.textAlign = "center";
        c.fillText(short, m.x, m.y + size * 0.35);
        c.textAlign = "left";
      }
    }
  }

  // Entities in transit.
  if (live.particles.length) {
    const alive = [];
    for (const it of live.particles) {
      const t = (now - it.start) / it.duration;
      if (t >= 1) continue;
      alive.push(it);
      if (t < 0 || !mine) continue;
      const q = s.curves.get(it.edge);
      if (!q) continue;
      const pos = pointAt(q, t < 0.5 ? 2 * t * t : 1 - 2 * (1 - t) * (1 - t));
      c.fillStyle = categoryColor(p, it.category);
      c.beginPath();
      c.arc(pos.x, pos.y, (it.priority > 0 ? 4.6 : 3.8) * Math.max(1, 0.75 / z), 0, Math.PI * 2);
      c.fill();
      if (it.priority > 0) {
        c.strokeStyle = p.text;
        c.lineWidth = 1.2;
        c.stroke();
      }
      entity(c, s, it.entity, pos, 5);
    }
    live.particles = alive;
    animating ||= alive.length > 0;
  }

  for (const n of sc.nodes) {
    const r = rects.get(n.id);
    if (r) drawNode(c, s, sc, n, r, now);
  }

  if (s.selectedNotes.size === 1 && !s.selectedNodes.size) {
    const n = sc.notes.find((x) => s.selectedNotes.has(x.id));
    if (n) handles(c, p, placed(n));
  }
  for (const g of s.guides) {
    c.strokeStyle = p.accentHi;
    c.lineWidth = 1 / z;
    c.beginPath();
    if (g.axis === "x") {
      c.moveTo(g.at, g.from - 12);
      c.lineTo(g.at, g.to + 12);
    } else {
      c.moveTo(g.from - 12, g.at);
      c.lineTo(g.to + 12, g.at);
    }
    c.stroke();
  }

  if (s.link) {
    const from = rects.get(s.link.from);
    const target = s.link.target ? rects.get(s.link.target) : undefined;
    if (from) {
      const q = curve(outPort(from), target ? inPort(target) : s.link.to);
      c.strokeStyle = p.accentHi;
      c.fillStyle = p.accentHi;
      c.lineWidth = 2;
      c.setLineDash(target ? [] : [5, 4]);
      trace(c, q);
      c.stroke();
      c.setLineDash([]);
      arrow(c, q);
    }
  }
  if (s.ghost) {
    roundRect(c, s.ghost.rect, 6);
    c.globalAlpha = 0.8;
    c.fillStyle = p.card;
    c.fill();
    c.strokeStyle = p.accentHi;
    c.setLineDash([5, 4]);
    c.lineWidth = 1.3;
    c.stroke();
    c.setLineDash([]);
    c.fillStyle = p.text;
    c.font = `600 12px ${p.font}`;
    c.textAlign = "center";
    c.fillText(s.ghost.label, s.ghost.rect.x + s.ghost.rect.w / 2, s.ghost.rect.y + s.ghost.rect.h / 2 + 4);
    c.textAlign = "left";
    c.globalAlpha = 1;
  }
  if (s.marquee) {
    c.beginPath();
    c.rect(s.marquee.x, s.marquee.y, s.marquee.w, s.marquee.h);
    c.fillStyle = `color-mix(in srgb, ${p.accentHi} 12%, transparent)`;
    c.fill();
    c.strokeStyle = p.accentHi;
    c.lineWidth = 1 / z;
    c.stroke();
  }
  return animating;
}
