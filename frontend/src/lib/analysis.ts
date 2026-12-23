// What can be varied, limited or replaced in a model, for the analysis views.

import { parseNumber } from "./format";
import { translate, type Key } from "./i18n";
import { capacityOf } from "./model";
import { store } from "./store";
import type { Constraint, Distribution, Factor, Graph, KpiName, Node, NodeMetric, Parameter, Scenario } from "./types";

const t = (key: Key) => translate(store.get().prefs.lang, key);

export interface FactorOption {
  id: string;
  factor: Factor;
  target?: string;
  /** Multipliers start at 1; capacities and shares are absolute. */
  current: number;
}
export const isMultiplier = (f: Factor) => f !== "capacity" && f !== "route_share";
export const factorId = (p: { factor: Factor; target?: string }) => `${p.factor}:${p.target ?? ""}`;

/** Every assumption of a scenario that a sensitivity analysis can change. */
export function factorsOf(sc: Scenario): FactorOption[] {
  const out: FactorOption[] = [];
  const add = (factor: Factor, target?: string, current = 1) => out.push({ id: factorId({ factor, target }), factor, target, current });
  const sources = sc.nodes.filter((n) => n.type === "source");
  if (sources.length) add("arrivals");
  if (sources.length > 1) for (const n of sources) add("arrivals", n.id);
  for (const n of sc.nodes) if (n.type === "server" || n.type === "delay") add("service_time", n.id);
  for (const n of sc.nodes) {
    const c = n.type === "queue" ? (n.config.capacity ?? null) : capacityOf(sc, n);
    if (c !== null && c > 0) add("capacity", n.id, c);
  }
  for (const n of sc.nodes) {
    if (n.type === "queue" && n.config.reneging) add("patience", n.id);
    if (n.type === "server" && n.config.setup) add("setup_time", n.id);
    if (n.type === "server" && n.config.failures) {
      add("time_to_failure", n.id);
      add("repair_time", n.id);
    }
    if (n.type === "router" && n.config.rule === "probabilistic") {
      const ways = sc.edges.filter((e) => e.from === n.id && e.weight > 0);
      const total = ways.reduce((a, e) => a + e.weight, 0);
      if (ways.length > 1) for (const e of ways) add("route_share", e.id, (100 * e.weight) / total);
    }
  }
  return out;
}

export function targetName(sc: Scenario, p: { factor: Factor; target?: string }): string {
  const name = (id: string) => sc.nodes.find((n) => n.id === id)?.name ?? id;
  if (!p.target) return "";
  const e = p.factor === "route_share" ? sc.edges.find((x) => x.id === p.target) : undefined;
  return e ? `${name(e.from)} → ${name(e.to)}` : name(p.target);
}
export function factorName(sc: Scenario, p: { factor: Factor; target?: string }): string {
  return p.target ? `${t(`factor.${p.factor}`)} · ${targetName(sc, p)}` : t("factor.all_arrivals");
}

const round = (v: number, step: number) => Math.round(v / step) * step;
/** Sensible range around the value of the model. */
export function rangeOf(o: FactorOption, wide: boolean): Omit<Parameter, "factor" | "target"> {
  const c = o.current;
  if (o.factor === "capacity") {
    const away = Math.max(wide ? 3 : 1, Math.round(c * (wide ? 0.4 : 0.1)));
    const [low, high] = [Math.max(1, c - away), c + away];
    return { low, high, steps: Math.min(11, high - low + 1) };
  }
  if (o.factor === "route_share") {
    const away = wide ? 30 : 10;
    return { low: round(Math.max(0, c - away), 0.1), high: round(Math.min(100, c + away), 0.1), steps: 9 };
  }
  return wide ? { low: 0.6, high: 1.4, steps: 9 } : { low: 0.8, high: 1.2, steps: 2 };
}

// --------------------------------------------------------------- distributions

export interface TimeSlot {
  id: string;
  node: Node;
  what: "service" | "duration" | "interarrival" | "patience" | "setup" | "mtbf" | "mttr";
}
/** Places of a model that take a distribution of times. */
export function timeSlots(g: Graph): TimeSlot[] {
  return g.nodes.flatMap((node) => {
    const what: TimeSlot["what"][] = [];
    if (node.type === "server") {
      what.push("service");
      if (node.config.setup) what.push("setup");
      if (node.config.failures) what.push("mtbf", "mttr");
    }
    if (node.type === "delay") what.push("duration");
    if (node.type === "source") what.push("interarrival");
    if (node.type === "queue" && node.config.reneging) what.push("patience");
    return what.map((w) => ({ id: `${node.id}:${w}`, node, what: w }));
  });
}
export function withTimes(n: Node, what: TimeSlot["what"], d: Distribution): Node {
  if (n.type === "server") {
    const f = n.config.failures;
    if (what === "mtbf" || what === "mttr") return f ? { ...n, config: { ...n.config, failures: { ...f, [what]: d } } } : n;
    return { ...n, config: { ...n.config, [what]: d } };
  }
  if (n.type === "delay") return { ...n, config: { ...n.config, duration: d } };
  if (n.type === "source") return { ...n, config: { ...n.config, arrivals: { type: "interarrival", distribution: d } } };
  if (n.type === "queue" && n.config.reneging) return { ...n, config: { ...n.config, reneging: { ...n.config.reneging, patience: d } } };
  return n;
}

/** Numbers of a pasted text, in any layout, and the lines that are not. */
export function parseSamples(text: string): { values: number[]; wrong: number[] } {
  const values: number[] = [];
  const wrong: number[] = [];
  text.split(/\r?\n/).forEach((line, i) => {
    const cells = line.split(/[;\t]|\s{1,}/).filter(Boolean);
    const read = cells.map(parseNumber);
    if (read.some((v) => v === null || v < 0)) {
      // The first line may be the name of the column.
      if (values.length || i > 0) wrong.push(i + 1);
    } else values.push(...(read as number[]));
  });
  return { values, wrong };
}

// --------------------------------------------------------------------- limits

export const NODE_METRICS: NodeMetric[] = ["utilization", "waiting", "wait_sec"];
export const LIMIT_KPIS: KpiName[] = [
  "wait_mean",
  "wait_p90",
  "wait_p95",
  "wait_p99",
  "lead_mean",
  "lead_p95",
  "abandon_pct",
  "throughput_per_hour",
  "queue_mean",
  "wip_mean",
  "unfinished",
  "total_cost_per_hour",
  "net_per_hour",
];
export const isNodeMetric = (m: Constraint["metric"]): m is NodeMetric => (NODE_METRICS as string[]).includes(m);
/** Blocks for which a measure makes sense. */
export const measured = (sc: Scenario, m: NodeMetric) =>
  sc.nodes.filter((n) => (m === "utilization" ? n.type === "server" || n.type === "resource_pool" : ["queue", "server", "seize", "batch", "assembly", "gate"].includes(n.type)));

export type MetricUnit = "time" | "percent" | "share" | "money" | "rate" | "number";
export function unitOf(m: Constraint["metric"]): MetricUnit {
  if (m === "utilization") return "share";
  if (m.startsWith("lead") || m.startsWith("wait_") || m.startsWith("unfinished_age")) return "time";
  if (m.endsWith("_pct")) return "percent";
  if (m.endsWith("cost_per_hour") || m === "revenue_per_hour" || m === "net_per_hour") return "money";
  return m.endsWith("per_hour") ? "rate" : "number";
}
