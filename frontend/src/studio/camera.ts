// Position of the canvas over the diagram. Lives outside React because it
// changes on every pointer movement.

import type { Point, Rect } from "./geometry";

export const camera = {
  x: 0,
  y: 0,
  zoom: 1,
  /** Zoom animation target. */
  target: null as { zoom: number; at: Point; world: Point } | null,
  width: 0,
  height: 0,
  /** Fit the whole diagram on the next repaint. */
  fit: true,
  /** The view still shows the fitted diagram: window changes keep it so. */
  fitted: false,
};
export const MIN_ZOOM = 0.2;
export const MAX_ZOOM = 2.5;

export const toWorld = (p: Point): Point => ({ x: p.x / camera.zoom + camera.x, y: p.y / camera.zoom + camera.y });

export function zoomAt(at: Point, factor: number) {
  camera.fitted = false;
  const base = camera.target?.zoom ?? camera.zoom;
  const zoom = Math.min(MAX_ZOOM, Math.max(MIN_ZOOM, base * factor));
  camera.target = { zoom, at, world: toWorld(at) };
}
/** Advances the zoom animation; true while it is running. */
export function animateCamera(): boolean {
  const t = camera.target;
  if (!t) return false;
  const next = camera.zoom + (t.zoom - camera.zoom) * 0.32;
  const done = Math.abs(next / t.zoom - 1) < 0.002;
  camera.zoom = done ? t.zoom : next;
  camera.x = t.world.x - t.at.x / camera.zoom;
  camera.y = t.world.y - t.at.y / camera.zoom;
  if (done) camera.target = null;
  return !done;
}
export function fitTo(r: Rect | null) {
  camera.target = null;
  camera.fitted = true;
  if (!r || !camera.width) {
    camera.zoom = 1;
    camera.x = -camera.width / 2;
    camera.y = -camera.height / 2;
    return;
  }
  const pad = 30;
  // The floating toolbar takes the bottom strip.
  const h = camera.height - 40;
  camera.zoom = Math.min(1.25, Math.max(MIN_ZOOM, Math.min((camera.width - 2 * pad) / r.w, (h - 2 * pad) / r.h)));
  camera.x = r.x + r.w / 2 - camera.width / 2 / camera.zoom;
  camera.y = r.y + r.h / 2 - h / 2 / camera.zoom;
}
/** Moves the view so that a block is in the middle, at a readable size. */
export function centerOn(r: Rect) {
  camera.target = null;
  camera.fit = false;
  camera.fitted = false;
  camera.zoom = Math.max(camera.zoom, 0.8);
  // The canvas may not be on screen yet.
  const [w, h] = [camera.width || innerWidth * 0.6, camera.height || innerHeight * 0.7];
  camera.x = r.x + r.w / 2 - w / 2 / camera.zoom;
  camera.y = r.y + r.h / 2 - h / 2 / camera.zoom;
}
