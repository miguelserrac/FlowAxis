// Pure helpers over the editable model.

import type {
  CostConfig,
  Distribution,
  DistributionType,
  Edge,
  Graph,
  Node,
  NodeKind,
  NodeOf,
  NodeType,
  ResourceNeed,
  Scenario,
  Schedule,
} from "./types";

export const HOUR = 3600;
/** Categories of the palette. */
export const NODE_GROUPS = [
  { id: "flow", types: ["source", "sink", "router", "gate"] },
  { id: "work", types: ["queue", "server", "delay"] },
  { id: "resources", types: ["resource_pool", "seize", "release"] },
  { id: "units", types: ["assign", "batch", "separate", "assembly"] },
] as const satisfies readonly { id: string; types: readonly NodeType[] }[];
export const NODE_TYPES: NodeType[] = NODE_GROUPS.flatMap((g) => [...g.types]);
/** Blocks where entities wait and that are not stations. */
export const HOLDS: ReadonlySet<NodeType> = new Set<NodeType>(["queue", "seize", "batch", "assembly", "gate"]);
/** Blocks with units that can be busy. */
export const hasUnits = (n: Node): n is NodeOf<"server"> | NodeOf<"resource_pool"> => n.type === "server" || n.type === "resource_pool";
export const DISTRIBUTIONS: DistributionType[] = [
  "deterministic",
  "exponential",
  "truncated_normal",
  "lognormal",
  "weibull",
  "gamma",
  "triangular",
  "uniform",
  "empirical",
];

export const NO_COST: CostConfig = {
  fixed_per_hour: 0,
  active_per_hour: 0,
  idle_per_hour: 0,
  holding_per_hour: 0,
  abandon_penalty: 0,
  sla_penalty: 0,
  revenue_per_entity: 0,
};

export function defaultKind(type: NodeType): NodeKind {
  switch (type) {
    case "source":
      return { type, config: { arrivals: { type: "poisson", rate_per_hour: 12 }, batch_size: 1, classes: [] } };
    case "queue":
      return { type, config: { discipline: "fifo", full_policy: "balking" } };
    case "server":
      return {
        type,
        config: { capacity: 1, shift_policy: "finish_current", service: { type: "exponential", mean: 240 }, resource_priority: 0 },
      };
    case "router":
      return { type, config: { rule: "probabilistic" } };
    case "resource_pool":
      return { type, config: { capacity: 2 } };
    case "sink":
      return { type, config: { counts_as_completed: true } };
    case "delay":
      return { type, config: { duration: { type: "deterministic", value: 600 } } };
    case "seize":
      return { type, config: { resources: [], priority: 0 } };
    case "release":
      return { type, config: { pools: [] } };
    case "assign":
      return { type, config: { operations: [{ target: "priority", op: "set", value: 1 }] } };
    case "batch":
      return { type, config: { size: 5, by_category: false } };
    case "separate":
      return { type, config: { mode: "split", copies: 1 } };
    case "assembly":
      return { type, config: { pieces: [], same_origin: false } };
    case "gate":
      return { type, config: {} };
  }
}

/** Smallest free identifier with the given prefix. */
export function freshId(prefix: string, taken: Iterable<string>): string {
  const used = new Set(taken);
  for (let i = 1; ; i++) if (!used.has(`${prefix}-${i}`)) return `${prefix}-${i}`;
}
export function freshName(base: string, taken: Iterable<string>): string {
  const used = new Set(taken);
  if (!used.has(base)) return base;
  for (let i = 2; ; i++) if (!used.has(`${base} ${i}`)) return `${base} ${i}`;
}

const PREFIX: Record<NodeType, string> = {
  source: "source",
  queue: "queue",
  server: "server",
  router: "router",
  resource_pool: "pool",
  sink: "sink",
  delay: "delay",
  seize: "seize",
  release: "release",
  assign: "assign",
  batch: "batch",
  separate: "separate",
  assembly: "assembly",
  gate: "gate",
};
export function createNode(g: Graph, type: NodeType, name: string, x: number, y: number): Node {
  const kind = defaultKind(type);
  // The only resource there is needs no choosing.
  const pools = g.nodes.filter((n) => n.type === "resource_pool");
  if (kind.type === "seize" && pools.length === 1) kind.config.resources = [{ pool_id: pools[0].id, units: 1 }];
  return {
    id: freshId(PREFIX[type], g.nodes.map((n) => n.id)),
    name: freshName(name, g.nodes.map((n) => n.name)),
    x,
    y,
    cost: NO_COST,
    ...kind,
  };
}

/** Shared resources that a node takes. */
export const needsOf = (n: Node): ResourceNeed[] => (n.type === "server" ? (n.config.resources ?? []) : n.type === "seize" ? n.config.resources : []);
export const poolsOf = (r: ResourceNeed): string[] => [r.pool_id, ...(r.alternatives ?? [])];
/** Nodes that take units of a pool. */
export const usersOfPool = (g: Graph, id: string) => g.nodes.filter((n) => needsOf(n).some((r) => poolsOf(r).includes(id)));

export const hasOutput = (n: Node) => n.type !== "sink" && n.type !== "resource_pool";
export const hasInput = (n: Node) => n.type !== "source" && n.type !== "resource_pool";

export function connect(g: Graph, from: string, to: string): Graph {
  const a = g.nodes.find((n) => n.id === from);
  const b = g.nodes.find((n) => n.id === to);
  if (!a || !b || a === b || !hasOutput(a) || !hasInput(b)) return g;
  if (g.edges.some((e) => e.from === from && e.to === to)) return g;
  const edge: Edge = { id: freshId("edge", g.edges.map((e) => e.id)), from, to, weight: 1 };
  return { ...g, edges: [...g.edges, edge] };
}

export function patchNode(g: Graph, id: string, f: (n: Node) => Node): Graph {
  return { ...g, nodes: g.nodes.map((n) => (n.id === id ? f(n) : n)) };
}
export function patchEdge(g: Graph, id: string, f: (e: Edge) => Edge): Graph {
  return { ...g, edges: g.edges.map((e) => (e.id === id ? f(e) : e)) };
}
export function removeItems(g: Graph, nodes: string[], edges: string[], notes: string[] = []): Graph {
  const n = new Set(nodes);
  const e = new Set(edges);
  return {
    ...g,
    nodes: g.nodes.filter((x) => !n.has(x.id)),
    notes: g.notes.filter((x) => !notes.includes(x.id)),
    edges: g.edges.filter((x) => !e.has(x.id) && !n.has(x.from) && !n.has(x.to)),
  };
}

/** Points the references of a copy to the blocks copied with it. */
function relink(n: Node, map: Map<string, string>): Node {
  const to = (id: string) => map.get(id) ?? id;
  const needs = (list: ResourceNeed[]) => list.map((r) => ({ ...r, pool_id: to(r.pool_id), ...(r.alternatives && { alternatives: r.alternatives.map(to) }) }));
  switch (n.type) {
    case "server":
      return n.config.resources ? { ...n, config: { ...n.config, resources: needs(n.config.resources) } } : n;
    case "seize":
      return { ...n, config: { ...n.config, resources: needs(n.config.resources) } };
    case "release":
      return { ...n, config: { pools: n.config.pools.map(to) } };
    case "assembly": {
      const { pieces, main_input } = n.config;
      return { ...n, config: { ...n.config, pieces: pieces.map((p) => ({ ...p, from: to(p.from) })), ...(main_input !== undefined && { main_input: to(main_input) }) } };
    }
    case "queue": {
      const { divert_to, reneging } = n.config;
      const patience = reneging?.divert_to !== undefined ? { ...reneging, divert_to: to(reneging.divert_to) } : reneging;
      return { ...n, config: { ...n.config, ...(divert_to !== undefined && { divert_to: to(divert_to) }), ...(patience && { reneging: patience }) } };
    }
    default:
      return n;
  }
}

export function duplicate(g: Graph, ids: string[], noteIds: string[] = []): { graph: Graph; created: string[]; notes: string[] } {
  const map = new Map<string, string>();
  const nodes = [...g.nodes];
  for (const id of ids) {
    const n = g.nodes.find((x) => x.id === id);
    if (!n) continue;
    const copy = {
      ...structuredClone(n),
      id: freshId(PREFIX[n.type], nodes.map((x) => x.id)),
      name: freshName(n.name.replace(/ \d+$/, ""), nodes.map((x) => x.name)),
      x: n.x + 32,
      y: n.y + 32,
    };
    map.set(id, copy.id);
    nodes.push(copy);
  }
  const own = new Set(map.values());
  const relinked = nodes.map((n) => (own.has(n.id) ? relink(n, map) : n));
  const edges = [...g.edges];
  for (const e of g.edges) {
    const from = map.get(e.from);
    const to = map.get(e.to);
    if (from && to) edges.push({ ...structuredClone(e), id: freshId("edge", edges.map((x) => x.id)), from, to });
  }
  const notes = [...g.notes];
  const copied = g.notes.filter((n) => noteIds.includes(n.id));
  for (const n of copied) notes.push({ ...n, id: freshId(n.kind, notes.map((x) => x.id)), x: n.x + 32, y: n.y + 32 });
  return { graph: { ...g, nodes: relinked, edges, notes }, created: [...map.values()], notes: notes.slice(g.notes.length).map((n) => n.id) };
}

/** Drops references to nodes and schedules that no longer exist. */
export function pruneGraph(g: Graph): Graph {
  const ids = new Map(g.nodes.map((n) => [n.id, n.type]));
  const schedules = new Set(g.schedules.map((s) => s.id));
  const isPool = (id: string) => ids.get(id) === "resource_pool";
  /** The first alternative replaces a pool that is gone. */
  const kept = (needs: ResourceNeed[]): ResourceNeed[] =>
    needs.every((r) => poolsOf(r).every(isPool))
      ? needs
      : needs.flatMap((r) => {
          const [pool_id, ...alternatives] = poolsOf(r).filter(isPool);
          return pool_id === undefined ? [] : [{ pool_id, units: r.units, ...(alternatives.length ? { alternatives } : {}) }];
        });
  const nodes = g.nodes.map((n): Node => {
    if (n.type === "seize") {
      const resources = kept(n.config.resources);
      return resources === n.config.resources ? n : { ...n, config: { ...n.config, resources } };
    }
    if (n.type === "release") {
      const pools = n.config.pools.filter(isPool);
      return pools.length === n.config.pools.length ? n : { ...n, config: { pools } };
    }
    if (n.type === "assembly") {
      const inputs = new Set(g.edges.filter((e) => e.to === n.id).map((e) => e.from));
      const c = n.config;
      const pieces = c.pieces.filter((p) => inputs.has(p.from));
      const lost = c.main_input !== undefined && !inputs.has(c.main_input);
      if (pieces.length === c.pieces.length && !lost) return n;
      const config = { ...c, pieces };
      if (lost) delete config.main_input;
      return { ...n, config };
    }
    if (n.type === "gate" && n.config.schedule_id !== undefined && !schedules.has(n.config.schedule_id)) return { ...n, config: {} };
    if (n.type === "queue") {
      const c = n.config;
      const lost = (id?: string) => id !== undefined && !ids.has(id);
      if (!lost(c.divert_to) && !lost(c.reneging?.divert_to)) return n;
      const config = { ...c };
      if (lost(c.divert_to)) delete config.divert_to;
      if (c.reneging && lost(c.reneging.divert_to)) config.reneging = { patience: c.reneging.patience };
      return { ...n, config };
    }
    if (n.type === "server") {
      const c = n.config;
      const lostSchedule = c.schedule_id !== undefined && !schedules.has(c.schedule_id);
      const resources = c.resources && kept(c.resources);
      if (!lostSchedule && resources === c.resources) return n;
      const config = { ...c, resources };
      if (lostSchedule) delete config.schedule_id;
      return { ...n, config };
    }
    if (n.type === "resource_pool" && n.config.schedule_id !== undefined && !schedules.has(n.config.schedule_id)) {
      return { ...n, config: { capacity: n.config.capacity } };
    }
    const own = scheduleOf(n);
    if (n.type === "source" && own !== undefined && !schedules.has(own)) {
      return { ...n, config: { ...n.config, arrivals: { type: "poisson", rate_per_hour: 12 } } };
    }
    return n;
  });
  return { ...g, nodes };
}

/** Nodes that use a weekly schedule. */
export const usersOf = (g: Graph, scheduleId: string) => g.nodes.filter((n) => scheduleOf(n) === scheduleId);
export function scheduleOf(n: Node): string | undefined {
  if (n.type === "source") return "schedule_id" in n.config.arrivals ? n.config.arrivals.schedule_id : undefined;
  if (hasUnits(n) || n.type === "gate") return n.config.schedule_id;
  return undefined;
}
export function createSchedule(g: Graph, kind: Schedule["kind"], name: string): Schedule {
  return {
    id: freshId("schedule", g.schedules.map((s) => s.id)),
    name: freshName(name, g.schedules.map((s) => s.name)),
    kind,
    values: Array.from({ length: 168 }, (_, i) => {
      const [day, hour] = [Math.floor(i / 24), i % 24];
      const open = day < 5 && hour >= 8 && hour < 18;
      return open ? (kind === "rate" ? 12 : 2) : 0;
    }),
  };
}

/** Largest number of channels or units the node can offer. */
export function capacityOf(sc: Scenario, n: Node): number | null {
  if (!hasUnits(n)) return null;
  const id = n.config.schedule_id;
  const s = id ? sc.schedules.find((x) => x.id === id) : undefined;
  return s ? Math.max(0, ...s.values) : n.config.capacity;
}

export function categoriesOf(g: Graph): string[] {
  const out = new Set<string>();
  for (const n of g.nodes) {
    if (n.type === "source") {
      for (const c of n.config.classes) out.add(c.category);
      if (n.config.arrivals.type === "trace") for (const c of n.config.arrivals.categories ?? []) out.add(c);
    }
    if (n.type === "assign") for (const o of n.config.operations) if (o.target === "category" && typeof o.value === "string") out.add(o.value);
    if (n.type === "batch" && n.config.category) out.add(n.config.category);
  }
  return [...out];
}
export function attributesOf(g: Graph): string[] {
  const out = new Set<string>(["category", "priority"]);
  for (const n of g.nodes) {
    if (n.type === "source") for (const c of n.config.classes) for (const k of Object.keys(c.attributes ?? {})) out.add(k);
    if (n.type === "assign") for (const o of n.config.operations) out.add(o.target);
  }
  return [...out];
}

/** Mean of a distribution, used to keep the scale when changing its family. */
export function meanOf(d: Distribution): number {
  switch (d.type) {
    case "deterministic":
      return d.value;
    case "exponential":
    case "truncated_normal":
    case "lognormal":
      return d.mean;
    case "weibull":
    case "gamma":
      return d.type === "gamma" ? d.shape * d.scale : d.scale * 0.9;
    case "triangular":
      return (d.min + d.mode + d.max) / 3;
    case "uniform":
      return (d.min + d.max) / 2;
    case "empirical": {
      const w = d.points.reduce((a, p) => a + p.weight, 0);
      return w > 0 ? d.points.reduce((a, p) => a + p.value * p.weight, 0) / w : 60;
    }
  }
}
export function convertDistribution(d: Distribution, type: DistributionType): Distribution {
  const m = Math.max(1, Math.round(meanOf(d) * 100) / 100);
  switch (type) {
    case "deterministic":
      return { type, value: m };
    case "exponential":
      return { type, mean: m };
    case "truncated_normal":
    case "lognormal":
      return { type, mean: m, std_dev: m * 0.3 };
    case "weibull":
      return { type, shape: 2, scale: m / 0.886227 };
    case "gamma":
      return { type, shape: 4, scale: m / 4 };
    case "triangular":
      return { type, min: m * 0.5, mode: m * 0.9, max: m * 1.6 };
    case "uniform":
      return { type, min: m * 0.5, max: m * 1.5 };
    case "empirical":
      return {
        type,
        interpolate: false,
        points: [
          { value: m * 0.5, weight: 1 },
          { value: m, weight: 2 },
          { value: m * 1.5, weight: 1 },
        ],
      };
  }
}

/** Whether somebody can be waiting for a station or a resource. */
export function hasLine(g: Graph, node: Node): boolean {
  if (node.type === "resource_pool") return usersOfPool(g, node.id).length > 0;
  const before = (id: string) => g.edges.filter((e) => e.to === id).flatMap((e) => g.nodes.filter((n) => n.id === e.from));
  const seen = new Set<string>();
  const todo = before(node.id);
  for (let n = todo.pop(); n; n = todo.pop()) {
    if (n.type === "queue" || n.type === "source") return true;
    if ((n.type === "router" || n.type === "assign" || n.type === "release") && !seen.has(n.id)) todo.push(...before(n.id));
    seen.add(n.id);
  }
  return false;
}
