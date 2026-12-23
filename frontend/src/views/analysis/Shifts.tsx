import { useState } from "react";
import { HeatMap, LineChart } from "../../charts/analysis";
import { ChartCard, SERIES } from "../../charts/plot";
import { useFormat } from "../../lib/format";
import { useT } from "../../lib/i18n";
import { useKept } from "../../lib/kept";
import { capacityOf, hasLine } from "../../lib/model";
import { applySizing, runSizing, setView, toast, useApp, useSettings } from "../../lib/store";
import type { Scenario, Service, SizingResult } from "../../lib/types";
import { Button, DurationInput, Empty, Field, NumberInput, Segmented, Select, Toggle } from "../../ui/controls";
import { RunConfigBar } from "../RunConfigBar";

interface Form {
  node: string;
  wait: number;
  level: number;
  block: string;
  min: number;
  max: number | null;
  keep: boolean;
}

export function Shifts({ scenario }: { scenario: Scenario }) {
  const t = useT();
  const settings = useSettings();
  const saved = useApp((s) => s.project?.studies.sizing);
  const [form, setForm] = useKept<Form>(`shifts:${scenario.id}`, { node: "", wait: 600, level: 90, block: "2", min: 1, max: null, keep: true });
  const nodes = scenario.nodes.filter((n) => n.type === "server" || n.type === "resource_pool");
  const node = nodes.find((n) => n.id === form.node) ?? nodes.find((n) => hasLine(scenario, n)) ?? nodes[0];
  if (!settings) return null;
  const set = (change: Partial<Form>) => setForm({ ...form, ...change });
  const max = form.max ?? Math.max(10, 3 * Math.round((node && capacityOf(scenario, node)) ?? 1));
  const result = saved?.result.scenario_id === scenario.id ? saved.result : null;
  return (
    <>
      <RunConfigBar
        kind="sizing"
        action={t("shifts.run")}
        disabled={!node}
        onRun={() =>
          void runSizing(scenario.id, {
            node_id: node.id,
            target_wait_sec: form.wait,
            target_level_pct: form.level,
            block_hours: Number(form.block),
            min_units: Math.min(form.min, max),
            max_units: max,
            keep_closed: form.keep,
            run: settings.run,
          })
        }
      />
      <div className="view-scroll optimize">
        <aside className="card">
          <header>
            <h3>{t("shifts.title")}</h3>
          </header>
          {node ? (
            <div className="aside-form">
              <p className="note">{t("shifts.text")}</p>
              <Field label={t("shifts.node")} wide>
                <Select value={node.id} options={nodes.map((n) => ({ value: n.id, label: n.name }))} onChange={(id) => set({ node: id, max: null })} />
              </Field>
              <div className="grid-2">
                <Field label={t("shifts.wait")} hint={t("shifts.wait_hint")}>
                  <DurationInput value={form.wait} onChange={(wait) => set({ wait })} />
                </Field>
                <Field label={t("shifts.level")} hint={t("shifts.level_hint")}>
                  <NumberInput min={1} max={99.9} unit="%" value={form.level} onChange={(level) => set({ level })} />
                </Field>
                <Field label={t("shifts.min")}>
                  <NumberInput integer min={0} max={5000} value={form.min} onChange={(min) => set({ min })} />
                </Field>
                <Field label={t("shifts.max")}>
                  <NumberInput integer min={1} max={5000} value={max} onChange={(v) => set({ max: v })} />
                </Field>
                <Field label={t("shifts.block")} hint={t("shifts.block_hint")}>
                  <Select value={form.block} options={["1", "2", "3", "4", "6", "8", "12", "24"].map((h) => ({ value: h, label: `${h} h` }))} onChange={(block) => set({ block })} />
                </Field>
              </div>
              {(node.type === "server" || node.type === "resource_pool") && node.config.schedule_id && (
                <Toggle checked={form.keep} label={t("shifts.keep_closed")} hint={t("shifts.keep_closed_hint")} onChange={(keep) => set({ keep })} />
              )}
            </div>
          ) : (
            <p className="note padded">{t("optimize.no_stations")}</p>
          )}
        </aside>
        {result ? (
          <Results key={saved?.at} result={result} scenario={scenario} stale={!!saved?.stale} />
        ) : (
          <Empty icon="resources" title={t("shifts.empty")}>
            <p>{t("shifts.empty_text")}</p>
          </Empty>
        )}
      </div>
    </>
  );
}

const HOURS = Array.from({ length: 168 }, (_, i) => i);
const DAYS = [0, 1, 2, 3, 4, 5, 6] as const;

function Results({ result: r, scenario, stale }: { result: SizingResult; scenario: Scenario; stale: boolean }) {
  const t = useT();
  const f = useFormat();
  const [when, setWhen] = useState<"before" | "after">("after");
  const name = scenario.nodes.find((n) => n.id === r.request.node_id)?.name ?? r.request.node_id;
  const hour = (i: number) => `${t(`day.${DAYS[Math.floor(i / 24)]}`)} ${i % 24}–${(i % 24) + 1} h`;
  const met = r.after.overall_pct >= r.request.target_level_pct;
  const cost = Math.max(r.before.operating_cost_per_hour, r.after.operating_cost_per_hour) > 0;
  const rows: [string, (s: Service) => string][] = [
    [t("shifts.within", { wait: f.dur(r.request.target_wait_sec) }), (s) => f.pct(s.overall_pct)],
    [t("kpi.wait_mean"), (s) => f.dur(s.wait_mean_sec)],
    [t("shifts.unit_hours"), (s) => f.num(s.unit_hours, 0)],
  ];
  if (cost) rows.push([t("kpi.operating_cost_per_hour"), (s) => `${f.money(s.operating_cost_per_hour)}/h`]);
  const level = r[when].level_pct;
  // Both pictures share a scale that shows what happens near the target.
  const lowest = Math.min(r.request.target_level_pct - 20, ...[...r.before.level_pct, ...r.after.level_pct].filter((v): v is number => v !== null));
  return (
    <div className="stack">
      {stale && <p className="note warn">{t("analysis.stale")}</p>}
      <section className="card detail">
        <header>
          <div>
            <h3>{t("shifts.proposal", { name })}</h3>
            <p>{t("shifts.verified", { n: r.simulations, sec: f.num(r.elapsed_ms / 1000, 1) })}</p>
          </div>
          <Button
            icon="save"
            kind="primary"
            onClick={async () => {
              if (await applySizing(t("shifts.name", { name }))) {
                toast(t("shifts.applied"));
                setView("compare");
              }
            }}
          >
            {t("shifts.apply")}
          </Button>
        </header>
        <div className="table-scroll">
          <table className="data">
            <thead>
              <tr>
                <th />
                <th>{t("shifts.now")}</th>
                <th>{t("shifts.proposed")}</th>
              </tr>
            </thead>
            <tbody>
              {rows.map(([label, value]) => (
                <tr key={label}>
                  <td>{label}</td>
                  <td>{value(r.before)}</td>
                  <td>{value(r.after)}</td>
                </tr>
              ))}
            </tbody>
          </table>
        </div>
        {r.short.length > 0 && (
          <p className="note warn padded">
            {t(met ? "shifts.short" : "shifts.missed", {
              n: r.short.length,
              hours: r.short.slice(0, 4).map(hour).join(", ") + (r.short.length > 4 ? "…" : ""),
            })}
          </p>
        )}
        {r.after.failed_replications > 0 && <p className="note bad padded">{t("optimize.failed", { n: r.after.failed_replications })}</p>}
      </section>
      <ChartCard
        title={t("shifts.week")}
        subtitle={t("shifts.week_text")}
        legend={[
          { label: t("shifts.proposed"), color: SERIES[0] },
          { label: t("shifts.now"), color: SERIES[1] },
          { label: t("shifts.load"), color: SERIES[2] },
        ]}
        table={() => ({
          head: [t("shifts.hour"), t("kpi.arrivals_per_hour"), t("shifts.load"), t("shifts.now"), t("shifts.proposed")],
          rows: HOURS.map((i) => [hour(i), f.num(r.demand[i]), f.num(r.load[i], 2), r.previous[i], r.units[i]]),
        })}
      >
        <LineChart
          x={HOURS}
          until={168}
          series={[
            { name: t("shifts.proposed"), color: SERIES[0], y: r.units, step: true },
            { name: t("shifts.now"), color: SERIES[1], y: r.previous, step: true },
            { name: t("shifts.load"), color: SERIES[2], y: r.load, step: true },
          ]}
          format={(v) => f.num(v, Number.isInteger(v) ? 0 : 1)}
          axis={f.axis}
          title={hour}
          label={t("shifts.week")}
          xTicks={DAYS.map((d) => ({ at: d * 24 + 12, label: t(`day.${d}`) }))}
        />
      </ChartCard>
      <ChartCard
        title={t("shifts.service")}
        subtitle={t("shifts.service_text", { wait: f.dur(r.request.target_wait_sec) })}
        controls={
          <Segmented
            value={when}
            options={[
              { value: "before", label: t("shifts.now") },
              { value: "after", label: t("shifts.proposed") },
            ]}
            onChange={setWhen}
          />
        }
        table={() => ({
          head: ["", ...Array.from({ length: 24 }, (_, h) => `${h} h`)],
          rows: DAYS.map((d) => [t(`day.${d}`), ...Array.from({ length: 24 }, (_, h) => f.pct(level[d * 24 + h], 0))]),
        })}
      >
        <HeatMap
          rows={DAYS.map((d) => t(`day.${d}`))}
          columns={24}
          value={(d, h) => level[d * 24 + h] ?? null}
          format={(v) => f.pct(v, 0)}
          min={Math.max(0, Math.floor(lowest / 10) * 10)}
          max={100}
          title={(d, h) => hour(d * 24 + h)}
          ticks={[0, 3, 6, 9, 12, 15, 18, 21, 24].map((h) => ({ at: h, label: `${h}` }))}
          label={t("shifts.in_time")}
          xTitle={t("week.hour")}
        />
      </ChartCard>
    </div>
  );
}
