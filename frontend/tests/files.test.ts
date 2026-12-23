import { describe, expect, it, vi } from "vitest";
import { ipc } from "../src/lib/ipc";
import { closeProject, fileName, manage, newProject, openProject, quit, resolveRecovery, saveProject, store, updateSettings } from "../src/lib/store";
import type { Recovery } from "../src/lib/types";
import { native } from "./native";

const settled = () => vi.waitFor(() => expect(native.calls.at(-1)).toBeDefined());
const name = () => store.get().project?.meta.name;
const modify = () => updateSettings({ currency: "$" });
const THUMB = { nodes: [], edges: [] };

describe("project files", () => {
  it("opens another project directly when there is nothing to lose", async () => {
    await openProject("D:\\b.flowaxis");
    await vi.waitFor(() => expect(store.get().path).toBe("D:\\b.flowaxis"));
    expect(store.get().dialog).toBeNull();
    expect(store.get().status.dirty).toBe(false);
  });

  it.each([
    ["opening", () => openProject("D:\\b.flowaxis"), "open_project"],
    ["creating", () => newProject("clinic"), "new_project"],
    ["closing", () => closeProject(), "close_project"],
    ["leaving", () => quit(), "quit"],
  ])("asks before losing changes when %s", async (_, act, command) => {
    modify();
    await act();
    const dialog = store.get().dialog;
    expect(dialog?.type).toBe("discard");
    expect(native.calls).not.toContain(command);
    if (dialog?.type === "discard") dialog.proceed();
    await vi.waitFor(() => expect(native.calls).toContain(command));
  });

  it("closing leads to the start screen", async () => {
    await closeProject();
    await vi.waitFor(() => expect(store.get().project).toBeNull());
    expect(store.get().home).toBe("start");
  });

  it("a template creates an untitled project", async () => {
    await newProject("clinic");
    await vi.waitFor(() => expect(name()).toBe("clinic"));
    expect(store.get().path).toBeNull();
    store.set({ prefs: { ...store.get().prefs, lang: "en" } });
    expect(fileName(null, store.get().project!)).toBe("Untitled · clinic");
    expect(fileName("/home/x/plan.flowaxis", store.get().project!)).toBe("plan.flowaxis");
  });

  it("saving asks for a path only the first time and can be cancelled", async () => {
    await newProject();
    await vi.waitFor(() => expect(store.get().path).toBeNull());
    modify();
    expect(await saveProject()).toBe(false);
    expect(store.get().status.dirty).toBe(true);
    native.pick = "D:\\new.flowaxis";
    expect(await saveProject()).toBe(true);
    native.pick = "D:\\other.flowaxis";
    modify();
    expect(await saveProject()).toBe(true);
    expect(store.get().path).toBe("D:\\new.flowaxis");
    expect(store.get().status.dirty).toBe(false);
    expect(await saveProject(true)).toBe(true);
    expect(store.get().path).toBe("D:\\other.flowaxis");
  });

  it("offers the unsaved work of a file and respects the answer", async () => {
    const recovery: Recovery = { key: "k1", path: "D:\\b.flowaxis", name: "B", at: 1, thumb: THUMB };
    native.library.recoveries = [recovery];
    await openProject("D:\\b.flowaxis");
    await vi.waitFor(() => expect(store.get().dialog?.type).toBe("recovery"));
    expect(name()).toBe("Test");
    resolveRecovery("file");
    await vi.waitFor(() => expect(store.get().path).toBe("D:\\b.flowaxis"));
    await openProject("D:\\b.flowaxis");
    await vi.waitFor(() => expect(store.get().dialog?.type).toBe("recovery"));
    resolveRecovery("recover");
    await vi.waitFor(() => expect(name()).toBe("recovered k1"));
  });

  it("a file that cannot be opened leaves the current project untouched", async () => {
    native.fail.open_project = "The file is damaged";
    await openProject("D:\\bad.flowaxis");
    await vi.waitFor(() => expect(store.get().toasts.at(-1)?.text).toBe("The file is damaged"));
    expect(name()).toBe("Test");
  });

  it("changes the list of recent files", async () => {
    native.library.recents = ["a", "b"].map((path) => ({ path, name: path, at: 1, pinned: false, exists: true, thumb: THUMB }));
    await manage(() => ipc.pinRecent("b", true));
    expect(store.get().library.recents.map((r) => r.pinned)).toEqual([false, true]);
    await manage(() => ipc.forgetRecent("a"));
    expect(store.get().library.recents.map((r) => r.path)).toEqual(["b"]);
    await settled();
  });
});
