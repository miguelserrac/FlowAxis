// Live playback buffer. Frames arrive about thirty times per second and are
// written to a mutable object that the canvas reads on every repaint; React
// only receives a snapshot about five times per second.

import { createStore, useStore } from "./create";
import type { FollowFrame, LiveIndex, LiveKpis, NodeFrame, StateFrame } from "./types";

export interface Particle {
  edge: string;
  category: number;
  priority: number;
  entity: number;
  start: number;
  duration: number;
}

const MAX_PARTICLES = 420;
/** At high speed most trips are skipped: more would only be noise. */
const MAX_FAST_PARTICLES = 90;

export const live = {
  index: null as LiveIndex | null,
  nodeAt: new Map<string, number>(),
  frame: null as StateFrame | null,
  particles: [] as Particle[],
  playing: false,
  speed: 5,
};

export interface Snapshot {
  time: number;
  playing: boolean;
  speed: number;
  warm: boolean;
  unstable: boolean;
  /** Blocks that wait for each other and will never move again. */
  deadlock: string[] | null;
  ready: boolean;
  kpis: LiveKpis | null;
  nodes: NodeFrame[];
  follow: FollowFrame | null;
  /** The playback is on its way to this instant. */
  until: number | null;
}
const EMPTY: Snapshot = { time: 0, playing: false, speed: 5, warm: false, unstable: false, deadlock: null, ready: false, kpis: null, nodes: [], follow: null, until: null };

export const hud = createStore<Snapshot>(EMPTY);
export const useHud = <T>(select: (s: Snapshot) => T): T => useStore(hud, select);
/** Live state of one node, or null before the first frame. */
export const useNodeFrame = (id: string): NodeFrame | null =>
  useHud((s) => {
    const i = live.nodeAt.get(id);
    return i === undefined ? null : (s.nodes[i] ?? null);
  });

const TREND = 240;
/** Entities inside the system (key "") and inside each block in the last
 * snapshots, kept across views. */
const trends = new Map<string, number[]>();
export const trendOf = (id: string): number[] => trends.get(id) ?? [];
let trendTime = -1;

function recordTrends(f: StateFrame) {
  if (f.time < trendTime) trends.clear();
  if (f.time === trendTime) return;
  trendTime = f.time;
  const push = (id: string, v: number) => {
    const t = trends.get(id) ?? [];
    t.push(v);
    if (t.length > TREND) t.shift();
    trends.set(id, t);
  };
  push("", f.kpis.wip);
  live.nodeAt.forEach((i, id) => push(id, (f.nodes[i]?.q ?? 0) + (f.nodes[i]?.b ?? 0)));
}

/** Called when something outside React needs to be drawn. */
export const repaint = { request: () => {} };

let publishedAt = 0;
let timer = 0;

function publish() {
  timer = 0;
  publishedAt = performance.now();
  const f = live.frame;
  if (!f) {
    hud.set({ ...EMPTY, speed: live.speed });
    return;
  }
  recordTrends(f);
  hud.set({
    time: f.time,
    playing: f.playing,
    speed: f.speed,
    warm: f.warm,
    unstable: f.unstable,
    deadlock: f.deadlock && f.deadlock.map((i) => live.index?.nodes[i] ?? ""),
    ready: true,
    kpis: f.kpis,
    nodes: f.nodes,
    follow: f.follow ?? null,
    until: f.until ?? null,
  });
}

export function setLiveIndex(index: LiveIndex | null) {
  // A frame of the previous model is only meaningful for the same nodes.
  const same = index && live.index && index.nodes.join() === live.index.nodes.join();
  if (!same) {
    live.frame = null;
    trends.clear();
    trendTime = -1;
  }
  live.index = index;
  live.nodeAt = new Map(index?.nodes.map((id, i) => [id, i]));
  live.particles = [];
  if (!live.frame) publish();
  repaint.request();
}

export function onFrame(f: StateFrame) {
  const { index } = live;
  if (!index || index.epoch !== f.epoch) return;
  const wasPlaying = live.playing;
  const restarted = live.frame !== null && f.time < live.frame.time;
  live.frame = f;
  live.playing = f.playing;
  live.speed = f.speed;
  const now = performance.now();
  if (restarted) live.particles = [];
  // Fast playback needs shorter trips to stay readable.
  const duration = f.speed === 0 ? 260 : Math.max(280, 900 / Math.sqrt(Math.max(1, f.speed / 5)));
  const limit = f.speed === 0 || f.speed >= 100 ? MAX_FAST_PARTICLES : MAX_PARTICLES;
  for (const [edge, category, priority, step, entity] of f.moves) {
    if (live.particles.length >= limit) break;
    const id = index.edges[edge];
    // Entities of the same frame are spread to look like a flow.
    const jitter = f.moves.length > 1 ? Math.random() * 40 : 0;
    if (id) live.particles.push({ edge: id, category, priority, entity, start: now + jitter + step * duration, duration });
  }
  if (wasPlaying !== f.playing || restarted || now - publishedAt >= 200) {
    if (timer) clearTimeout(timer);
    publish();
  } else if (!timer) {
    timer = window.setTimeout(publish, 200 - (now - publishedAt));
  }
  repaint.request();
}
