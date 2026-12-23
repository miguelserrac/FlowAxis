import { useRef, useState } from "react";
import { useFormat } from "../lib/format";
import { useT } from "../lib/i18n";
import { NODE_GROUPS } from "../lib/model";
import { cloneScenario, deleteScenario, selectScenario, setScenarioInfo, useApp, useScenario } from "../lib/store";
import type { Scenario } from "../lib/types";
import { reveal, revealNote } from "../studio/actions";
import { palettePick, type Item } from "../studio/palette";
import { Button, cx, Section, TextInput } from "../ui/controls";
import { rank } from "../ui/Finder";
import { Icon } from "../ui/icons";

export function LeftPanel() {
  const t = useT();
  const view = useApp((s) => s.view);
  const project = useApp((s) => s.project);
  return (
    <>
      {view === "studio" && (
        <>
          <Palette />
          <Outline />
        </>
      )}
      <Section title={t("left.scenarios")}>
        <ul className="scenarios">
          {project?.scenarios.map((s) => (
            <ScenarioItem key={s.id} scenario={s} base={project.scenarios[0]} active={s.id === project.active_scenario} />
          ))}
        </ul>
      </Section>
    </>
  );
}

function SearchBox({ value, onChange, label }: { value: string; onChange: (v: string) => void; label: string }) {
  return (
    <span className="input search">
      <Icon name="search" size={13} />
      <input type="text" spellCheck={false} value={value} placeholder={label} aria-label={label} onChange={(e) => onChange(e.target.value)} onKeyDown={(e) => e.key === "Escape" && onChange("")} />
    </span>
  );
}

const PALETTE = [...NODE_GROUPS, { id: "organize", types: ["frame", "note"] }] as const;

/** Blocks by category. */
function Palette() {
  const t = useT();
  const [query, setQuery] = useState("");
  const shown = (types: readonly Item[]) => types.filter((n) => rank(`${t(`node.${n}`)} ${t(`node.${n}_text`)}`, query) < Infinity);
  const groups = PALETTE.map((g) => ({ ...g, types: shown(g.types) })).filter((g) => g.types.length);
  return (
    <Section title={t("left.blocks")}>
      <SearchBox value={query} onChange={setQuery} label={t("left.search_blocks")} />
      {groups.map((g) => (
        <div key={g.id} className="palette-group">
          <h4>{t(`blocks.${g.id}`)}</h4>
          <div className="palette">
            {g.types.map((n) => (
              <PaletteItem key={n} type={n} />
            ))}
          </div>
        </div>
      ))}
      {!groups.length && <p className="note">{t("finder.none")}</p>}
    </Section>
  );
}

/** Every block of the model, to jump to it. */
function Outline() {
  const t = useT();
  const scenario = useScenario();
  const nodes = scenario?.nodes;
  const selected = useApp((s) => s.selection.nodes);
  const chosen = useApp((s) => s.selection.notes);
  const issues = useApp((s) => s.issues);
  const [query, setQuery] = useState("");
  const list = (nodes ?? []).filter((n) => rank(`${n.name} ${t(`node.${n.type}`)}`, query) < Infinity);
  const notes = (scenario?.notes ?? []).filter((n) => rank(`${n.text} ${t(`node.${n.kind}`)}`, query) < Infinity);
  return (
    <Section title={t("left.outline")}>
      {(nodes?.length ?? 0) > 12 && <SearchBox value={query} onChange={setQuery} label={t("finder.blocks")} />}
      <ul className="outline">
        {list.map((n) => {
          const issue = issues.find((i) => i.node_id === n.id && i.severity === "error") ?? issues.find((i) => i.node_id === n.id);
          return (
            <li key={n.id}>
              <button type="button" className={cx(selected.includes(n.id) && "active")} title={`${n.name} · ${t(`node.${n.type}`)}`} onClick={() => reveal(n.id)}>
                <Icon name={n.type} size={14} />
                <span>{n.name}</span>
                {issue && <i className={cx("issue-dot", issue.severity)} />}
              </button>
            </li>
          );
        })}
        {notes.map((n) => (
          <li key={`note:${n.id}`}>
            <button type="button" className={cx("quiet", chosen?.includes(n.id) && "active")} title={`${n.text} · ${t(`node.${n.kind}`)}`} onClick={() => revealNote(n.id)}>
              <Icon name={n.kind} size={14} />
              <span>{n.text.split("\n")[0] || t(`node.${n.kind}`)}</span>
            </button>
          </li>
        ))}
      </ul>
      {!nodes?.length && <p className="note">{t("left.no_blocks")}</p>}
    </Section>
  );
}

function PaletteItem({ type }: { type: Item }) {
  const t = useT();
  const drag = useRef(false);
  return (
    <button
      type="button"
      title={t(`node.${type}_text`)}
      onPointerDown={(e) => {
        if (e.button !== 0) return;
        const [x, y] = [e.clientX, e.clientY];
        drag.current = false;
        const el = e.currentTarget;
        el.setPointerCapture(e.pointerId);
        const move = (m: PointerEvent) => {
          drag.current ||= Math.hypot(m.clientX - x, m.clientY - y) > 5;
          if (drag.current) palettePick.onMove?.(type, m);
        };
        const up = (m: PointerEvent) => {
          el.removeEventListener("pointermove", move);
          el.removeEventListener("pointerup", up);
          if (drag.current) palettePick.onDrop?.(type, m);
        };
        el.addEventListener("pointermove", move);
        el.addEventListener("pointerup", up);
      }}
      onClick={() => {
        // The click that ends a drag has already placed the block.
        if (!drag.current) palettePick.onClick?.(type);
        drag.current = false;
      }}
    >
      <Icon name={type} size={16} />
      {t(`node.${type}`)}
    </button>
  );
}

function ScenarioItem({ scenario: s, base, active }: { scenario: Scenario; base: Scenario; active: boolean }) {
  const t = useT();
  const f = useFormat();
  const only = useApp((x) => x.project?.scenarios.length === 1);
  const [renaming, setRenaming] = useState(false);
  // Change of the P95 wait against the first scenario, when both have results.
  const [a, b] = [base.last_result?.kpis.wait_p95?.mean, s.last_result?.kpis.wait_p95?.mean];
  const delta = s.id !== base.id && a !== undefined && b !== undefined && a > 0 ? ((b - a) / a) * 100 : null;
  return (
    <li className={cx(active && "active")}>
      {renaming ? (
        <TextInput autoFocus value={s.name} label={t("scenario.rename")} onChange={(name) => void setScenarioInfo(s.id, { name })} onDone={() => setRenaming(false)} />
      ) : (
        <button type="button" className="scenario" onClick={() => void selectScenario(s.id)} onDoubleClick={() => setRenaming(true)} title={s.description || s.name}>
          <span className="scenario-name">{s.name}</span>
          <span className="badges">
            {s.origin === "mcp" && <em className="badge mcp">MCP</em>}
            {s.origin === "optimizer" && <em className="badge">OPT</em>}
            {delta !== null && Math.abs(delta) < 1000 && (
              <em className={cx("badge", delta < -0.5 ? "ok" : delta > 0.5 ? "bad" : "")} title={t("scenario.delta_hint", { name: base.name })}>
                {delta > 0 ? "+" : "−"}
                {f.num(Math.abs(delta), 0)} %{s.result_stale || base.result_stale ? "*" : ""}
              </em>
            )}
          </span>
        </button>
      )}
      <span className="scenario-actions">
        <Button
          icon={s.locked ? "lock" : "unlock"}
          kind="ghost"
          small
          active={s.locked}
          title={t(s.locked ? "scenario.unlock" : "scenario.lock")}
          onClick={() => void setScenarioInfo(s.id, { locked: !s.locked })}
        />
        <Button icon="clone" kind="ghost" small title={t("scenario.clone")} onClick={() => void cloneScenario(s.id)} />
        <Button icon="edit" kind="ghost" small title={t("scenario.rename")} onClick={() => setRenaming(true)} />
        <Button
          icon="trash"
          kind="ghost"
          small
          title={t("scenario.delete")}
          disabled={only || s.locked}
          onClick={() => void deleteScenario(s.id)}
        />
      </span>
    </li>
  );
}

