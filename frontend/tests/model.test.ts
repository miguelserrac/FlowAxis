import { describe, expect, it } from "vitest";
import { clockText } from "../src/lib/format";
import { attributesOf, categoriesOf, connect, createNode, duplicate, hasLine, NODE_GROUPS, NODE_TYPES, pruneGraph, removeItems, usersOfPool } from "../src/lib/model";
import type { Calendar, Graph, Node, NodeOf, NodeType } from "../src/lib/types";

const empty: Graph = { nodes: [], edges: [], schedules: [], notes: [] };
const withNodes = (...types: NodeType[]) => types.reduce<Graph>((g, type) => ({ ...g, nodes: [...g.nodes, createNode(g, type, type, 0, 0)] }), empty);
const get = <T extends NodeType>(g: Graph, type: T, i = 0) => g.nodes.filter((n) => n.type === type)[i] as NodeOf<T>;
const patch = (g: Graph, id: string, config: object): Graph => ({ ...g, nodes: g.nodes.map((n) => (n.id === id ? ({ ...n, config: { ...n.config, ...config } } as Node) : n)) });

describe("blocks", () => {
  it("knows where somebody can be waiting", () => {
    const g = withNodes("queue", "router", "server", "delay", "server", "resource_pool");
    const [q, r, near, delay, far, pool] = g.nodes.map((n) => n.id);
    const all = [[q, r], [r, near], [near, delay], [delay, far]].reduce((h, [a, b]) => connect(h, a, b), g);
    const line = (h: Graph, id: string) => hasLine(h, h.nodes.find((n) => n.id === id)!);
    expect([line(all, near), line(all, far), line(all, pool)]).toEqual([true, false, false]);
    expect(line(patch(all, near, { resources: [{ pool_id: pool, units: 1 }] }), pool)).toBe(true);
  });

  it("offers every type once in the palette", () => {
    const all = NODE_GROUPS.flatMap((g) => [...g.types]);
    expect(new Set(all).size).toBe(all.length);
    expect(all).toEqual(NODE_TYPES);
    expect(all).toHaveLength(14);
  });

  it("takes the only pool there is", () => {
    const g = withNodes("resource_pool", "seize");
    expect(get(g, "seize").config.resources).toEqual([{ pool_id: get(g, "resource_pool").id, units: 1 }]);
    expect(usersOfPool(g, get(g, "resource_pool").id)).toHaveLength(1);
    expect(get(withNodes("resource_pool", "resource_pool", "seize"), "seize").config.resources).toEqual([]);
  });

  it("uses the alternative when the preferred pool is deleted", () => {
    let g = withNodes("resource_pool", "resource_pool", "seize", "server", "release");
    const [a, b] = [get(g, "resource_pool").id, get(g, "resource_pool", 1).id];
    const resources = [{ pool_id: a, units: 2, alternatives: [b] }];
    g = patch(patch(patch(g, get(g, "seize").id, { resources }), get(g, "server").id, { resources }), get(g, "release").id, { pools: [a, b] });
    expect(pruneGraph(g)).toEqual(g);
    g = pruneGraph(removeItems(g, [a], []));
    expect(get(g, "seize").config.resources).toEqual([{ pool_id: b, units: 2 }]);
    expect(get(g, "server").config.resources).toEqual([{ pool_id: b, units: 2 }]);
    expect(get(g, "release").config.pools).toEqual([b]);
    g = pruneGraph(removeItems(g, [b], []));
    expect(get(g, "seize").config.resources).toEqual([]);
  });

  it("forgets the pieces of an input that is no longer connected", () => {
    let g = withNodes("delay", "queue", "assembly");
    const [a, b, join] = g.nodes.map((n) => n.id);
    g = patch(connect(connect(g, a, join), b, join), join, { pieces: [{ from: a, units: 4 }, { from: b, units: 2 }], main_input: a });
    expect(pruneGraph(g)).toEqual(g);
    const { pieces, main_input } = get(pruneGraph(removeItems(g, [], [g.edges[0].id])), "assembly").config;
    expect(pieces).toEqual([{ from: b, units: 2 }]);
    expect(main_input).toBeUndefined();
  });

  it("opens a gate and changes the arrivals when their schedule is deleted", () => {
    let g = withNodes("gate", "source");
    g = patch(patch(g, get(g, "gate").id, { schedule_id: "x" }), get(g, "source").id, {
      arrivals: { type: "appointments", schedule_id: "x", lateness_mean_sec: 0, lateness_sd_sec: 0, no_show_pct: 0 },
    });
    g = pruneGraph(g);
    expect(get(g, "gate").config).toEqual({});
    expect(get(g, "source").config.arrivals.type).toBe("poisson");
  });

  it("links copies to the blocks copied with them", () => {
    let g = withNodes("resource_pool", "seize", "delay", "assembly");
    const [pool, seize, delay, join] = g.nodes.map((n) => n.id);
    g = patch(connect(g, delay, join), join, { pieces: [{ from: delay, units: 3 }] });
    const all = duplicate(g, [pool, seize, delay, join]);
    const copies = all.graph.nodes.slice(4);
    expect(get({ ...g, nodes: copies }, "seize").config.resources[0].pool_id).toBe(copies[0].id);
    expect(get({ ...g, nodes: copies }, "assembly").config.pieces).toEqual([{ from: copies[2].id, units: 3 }]);
    // What is not copied is shared.
    const one = duplicate(g, [seize]);
    expect((one.graph.nodes[4] as NodeOf<"seize">).config.resources[0].pool_id).toBe(pool);
    expect(get(g, "seize").config.resources[0].pool_id).toBe(pool);
  });

  it("knows the categories and attributes that the blocks create", () => {
    let g = withNodes("source", "assign", "batch");
    g = patch(g, get(g, "source").id, { arrivals: { type: "trace", times_sec: [1, 2], categories: ["A", "B"] } });
    g = patch(g, get(g, "assign").id, { operations: [{ target: "category", op: "set", value: "C" }, { target: "visits", op: "add", value: 1 }] });
    g = patch(g, get(g, "batch").id, { category: "Pallet" });
    expect(categoriesOf(g)).toEqual(expect.arrayContaining(["A", "B", "C", "Pallet"]));
    expect(attributesOf(g)).toEqual(["category", "priority", "visits"]);
  });
});

describe("clock", () => {
  const cal: Calendar = { enabled: true, start_day: 2, start_hour: 8 };
  it("counts days and names weekdays", () => {
    expect(clockText(0, cal, "es")).toBe("Día 01 · Mié 08:00:00");
    expect(clockText(17 * 3600, cal, "es")).toBe("Día 02 · Jue 01:00:00");
  });
  it("shows real dates across months and leap days", () => {
    const real = { ...cal, start_date: "2028-02-28" };
    expect(clockText(0, real, "en")).toBe("Mon 28 Feb 2028 · 08:00:00");
    expect(clockText(24 * 3600, real, "en")).toBe("Tue 29 Feb 2028 · 08:00:00");
    expect(clockText(48 * 3600 + 61, real, "en")).toBe("Wed 01 Mar 2028 · 08:01:01");
    expect(clockText(0, { ...real, start_date: "2027-02-30" }, "es")).toBe("Día 01 · Mié 08:00:00");
  });
});
