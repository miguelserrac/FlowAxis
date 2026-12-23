import { describe, expect, it } from "vitest";
import { createNode } from "../src/lib/model";
import { activeOf, cloneScenario, deleteScenario, edit, flush, redo, refresh, resolveLocked, setScenarioInfo, store, undo, updateSettings } from "../src/lib/store";
import { native } from "./native";

const nodes = () => activeOf(store.get().project)!.nodes;
const add = (type: "queue" | "server", merge?: string) => edit((g) => ({ ...g, nodes: [...g.nodes, createNode(g, type, type, 0, 0)] }), { merge });

describe("editing", () => {
  it("shows an edit at once and sends it once", async () => {
    add("queue");
    expect(nodes()).toHaveLength(1);
    expect(store.get().status.dirty).toBe(true);
    expect(native.calls).not.toContain("update_scenario");
    await flush();
    expect(native.calls.filter((c) => c === "update_scenario")).toHaveLength(1);
    expect(native.project!.scenarios[0].nodes).toHaveLength(1);
  });

  it("joins edits with the same key in one step and separates the rest", async () => {
    add("queue", "drag");
    add("queue", "drag");
    await flush();
    expect(native.past).toHaveLength(1);
    add("server");
    add("server");
    await flush();
    expect(native.past).toHaveLength(3);
  });

  it("goes back to the accepted document when the core rejects an edit", async () => {
    native.fail.update_scenario = "too many blocks";
    add("queue");
    await expect(flush()).rejects.toBe("too many blocks");
    expect(nodes()).toHaveLength(0);
  });

  it("does not lose an edit made while the document is being read", async () => {
    const reading = refresh();
    add("queue");
    await reading;
    await flush();
    expect(nodes()).toHaveLength(1);
    expect(native.project!.scenarios[0].nodes).toHaveLength(1);
  });

  it("asks before editing a locked scenario", async () => {
    await setScenarioInfo("base", { locked: true });
    add("queue");
    expect(nodes()).toHaveLength(0);
    expect(store.get().dialog?.type).toBe("locked");
    await resolveLocked("clone");
    await flush();
    expect(store.get().project!.active_scenario).toBe("copy1");
    expect(nodes()).toHaveLength(1);
    expect(native.project!.scenarios[0].nodes).toHaveLength(0);
  });
});

describe("undo and redo", () => {
  it("includes the edit that has not been sent yet", async () => {
    add("queue");
    await undo();
    expect(nodes()).toHaveLength(0);
    expect(store.get().status.redo).not.toBeNull();
    await redo();
    expect(nodes()).toHaveLength(1);
  });

  it("covers settings, scenarios and their removal", async () => {
    updateSettings({ currency: "$" });
    await flush();
    await cloneScenario("base");
    await deleteScenario("copy1");
    expect(store.get().project!.scenarios).toHaveLength(1);
    await undo();
    expect(store.get().project!.scenarios).toHaveLength(2);
    await undo();
    await undo();
    expect(store.get().project!.settings.currency).toBe("€");
    expect(store.get().status.undo).toBeNull();
  });

  it("forgets the redo steps after a new edit", async () => {
    add("queue");
    await undo();
    add("server");
    expect(store.get().status.redo).toBeNull();
    await redo();
    expect(nodes().map((n) => n.type)).toEqual(["server"]);
  });

  it("drops from the selection the blocks that no longer exist", async () => {
    add("queue");
    const id = nodes()[0].id;
    store.set({ selection: { nodes: [id], edges: [] } });
    await undo();
    expect(store.get().selection.nodes).toEqual([]);
  });
});
