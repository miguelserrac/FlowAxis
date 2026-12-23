import { useMemo, useState } from "react";
import { BandChart, HistogramChart } from "../charts/charts";
import { ChartCard, SERIES } from "../charts/plot";
import { between, useFormat, type Formatter } from "../lib/format";
import { useT } from "../lib/i18n";
import { runMonteCarlo, select, selectScenario, setView, useApp, useScenario, useSettings } from "../lib/store";
import type { Band, Bottleneck, Estimate, KpiName, MonteCarloResult, RunWarning, Scenario } from "../lib/types";
import { clonePlusOne } from "../studio/actions";
import { Button, cx, Empty, Field, Segmented, Select } from "../ui/controls";
import { Explain, kpiHelp } from "../ui/Explain";
import { Icon } from "../ui/icons";
import { BlocksOverTime, Periods, Summary, WeekWaits } from "./Evolution";
import { RunConfigBar } from "./RunConfigBar";

/** Formats an indicator with its natural unit. */
export function kpiText(k: KpiName, v: number | undefined, f: Formatter): string {
  if (v === undefined) return "–";
  if (k.startsWith("lead") || k.startsWith("wait") || k.startsWith("unfinished_age")) return f.dur(v);
  if (k.endsWith("_pct")) return f.pct(v);
  if (k.endsWith("cost_per_hour") || k === "revenue_per_hour" || k === "net_per_hour") return `${f.money(v)}/h`;
  if (k.endsWith("per_hour")) return `${f.num(v)}/h`;
  return f.num(v);
}

export function MonteCarlo() {
  const t = useT();
  const scenario = useScenario();
  const scenarios = useApp((s) => s.project?.scenarios);
  const settings = useSettings();
  const blocked = useApp((s) => s.issues.some((i) => i.severity === "error"));
  if (!scenario || !settings) return null;
  const r = scenario.last_result;
  return (
    <div className="view">
      <RunConfigBar kind="monte_carlo" action={t("mc.run")} disabled={blocked} onRun={() => void runMonteCarlo(scenario.id, settings.run)}>
        <Field label={t("run.scenario")}>
          <Select value={scenario.id} options={(scenarios ?? []).map((s) => ({ value: s.id, label: s.name }))} onChange={(id) => void selectScenario(id)} />
        </Field>
      </RunConfigBar>
      <div className="view-scroll">
        {blocked && <p className="note bad">{t("mc.blocked")}</p>}
        {r ? (
          <Results result={r} scenario={scenario} />
        ) : (
          <Empty icon="monte_carlo" title={t("mc.empty")}>
            <p>{t("mc.empty_text")}</p>
          </Empty>
        )}
      </div>
    </div>
  );
}

const CARDS: KpiName[] = ["throughput_per_hour", "wait_mean", "wait_p95", "lead_mean", "lead_p95", "sla_pct", "abandon_pct", "wip_mean", "unfinished", "total_cost_per_hour"];
const ALL: KpiName[] = [
  "throughput_per_hour",
  "arrivals_per_hour",
  "wip_mean",
  "queue_mean",
  "lead_mean",
  "lead_p50",
  "lead_p90",
  "lead_p95",
  "lead_p99",
  "wait_mean",
  "wait_p50",
  "wait_p90",
  "wait_p95",
  "wait_p99",
  "sla_pct",
  "out_of_sla_pct",
  "abandon_pct",
  "efficiency_pct",
  "operating_cost_per_hour",
  "holding_cost_per_hour",
  "penalty_cost_per_hour",
  "total_cost_per_hour",
  "revenue_per_hour",
  "net_per_hour",
  "unfinished",
  "unfinished_age_mean",
  "unfinished_age_max",
];

function Results({ result: r, scenario }: { result: MonteCarloResult; scenario: Scenario }) {
  const t = useT();
  const f = useFormat();
  const [metric, setMetric] = useState<"wip" | "waiting" | "throughput_per_hour" | "wait_sec">("wip");
  const [dist, setDist] = useState<"lead" | "wait">("lead");
  const duration = metric === "wait_sec";
  // In the unit that is shown, so that the ticks are round.
  const shown = (list: number[]) => (duration ? list.map(f.durValue) : list);
  const band: Band = { p10: shown(r.series[metric].p10), p50: shown(r.series[metric].p50), p90: shown(r.series[metric].p90) };
  const format = (v: number) => (duration ? f.dur(v * f.unitSec) : metric === "throughput_per_hour" ? `${f.num(v)}/h` : f.num(v));
  const h = dist === "lead" ? r.lead_histogram : r.wait_histogram;
  const marks = useMemo(() => {
    const out = [];
    const mean = r.kpis[`${dist}_mean`]?.mean;
    const p95 = r.kpis[`${dist}_p95`]?.mean;
    if (mean !== undefined) out.push({ label: t("chart.mean"), value: mean });
    if (p95 !== undefined) out.push({ label: "P95", value: p95 });
    if (dist === "lead" && r.sla_target_sec) out.push({ label: "SLA", value: r.sla_target_sec });
    return out;
  }, [r, dist, t]);
  return (
    <>
      <p className="run-info">
        {t("mc.info", {
          n: r.config.replications,
          days: f.plain(r.config.horizon_sec / 86400, 2),
          events: f.int(r.events),
          sec: f.num(r.elapsed_ms / 1000, 2),
          mem: f.bytes(r.engine_bytes),
        })}
        {r.warmup && ` · ${t(r.warmup.settles ? "mc.auto_warmup" : "mc.no_warmup", { h: f.plain(r.config.warmup_sec / 3600, 1) })}`}
        {r.precision?.met && ` · ${t("mc.precision_met", { v: f.pct(r.precision.reached_pct) })}`}
        {scenario.result_stale && <em className="note warn">{t("mc.stale")}</em>}
      </p>
      <Summary result={r} scenario={scenario} />
      <div className="kpis">
        {CARDS.map((k) => (
          <KpiCard key={k} name={k} value={r.kpis[k]} />
        ))}
      </div>
      <div className="cards">
        <ChartCard
          title={t(dist === "lead" ? "mc.lead_title" : "mc.wait_title")}
          subtitle={t("mc.hist_text", { n: f.int(h.count) })}
          controls={
            <Segmented
              value={dist}
              options={[
                { value: "lead", label: t("kpi.lead") },
                { value: "wait", label: t("kpi.wait") },
              ]}
              onChange={setDist}
            />
          }
          table={() => ({
            head: [`${t(`kpi.${dist}`)} ≤ (${f.unit})`, t("chart.share"), t("chart.cumulative")],
            rows: h.density.map((d, i) => [f.plain(f.durValue((i + 1) * h.bin_width), 2), f.pct(d * 100, 2), f.pct(h.cdf[i] * 100, 2)]),
          })}
        >
          <HistogramChart data={h} marks={marks} label={t(`kpi.${dist}`)} />
        </ChartCard>
        <ChartCard
          title={t("mc.series_title")}
          subtitle={t("mc.series_text")}
          legend={[
            { label: t("chart.median"), color: SERIES[0] },
            { label: "P10–P90", color: "color-mix(in srgb, var(--s1) 30%, transparent)", shape: "box" },
          ]}
          controls={
            <Select
              label={t("mc.series_title")}
              value={metric}
              options={[
                { value: "wip", label: "WIP" },
                { value: "waiting", label: t("telemetry.waiting") },
                { value: "throughput_per_hour", label: t("kpi.throughput") },
                { value: "wait_sec", label: t("kpi.wait") },
              ]}
              onChange={setMetric}
            />
          }
          table={() => ({
            head: [t("chart.time_hours"), "P10", t("chart.median"), "P90"],
            rows: band.p50.map((v, i) => [f.plain(((i + 1) * r.series.bucket_sec) / 3600, 1), format(band.p10[i]), format(v), format(band.p90[i])]),
          })}
        >
          <BandChart band={band} bucketSec={r.series.bucket_sec} warmupSec={r.config.warmup_sec} format={format} axis={f.axis} label={t("mc.series_title")} />
        </ChartCard>
      </div>
      <Bottlenecks result={r} scenario={scenario} />
      <div className="cards">
        {r.week && <WeekWaits week={r.week} />}
        {!!r.series.nodes?.length && <BlocksOverTime result={r} scenario={scenario} />}
        {(r.periods?.length ?? 0) > 1 && <Periods periods={r.periods!} />}
      </div>
      <section className="card">
        <header>
          <h3>{t("mc.all_kpis")}</h3>
        </header>
        <div className="table-scroll">
          <table className="data">
            <thead>
              <tr>
                {["mc.indicator", "chart.mean", "mc.ci_low", "mc.ci_high", "dist.p.std_dev", "mc.min", "mc.max"].map((k) => (
                  <th key={k}>{t(k as "mc.min")}</th>
                ))}
              </tr>
            </thead>
            <tbody>
              {ALL.map((k) => {
                const e = r.kpis[k];
                return (
                  e && (
                    <tr key={k}>
                      <td>
                        <Explain text={kpiHelp(k, t)}>{t(`kpi.${k}`)}</Explain>
                      </td>
                      {[e.mean, e.ci_low, e.ci_high, e.std_dev, e.min, e.max].map((v, i) => (
                        <td key={i}>{kpiText(k, v, f)}</td>
                      ))}
                    </tr>
                  )
                );
              })}
            </tbody>
          </table>
        </div>
      </section>
    </>
  );
}

/** Reasons to be careful with the figures of a run. */
export function RunNotices({ result: r, title }: { result: MonteCarloResult; title?: string }) {
  const t = useT();
  const f = useFormat();
  const scenario = useApp((s) => s.project?.scenarios.find((x) => x.id === r.scenario_id));
  if (!r.warnings.length) return null;
  const name = (id?: string) => scenario?.nodes.find((n) => n.id === id)?.name ?? id ?? "";
  const text = (w: RunWarning) => {
    switch (w.code) {
      case "deadlock":
        return t("warning.deadlock", {
          n: w.value,
          total: r.config.replications,
          time: f.dur(r.deadlock?.first_sec),
          nodes: r.deadlock?.nodes.map(name).join(", ") ?? "",
        });
      case "unstable":
        return t("mc.unstable", { n: w.value });
      case "sustained_growth":
        return t("warning.growth", { name: name(w.node_id), n: f.num(w.value) });
      case "unfinished":
        return t("warning.unfinished", {
          n: f.num(w.value),
          mean: f.dur(r.kpis.unfinished_age_mean?.mean),
          max: f.dur(r.kpis.unfinished_age_max?.max),
          lead: f.dur(r.kpis.lead_mean?.mean),
        });
      case "not_settled":
        return t("warning.not_settled");
      case "imprecise":
        return t("warning.imprecise", { v: f.pct(r.precision?.reached_pct), n: r.config.replications });
    }
  };
  return (
    <div className="notices" role="status">
      {title && <strong>{title}</strong>}
      {r.warnings.map((w, i) => (
        <p key={i} className={cx("note", ["unfinished", "not_settled", "imprecise"].includes(w.code) ? "warn" : "bad")}>
          {text(w)}
        </p>
      ))}
    </div>
  );
}

function KpiCard({ name, value }: { name: KpiName; value?: Estimate }) {
  const t = useT();
  const f = useFormat();
  return (
    <div className={cx("kpi", !value && "none")}>
      <span>
        <Explain text={kpiHelp(name, t)}>{t(`kpi.${name}`)}</Explain>
      </span>
      <b>{kpiText(name, value?.mean, f)}</b>
      <small>{value && value.n > 1 ? `${t("mc.ci")} ${between(kpiText(name, value.ci_low, f), kpiText(name, value.ci_high, f))}` : t(value ? "mc.no_ci" : "mc.not_applicable")}</small>
    </div>
  );
}

const LEVEL_ICON = { healthy: "check", pressure: "warning", bottleneck: "error" } as const;

function Bottlenecks({ result, scenario }: { result: MonteCarloResult; scenario: Scenario }) {
  const t = useT();
  const f = useFormat();
  const name = (id?: string) => scenario.nodes.find((n) => n.id === id)?.name ?? id ?? "";
  const explain = (b: Bottleneck) => (b.cause && b.level !== "healthy" ? t(`cause.${b.cause}`) + (b.related_node ? ` (${name(b.related_node)})` : "") : "–");
  const rows = result.bottlenecks.filter((b) => scenario.nodes.some((n) => n.id === b.node_id));
  return (
    <section className="card">
      <header>
        <div>
          <h3>{t("bottleneck.title")}</h3>
          <p>{t("bottleneck.text")}</p>
        </div>
      </header>
      <div className="table-scroll">
        <table className="data bottlenecks">
          <thead>
            <tr>
              <th>{t("bottleneck.station")}</th>
              <th>
                <Explain text={t("help.score")}>{t("bottleneck.score")}</Explain>
              </th>
              <th>{t("bottleneck.level")}</th>
              <th>
                <Explain text={t("help.utilization")}>ρ</Explain>
              </th>
              <th>
                <Explain text={t("help.growth")}>{t("bottleneck.growth")}</Explain>
              </th>
              <th>
                <Explain text={t("help.wait_share")}>{t("bottleneck.wait_share")}</Explain>
              </th>
              <th>
                <Explain text={t("help.blocking")}>{t("bottleneck.blocking")}</Explain>
              </th>
              <th>{t("bottleneck.cause")}</th>
              <th />
            </tr>
          </thead>
          <tbody>
            {rows.map((b) => (
              <tr key={b.node_id}>
                <td>
                  <button
                    type="button"
                    className="link-row"
                    onClick={() => {
                      select({ nodes: [b.node_id], edges: [] });
                      setView("studio");
                    }}
                  >
                    {name(b.node_id)}
                  </button>
                </td>
                <td>
                  <span className="score">
                    <i className={b.level} style={{ width: `${b.score * 0.6}px` }} />
                    {f.num(b.score, 0)}
                  </span>
                </td>
                <td>
                  <span className={cx("level", b.level)}>
                    <Icon name={LEVEL_ICON[b.level]} size={13} />
                    {t(`level.${b.level}`)}
                  </span>
                </td>
                <td>{f.num(b.rho, 2)}</td>
                <td>{f.num(b.queue_growth_per_hour, 2)}/h</td>
                <td>{f.pct(b.wait_share * 100)}</td>
                <td>{f.num(b.blocking_upstream, 2)}</td>
                <td>{explain(b)}</td>
                <td>
                  <Button
                    icon="clone"
                    small
                    title={t("action.clone_plus_one")}
                    kind={b.level === "healthy" ? "plain" : "primary"}
                    onClick={async () => {
                      const id = await clonePlusOne(scenario, b.node_id, t("bottleneck.variant", { name: name(b.node_id) }));
                      if (id) void runMonteCarlo(id, result.config);
                    }}
                  >
                    {t("action.clone_plus_one")}
                  </Button>
                </td>
              </tr>
            ))}
          </tbody>
        </table>
      </div>
    </section>
  );
}
