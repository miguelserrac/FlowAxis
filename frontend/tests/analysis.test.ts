import { describe, expect, it } from "vitest";
import { factorsOf, isMultiplier, parseSamples, rangeOf, timeSlots, unitOf, withTimes } from "../src/lib/analysis";
import { createNode } from "../src/lib/model";
import type { Distribution, Graph, Node, NodeType, Scenario } from "../src/lib/types";

const graph = (...types: NodeType[]) => types.reduce<Graph>((g, type) => ({ ...g, nodes: [...g.nodes, createNode(g, type, type, 0, 0)] }), { nodes: [], edges: [], schedules: [], notes: [] });
const scenario = (g: Graph) => ({ id: "s", name: "s", ...g }) as Scenario;
const patch = (g: Graph, i: number, config: object): Graph => ({ ...g, nodes: g.nodes.map((n, k) => (k === i ? ({ ...n, config: { ...n.config, ...config } } as Node) : n)) });

describe("factors", () => {
  it("offers only what the model has", () => {
    let g = graph("source", "queue", "server", "sink");
    const kinds = () => factorsOf(scenario(g)).map((f) => f.factor);
    expect(kinds()).toEqual(["arrivals", "service_time", "capacity"]);
    const times: Distribution = { type: "exponential", mean: 60 };
    g = patch(patch(g, 1, { capacity: 6, reneging: { patience: times } }), 2, { setup: times, failures: { mtbf: times, mttr: times } });
    expect(kinds()).toEqual(["arrivals", "service_time", "capacity", "capacity", "patience", "setup_time", "time_to_failure", "repair_time"]);
  });

  it("reads the share of each way out of a router", () => {
    const g = graph("source", "router", "sink", "sink");
    const [s, r, a, b] = g.nodes.map((n) => n.id);
    g.nodes[1] = { ...g.nodes[1], config: { rule: "probabilistic" } } as Node;
    g.edges = [
      { id: "e0", from: s, to: r, weight: 1 },
      { id: "e1", from: r, to: a, weight: 3 },
      { id: "e2", from: r, to: b, weight: 1 },
    ];
    expect(factorsOf(scenario(g)).flatMap((f) => (f.factor === "route_share" ? [[f.target, f.current]] : []))).toEqual([
      ["e1", 75],
      ["e2", 25],
    ]);
  });

  it("proposes ranges that go up and contain the current value", () => {
    for (const wide of [false, true])
      for (const [factor, current] of [["capacity", 1], ["capacity", 40], ["route_share", 5], ["route_share", 97], ["arrivals", 1]] as const) {
        const r = rangeOf({ id: "", factor, current }, wide);
        expect(r.low).toBeLessThan(r.high);
        expect(r.low <= current && current <= r.high, `${factor} ${current}`).toBe(true);
        if (factor === "capacity") expect(r.low).toBeGreaterThanOrEqual(1);
        if (factor === "route_share") expect(r.high).toBeLessThanOrEqual(100);
        expect(isMultiplier(factor)).toBe(factor === "arrivals");
      }
  });
});

describe("samples", () => {
  it("reads both decimal marks in any layout", () => {
    expect(parseSamples("4,2\n5.1\r\n\n3").values).toEqual([4.2, 5.1, 3]);
    expect(parseSamples("1,5; 2,5\t3 4").values).toEqual([1.5, 2.5, 3, 4]);
  });
  it("skips a header and reports the wrong lines", () => {
    expect(parseSamples("minutos\n4\n5")).toEqual({ values: [4, 5], wrong: [] });
    expect(parseSamples("4\nabc\n-3\n5")).toEqual({ values: [4, 5], wrong: [2, 3] });
  });
});

describe("times of a block", () => {
  it("replaces each distribution without touching the rest", () => {
    const d: Distribution = { type: "uniform", min: 1, max: 2 };
    const old: Distribution = { type: "exponential", mean: 60 };
    const g = patch(patch(graph("source", "queue", "server", "delay"), 1, { reneging: { patience: old, divert_to: "x" } }), 2, { failures: { mtbf: old, mttr: old } });
    expect(timeSlots(g).map((s) => s.what)).toEqual(["interarrival", "patience", "service", "mtbf", "mttr", "duration"]);
    for (const { node, what } of timeSlots(g)) {
      const next = withTimes(node, what, d);
      expect(JSON.stringify(next)).toContain('"uniform"');
      expect(next.id).toBe(node.id);
    }
    expect(withTimes(g.nodes[1], "patience", d).config).toMatchObject({ reneging: { patience: d, divert_to: "x" } });
    expect(withTimes(g.nodes[2], "mttr", d).config).toMatchObject({ failures: { mtbf: old, mttr: d } });
  });
});

it("knows the unit of every indicator", () => {
  expect((["wait_mean", "wait_sec", "abandon_pct", "utilization", "net_per_hour", "throughput_per_hour", "queue_mean", "waiting"] as const).map(unitOf)).toEqual(["time", "time", "percent", "share", "money", "rate", "number", "number"]);
});
