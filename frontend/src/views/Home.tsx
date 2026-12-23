import { useEffect, useMemo, useState } from "react";
import { useT, type Translate } from "../lib/i18n";
import { ipc } from "../lib/ipc";
import { manage, newProject, openProject, recoverProject, refreshLibrary, store, toast, untitled, useApp, type HomeSection } from "../lib/store";
import type { Recent, Recovery, Sector, TemplateInfo } from "../lib/types";
import { Button, cx, Empty, Menu, Segmented, type MenuEntry } from "../ui/controls";
import { Icon, type IconName } from "../ui/icons";
import { Thumb } from "../ui/Thumb";
import { SettingsView } from "./Settings";

const SECTIONS: [HomeSection, IconName][] = [
  ["start", "home"],
  ["new", "file"],
  ["open", "open"],
];
const BLANK: TemplateInfo = { id: "blank", own: false, name: "", description: "", sector: null, thumb: { nodes: [], edges: [] } };

/** Start screen: without a project, or over it to begin another one. */
export function Home() {
  const t = useT();
  const section = useApp((s) => s.home) ?? "start";
  const project = useApp((s) => s.project);
  const go = (home: HomeSection) => store.set({ home });
  useEffect(() => {
    void refreshLibrary();
  }, []);
  // Escape returns to the project, like the other panels of this kind.
  useEffect(() => {
    if (!project) return;
    const key = (e: KeyboardEvent) => e.key === "Escape" && !document.querySelector("dialog[open], .menu, .finder") && store.set({ home: null });
    addEventListener("keydown", key);
    return () => removeEventListener("keydown", key);
  }, [project]);
  const item = (id: HomeSection, icon: IconName) => (
    <button key={id} type="button" className={cx(section === id && "active")} aria-current={section === id ? "page" : undefined} onClick={() => go(id)}>
      <Icon name={icon} size={16} />
      {t(`home.${id}`)}
    </button>
  );
  return (
    <div className="home">
      <nav className="home-nav">
        {project && (
          <button type="button" className="back" onClick={() => store.set({ home: null })}>
            <Icon name="left" size={16} />
            {t("home.back")}
          </button>
        )}
        {SECTIONS.map(([id, icon]) => item(id, icon))}
        <span className="spacer" />
        {item("settings", "settings")}
      </nav>
      <main className="home-main">
        {section === "start" && <Start />}
        {section === "new" && <Gallery />}
        {section === "open" && <OpenSection />}
        {section === "settings" && <SettingsView />}
      </main>
    </div>
  );
}

function Start() {
  const t = useT();
  const templates = useApp((s) => s.library.templates);
  return (
    <div className="view-scroll home-page">
      <h2>{t("home.new_title")}</h2>
      <div className="cards start-cards">
        <TemplateCard template={{ ...BLANK, name: t("home.blank") }} compact />
        {templates.slice(0, 4).map((x) => (
          <TemplateCard key={x.id} template={x} compact />
        ))}
        <button type="button" className="card-button more" onClick={() => store.set({ home: "new" })}>
          <Icon name="plus" size={18} />
          {t("home.more_templates")}
        </button>
      </div>
      <Recovered />
      <Recents />
    </div>
  );
}

function OpenSection() {
  const t = useT();
  return (
    <div className="view-scroll home-page">
      <h2>{t("home.open")}</h2>
      <p className="home-text">{t("home.open_text")}</p>
      <div className="home-actions">
        <Button icon="folder" kind="primary" onClick={() => void openProject()}>
          {t("home.browse")}
        </Button>
      </div>
      <Recovered />
      <Recents />
    </div>
  );
}

// ---------------------------------------------------------------- templates

function Gallery() {
  const t = useT();
  const templates = useApp((s) => s.library.templates);
  const [filter, setFilter] = useState<"all" | "own" | Sector>("all");
  const sectors = [...new Set(templates.map((x) => x.sector).filter((x): x is Sector => x !== null))];
  const own = templates.some((x) => x.own);
  const shown = templates.filter((x) => filter === "all" || (filter === "own" ? x.own : x.sector === filter));
  return (
    <div className="view-scroll home-page">
      <div className="home-head">
        <h2>{t("home.templates")}</h2>
        <Segmented
          label={t("home.sector")}
          value={filter}
          options={[
            { value: "all" as const, label: t("sector.all") },
            ...sectors.map((s) => ({ value: s, label: t(`sector.${s}`) })),
            ...(own ? [{ value: "own" as const, label: t("sector.own") }] : []),
          ]}
          onChange={setFilter}
        />
        <Button icon="open" onClick={() => void manage(ipc.importTemplate).then((ok) => ok && toast(t("toast.template_saved")))}>
          {t("home.import_template")}
        </Button>
      </div>
      <p className="home-text">{t("home.templates_text")}</p>
      <div className="cards gallery">
        {filter === "all" && <TemplateCard template={{ ...BLANK, name: t("home.blank"), description: t("home.blank_text") }} />}
        {shown.map((x) => (
          <TemplateCard key={`${x.own}-${x.id}`} template={x} />
        ))}
      </div>
    </div>
  );
}

function TemplateCard({ template: x, compact }: { template: TemplateInfo; compact?: boolean }) {
  const t = useT();
  const [menu, setMenu] = useState<{ x: number; y: number } | null>(null);
  const items: MenuEntry[] = [
    { label: t("scenario.rename"), icon: "edit", run: () => store.set({ dialog: { type: "template", template: x } }) },
    { label: t("home.export_template"), icon: "save_as", run: () => void ipc.exportTemplate(x.id).then((p) => p && toast(t("toast.copy_saved", { path: p })), (e) => toast(String(e), "error")) },
    "separator",
    { label: t("action.delete"), icon: "trash", danger: true, run: () => void manage(() => ipc.deleteTemplate(x.id)) },
  ];
  return (
    <div className="card-slot">
      <button type="button" className={cx("card-button", compact && "compact")} title={compact ? x.description || undefined : undefined} onClick={() => void newProject(x.id, x.own)}>
        <Thumb thumb={x.thumb} height={compact ? 66 : 104} />
        <strong>{x.name}</strong>
        {!compact && (
          <>
            <span>{x.description}</span>
            {(x.sector || x.own) && <em>{x.own ? t("sector.own") : t(`sector.${x.sector as Sector}`)}</em>}
          </>
        )}
      </button>
      {x.own && !compact && (
        <Button className="card-more" icon="more" kind="ghost" small title={t("home.template_actions")} onClick={() => setMenu(anchor())} />
      )}
      {menu && <Menu {...menu} items={items} onClose={() => setMenu(null)} />}
    </div>
  );
}

/** Position of a menu under the button that has the focus. */
function anchor() {
  const r = document.activeElement?.getBoundingClientRect();
  return { x: r?.left ?? 0, y: (r?.bottom ?? 0) + 2 };
}

// ------------------------------------------------------------------- files

/** "Yesterday", "3 days ago" or the date. */
export function ago(at: number, t: Translate, lang: string): string {
  const then = new Date(at * 1000);
  const day = (d: Date) => new Date(d.getFullYear(), d.getMonth(), d.getDate()).getTime();
  const days = Math.round((day(new Date()) - day(then)) / 86_400_000);
  const locale = lang === "es" ? "es-ES" : "en-US";
  const time = then.toLocaleTimeString(locale, { hour: "2-digit", minute: "2-digit" });
  if (days <= 0) return t("ago.today", { time });
  if (days === 1) return t("ago.yesterday", { time });
  if (days < 7) return t("ago.days", { n: days });
  return then.toLocaleDateString(locale, { dateStyle: "medium" });
}

function Recovered() {
  const t = useT();
  const lang = useApp((s) => s.prefs.lang);
  const list = useApp((s) => s.library.recoveries);
  if (!list.length) return null;
  return (
    <section className="recovered">
      <h2>
        <Icon name="warning" size={14} /> {t("home.recovered")}
      </h2>
      <p className="home-text">{t("home.recovered_text")}</p>
      <ul className="files">
        {list.map((r: Recovery) => (
          <li key={r.key}>
            <button type="button" className="file-row" onClick={() => void recoverProject(r.key)}>
              <Thumb thumb={r.thumb} height={40} />
              <span className="file-name">
                <strong>{r.path?.split(/[\\/]/).pop() ?? untitled(r.name)}</strong>
                <span>{r.path ?? t("file.unsaved")}</span>
              </span>
              <time>{ago(r.at, t, lang)}</time>
            </button>
            <Button small kind="primary" onClick={() => void recoverProject(r.key)}>
              {t("home.recover")}
            </Button>
            <Button small icon="trash" kind="ghost" title={t("home.discard_recovery")} onClick={() => void manage(() => ipc.discardRecovery(r.key))} />
          </li>
        ))}
      </ul>
    </section>
  );
}

function Recents() {
  const t = useT();
  const recents = useApp((s) => s.library.recents);
  const [query, setQuery] = useState("");
  const shown = useMemo(() => {
    const words = query.toLowerCase().split(/\s+/).filter(Boolean);
    return recents.filter((r) => words.every((w) => `${r.path} ${r.name}`.toLowerCase().includes(w)));
  }, [recents, query]);
  return (
    <section>
      <div className="home-head">
        <h2>{t("home.recents")}</h2>
        <span className="spacer" />
        {recents.length > 0 && (
          <span className="input search">
            <Icon name="search" size={13} />
            <input type="text" value={query} placeholder={t("home.search")} aria-label={t("home.search")} onChange={(e) => setQuery(e.target.value)} />
          </span>
        )}
      </div>
      {!recents.length ? (
        <Empty icon="open" title={t("home.no_recents")}>
          <p>{t("home.no_recents_text")}</p>
        </Empty>
      ) : !shown.length ? (
        <p className="home-text">{t("home.no_matches")}</p>
      ) : (
        <ul className="files">
          {shown.map((r) => (
            <RecentRow key={r.path} file={r} />
          ))}
        </ul>
      )}
    </section>
  );
}

function RecentRow({ file: r }: { file: Recent }) {
  const t = useT();
  const lang = useApp((s) => s.prefs.lang);
  const [menu, setMenu] = useState<{ x: number; y: number } | null>(null);
  const parts = r.path.split(/[\\/]/);
  const pin = () => void manage(() => ipc.pinRecent(r.path, !r.pinned));
  const items: MenuEntry[] = [
    { label: t("home.open"), icon: "open", disabled: !r.exists, run: () => void openProject(r.path) },
    { label: t(r.pinned ? "home.unpin" : "home.pin"), icon: "pin", run: pin },
    { label: t("home.reveal"), icon: "folder", run: () => void ipc.revealRecent(r.path).catch((e) => toast(String(e), "error")) },
    { label: t("action.duplicate"), icon: "copy", disabled: !r.exists, run: () => void manage(() => ipc.duplicateRecent(r.path)) },
    "separator",
    { label: t("home.forget"), icon: "close", run: () => void manage(() => ipc.forgetRecent(r.path)) },
  ];
  return (
    <li className={cx(!r.exists && "missing")}>
      <button
        type="button"
        className="file-row"
        title={r.path}
        aria-disabled={!r.exists}
        onClick={() => (r.exists ? void openProject(r.path) : toast(t("home.missing_text", { path: r.path }), "error"))}
        onContextMenu={(e) => setMenu({ x: e.clientX, y: e.clientY })}
      >
        <Thumb thumb={r.thumb} height={40} />
        <span className="file-name">
          <strong>
            {parts.pop()}
            {!r.exists && <em className="badge bad">{t("home.missing")}</em>}
          </strong>
          <span>{parts.join(r.path.includes("\\") ? "\\" : "/")}</span>
        </span>
        <time>{ago(r.at, t, lang)}</time>
      </button>
      <Button small icon="pin" kind="ghost" className={cx("pin", r.pinned && "on")} active={r.pinned} title={t(r.pinned ? "home.unpin" : "home.pin")} onClick={pin} />
      <Button small icon="more" kind="ghost" title={t("home.file_actions")} onClick={() => setMenu(anchor())} />
      {menu && <Menu {...menu} items={items} onClose={() => setMenu(null)} />}
    </li>
  );
}

