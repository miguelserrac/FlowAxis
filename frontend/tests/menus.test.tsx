import { act } from "react";
import { createRoot, type Root } from "react-dom/client";
import { afterEach, beforeEach, describe, expect, it } from "vitest";
import { chordOf, COMMAND_IDS, commandFor, COMMANDS, isEnabled, MENUS, type CommandId, type MenuItemSpec } from "../src/lib/commands";
import { en } from "../src/lib/en";
import { es } from "../src/lib/es";
import { store, updateSettings } from "../src/lib/store";
import { MenuBar } from "../src/panels/MenuBar";
import { rank } from "../src/ui/Finder";

const key = (k: string, m: Partial<Record<"ctrlKey" | "shiftKey" | "altKey", boolean>> = {}) => ({ key: k, ctrlKey: false, metaKey: false, shiftKey: false, altKey: false, ...m });
const flat = (items: MenuItemSpec[]): CommandId[] => items.flatMap((i) => (i === "-" ? [] : typeof i === "string" ? [i] : "items" in i ? flat(i.items) : []));

describe("commands", () => {
  it("has no shortcut twice", () => {
    const keys = COMMAND_IDS.flatMap((id) => [COMMANDS[id].keys, ...(COMMANDS[id].also ?? [])]).filter(Boolean);
    expect(new Set(keys).size).toBe(keys.length);
  });

  it("offers every command in the menus, once", () => {
    const listed = MENUS.flatMap((m) => flat(m.items));
    expect([...listed].sort()).toEqual([...COMMAND_IDS].sort());
  });

  it("reads key presses", () => {
    expect(chordOf(key("s", { ctrlKey: true }))).toBe("Ctrl+S");
    expect(chordOf(key("S", { ctrlKey: true, shiftKey: true }))).toBe("Ctrl+Shift+S");
    expect(chordOf(key("+", { ctrlKey: true, shiftKey: true }))).toBe("Ctrl++");
    expect(commandFor(key("Z", { ctrlKey: true, shiftKey: true }), false)).toBe("edit.redo");
    expect(commandFor(key("Delete"), false)).toBe("edit.delete");
  });

  it("leaves to text fields the keys they need", () => {
    for (const k of ["z", "x", "c", "v", "a"]) expect(commandFor(key(k, { ctrlKey: true }), true)).toBeUndefined();
    expect(commandFor(key("f"), true)).toBeUndefined();
    expect(commandFor(key("s", { ctrlKey: true }), true)).toBe("file.save");
    // AltGr+2 writes @ on a Spanish keyboard.
    expect(commandFor(key("2", { ctrlKey: true, altKey: true }), false)).toBeUndefined();
  });

  it("disables what makes no sense", async () => {
    expect(isEnabled("edit.undo")).toBe(false);
    updateSettings({ currency: "$" });
    expect(isEnabled("edit.undo")).toBe(true);
    expect(isEnabled("edit.copy")).toBe(false);
    store.set({ home: "start" });
    expect(isEnabled("edit.undo")).toBe(false);
    expect(isEnabled("file.save")).toBe(true);
    store.set({ project: null });
    expect(isEnabled("file.save")).toBe(false);
    expect(isEnabled("file.open")).toBe(true);
  });
});

describe("texts", () => {
  it("has the same keys and parameters in both languages", () => {
    expect(Object.keys(en).sort()).toEqual(Object.keys(es).sort());
    const params = (s: string) => [...s.matchAll(/\{(\w+)\}/g)].map((m) => m[1]).sort();
    for (const k of Object.keys(es) as (keyof typeof es)[]) expect(params(en[k]), k).toEqual(params(es[k]));
  });

  it("gives each menu its own letter", () => {
    for (const texts of [es, en]) {
      const letters = MENUS.map((m) => texts[m.label].split("&")[1][0].toLowerCase());
      expect(new Set(letters).size).toBe(MENUS.length);
    }
  });

  it("finds without accents and prefers the start of a word", () => {
    expect(rank("Simulación", "simulacion")).toBe(0);
    expect(rank("Cola de imagen", "imagen cola")).toBeLessThan(Infinity);
    expect(rank("Guardar", "ar")).toBeGreaterThan(rank("Arrastrar", "ar"));
    expect(rank("Cola", "x")).toBe(Infinity);
  });
});

describe("menu bar", () => {
  let root: Root;
  const press = (k: string, m: KeyboardEventInit = {}) =>
    act(async () => {
      const target = document.activeElement ?? document.body;
      target.dispatchEvent(new KeyboardEvent("keydown", { key: k, bubbles: true, cancelable: true, ...m }));
      target.dispatchEvent(new KeyboardEvent("keyup", { key: k, bubbles: true, cancelable: true }));
    });
  const focused = () => document.activeElement?.textContent ?? "";

  beforeEach(async () => {
    store.set({ prefs: { ...store.get().prefs, lang: "en" } });
    document.body.innerHTML = "<div id=root></div>";
    root = createRoot(document.getElementById("root")!);
    await act(async () => root.render(<MenuBar />));
  });
  afterEach(() => act(async () => root.unmount()));

  it("opens and moves with the keyboard alone", async () => {
    await press("Alt");
    expect(focused()).toBe("File");
    await press("ArrowRight");
    expect(focused()).toBe("Edit");
    await press("ArrowLeft");
    await press("ArrowDown");
    expect(focused()).toContain("New");
    await press("ArrowUp");
    expect(focused()).toContain("Exit");
    await press("ArrowRight");
    expect(document.querySelector("[aria-expanded=true]")?.textContent).toBe("Edit");
    await press("Escape");
    expect(document.querySelector(".menu")).toBeNull();
  });

  it("opens a menu with its letter and jumps to an item", async () => {
    await press("v", { altKey: true });
    expect(document.querySelector("[aria-expanded=true]")?.textContent).toBe("View");
    await press("t");
    expect(focused()).toBe("Theme");
    await press("ArrowRight");
    expect(document.querySelectorAll(".menu")).toHaveLength(2);
    expect(focused()).toBe("Dark");
    await press("ArrowLeft");
    expect(focused()).toBe("Theme");
  });

  it("runs the chosen command and shows its state", async () => {
    await press("v", { altKey: true });
    const items = [...document.querySelectorAll<HTMLButtonElement>(".menu button")];
    const compare = items.find((b) => b.textContent?.startsWith("Compare"))!;
    expect(items[0].getAttribute("aria-checked")).toBe("true");
    await act(async () => compare.click());
    expect(store.get().view).toBe("compare");
    expect(document.querySelector(".menu")).toBeNull();
  });
});
