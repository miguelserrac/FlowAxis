import { useEffect, useRef, useState, type PointerEvent as ReactPointerEvent } from "react";
import { useT } from "../lib/i18n";
import { live, repaint } from "../lib/live";
import { camera, viewport } from "./camera";
import { bounds, hides, rectOf, type Rect } from "./geometry";
import { heatColor, noteColor, type Scene } from "./render";

const [W, H] = [168, 104];

/** Drawn by the frame loop of the canvas, not by React. */
export const minimap = { draw: (_: Scene) => {} };

/** Whole diagram in a corner, shown only when it does not fit on screen. */
export function Minimap() {
  const t = useT();
  const canvas = useRef<HTMLCanvasElement>(null);
  const [shown, setShown] = useState(false);
  /** From a point of the map to the diagram, as it was last drawn. */
  const map = useRef({ x: 0, y: 0, k: 1 });

  useEffect(() => {
    let was = false;
    minimap.draw = (s) => {
      const sc = s.scenario;
      const view = viewport();
      const all = sc && bounds(sc.nodes, sc.notes);
      const now = hides(all, view);
      if (now !== was) setShown((was = now));
      const c = canvas.current?.getContext("2d");
      if (!c || !sc || !all || !now) return;
      const area = { x: Math.min(all.x, view.x), y: Math.min(all.y, view.y) };
      const [w, h] = [Math.max(all.x + all.w, view.x + view.w) - area.x, Math.max(all.y + all.h, view.y + view.h) - area.y];
      const k = Math.min((W - 8) / w, (H - 8) / h);
      const [x, y] = [area.x - (W / k - w) / 2, area.y - (H / k - h) / 2];
      map.current = { x, y, k };
      const dpr = devicePixelRatio;
      c.setTransform(dpr, 0, 0, dpr, 0, 0);
      c.clearRect(0, 0, W, H);
      const box = (r: Rect) => [(r.x - x) * k, (r.y - y) * k, Math.max(2, r.w * k), Math.max(2, r.h * k)] as const;
      const p = s.palette;
      for (const n of sc.notes) {
        c.globalAlpha = n.kind === "frame" ? 0.22 : 0.5;
        c.fillStyle = noteColor(p, n.color);
        c.fillRect(...box(n));
      }
      c.globalAlpha = 1;
      const mine = live.index?.scenario_id === sc.id;
      for (const n of sc.nodes) {
        const at = live.nodeAt.get(n.id);
        const heat = mine && at !== undefined ? (live.frame?.nodes[at]?.h ?? 0) : 0;
        c.fillStyle = s.selectedNodes.has(n.id) ? p.accentHi : heat >= 0.65 ? heatColor(p, heat) : p.text3;
        c.fillRect(...box(rectOf(n)));
      }
      c.strokeStyle = p.accentHi;
      c.lineWidth = 1.5;
      c.strokeRect(...box(view));
    };
    repaint.request();
    return () => {
      minimap.draw = () => {};
    };
  }, []);
  // The canvas appears after the frame that found it necessary.
  useEffect(() => {
    if (shown) repaint.request();
  }, [shown]);

  const go = (e: ReactPointerEvent<HTMLCanvasElement>) => {
    const r = e.currentTarget.getBoundingClientRect();
    const m = map.current;
    camera.target = null;
    camera.fitted = false;
    camera.x = m.x + (e.clientX - r.left) / m.k - camera.width / camera.zoom / 2;
    camera.y = m.y + (e.clientY - r.top) / m.k - camera.height / camera.zoom / 2;
    repaint.request();
  };
  if (!shown) return null;
  return (
    <canvas
      ref={canvas}
      className="minimap acrylic"
      aria-label={t("cmd.minimap")}
      width={W * devicePixelRatio}
      height={H * devicePixelRatio}
      style={{ width: W, height: H }}
      onPointerDown={(e) => {
        if (e.button !== 0) return;
        e.currentTarget.setPointerCapture(e.pointerId);
        go(e);
      }}
      onPointerMove={(e) => e.currentTarget.hasPointerCapture(e.pointerId) && go(e)}
    />
  );
}
