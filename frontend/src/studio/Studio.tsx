import { useCallback, useEffect, useMemo, useRef, useState, type PointerEvent as ReactPointerEvent } from "react";
import { useT, type Key } from "../lib/i18n";
import { formatter, useFormat } from "../lib/format";
import { ipc } from "../lib/ipc";
import { live, repaint, useHud } from "../lib/live";
import { connect, createNode, duplicate, patchNode, removeItems } from "../lib/model";
import { cloneWithCapacity, edit, redo, remoteTouch, select, store, toast, undo, useApp, useScenario } from "../lib/store";
import type { Edge, Graph, Issue, Node, NodeType, Scenario } from "../lib/types";
import { SERIES } from "../charts/plot";
import { Button, cx, isTyping, Menu, type MenuEntry } from "../ui/controls";
import { animateCamera, camera, fitTo, toWorld, zoomAt } from "./camera";
import { bounds, dropTarget, hitTest, overlaps, rectOf, SIZES, snap, type Point } from "./geometry";
import { conditionText, nodeSubtitle } from "./labels";
import { palettePick } from "./palette";
import { draw, readPalette, type Scene } from "./render";

let clipboard: { graph: Graph; ids: string[] } | null = null;

type Gesture =
  | { type: "pan"; x: number; y: number; cx: number; cy: number }
  | { type: "move"; start: Point; ids: Set<string>; anchor: Node; moved: boolean; toggle: string | null }
  | { type: "link"; from: string }
  | { type: "marquee"; start: Point; base: Set<string> };

export function Studio() {
  const t = useT();
  const canvas = useRef<HTMLCanvasElement>(null);
  const scene = useRef<Scene | null>(null);
  const gesture = useRef<Gesture | null>(null);
  const space = useRef(false);
  const scenario = useScenario();
  const selection = useApp((s) => s.selection);
  const issues = useApp((s) => s.issues);
  const heatMap = useApp((s) => s.heatMap);
  const prefs = useApp((s) => s.prefs);
  const settings = useApp((s) => s.project?.settings);
  const [menu, setMenu] = useState<{ x: number; y: number; items: MenuEntry[] } | null>(null);
  const [zoom, setZoom] = useState(100);

  // ---------------------------------------------------------------- drawing
  if (!scene.current) {
    scene.current = {
      scenario: null,
      selectedNodes: new Set(),
      selectedEdges: new Set(),
      hover: null,
      issues: new Map(),
      heatMap: false,
      drag: null,
      link: null,
      marquee: null,
      ghost: null,
      remote: remoteTouch,
      palette: readPalette(),
      text: { subtitle: () => "", edge: () => "", int: String },
      curves: new Map(),
    };
  }

  useEffect(() => {
    const el = canvas.current;
    const c = el?.getContext("2d", { alpha: false });
    if (!el || !c) return;
    let handle = 0;
    let shownZoom = 0;
    const frame = (now: number) => {
      handle = 0;
      const s = scene.current;
      if (!s || !camera.width) return;
      if (camera.fit && s.scenario) {
        camera.fit = false;
        fitTo(bounds(s.scenario.nodes));
      }
      const zooming = animateCamera();
      const more = draw(c, s, devicePixelRatio, now);
      const z = Math.round(camera.zoom * 100);
      if (z !== shownZoom && !zooming) setZoom((shownZoom = z));
      if (zooming || more) request();
    };
    const request = () => {
      if (!handle) handle = requestAnimationFrame(frame);
    };
    repaint.request = request;
    const resize = new ResizeObserver(([e]) => {
      const { width, height } = e.contentRect;
      camera.width = width;
      camera.height = height;
      if (camera.fitted) camera.fit = true;
      el.width = Math.round(width * devicePixelRatio);
      el.height = Math.round(height * devicePixelRatio);
      // Resizing clears the canvas: repaint now to avoid a blank frame.
      cancelAnimationFrame(handle);
      handle = 0;
      frame(performance.now());
    });
    resize.observe(el);
    return () => {
      resize.disconnect();
      cancelAnimationFrame(handle);
      repaint.request = () => {};
    };
  }, []);

  const deadlock = useHud((s) => s.deadlock);
  useEffect(() => {
    const s = scene.current;
    if (!s) return;
    s.scenario = scenario;
    s.selectedNodes = new Set(selection.nodes);
    s.selectedEdges = new Set(selection.edges);
    s.heatMap = heatMap;
    s.issues = new Map();
    for (const id of deadlock ?? []) s.issues.set(id, "error");
    for (const i of issues) if (i.node_id && s.issues.get(i.node_id) !== "error") s.issues.set(i.node_id, i.severity);
    s.text = {
      subtitle: (n) => nodeSubtitle(n, scenario, t),
      edge: (e, from) => edgeLabel(e, from, scenario),
      int: (v) => (v >= 10000 ? formatter().axis(v) : formatter().int(v)),
    };
    repaint.request();
  }, [scenario, selection, issues, deadlock, heatMap, prefs.lang, prefs.number_format, settings, t]);

  useEffect(() => {
    if (scene.current) scene.current.palette = readPalette();
    repaint.request();
  }, [prefs.theme, prefs.accent]);

  // --------------------------------------------------------------- actions
  const remove = useCallback(() => {
    const { selection } = store.get();
    if (selection.nodes.length + selection.edges.length) edit((g) => removeItems(g, selection.nodes, selection.edges));
    if (!activeLocked()) select({ nodes: [], edges: [] });
  }, []);
  const copyOf = useCallback((source: { graph: Graph; ids: string[] }) => {
    let created: string[] = [];
    edit((g) => {
      const r = duplicate({ ...g, nodes: mergeById(g.nodes, source.graph.nodes), edges: mergeById(g.edges, source.graph.edges) }, source.ids);
      created = r.created;
      const keep = new Set(g.nodes.map((n) => n.id).concat(created));
      const known = new Set(g.edges.map((e) => e.id));
      return {
        ...g,
        nodes: r.graph.nodes.filter((n) => keep.has(n.id)),
        edges: r.graph.edges.filter((e) => known.has(e.id) || (created.includes(e.from) && created.includes(e.to))),
      };
    });
    if (created.length) select({ nodes: created, edges: [] });
  }, []);
  const copySelection = useCallback(() => {
    const sc = scene.current?.scenario;
    const { nodes } = store.get().selection;
    if (sc && nodes.length) clipboard = { graph: { nodes: sc.nodes, edges: sc.edges, schedules: sc.schedules }, ids: [...nodes] };
  }, []);
  const duplicateSelection = useCallback(() => {
    const sc = scene.current?.scenario;
    const { nodes } = store.get().selection;
    if (sc && nodes.length) copyOf({ graph: { nodes: sc.nodes, edges: sc.edges, schedules: sc.schedules }, ids: nodes });
  }, [copyOf]);
  const add = useCallback(
    (type: NodeType, at: Point) => {
      const [w, h] = SIZES[type];
      let id = "";
      edit((g) => {
        const n = createNode(g, type, t(`node.${type}`), snap(at.x - w / 2), snap(at.y - h / 2));
        id = n.id;
        return { ...g, nodes: [...g.nodes, n] };
      });
      if (id) select({ nodes: [id], edges: [] });
    },
    [t],
  );
  const arrange = useCallback(async () => {
    const sc = scene.current?.scenario;
    if (!sc) return;
    try {
      const at = new Map(await ipc.layout({ nodes: sc.nodes, edges: sc.edges, schedules: sc.schedules }));
      edit((g) => ({ ...g, nodes: g.nodes.map((n) => ({ ...n, x: at.get(n.id)?.[0] ?? n.x, y: at.get(n.id)?.[1] ?? n.y })) }), { layout: true });
      camera.fit = true;
      repaint.request();
    } catch (e) {
      toast(String(e), "error");
    }
  }, []);
  const fit = useCallback(() => {
    camera.fit = true;
    repaint.request();
  }, []);

  // -------------------------------------------------------------- keyboard
  useEffect(() => {
    const down = (e: KeyboardEvent) => {
      if (isTyping(e.target) || document.querySelector("dialog[open]")) return;
      const ctrl = e.ctrlKey || e.metaKey;
      const key = e.key.toLowerCase();
      if (e.code === "Space") {
        space.current = true;
        if (canvas.current) canvas.current.style.cursor = "grab";
      } else if (key === "delete" || key === "backspace") remove();
      else if (key === "escape") select({ nodes: [], edges: [] });
      else if (ctrl && key === "d") duplicateSelection();
      else if (ctrl && key === "c") copySelection();
      else if (ctrl && key === "v") clipboard && copyOf(clipboard);
      else if (ctrl && key === "a") select({ nodes: scene.current?.scenario?.nodes.map((n) => n.id) ?? [], edges: [] });
      else if (!ctrl && key === "f") fit();
      else if (key.startsWith("arrow") && store.get().selection.nodes.length) {
        const d = e.shiftKey ? 50 : 10;
        const [dx, dy] = key === "arrowleft" ? [-d, 0] : key === "arrowright" ? [d, 0] : key === "arrowup" ? [0, -d] : [0, d];
        move(new Set(store.get().selection.nodes), dx, dy, "nudge");
      } else return;
      e.preventDefault();
    };
    const up = (e: KeyboardEvent) => {
      if (e.code !== "Space") return;
      space.current = false;
      if (canvas.current) canvas.current.style.cursor = "";
    };
    addEventListener("keydown", down);
    addEventListener("keyup", up);
    return () => {
      removeEventListener("keydown", down);
      removeEventListener("keyup", up);
    };
  }, [remove, duplicateSelection, copySelection, copyOf, fit]);

  // --------------------------------------------------------------- pointer
  const local = (e: { clientX: number; clientY: number }): Point => {
    const r = canvas.current?.getBoundingClientRect();
    return { x: e.clientX - (r?.left ?? 0), y: e.clientY - (r?.top ?? 0) };
  };

  // The wheel listener must not be passive to keep the page still.
  useEffect(() => {
    const el = canvas.current;
    if (!el) return;
    const wheel = (e: WheelEvent) => {
      e.preventDefault();
      const scale = e.deltaMode === 1 ? 24 : 1;
      if (e.shiftKey) {
        camera.target = null;
        camera.fitted = false;
        camera.x += ((e.deltaX || e.deltaY) * scale) / camera.zoom;
      } else zoomAt(local(e), Math.exp(-Math.max(-240, Math.min(240, e.deltaY * scale)) * 0.0022));
      repaint.request();
    };
    el.addEventListener("wheel", wheel, { passive: false });
    return () => el.removeEventListener("wheel", wheel);
  }, []);

  // Blocks dragged from the palette are followed here.
  useEffect(() => {
    palettePick.onMove = (type, e) => {
      const s = scene.current;
      if (!s) return;
      const p = local(e);
      const over = p.x >= 0 && p.y >= 0 && p.x <= camera.width && p.y <= camera.height;
      const [w, h] = SIZES[type];
      const at = toWorld(p);
      s.ghost = over ? { rect: { x: snap(at.x - w / 2), y: snap(at.y - h / 2), w, h }, label: t(`node.${type}`) } : null;
      repaint.request();
      return over;
    };
    palettePick.onDrop = (type, e) => {
      const over = palettePick.onMove?.(type, e);
      if (scene.current) scene.current.ghost = null;
      if (over) add(type, toWorld(local(e)));
      repaint.request();
    };
    palettePick.onClick = (type) => {
      // Without dragging, the block goes to a free spot near the center.
      const sc = scene.current?.scenario;
      const c = toWorld({ x: camera.width / 2, y: camera.height / 2 });
      const [w, h] = SIZES[type];
      let y = c.y;
      const busy = () => sc?.nodes.some((n) => overlaps(rectOf(n), { x: c.x - w / 2 - 10, y: y - h / 2 - 10, w: w + 20, h: h + 20 }));
      for (let i = 0; i < 40 && busy(); i++) y += 30;
      add(type, { x: c.x, y });
    };
    return () => {
      palettePick.onMove = palettePick.onDrop = palettePick.onClick = null;
    };
  }, [add, t]);

  const onPointerDown = (e: ReactPointerEvent<HTMLCanvasElement>) => {
    const s = scene.current;
    const sc = s?.scenario;
    if (!s || !sc || gesture.current) return;
    (document.activeElement as HTMLElement | null)?.blur();
    const p = local(e);
    const w = toWorld(p);
    if (e.button === 1 || (e.button === 0 && space.current)) {
      e.preventDefault();
      camera.target = null;
      camera.fitted = false;
      gesture.current = { type: "pan", x: p.x, y: p.y, cx: camera.x, cy: camera.y };
      e.currentTarget.style.cursor = "grabbing";
    } else if (e.button === 0) {
      const hit = hitTest(sc, s.curves, w, camera.zoom);
      const add = e.shiftKey || e.ctrlKey || e.metaKey;
      const { selection } = store.get();
      if (hit?.type === "port") {
        gesture.current = { type: "link", from: hit.id };
        s.link = { from: hit.id, to: w, target: null };
      } else if (hit?.type === "node") {
        const has = selection.nodes.includes(hit.id);
        let ids = selection.nodes;
        if (!has) {
          ids = add ? [...ids, hit.id] : [hit.id];
          select({ nodes: ids, edges: add ? selection.edges : [] });
        }
        const anchor = sc.nodes.find((n) => n.id === hit.id);
        if (anchor) gesture.current = { type: "move", start: w, ids: new Set(ids), anchor, moved: false, toggle: has ? hit.id : null };
      } else if (hit?.type === "edge") {
        const has = selection.edges.includes(hit.id);
        select(add ? { nodes: selection.nodes, edges: has ? selection.edges.filter((x) => x !== hit.id) : [...selection.edges, hit.id] } : { nodes: [], edges: [hit.id] });
        return;
      } else {
        if (!add) select({ nodes: [], edges: [] });
        gesture.current = { type: "marquee", start: w, base: new Set(add ? selection.nodes : []) };
      }
    } else return;
    e.currentTarget.setPointerCapture(e.pointerId);
    repaint.request();
  };

  const onPointerMove = (e: ReactPointerEvent<HTMLCanvasElement>) => {
    const s = scene.current;
    const sc = s?.scenario;
    if (!s || !sc) return;
    const p = local(e);
    const w = toWorld(p);
    const g = gesture.current;
    if (!g) {
      const hit = hitTest(sc, s.curves, w, camera.zoom);
      const hover = hit ? (hit.type === "port" ? `port:${hit.id}` : hit.id) : null;
      if (hover !== s.hover) {
        s.hover = hover;
        if (!space.current) e.currentTarget.style.cursor = !hit ? "" : hit.type === "port" ? "crosshair" : "pointer";
        repaint.request();
      }
      return;
    }
    if (g.type === "pan") {
      camera.x = g.cx - (p.x - g.x) / camera.zoom;
      camera.y = g.cy - (p.y - g.y) / camera.zoom;
    } else if (g.type === "move") {
      const [dx, dy] = [w.x - g.start.x, w.y - g.start.y];
      if (!g.moved && Math.hypot(dx, dy) * camera.zoom < 4) return;
      g.moved = true;
      s.drag = { ids: g.ids, offset: { x: snap(g.anchor.x + dx) - g.anchor.x, y: snap(g.anchor.y + dy) - g.anchor.y } };
      e.currentTarget.style.cursor = "grabbing";
    } else if (g.type === "link") {
      s.link = { from: g.from, to: w, target: dropTarget(sc, w, g.from)?.id ?? null };
    } else {
      const r = { x: Math.min(w.x, g.start.x), y: Math.min(w.y, g.start.y), w: Math.abs(w.x - g.start.x), h: Math.abs(w.y - g.start.y) };
      s.marquee = r;
      const nodes = sc.nodes.filter((n) => g.base.has(n.id) || overlaps(rectOf(n), r)).map((n) => n.id);
      if (nodes.join() !== store.get().selection.nodes.join()) select({ nodes, edges: [] });
    }
    repaint.request();
  };

  const onPointerUp = (e: ReactPointerEvent<HTMLCanvasElement>) => {
    const s = scene.current;
    const g = gesture.current;
    gesture.current = null;
    e.currentTarget.style.cursor = space.current ? "grab" : "";
    if (!s || !g) return;
    if (g.type === "move") {
      const { drag } = s;
      s.drag = null;
      if (drag && (drag.offset.x || drag.offset.y)) move(g.ids, drag.offset.x, drag.offset.y);
      else if (!g.moved && g.toggle) {
        // Clicking an already selected node reduces or toggles the selection.
        const { nodes } = store.get().selection;
        if (e.shiftKey || e.ctrlKey || e.metaKey) select({ nodes: nodes.filter((x) => x !== g.toggle), edges: [] });
        else select({ nodes: [g.toggle], edges: [] });
      }
    } else if (g.type === "link") {
      const target = s.link?.target;
      s.link = null;
      if (target) edit((x) => connect(x, g.from, target));
    } else if (g.type === "marquee") s.marquee = null;
    repaint.request();
  };

  const openMenu = (e: React.MouseEvent) => {
    e.preventDefault();
    const s = scene.current;
    const sc = s?.scenario;
    if (!s || !sc) return;
    const w = toWorld(local(e));
    const hit = hitTest(sc, s.curves, w, camera.zoom);
    const items: MenuEntry[] = [];
    if (hit?.type === "node" || hit?.type === "port") {
      if (!store.get().selection.nodes.includes(hit.id)) select({ nodes: [hit.id], edges: [] });
      const n = sc.nodes.find((x) => x.id === hit.id);
      items.push(
        { label: t("menu.properties"), icon: "edit", run: () => store.set({ rightOpen: true }) },
        { label: t("menu.duplicate"), icon: "copy", shortcut: "Ctrl+D", run: duplicateSelection },
      );
      if (n?.type === "server" || n?.type === "resource_pool")
        items.push({ label: t("action.clone_plus_one"), icon: "clone", run: () => void clonePlusOne(sc, n.id, t("bottleneck.variant", { name: n.name })) });
      items.push("separator", { label: t("action.delete"), icon: "trash", shortcut: "Del", danger: true, run: remove });
    } else if (hit?.type === "edge") {
      select({ nodes: [], edges: [hit.id] });
      items.push(
        { label: t("menu.properties"), icon: "edit", run: () => store.set({ rightOpen: true }) },
        "separator",
        { label: t("action.delete"), icon: "trash", shortcut: "Del", danger: true, run: remove },
      );
    } else {
      for (const type of ["source", "queue", "server", "router", "resource_pool", "sink"] as const)
        items.push({ label: t("menu.add", { type: t(`node.${type}`) }), icon: type, run: () => add(type, w) });
      items.push(
        "separator",
        { label: t("menu.paste"), icon: "copy", shortcut: "Ctrl+V", disabled: !clipboard, run: () => clipboard && copyOf(clipboard) },
        { label: t("studio.arrange"), icon: "layout", run: () => void arrange() },
        { label: t("studio.fit"), icon: "fit", shortcut: "F", run: fit },
      );
    }
    setMenu({ x: e.clientX, y: e.clientY, items });
  };
  const closeMenu = useCallback(() => setMenu(null), []);

  return (
    <div className="studio">
      <canvas
        ref={canvas}
        aria-label={t("studio.canvas")}
        onPointerDown={onPointerDown}
        onPointerMove={onPointerMove}
        onPointerUp={onPointerUp}
        onPointerCancel={onPointerUp}
        onContextMenu={openMenu}
        onDoubleClick={() => store.set({ rightOpen: true })}
      />
      {scenario && scenario.nodes.length === 0 && (
        <div className="canvas-hint">
          <strong>{t("studio.empty_title")}</strong>
          <span>{t("studio.empty_text")}</span>
        </div>
      )}
      <Banner scenario={scenario} issues={issues} />
      <div className="canvas-tools acrylic">
        <Button icon="minus" kind="ghost" small title={t("studio.zoom_out")} onClick={() => step(1 / 1.25)} />
        <button type="button" className="zoom" title={t("studio.zoom_reset")} onClick={() => step(1 / camera.zoom)}>
          {zoom} %
        </button>
        <Button icon="plus" kind="ghost" small title={t("studio.zoom_in")} onClick={() => step(1.25)} />
        <Button icon="fit" kind="ghost" small title={`${t("studio.fit")} (F)`} onClick={fit} />
        <Button icon="layout" kind="ghost" small title={t("studio.arrange")} onClick={() => void arrange()} />
        <span className="divider" />
        <UndoButtons />
        <span className="divider" />
        <Button className="heat-toggle" icon="heat" kind="ghost" small title={t("studio.heat_map")} active={heatMap} onClick={() => store.set({ heatMap: !heatMap })}>
          {t("studio.heat_map")}
        </Button>
        {heatMap && (
          <span className="heat-scale">
            <i className="ok" /> {t("level.healthy")}
            <i className="warn" /> {t("level.pressure")}
            <i className="bad" /> {t("level.bottleneck")}
          </span>
        )}
      </div>
      <Categories />
      {menu && <Menu {...menu} onClose={closeMenu} />}
    </div>
  );
}

function step(factor: number) {
  zoomAt({ x: camera.width / 2, y: camera.height / 2 }, factor);
  repaint.request();
}
const activeLocked = () => {
  const { project } = store.get();
  return !!project?.scenarios.find((s) => s.id === project.active_scenario)?.locked;
};
function mergeById<T extends { id: string }>(a: T[], b: T[]): T[] {
  const ids = new Set(a.map((x) => x.id));
  return [...a, ...b.filter((x) => !ids.has(x.id))];
}
function move(ids: Set<string>, dx: number, dy: number, merge?: string) {
  edit((g) => [...ids].reduce((acc, id) => patchNode(acc, id, (n) => ({ ...n, x: n.x + dx, y: n.y + dy })), g), { layout: true, merge });
}
export function clonePlusOne(sc: Scenario, nodeId: string, name: string) {
  const n = sc.nodes.find((x) => x.id === nodeId);
  if (!n || (n.type !== "server" && n.type !== "resource_pool")) return Promise.resolve(undefined);
  const s = n.config.schedule_id ? sc.schedules.find((x) => x.id === n.config.schedule_id) : undefined;
  const now = s ? Math.max(1, ...s.values) : n.config.capacity;
  return cloneWithCapacity(sc.id, [[nodeId, Math.round(now) + 1]], name, false);
}

/** Text of a connection: probability or condition of its router. */
function edgeLabel(e: Edge, from: Node | undefined, sc: Scenario | null): string {
  if (!from || !sc) return "";
  const out = sc.edges.filter((x) => x.from === e.from);
  if (from.type === "router" && from.config.rule === "conditional") return e.condition ? conditionText(e.condition) : "∗";
  if (from.type === "router" && from.config.rule === "overflow") return `${out.indexOf(e) + 1}`;
  if (from.type === "router" && from.config.rule !== "probabilistic") return "";
  if (out.length < 2) return "";
  const total = out.reduce((a, x) => a + x.weight, 0);
  const f = formatter();
  return `${f.plain(total > 0 ? (e.weight / total) * 100 : 0, 1)}${f.percent}`;
}

function UndoButtons() {
  const t = useT();
  const { undo: canUndo, redo: canRedo } = useApp((s) => s.status);
  return (
    <>
      <Button icon="undo" kind="ghost" small title={`${t("action.undo")} (Ctrl+Z)`} disabled={!canUndo} onClick={() => void undo()} />
      <Button icon="redo" kind="ghost" small title={`${t("action.redo")} (Ctrl+Y)`} disabled={!canRedo} onClick={() => void redo()} />
    </>
  );
}

/** Legend of the entity colors. */
function Categories() {
  const t = useT();
  useHud((s) => s.ready);
  const epoch = live.index?.categories ?? [];
  const shown = useMemo(() => epoch.slice(0, 9), [epoch]);
  if (shown.length < 2) return null;
  return (
    <div className="categories acrylic" aria-label={t("studio.categories")}>
      {shown.map((c, i) => (
        <span key={c}>
          <i style={{ background: SERIES[i] ?? "var(--text-3)" }} />
          {c}
        </span>
      ))}
    </div>
  );
}

function Banner({ scenario, issues }: { scenario: Scenario | null; issues: Issue[] }) {
  const t = useT();
  const unstable = useHud((s) => s.unstable);
  const locked = useHud((s) => s.deadlock);
  const at = useHud((s) => (s.deadlock ? s.time : 0));
  const f = useFormat();
  const reason = useApp((s) => s.liveError);
  const errors = issues.filter((i) => i.severity === "error");
  if (!scenario?.nodes.length) return null;
  const names = locked?.map((id) => scenario.nodes.find((n) => n.id === id)?.name ?? id).join(", ");
  const warning = issues.find((i) => i.code.startsWith("overload") || i.code === "deadlock_risk");
  const text = locked
    ? t("studio.deadlock", { nodes: names ?? "", time: f.dur(at) })
    : unstable
      ? t("studio.unstable")
      : errors.length
        ? issueText(errors[0], scenario, t)
        : (reason ?? (warning && issueText(warning, scenario, t)));
  if (!text) return null;
  const target = locked?.[0] ?? (errors[0] ?? warning)?.node_id;
  return (
    <button
      type="button"
      className={cx("canvas-banner acrylic", unstable || locked ? "bad" : "warn")}
      onClick={() => target && select({ nodes: [target], edges: [] })}
    >
      {text}
    </button>
  );
}

export function issueText(i: Issue, sc: Scenario | null, t: ReturnType<typeof useT>): string {
  const node = sc?.nodes.find((n) => n.id === i.node_id)?.name;
  const edge = sc?.edges.find((e) => e.id === i.edge_id);
  const name = (id?: string) => sc?.nodes.find((n) => n.id === id)?.name ?? id ?? "";
  const where = node ?? (edge ? `${name(edge.from)} → ${name(edge.to)}` : "");
  const text = t(`issue.${i.code}` as Key);
  const detail = i.detail ? ` (${name(i.detail)})` : "";
  return `${where ? `${where}: ` : ""}${text.startsWith("issue.") ? i.message : text}${detail}`;
}
