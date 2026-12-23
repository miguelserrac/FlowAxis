import { beforeEach, vi } from "vitest";
import { native } from "./native";

vi.mock("@tauri-apps/api/core", () => ({ invoke: native.invoke }));
vi.mock("@tauri-apps/api/event", () => ({ listen: vi.fn(async () => () => undefined) }));
vi.mock("@tauri-apps/api/webview", () => ({ getCurrentWebview: () => ({ onDragDropEvent: vi.fn(async () => () => undefined) }) }));
vi.mock("@tauri-apps/api/window", () => ({
  getCurrentWindow: () => ({ setTitle: vi.fn(async () => undefined), isFullscreen: async () => false, setFullscreen: vi.fn(async () => undefined) }),
}));

(globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;

beforeEach(async () => {
  const { store, NO_SELECTION, refresh } = await import("../src/lib/store");
  native.calls = [];
  native.fail = {};
  native.pick = null;
  native.library = { recents: [], recoveries: [], templates: [] };
  native.load("Test", "C:\\models\\test.flowaxis");
  await refresh();
  store.set({ home: null, view: "studio", dialog: null, finder: null, toasts: [], selection: NO_SELECTION, job: null });
});
