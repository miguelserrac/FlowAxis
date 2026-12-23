import { useEffect, useLayoutEffect, useState } from "react";
import { useT } from "./lib/i18n";
import { commandFor, execute } from "./lib/commands";
import { dismissToast, setPreferences, store, useApp } from "./lib/store";
import { ActivityBar } from "./panels/ActivityBar";
import { CommandBar } from "./panels/CommandBar";
import { Inspector } from "./panels/Inspector";
import { LeftPanel } from "./panels/LeftPanel";
import { MenuBar } from "./panels/MenuBar";
import { StatusBar } from "./panels/StatusBar";
import { Studio } from "./studio/Studio";
import { cx, isTyping, Resizer } from "./ui/controls";
import { Dialogs } from "./ui/Dialogs";
import { Finder } from "./ui/Finder";
import { Tour } from "./ui/Guide";
import { Icon, Logo } from "./ui/icons";
import { Compare } from "./views/Compare";
import { Home } from "./views/Home";
import { MonteCarlo } from "./views/MonteCarlo";
import { Analysis } from "./views/Analysis";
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
  const t = useT();
  const view = useApp((s) => s.view);
  const home = useApp((s) => s.home !== null || s.project === null);
  const finder = useApp((s) => s.finder);
  const dropping = useApp((s) => s.dropping);
  return (
    <div className={cx("workbench", home && "at-home")}>
      <MenuBar />
      {home ? (
        <Home />
      ) : (
        <>
          <CommandBar />
          <div className="body">
            <ActivityBar />
            <Dock side="left" />
            <main>
              {view === "studio" && <Studio />}
              {view === "monte_carlo" && <MonteCarlo />}
              {view === "compare" && <Compare />}
              {view === "optimize" && <Optimize />}
              {view === "analysis" && <Analysis />}
              {view === "resources" && <Resources />}
              {view === "settings" && <SettingsView />}
            </main>
            {view === "studio" && <Dock side="right" />}
          </div>
          <StatusBar />
        </>
      )}
      {finder && <Finder key={finder} mode={finder} />}
      {dropping && (
        <div className="drop-layer">
          <span>
            <Icon name="open" size={28} />
            {t("home.drop")}
          </span>
        </div>
      )}
      <Dialogs />
      {!home && <Tour />}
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
      if (e.defaultPrevented || document.querySelector("dialog[open], .menu, .tour")) return;
      const id = commandFor(e, isTyping(e.target));
      if (!id) return;
      e.preventDefault();
      execute(id);
    };
    // The web view menu (reload, print...) makes no sense in the application.
    const menu = (e: MouseEvent) => {
      if (!(e.target instanceof HTMLInputElement || e.target instanceof HTMLTextAreaElement)) e.preventDefault();
    };
    addEventListener("keydown", key);
    addEventListener("contextmenu", menu);
    return () => {
      removeEventListener("keydown", key);
      removeEventListener("contextmenu", menu);
    };
  }, []);
}

function Toasts() {
  const toasts = useApp((s) => s.toasts);
  return (
    <div className="toasts" role="status">
      {toasts.map((x) => (
        <div key={x.id} className={cx("toast acrylic", x.tone)}>
          <button type="button" onClick={() => dismissToast(x.id)}>
            <Icon name={x.tone === "error" ? "error" : x.tone === "mcp" ? "mcp" : "info"} size={15} />
            <span>{x.text}</span>
          </button>
          {x.action && (
            <button
              type="button"
              className="toast-action"
              onClick={() => {
                dismissToast(x.id);
                x.action?.run();
              }}
            >
              {x.action.label}
            </button>
          )}
        </div>
      ))}
    </div>
  );
}
