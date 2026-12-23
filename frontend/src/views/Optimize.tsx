import { useMemo, useState } from "react";
import { ParetoChart, type ParetoAxis } from "../charts/charts";
import { ChartCard, SERIES } from "../charts/plot";
import { useFormat } from "../lib/format";
import { useT } from "../lib/i18n";
import { isNodeMetric, LIMIT_KPIS, measured, NODE_METRICS, unitOf } from "../lib/analysis";
import { useKept } from "../lib/kept";
import { capacityOf } from "../lib/model";
import { cloneWithCapacity, runOptimize, setView, useApp, useScenario, useSettings } from "../lib/store";
import type { Candidate, Constraint, Node, OptimizeResult, Scenario } from "../lib/types";
import { Button, currencyUnit, cx, DurationInput, Empty, Field, NumberInput, Segmented, Select } from "../ui/controls";
import { Icon } from "../ui/icons";
import { kpiText } from "./MonteCarlo";
import { RunConfigBar } from "./RunConfigBar";

interface Range {
  on: boolean;
  min: number;
  max: number;
}

interface Limit {
  metric: Constraint["metric"];
  node: string;
  side: "max" | "min";
  value: number;
}
interface Form {
  ranges: Record<string, Range>;
  budget?: number;
  target?: number;
  minSla: number;
  limit: number;
  limits: Limit[];
}

/** Units, or places of a queue with a limit. */
const unitsOf = (sc: Scenario, n: Node) => (n.type === "queue" ? (n.config.capacity ?? null) : capacityOf(sc, n));

export function Optimize() {
  const scenario = useScenario();
  // Ranges belong to a scenario: another one starts from its own capacities.
  return scenario && <Study key={scenario.id} scenario={scenario} />;
}

function Study({ scenario }: { scenario: Scenario }) {
  const t = useT();
  const settings = useSettings();
  const saved = useApp((s) => s.project?.studies.optimization);
  const [form, setForm] = useKept<Form>(`optimize:${scenario.id}`, { ranges: {}, minSla: 95, limit: 200, limits: [] });
  const { ranges, budget, target, minSla, limit, limits } = form;
  const change = (c: Partial<Form>) => setForm({ ...form, ...c });
  const stations = [
    ...scenario.nodes.filter((n) => n.type === "server" || n.type === "resource_pool"),
    ...scenario.nodes.filter((n) => n.type === "queue" && unitsOf(scenario, n) !== null),
  ];
  const rangeOf = (n: Node, index: number): Range => {
    const c = Math.max(1, Math.round(unitsOf(scenario, n) ?? 1));
    const near = n.type === "queue" ? { on: false, min: Math.max(1, Math.round(c / 2)), max: c * 2 } : { on: index < 3, min: Math.max(1, c - 1), max: c + 3 };
    return ranges[n.id] ?? near;
  };
  const variables = stations.map((n, i) => ({ n, r: rangeOf(n, i) }));
  const chosen = variables.filter((v) => v.r.on && v.r.max >= v.r.min);
  const combinations = chosen.reduce((a, v) => a * (v.r.max - v.r.min + 1), chosen.length ? 1 : 0);
  if (!settings) return null;
  const set = (id: string, r: Range) => change({ ranges: { ...ranges, [id]: r } });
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
            constraints: limits.map((l) => ({ metric: l.metric, ...(isNodeMetric(l.metric) && { node_id: l.node }), [l.side]: l.value })),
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
              <NumberInput value={budget} unit={currencyUnit("h")} placeholder={t("optimize.none")} onClear={() => change({ budget: undefined })} onChange={(v) => change({ budget: v })} />
            </Field>
            <Field label={t("optimize.target")} hint={t("optimize.target_hint")}>
              <DurationInput value={target} min={0.001} placeholder={t("optimize.of_model")} onClear={() => change({ target: undefined })} onChange={(v) => change({ target: v })} />
            </Field>
            <Field label={t("optimize.min_sla")}>
              <NumberInput value={minSla} max={100} unit="%" onChange={(v) => change({ minSla: v })} />
            </Field>
            <Field label={t("optimize.limit")} hint={t("optimize.limit_hint")}>
              <NumberInput integer min={5} max={5000} value={limit} onChange={(v) => change({ limit: v })} />
            </Field>
          </div>
          <Limits scenario={scenario} value={limits} onChange={(v) => change({ limits: v })} />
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

/** Limit in the natural unit of its indicator. */
function LimitValue({ limit, onChange }: { limit: Limit; onChange: (v: number) => void }) {
  const t = useT();
  const label = t("optimize.limit_value");
  switch (unitOf(limit.metric)) {
    case "time":
      return <DurationInput value={limit.value} label={label} onChange={onChange} />;
    case "share":
      return <NumberInput max={100} scale={0.01} unit="%" value={limit.value} label={label} onChange={onChange} />;
    case "percent":
      return <NumberInput max={100} unit="%" value={limit.value} label={label} onChange={onChange} />;
    case "money":
      return <NumberInput min={-1e12} unit={currencyUnit("h")} value={limit.value} label={label} onChange={onChange} />;
    case "rate":
      return <NumberInput unit="/h" value={limit.value} label={label} onChange={onChange} />;
    case "number":
      return <NumberInput value={limit.value} label={label} onChange={onChange} />;
  }
}
const START: Record<ReturnType<typeof unitOf>, number> = { time: 600, share: 0.85, percent: 5, money: 100, rate: 10, number: 10 };
const AT_LEAST: Constraint["metric"][] = ["throughput_per_hour", "net_per_hour"];

function Limits({ scenario, value, onChange }: { scenario: Scenario; value: Limit[]; onChange: (v: Limit[]) => void }) {
  const t = useT();
  const set = (i: number, c: Partial<Limit>) => onChange(value.map((l, k) => (k === i ? { ...l, ...c } : l)));
  const metrics = [...LIMIT_KPIS, ...NODE_METRICS.filter((m) => measured(scenario, m).length)];
  const name = (m: Constraint["metric"]) => (isNodeMetric(m) ? t(`metric.${m}`) : t(`kpi.${m}`));
  const start = (metric: Constraint["metric"]): Limit => ({ metric, node: isNodeMetric(metric) ? measured(scenario, metric)[0].id : "", side: AT_LEAST.includes(metric) ? "min" : "max", value: START[unitOf(metric)] });
  return (
    <div className="constraints">
      <span className="field-label" title={t("optimize.limits_hint")}>
        {t("optimize.limits")}
      </span>
      {value.map((l, i) => (
        <div className="sub-card" key={i}>
          <div className="row">
            <Select label={t("mc.indicator")} value={l.metric} options={metrics.map((m) => ({ value: m, label: name(m) }))} onChange={(m) => set(i, start(m))} />
            <Button icon="close" kind="ghost" small title={t("action.remove")} onClick={() => onChange(value.filter((_, k) => k !== i))} />
          </div>
          {isNodeMetric(l.metric) && <Select label={t("sens.block")} value={l.node} options={measured(scenario, l.metric).map((n) => ({ value: n.id, label: n.name }))} onChange={(node) => set(i, { node })} />}
          <div className="grid-2">
            <Select
              label={t("optimize.limit_side")}
              value={l.side}
              options={[
                { value: "max", label: t("optimize.at_most") },
                { value: "min", label: t("optimize.at_least") },
              ]}
              onChange={(side) => set(i, { side })}
            />
            <LimitValue limit={l} onChange={(v) => set(i, { value: v })} />
          </div>
        </div>
      ))}
      {value.length < 8 && (
        <Button icon="plus" small onClick={() => onChange([...value, start("wait_p95")])}>
          {t("optimize.add_limit")}
        </Button>
      )}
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
            {result.constraints?.map((c, i) => {
              const v = pick.measures?.[i] ?? undefined;
              const text = (x: number | undefined) => (isNodeMetric(c.metric) ? (x === undefined ? "–" : c.metric === "utilization" ? f.pct(x * 100) : c.metric === "wait_sec" ? f.dur(x) : f.num(x)) : kpiText(c.metric, x, f));
              const ok = (v ?? 0) <= (c.max ?? Infinity) + 1e-9 && (v ?? 0) >= (c.min ?? -Infinity) - 1e-9;
              return (
                <div className="figure" key={i}>
                  <span>
                    <i className={ok ? "ok" : "bad"} />
                    {isNodeMetric(c.metric) ? `${names.get(c.node_id ?? "") ?? c.node_id} · ${t(`metric.${c.metric}`)}` : t(`kpi.${c.metric}`)}
                  </span>
                  <b>
                    {text(v)}
                    <small>
                      {" "}
                      {c.max !== undefined ? `≤ ${text(c.max)}` : `≥ ${text(c.min)}`}
                    </small>
                  </b>
                </div>
              );
            })}
          </div>
        </section>
      )}
    </div>
  );
}
