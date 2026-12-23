import { useMemo, useState } from "react";
import { ParetoChart, type ParetoAxis } from "../charts/charts";
import { ChartCard, SERIES } from "../charts/plot";
import { useFormat } from "../lib/format";
import { useT } from "../lib/i18n";
import { capacityOf } from "../lib/model";
import { cloneWithCapacity, runOptimize, setView, useApp, useScenario, useSettings } from "../lib/store";
import type { Candidate, OptimizeResult, Scenario } from "../lib/types";
import { Button, currencyUnit, cx, DurationInput, Empty, Field, NumberInput, Segmented } from "../ui/controls";
import { Icon } from "../ui/icons";
import { RunConfigBar } from "./RunConfigBar";

interface Range {
  on: boolean;
  min: number;
  max: number;
}

export function Optimize() {
  const scenario = useScenario();
  // Ranges belong to a scenario: another one starts from its own capacities.
  return scenario && <Study key={scenario.id} scenario={scenario} />;
}

function Study({ scenario }: { scenario: Scenario }) {
  const t = useT();
  const settings = useSettings();
  const saved = useApp((s) => s.project?.studies.optimization);
  const [ranges, setRanges] = useState<Record<string, Range>>({});
  const [budget, setBudget] = useState<number>();
  const [target, setTarget] = useState<number>();
  const [minSla, setMinSla] = useState(95);
  const [limit, setLimit] = useState(200);
  const stations = scenario.nodes.filter((n) => n.type === "server" || n.type === "resource_pool");
  const rangeOf = (id: string, index: number): Range => {
    const n = scenario.nodes.find((x) => x.id === id);
    const c = Math.max(1, Math.round((n && capacityOf(scenario, n)) ?? 1));
    return ranges[id] ?? { on: index < 3, min: Math.max(1, c - 1), max: c + 3 };
  };
  const variables = stations.map((n, i) => ({ n, r: rangeOf(n.id, i) }));
  const chosen = variables.filter((v) => v.r.on && v.r.max >= v.r.min);
  const combinations = chosen.reduce((a, v) => a * (v.r.max - v.r.min + 1), chosen.length ? 1 : 0);
  if (!settings) return null;
  const set = (id: string, r: Range) => setRanges({ ...ranges, [id]: r });
  const result = saved?.result.scenario_id === scenario.id ? saved.result : null;
  return (
    <div className="view">
      <RunConfigBar
        kind="optimize"
        action={t("optimize.run")}
        disabled={!chosen.length}
        onRun={() =>
          void runOptimize(scenario.id, {
            variables: chosen.map((v) => ({ node_id: v.n.id, min: v.r.min, max: v.r.max })),
            max_budget: budget,
            target_sla_sec: target,
            min_sla_pct: minSla,
            run: settings.run,
            max_evaluations: limit,
          })
        }
      />
      <div className="view-scroll optimize">
        <aside className="card">
          <header>
            <h3>{t("optimize.variables")}</h3>
          </header>
          {stations.length === 0 && <p className="note padded">{t("optimize.no_stations")}</p>}
          <div className="variables">
            {stations.length > 0 && (
              <div className="variable head">
                <span />
                <span>{t("optimize.min")}</span>
                <span>{t("optimize.max")}</span>
              </div>
            )}
            {variables.map(({ n, r }) => (
              <div key={n.id} className={cx("variable", !r.on && "off")}>
                <label>
                  <input type="checkbox" checked={r.on} onChange={(e) => set(n.id, { ...r, on: e.target.checked })} />
                  <Icon name={n.type} size={13} />
                  <span title={n.name}>{n.name}</span>
                </label>
                <NumberInput integer min={0} max={1000} disabled={!r.on} value={r.min} label={`${n.name}: ${t("optimize.min")}`} onChange={(min) => set(n.id, { ...r, min, max: Math.max(min, r.max) })} />
                <NumberInput integer min={0} max={1000} disabled={!r.on} value={r.max} label={`${n.name}: ${t("optimize.max")}`} onChange={(max) => set(n.id, { ...r, max, min: Math.min(max, r.min) })} />
              </div>
            ))}
          </div>
          <div className="limits">
            <Field label={t("optimize.budget")} hint={t("optimize.budget_hint")}>
              <NumberInput value={budget} unit={currencyUnit("h")} placeholder={t("optimize.none")} onClear={() => setBudget(undefined)} onChange={setBudget} />
            </Field>
            <Field label={t("optimize.target")} hint={t("optimize.target_hint")}>
              <DurationInput value={target} min={0.001} placeholder={t("optimize.of_model")} onClear={() => setTarget(undefined)} onChange={setTarget} />
            </Field>
            <Field label={t("optimize.min_sla")}>
              <NumberInput value={minSla} max={100} unit="%" onChange={setMinSla} />
            </Field>
            <Field label={t("optimize.limit")} hint={t("optimize.limit_hint")}>
              <NumberInput integer min={5} max={5000} value={limit} onChange={setLimit} />
            </Field>
          </div>
          <p className="note padded">{t(combinations > limit ? "optimize.guided" : "optimize.exhaustive", { n: combinations })}</p>
        </aside>
        {result?.candidates.length ? (
          <Results key={saved?.at} result={result} scenario={scenario} stale={!!saved?.stale} />
        ) : (
          <Empty icon="optimize" title={t("optimize.empty")}>
            <p>{t("optimize.empty_text")}</p>
          </Empty>
        )}
      </div>
    </div>
  );
}

function Results({ result, scenario, stale }: { result: OptimizeResult; scenario: Scenario; stale: boolean }) {
  const t = useT();
  const f = useFormat();
  const hasSla = result.candidates.some((c) => c.out_of_sla_pct !== undefined);
  const [axis, setAxis] = useState<ParetoAxis>("wait");
  const [selected, setSelected] = useState<number | null>(result.recommended);
  const names = useMemo(() => new Map(scenario.nodes.map((n) => [n.id, n.name])), [scenario]);
  const front = result.candidates.map((c, i) => ({ c, i })).filter(({ c }) => (axis === "wait" ? c.pareto_wait : c.pareto_sla));
  const cost = (c: Candidate) => (result.cost_is_capacity ? f.plain(c.cost_per_hour, 1) : `${f.money(c.cost_per_hour)}/h`);
  const values = (c: Candidate) =>
    Object.entries(c.values)
      .map(([id, v]) => `${names.get(id) ?? id}: ${v}`)
      .join(" · ");
  const current = result.current !== null ? result.candidates[result.current] : undefined;
  const pick = selected !== null ? result.candidates[selected] : undefined;
  return (
    <div className="stack">
      {stale && <p className="note warn">{t("optimize.stale")}</p>}
      <ChartCard
        title={t("optimize.pareto")}
        subtitle={t("optimize.pareto_text", { n: result.evaluations, sec: f.num(result.elapsed_ms / 1000, 1) })}
        legend={[
          { label: t("optimize.front"), color: SERIES[0] },
          { label: t("optimize.dominated"), color: "var(--text-3)", shape: "dot" },
          { label: t("optimize.recommended"), color: "var(--ok)", shape: "dot" },
          { label: t("optimize.current"), color: "var(--text)", shape: "dot" },
        ]}
        controls={
          <Segmented
            value={axis}
            options={[
              { value: "wait", label: t("kpi.wait_p95") },
              { value: "sla", label: t("kpi.out_of_sla_pct"), disabled: !hasSla, title: hasSla ? undefined : t("optimize.no_sla") },
            ]}
            onChange={setAxis}
          />
        }
        table={() => ({
          head: [t("optimize.config"), t("kpi.operating_cost_per_hour"), t("kpi.wait_p95"), t("kpi.out_of_sla_pct"), t("kpi.throughput"), t("optimize.feasible")],
          rows: front.map(({ c }) => [values(c), cost(c), f.dur(c.wait_p95), f.pct(c.out_of_sla_pct), `${f.num(c.throughput_per_hour)}/h`, c.feasible ? "✓" : "–"]),
        })}
      >
        <ParetoChart result={result} axis={axis} selected={selected} onSelect={setSelected} />
        {result.cost_is_capacity && <p className="note">{t("optimize.capacity_note")}</p>}
        {result.recommended === null && <p className="note warn">{t("optimize.no_feasible")}</p>}
      </ChartCard>
      {pick && (
        <section className="card detail">
          <header>
            <div>
              <h3>{selected === result.recommended ? t("optimize.recommended") : selected === result.current ? t("optimize.current") : t("optimize.selected")}</h3>
              {!pick.feasible && <p>{pick.failed_replications ? t("optimize.failed", { n: pick.failed_replications }) : t("optimize.infeasible")}</p>}
            </div>
            <Button
              icon="save"
              kind="primary"
              onClick={async () => {
                const label = Object.values(pick.values).join("/");
                const id = await cloneWithCapacity(scenario.id, Object.entries(pick.values), t("optimize.name", { v: label }), true);
                if (id) setView("studio");
              }}
            >
              {t("optimize.save")}
            </Button>
          </header>
          <div className="detail-grid">
            {Object.entries(pick.values).map(([id, v]) => (
              <div className="figure" key={id}>
                <span>{names.get(id) ?? id}</span>
                <b>
                  {v}
                  {current && current.values[id] !== v && <small> ({current.values[id]})</small>}
                </b>
              </div>
            ))}
            <div className="figure">
              <span>{t(result.cost_is_capacity ? "optimize.capacity" : "kpi.operating_cost_per_hour")}</span>
              <b>{cost(pick)}</b>
            </div>
            <div className="figure">
              <span>{t("kpi.total_cost_per_hour")}</span>
              <b>{f.money(pick.total_cost_per_hour)}/h</b>
            </div>
            <div className="figure">
              <span>{t("kpi.wait_mean")}</span>
              <b>{f.dur(pick.wait_mean)}</b>
            </div>
            <div className="figure">
              <span>{t("kpi.wait_p95")}</span>
              <b>{f.dur(pick.wait_p95)}</b>
            </div>
            <div className="figure">
              <span>{t("kpi.out_of_sla_pct")}</span>
              <b>{f.pct(pick.out_of_sla_pct)}</b>
            </div>
            <div className="figure">
              <span>{t("kpi.abandon_pct")}</span>
              <b>{f.pct(pick.abandon_pct)}</b>
            </div>
            <div className="figure">
              <span>{t("kpi.throughput")}</span>
              <b>{f.num(pick.throughput_per_hour)}/h</b>
            </div>
          </div>
        </section>
      )}
    </div>
  );
}
