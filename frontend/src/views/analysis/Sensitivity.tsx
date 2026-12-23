import { useState } from "react";
import { HeatMap, LineChart, TornadoChart, type TornadoRow } from "../../charts/analysis";
import { ChartCard, SERIES } from "../../charts/plot";
import { factorName, factorsOf, isMultiplier, rangeOf, targetName, unitOf, type FactorOption } from "../../lib/analysis";
import { useFormat, type Formatter } from "../../lib/format";
import { useT } from "../../lib/i18n";
import { useKept } from "../../lib/kept";
import { runSensitivity, useApp, useSettings } from "../../lib/store";
import type { Factor, KpiName, Parameter, Scenario, SensitivityMode, SensitivityResult } from "../../lib/types";
import { cx, Empty, Field, NumberInput, Segmented, Select } from "../../ui/controls";
import { kpiText } from "../MonteCarlo";
import { RunConfigBar } from "../RunConfigBar";

const MAX_TORNADO = 24;
type Range = Omit<Parameter, "factor" | "target">;
interface Form {
  mode: SensitivityMode;
  /** Ranges changed by the user, by mode and parameter. */
  ranges: Record<string, Range>;
  off: string[];
  first: string;
  second: string;
}

export const factorValue = (factor: Factor, v: number, f: Formatter) => (factor === "capacity" ? f.plain(v, 0) : f.pct(isMultiplier(factor) ? v * 100 : v, factor === "route_share" ? 1 : 0));

/** Low or high end of a parameter: percentages, or whole units. */
function Bound({ factor, value, label, onChange }: { factor: Factor; value: number; label: string; onChange: (v: number) => void }) {
  if (factor === "capacity") return <NumberInput integer min={1} max={5000} value={value} label={label} onChange={onChange} />;
  return isMultiplier(factor) ? (
    <NumberInput min={1} max={10000} step={5} scale={0.01} unit="%" value={value} label={label} onChange={onChange} />
  ) : (
    <NumberInput min={0} max={100} step={5} unit="%" value={value} label={label} onChange={onChange} />
  );
}

export function Sensitivity({ scenario }: { scenario: Scenario }) {
  const t = useT();
  const settings = useSettings();
  const saved = useApp((s) => s.project?.studies.sensitivity);
  const factors = factorsOf(scenario);
  const [form, setForm] = useKept<Form>(`sensitivity:${scenario.id}`, { mode: "tornado", ranges: {}, off: factors.slice(12).map((x) => x.id), first: "", second: "" });
  if (!settings) return null;
  const { mode } = form;
  const wide = mode !== "tornado";
  const keyOf = (id: string) => `${wide ? "wide" : "narrow"}:${id}`;
  const range = (o: FactorOption) => form.ranges[keyOf(o.id)] ?? rangeOf(o, wide);
  const setRange = (o: FactorOption, change: Partial<Range>) => {
    const next = { ...range(o), ...change };
    if (next.low >= next.high) return;
    setForm({ ...form, ranges: { ...form.ranges, [keyOf(o.id)]: next } });
  };
  const on = factors.filter((o) => !form.off.includes(o.id));
  const first = factors.find((o) => o.id === form.first) ?? factors[0];
  const second = factors.find((o) => o.id === form.second && o !== first) ?? factors.find((o) => o !== first);
  const chosen = mode === "tornado" ? on : mode === "sweep" ? [first] : [first, second];
  const ready = chosen.length > 0 && chosen.length <= MAX_TORNADO && chosen.every(Boolean);
  const result = saved?.result.scenario_id === scenario.id ? saved.result : null;
  const own = (o: FactorOption, limit: number) => {
    const r = range(o);
    return (
      <div className="limits">
        <Field label={t("sens.from")}>
          <Bound factor={o.factor} value={r.low} label={t("sens.from")} onChange={(low) => setRange(o, { low })} />
        </Field>
        <Field label={t("sens.to")}>
          <Bound factor={o.factor} value={r.high} label={t("sens.to")} onChange={(high) => setRange(o, { high })} />
        </Field>
        <Field label={t("sens.steps")} hint={t("sens.steps_hint")}>
          <NumberInput integer min={2} max={limit} value={Math.min(limit, r.steps)} onChange={(steps) => setRange(o, { steps })} />
        </Field>
      </div>
    );
  };
  const picker = (value: FactorOption, set: (id: string) => void, label: string, not?: FactorOption) => (
    <Field label={label} wide>
      <Select value={value.id} options={factors.map((o) => ({ value: o.id, label: factorName(scenario, o), disabled: o === not }))} onChange={set} />
    </Field>
  );
  return (
    <>
      <RunConfigBar
        kind="sensitivity"
        action={t("sens.run")}
        disabled={!ready}
        onRun={() => {
          const limit = mode === "grid" ? 15 : 41;
          void runSensitivity(scenario.id, {
            mode,
            parameters: chosen.map((o) => ({ factor: o!.factor, ...(o!.target && { target: o!.target }), ...range(o!), steps: Math.min(limit, range(o!).steps) })),
            run: settings.run,
          });
        }}
      />
      <div className="view-scroll optimize">
        <aside className="card">
          <header>
            <h3>{t("sens.title")}</h3>
          </header>
          <div className="aside-top">
            <Segmented
              label={t("sens.mode")}
              value={mode}
              options={[
                { value: "tornado", label: t("sens.tornado"), title: t("sens.tornado_hint") },
                { value: "sweep", label: t("sens.sweep"), title: t("sens.sweep_hint") },
                { value: "grid", label: t("sens.grid"), title: t("sens.grid_hint"), disabled: factors.length < 2 },
              ]}
              onChange={(m) => setForm({ ...form, mode: m })}
            />
            <p className="note">{t(`sens.${mode}_hint`)}</p>
          </div>
          {!factors.length && <p className="note padded">{t("sens.nothing")}</p>}
          {mode === "tornado" ? (
            <div className="variables">
              {factors.map((o) => {
                const r = range(o);
                const active = !form.off.includes(o.id);
                const name = factorName(scenario, o);
                return (
                  <div key={o.id} className={cx("variable roomy", !active && "off")}>
                    <label title={name}>
                      <input type="checkbox" checked={active} onChange={(e) => setForm({ ...form, off: e.target.checked ? form.off.filter((x) => x !== o.id) : [...form.off, o.id] })} />
                      <span>
                        {t(o.target ? `factor.${o.factor}` : "factor.all_arrivals")}
                        {o.target && <small>{targetName(scenario, o)}</small>}
                      </span>
                    </label>
                    <Bound factor={o.factor} value={r.low} label={`${name}: ${t("sens.from")}`} onChange={(low) => setRange(o, { low })} />
                    <Bound factor={o.factor} value={r.high} label={`${name}: ${t("sens.to")}`} onChange={(high) => setRange(o, { high })} />
                  </div>
                );
              })}
            </div>
          ) : (
            first && (
              <div className="aside-form">
                {picker(first, (id) => setForm({ ...form, first: id, second: id === form.second ? "" : form.second }), t(mode === "grid" ? "sens.rows" : "sens.parameter"))}
                {own(first, mode === "grid" ? 15 : 41)}
                {mode === "grid" && second && (
                  <>
                    {picker(second, (id) => setForm({ ...form, second: id }), t("sens.columns"), first)}
                    {own(second, 15)}
                  </>
                )}
              </div>
            )
          )}
          {chosen.length > MAX_TORNADO && <p className="note warn padded">{t("sens.too_many", { n: MAX_TORNADO })}</p>}
        </aside>
        {result ? (
          <Results key={saved?.at} result={result} scenario={scenario} stale={!!saved?.stale} />
        ) : (
          <Empty icon="analysis" title={t("sens.empty")}>
            <p>{t("sens.empty_text")}</p>
          </Empty>
        )}
      </div>
    </>
  );
}

function Results({ result: r, scenario, stale }: { result: SensitivityResult; scenario: Scenario; stale: boolean }) {
  const t = useT();
  const f = useFormat();
  const known = r.kpis.filter((_, k) => r.base.readings[k]);
  const [picked, setKpi] = useState<KpiName>("wait_mean");
  const kpi = known.includes(picked) ? picked : known[0];
  const k = r.kpis.indexOf(kpi);
  const base = r.base.readings[k];
  if (!kpi || !base) return <p className="note warn">{t("sens.no_data")}</p>;
  const format = (v: number) => kpiText(kpi, v, f);
  // Charts work in the unit that is shown, so that their ticks are round.
  const scale = unitOf(kpi) === "time" ? f.unitSec : 1;
  const shownText = (v: number) => format(v * scale);
  const [a, b] = r.parameters;
  const names = r.parameters.map((p) => factorName(scenario, p));
  const failed = r.points.filter((p) => p.failed_replications > 0).length;
  const title = t(`kpi.${kpi}`);
  const unit = unitOf(kpi) === "time" ? ` (${f.unit})` : "";
  const controls = <Select label={t("sens.kpi")} value={kpi} options={known.map((x) => ({ value: x, label: t(`kpi.${x}`) }))} onChange={setKpi} />;
  const change = (i: number) => {
    const c = r.points[i].changes[k];
    return c ? `${c[0] > 0 ? "+" : ""}${format(c[0])} ± ${format(c[1])}` : "–";
  };

  let chart;
  if (r.mode === "tornado") {
    const rows = r.parameters
      .map((p, i): TornadoRow & { spread: number; i: number } => {
        const [lo, hi] = [r.points[2 * i], r.points[2 * i + 1]];
        const at = (x: typeof lo) => x.readings[k]?.[0] ?? null;
        const real = (x: typeof lo) => {
          const c = x.changes[k];
          return !!c && Math.abs(c[0]) > c[1];
        };
        return {
          i,
          label: names[i],
          low: at(lo),
          high: at(hi),
          lowText: factorValue(p.factor, p.low, f),
          highText: factorValue(p.factor, p.high, f),
          lowReal: real(lo),
          highReal: real(hi),
          spread: Math.max(...[at(lo), at(hi)].map((v) => (v === null ? 0 : Math.abs(v - base[0])))),
        };
      })
      .sort((x, y) => y.spread - x.spread);
    chart = (
      <ChartCard
        title={title + unit}
        subtitle={t("sens.tornado_text")}
        controls={controls}
        legend={[
          { label: t("sens.low_end"), color: SERIES[0], shape: "box" },
          { label: t("sens.high_end"), color: SERIES[1], shape: "box" },
        ]}
        table={() => ({
          head: [t("sens.parameter"), t("sens.low_end"), title, t("sens.change"), t("sens.high_end"), title, t("sens.change")],
          rows: rows.map((x) => [x.label, x.lowText, x.low === null ? "–" : format(x.low), change(2 * x.i), x.highText, x.high === null ? "–" : format(x.high), change(2 * x.i + 1)]),
        })}
      >
        <TornadoChart
          rows={rows.map((x) => ({ ...x, low: x.low === null ? null : x.low / scale, high: x.high === null ? null : x.high / scale }))}
          base={base[0] / scale}
          format={shownText}
          axis={f.axis}
          names={[t("sens.low_end"), t("sens.high_end")]} label={title} />
      </ChartCard>
    );
  } else if (r.mode === "sweep") {
    const x = r.points.map((p) => p.values[0] ?? 0);
    const reading = (i: number) => r.points[i].readings[k];
    const shown = isMultiplier(a.factor) ? 100 : 1;
    chart = (
      <ChartCard
        title={title + unit}
        subtitle={t("sens.sweep_text", { name: names[0] })}
        controls={controls}
        table={() => ({
          head: [names[0], title, "± 95 %", t("sens.change")],
          rows: x.map((v, i) => [factorValue(a.factor, v, f), reading(i) ? format(reading(i)![0]) : "–", reading(i) ? format(reading(i)![1]) : "–", change(i)]),
        })}
      >
        <LineChart
          x={x.map((v) => v * shown)}
          series={[
            {
              name: title,
              color: SERIES[0],
              y: x.map((_, i) => (reading(i) ? reading(i)![0] / scale : null)),
              low: x.map((_, i) => (reading(i) ? (reading(i)![0] - reading(i)![1]) / scale : null)),
              high: x.map((_, i) => (reading(i) ? (reading(i)![0] + reading(i)![1]) / scale : null)),
            },
          ]}
          format={shownText}
          axis={f.axis}
          xFormat={(v) => (a.factor === "capacity" ? f.plain(v, 1) : `${f.plain(v, 0)}${f.percent}`)}
          title={(i) => `${names[0]}: ${factorValue(a.factor, x[i], f)}`}
          label={title}
          xTitle={names[0]}
          marks={r.current[0] >= x[0] && r.current[0] <= x[x.length - 1] ? [{ at: r.current[0] * shown, label: t("optimize.current") }] : []}
          dots
          height={340}
        />
      </ChartCard>
    );
  } else {
    const ys = [...new Set(r.points.map((p) => p.values[0] ?? 0))];
    const xs = [...new Set(r.points.map((p) => p.values[1] ?? 0))];
    const at = (i: number, j: number) => r.points[i * xs.length + j]?.readings[k]?.[0] ?? null;
    const near = (list: number[], v: number) => list.findIndex((x) => Math.abs(x - v) < 1e-9);
    const now: [number, number] = [near(ys, r.current[0]), near(xs, r.current[1])];
    chart = (
      <ChartCard
        title={title + unit}
        subtitle={t("sens.grid_text", { a: names[0], b: names[1] })}
        controls={controls}
        table={() => ({ head: [`${names[0]} \\ ${names[1]}`, ...xs.map((v) => factorValue(b.factor, v, f))], rows: ys.map((v, i) => [factorValue(a.factor, v, f), ...xs.map((_, j) => (at(i, j) === null ? "–" : format(at(i, j)!)))]) })}
      >
        <HeatMap
          rows={ys.map((v) => factorValue(a.factor, v, f))}
          columns={xs.length}
          value={at}
          format={format}
          text={(v) => f.num(v / scale)}
          tight
          rowHeight={30}
          title={(i, j) => `${factorValue(a.factor, ys[i], f)} · ${factorValue(b.factor, xs[j], f)}`}
          ticks={xs.map((v, j) => ({ at: j + 0.5, label: factorValue(b.factor, v, f) }))}
          label={title}
          xTitle={names[1]}
          yTitle={names[0]}
          mark={now[0] >= 0 && now[1] >= 0 ? now : undefined}
        />
      </ChartCard>
    );
  }
  return (
    <div className="stack">
      {stale && <p className="note warn">{t("analysis.stale")}</p>}
      {failed > 0 && <p className="note warn">{t("sens.failed", { n: failed })}</p>}
      {chart}
      <p className="note">{t("sens.note", { n: r.points.length, sec: f.num(r.elapsed_ms / 1000, 1) })}</p>
    </div>
  );
}
