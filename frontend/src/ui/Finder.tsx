import { useEffect, useMemo, useRef, useState } from "react";
import { COMMAND_IDS, COMMANDS, execute, isEnabled } from "../lib/commands";
import { useT } from "../lib/i18n";
import { selectScenario, store, useApp, useScenario } from "../lib/store";
import { reveal } from "../studio/actions";
import { cx } from "./controls";
import { Icon, type IconName } from "./icons";

interface Hit {
  id: string;
  icon?: IconName;
  label: string;
  detail: string;
  keys?: string;
  run: () => void;
}

/** Lower case without accents, so that "simulacion" finds "Simulación". */
export const plain = (s: string) => s.normalize("NFD").replace(/\p{M}/gu, "").toLowerCase();

/** Position of the match: earlier and at the start of a word is better. */
export function rank(text: string, query: string): number {
  const [t, words] = [plain(text), plain(query).split(/\s+/).filter(Boolean)];
  let total = 0;
  for (const w of words) {
    const at = t.indexOf(w);
    if (at < 0) return Infinity;
    total += at + (at === 0 || t[at - 1] === " " ? 0 : 50);
  }
  return total;
}

/** Search box of the blocks (Ctrl+F) and of every command (Ctrl+K). */
export function Finder({ mode }: { mode: "blocks" | "commands" }) {
  const t = useT();
  const scenario = useScenario();
  const project = useApp((s) => s.project);
  const [query, setQuery] = useState("");
  const [at, setAt] = useState(0);
  const list = useRef<HTMLUListElement>(null);
  const close = () => store.set({ finder: null });

  const all = useMemo(() => {
    const blocks: Hit[] = (scenario?.nodes ?? []).map((n) => ({ id: `node:${n.id}`, icon: n.type, label: n.name, detail: t(`node.${n.type}`), run: () => reveal(n.id) }));
    if (mode === "blocks") return blocks;
    const commands: Hit[] = COMMAND_IDS.filter((id) => id !== "view.palette" && isEnabled(id)).map((id) => ({
      id,
      icon: COMMANDS[id].icon,
      label: t(COMMANDS[id].label),
      detail: t(`group.${id.split(".")[0]}` as "group.file"),
      keys: COMMANDS[id].keys,
      run: () => execute(id),
    }));
    const scenarios: Hit[] = (project?.scenarios ?? []).map((s) => ({ id: `scenario:${s.id}`, icon: "layout", label: s.name, detail: t("group.scenario"), run: () => void selectScenario(s.id) }));
    return [...commands, ...scenarios, ...blocks];
  }, [mode, scenario, project, t]);

  const hits = useMemo(() => {
    if (!query.trim()) return all.slice(0, 60);
    return all
      .map((h) => ({ h, r: Math.min(rank(h.label, query), rank(`${h.detail} ${h.label}`, query) + 200) }))
      .filter((x) => x.r < Infinity)
      .sort((a, b) => a.r - b.r)
      .slice(0, 60)
      .map((x) => x.h);
  }, [all, query]);
  const now = Math.min(at, hits.length - 1);
  useEffect(() => {
    list.current?.children[now]?.scrollIntoView({ block: "nearest" });
  }, [now]);

  const choose = (h: Hit | undefined) => {
    if (!h) return;
    close();
    h.run();
  };
  return (
    <div className="finder-layer" onPointerDown={(e) => e.target === e.currentTarget && close()}>
      <div className="finder" role="dialog" aria-label={t(mode === "blocks" ? "cmd.find" : "cmd.palette")}>
        <span className="finder-input">
          <Icon name="search" size={15} />
          <input
            type="text"
            autoFocus
            spellCheck={false}
            value={query}
            placeholder={t(mode === "blocks" ? "finder.blocks" : "finder.commands")}
            role="combobox"
            aria-expanded="true"
            aria-controls="finder-list"
            aria-activedescendant={hits[now] ? `finder-${now}` : undefined}
            onChange={(e) => {
              setQuery(e.target.value);
              setAt(0);
            }}
            onBlur={close}
            onKeyDown={(e) => {
              if (e.key === "ArrowDown") setAt(hits.length ? (now + 1) % hits.length : 0);
              else if (e.key === "ArrowUp") setAt(hits.length ? (now + hits.length - 1) % hits.length : 0);
              else if (e.key === "Enter") choose(hits[now]);
              else if (e.key === "Escape") close();
              else return;
              e.preventDefault();
              e.stopPropagation();
            }}
          />
        </span>
        <ul id="finder-list" ref={list} role="listbox">
          {hits.map((h, i) => (
            <li
              key={h.id}
              id={`finder-${i}`}
              role="option"
              aria-selected={i === now}
              className={cx(i === now && "active")}
              onPointerMove={() => i !== now && setAt(i)}
              onPointerDown={(e) => {
                e.preventDefault();
                choose(h);
              }}
            >
              {h.icon ? <Icon name={h.icon} size={14} /> : <span className="icon-gap" />}
              <span>{h.label}</span>
              <small>{h.detail}</small>
              {h.keys && <kbd>{h.keys}</kbd>}
            </li>
          ))}
          {!hits.length && <li className="none">{t("finder.none")}</li>}
        </ul>
      </div>
    </div>
  );
}
