import { useCallback, useEffect, useMemo, useRef, useState } from "react";
import { COMMANDS, execute, isEnabled, MENUS, type MenuItemSpec } from "../lib/commands";
import { useT, type Translate } from "../lib/i18n";
import { hud } from "../lib/live";
import { fileName, liveControl, openProject, store, useApp } from "../lib/store";
import { cx, isTyping, Menu, type MenuEntry } from "../ui/controls";
import { Logo } from "../ui/icons";
import { SPEEDS } from "./CommandBar";

/** Turns the description of a menu into items for the current state. */
export function entries(items: MenuItemSpec[], t: Translate): MenuEntry[] {
  return items.map((item): MenuEntry => {
    if (item === "-") return "separator";
    if (typeof item === "string") {
      const c = COMMANDS[item];
      return { label: t(c.label), icon: c.icon, shortcut: c.keys, disabled: !isEnabled(item), checked: c.checked?.(store.get()), run: () => execute(item) };
    }
    if ("items" in item) return { label: t(item.label), items: entries(item.items, t) };
    if (item.list === "speeds") {
      return {
        label: t(item.label),
        disabled: store.get().project === null,
        items: SPEEDS.map((s) => ({ label: s ? `x${s}` : t("live.max"), checked: hud.get().speed === s, run: () => liveControl({ speed: s }) })),
      };
    }
    const recents = store.get().library.recents.filter((r) => r.exists).slice(0, 10);
    return {
      label: t(item.label),
      icon: "history",
      disabled: !recents.length,
      items: recents.map((r) => ({ label: r.path.split(/[\\/]/).pop() ?? r.path, detail: r.name, run: () => void openProject(r.path) })),
    };
  });
}

/** Menus and name of the project. Alt gives them the focus. */
export function MenuBar() {
  const t = useT();
  const bar = useRef<HTMLDivElement>(null);
  const [open, setOpen] = useState<number | null>(null);
  const [letters, setLetters] = useState(false);
  const back = useRef<HTMLElement | null>(null);
  const project = useApp((s) => s.project);
  const path = useApp((s) => s.path);
  const dirty = useApp((s) => s.status.dirty);

  const names = useMemo(
    () =>
      MENUS.map((m) => {
        const text = t(m.label);
        const at = text.indexOf("&");
        return { before: text.slice(0, at), letter: text[at + 1], after: text.slice(at + 2) };
      }),
    [t],
  );
  const buttons = () => [...(bar.current?.querySelectorAll<HTMLButtonElement>("[role=menuitem]") ?? [])];
  const show = useCallback((i: number | null) => {
    if (i !== null && !bar.current?.contains(document.activeElement) && !document.activeElement?.closest(".menu")) back.current = document.activeElement as HTMLElement;
    setOpen(i);
  }, []);
  const leave = useCallback(() => {
    setOpen(null);
    setLetters(false);
    if (back.current?.isConnected) back.current.focus();
    else (document.activeElement as HTMLElement | null)?.blur();
    back.current = null;
  }, []);

  useEffect(() => {
    let alone = false;
    const down = (e: KeyboardEvent) => {
      if (document.querySelector("dialog[open]")) return;
      if (e.key === "Alt") {
        alone = !e.ctrlKey && !e.repeat;
        setLetters(true);
        e.preventDefault();
        return;
      }
      alone = false;
      const inside = bar.current?.contains(document.activeElement);
      if (e.key.length === 1 && !e.ctrlKey && (e.altKey || (inside && open === null))) {
        const i = names.findIndex((n) => n.letter.toLowerCase() === e.key.toLowerCase());
        if (i >= 0) {
          show(i);
          e.preventDefault();
          e.stopImmediatePropagation();
        }
      }
    };
    const up = (e: KeyboardEvent) => {
      if (e.key !== "Alt") return;
      e.preventDefault();
      if (!alone) return setLetters(false);
      if (open !== null || bar.current?.contains(document.activeElement)) return leave();
      back.current = isTyping(document.activeElement) ? (document.activeElement as HTMLElement) : null;
      buttons()[0]?.focus();
    };
    const blur = () => setLetters(false);
    // Before the shortcuts of the application.
    addEventListener("keydown", down, true);
    addEventListener("keyup", up, true);
    addEventListener("blur", blur);
    return () => {
      removeEventListener("keydown", down, true);
      removeEventListener("keyup", up, true);
      removeEventListener("blur", blur);
    };
  }, [names, open, show, leave]);

  const at = open === null ? null : buttons()[open]?.getBoundingClientRect();
  const count = MENUS.length;
  return (
    <div className="menu-bar">
      <span className="brand">
        <Logo />
        FlowAxis
      </span>
      <div
        role="menubar"
        ref={bar}
        className={cx("menus", letters && "letters")}
        onKeyDown={(e) => {
          const now = buttons().indexOf(document.activeElement as HTMLButtonElement);
          if (now < 0 || open !== null) return;
          if (e.key === "ArrowRight") buttons()[(now + 1) % count].focus();
          else if (e.key === "ArrowLeft") buttons()[(now + count - 1) % count].focus();
          else if (e.key === "ArrowDown" || e.key === "Enter" || e.key === " ") show(now);
          else if (e.key === "Escape") leave();
          else return;
          e.preventDefault();
          e.stopPropagation();
        }}
      >
        {names.map((n, i) => (
          <button
            key={MENUS[i].label}
            type="button"
            role="menuitem"
            tabIndex={i === 0 ? 0 : -1}
            aria-haspopup="menu"
            aria-expanded={open === i}
            className={cx(open === i && "active")}
            onPointerDown={(e) => {
              if (e.button !== 0) return;
              e.preventDefault();
              if (open === i) leave();
              else show(i);
            }}
            onPointerEnter={() => open !== null && open !== i && setOpen(i)}
          >
            {n.before}
            <u>{n.letter}</u>
            {n.after}
          </button>
        ))}
      </div>
      {project && (
        <span className="file" title={path ?? t("file.unsaved")}>
          {fileName(path, project)}
          {dirty && (
            <em className="dirty" title={t("file.modified")}>
              <i />
              {t("file.modified")}
            </em>
          )}
        </span>
      )}
      {open !== null && at && (
        <Menu
          key={open}
          x={at.left}
          y={at.bottom + 2}
          owner={bar}
          items={entries(MENUS[open].items, t)}
          onClose={leave}
          onSide={(d) => setOpen((open + d + count) % count)}
        />
      )}
    </div>
  );
}
