import { useRef, useState } from "react";
import { useFormat } from "../lib/format";
import { useT } from "../lib/i18n";
import { NODE_TYPES } from "../lib/model";
import { cloneScenario, loadTemplate, selectScenario, setScenarioInfo, store, useApp } from "../lib/store";
import type { NodeType, Scenario, TemplateId } from "../lib/types";
import { palettePick } from "../studio/palette";
import { Button, cx, Section, TextInput } from "../ui/controls";
import { Icon } from "../ui/icons";

const TEMPLATES: TemplateId[] = ["clinic", "supermarket", "factory", "warehouse", "blank"];

export function LeftPanel() {
  const t = useT();
  const view = useApp((s) => s.view);
  const project = useApp((s) => s.project);
  return (
    <>
      {view === "studio" && (
        <Section title={t("left.blocks")}>
          <div className="palette">
            {NODE_TYPES.map((n) => (
              <PaletteItem key={n} type={n} />
            ))}
          </div>
        </Section>
      )}
      <Section title={t("left.scenarios")}>
        <ul className="scenarios">
          {project?.scenarios.map((s) => (
            <ScenarioItem key={s.id} scenario={s} base={project.scenarios[0]} active={s.id === project.active_scenario} />
          ))}
        </ul>
      </Section>
      <Section title={t("left.templates")}>
        <div className="templates">
          {TEMPLATES.map((id) => (
            <button key={id} type="button" onClick={() => loadTemplate(id)}>
              <strong>{t(`template.${id}`)}</strong>
              <span>{t(`template.${id}_text`)}</span>
            </button>
          ))}
        </div>
      </Section>
    </>
  );
}

function PaletteItem({ type }: { type: NodeType }) {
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
          onClick={() => store.set({ dialog: { type: "delete_scenario", id: s.id } })}
        />
      </span>
    </li>
  );
}

