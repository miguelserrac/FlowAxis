import { useEffect, useLayoutEffect, useState } from "react";
import { useT } from "./lib/i18n";
import { liveControl, deleteScenario, dismissToast, openProject, resolveLocked, saveProject, setPreferences, store, useApp, useScenario } from "./lib/store";
import { hud } from "./lib/live";
import { ActivityBar } from "./panels/ActivityBar";
import { CommandBar } from "./panels/CommandBar";
import { Inspector } from "./panels/Inspector";
import { LeftPanel } from "./panels/LeftPanel";
import { StatusBar } from "./panels/StatusBar";
import { Studio } from "./studio/Studio";
import { Button, cx, Modal, Resizer } from "./ui/controls";
import { Icon, Logo } from "./ui/icons";
import { Compare } from "./views/Compare";
import { MonteCarlo } from "./views/MonteCarlo";
import { Optimize } from "./views/Optimize";
import { Resources } from "./views/Resources";
import { SettingsView } from "./views/Settings";

export function App() {
  const t = useT();
  const ready = useApp((s) => s.ready);
  const fatal = useApp((s) => s.fatal);
  const { lang, theme, accent } = useApp((s) => s.prefs);
  // Layout effects run before the canvas reads the computed colors.
  useLayoutEffect(() => {
    Object.assign(document.documentElement, { lang });
    Object.assign(document.documentElement.dataset, { theme, accent });
  }, [lang, theme, accent]);
  useShortcuts();
  if (fatal) {
    return (
      <div className="splash">
        <Logo size={40} />
        <strong>{t("app.failed")}</strong>
        <code>{fatal}</code>
      </div>
    );
  }
  if (!ready) {
    return (
      <div className="splash">
        <Logo size={40} />
      </div>
    );
  }
  return <Workbench />;
}

function Workbench() {
  const view = useApp((s) => s.view);
  return (
    <div className="workbench">
      <CommandBar />
      <div className="body">
        <ActivityBar />
        <Dock side="left" />
        <main>
          {view === "studio" && <Studio />}
          {view === "monte_carlo" && <MonteCarlo />}
          {view === "compare" && <Compare />}
          {view === "optimize" && <Optimize />}
          {view === "resources" && <Resources />}
          {view === "settings" && <SettingsView />}
        </main>
        {view === "studio" && <Dock side="right" />}
      </div>
      <StatusBar />
      <Dialogs />
      <Toasts />
    </div>
  );
}

/** Docked panel: resizable and collapsible to a thin strip. */
function Dock({ side }: { side: "left" | "right" }) {
  const t = useT();
  const open = useApp((s) => (side === "left" ? s.leftOpen : s.rightOpen));
  const saved = useApp((s) => (side === "left" ? s.prefs.left_width : s.prefs.right_width));
  const [draft, setDraft] = useState<number | null>(null);
  const [min, max] = side === "left" ? [180, 420] : [240, 520];
  const clamp = (w: number) => Math.min(max, Math.max(min, w));
  const width = clamp(draft ?? saved);
  const toggle = () => store.set(side === "left" ? { leftOpen: !open } : { rightOpen: !open });
  const pointing = (side === "left") === open ? "left" : "right";
  return (
    <aside className={cx("dock", side, !open && "closed")} style={{ width: open ? width : 14 }}>
      {open && (
        <>
          <div className="dock-content">{side === "left" ? <LeftPanel /> : <Inspector />}</div>
          <Resizer
            side={side}
            width={width}
            onChange={(w) => setDraft(clamp(w))}
            onDone={(w) => {
              setDraft(null);
              void setPreferences(side === "left" ? { left_width: clamp(w) } : { right_width: clamp(w) });
            }}
          />
        </>
      )}
      <button type="button" className="dock-toggle" title={t(open ? "panel.collapse" : "panel.expand")} onClick={toggle}>
        <Icon name={pointing} size={12} />
      </button>
    </aside>
  );
}

function useShortcuts() {
  useEffect(() => {
    const key = (e: KeyboardEvent) => {
      const ctrl = e.ctrlKey || e.metaKey;
      const k = e.key.toLowerCase();
      if (ctrl && k === "s") void saveProject(e.shiftKey);
      else if (ctrl && k === "o") openProject();
      else if (k === "f5") liveControl(hud.get().playing ? "pause" : "play");
      else if (k === "f10") liveControl("step");
      else return;
      e.preventDefault();
    };
    // The web view menu (reload, print...) makes no sense in the application.
    const menu = (e: MouseEvent) => {
      if (!(e.target instanceof HTMLInputElement)) e.preventDefault();
    };
    addEventListener("keydown", key);
    addEventListener("contextmenu", menu);
    return () => {
      removeEventListener("keydown", key);
      removeEventListener("contextmenu", menu);
    };
  }, []);
}

function Dialogs() {
  const t = useT();
  const dialog = useApp((s) => s.dialog);
  const scenario = useScenario();
  const scenarios = useApp((s) => s.project?.scenarios);
  if (!dialog) return null;
  const close = () => store.set({ dialog: null });
  if (dialog.type === "locked") {
    return (
      <Modal
        title={t("dialog.locked_title", { name: scenario?.name ?? "" })}
        onClose={close}
        actions={
          <>
            <Button kind="ghost" onClick={close}>
              {t("action.cancel")}
            </Button>
            <Button icon="unlock" onClick={() => void resolveLocked("unlock")}>
              {t("scenario.unlock")}
            </Button>
            <Button icon="clone" kind="primary" onClick={() => void resolveLocked("clone")}>
              {t("dialog.clone_edit")}
            </Button>
          </>
        }
      >
        {t("dialog.locked_text")}
      </Modal>
    );
  }
  if (dialog.type === "discard") {
    const proceed = () => {
      close();
      dialog.proceed();
    };
    return (
      <Modal
        title={t("dialog.discard_title")}
        onClose={close}
        actions={
          <>
            <Button kind="ghost" onClick={close}>
              {t("action.cancel")}
            </Button>
            <Button kind="danger" onClick={proceed}>
              {t("dialog.discard")}
            </Button>
            <Button
              icon="save"
              kind="primary"
              onClick={async () => {
                if (await saveProject()) proceed();
              }}
            >
              {t("dialog.save_continue")}
            </Button>
          </>
        }
      >
        {t("dialog.discard_text")}
      </Modal>
    );
  }
  const name = scenarios?.find((s) => s.id === dialog.id)?.name ?? "";
  return (
    <Modal
      title={t("dialog.delete_title", { name })}
      onClose={close}
      actions={
        <>
          <Button kind="ghost" onClick={close}>
            {t("action.cancel")}
          </Button>
          <Button
            icon="trash"
            kind="danger"
            onClick={() => {
              close();
              void deleteScenario(dialog.id);
            }}
          >
            {t("action.delete")}
          </Button>
        </>
      }
    >
      {t("dialog.delete_text")}
    </Modal>
  );
}

function Toasts() {
  const toasts = useApp((s) => s.toasts);
  return (
    <div className="toasts" role="status">
      {toasts.map((x) => (
        <button key={x.id} type="button" className={cx("toast acrylic", x.tone)} onClick={() => dismissToast(x.id)}>
          <Icon name={x.tone === "error" ? "error" : x.tone === "mcp" ? "mcp" : "info"} size={15} />
          <span>{x.text}</span>
        </button>
      ))}
    </div>
  );
}
