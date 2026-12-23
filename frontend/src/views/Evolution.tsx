import { useEffect, useState } from "react";
import { HeatMap, LineChart } from "../charts/analysis";
import { ChartCard, SERIES, ticks } from "../charts/plot";
import { useFormat } from "../lib/format";
import { useT } from "../lib/i18n";
import { ipc } from "../lib/ipc";
import { useApp } from "../lib/store";
import type { Finding, MonteCarloResult, Period, Scenario } from "../lib/types";
import { reveal } from "../studio/actions";
import { Segmented, Select } from "../ui/controls";
import { Icon } from "../ui/icons";

const DAYS = [0, 1, 2, 3, 4, 5, 6] as const;
const TONE_ICON = { info: "info", good: "check", warn: "warning", bad: "error" } as const;

/** Main conclusions, written by fixed rules from the figures. */
export function Summary({ result, scenario }: { result: MonteCarloResult; scenario: Scenario }) {
  const t = useT();
  const lang = useApp((s) => s.prefs.lang);
  const [list, setList] = useState<Finding[]>([]);
  useEffect(() => {
    let alive = true;
    ipc.summary(scenario.id, lang).then(
      (x) => alive && setList(x ?? []),
      () => alive && setList([]),
    );
    return () => {
      alive = false;
    };
  }, [scenario.id, scenario.name, result, lang]);
  if (!list.length) return null;
  return (
    <section className="card summary" role="status">
      <header>
        <h3>{t("summary.title")}</h3>
      </header>
      <ul>
        {list.map((x, i) => (
          <li key={i} className={x.tone}>
            <Icon name={TONE_ICON[x.tone]} size={14} />
            <span>{x.text}</span>
            {x.node_id && scenario.nodes.some((n) => n.id === x.node_id) && (
              <button type="button" className="link" onClick={() => reveal(x.node_id!)}>
                {t("summary.see")}
              </button>
            )}
          </li>
        ))}
      </ul>
    </section>
  );
}

/** Mean wait by day and hour of arrival. */
export function WeekWaits({ week }: { week: NonNullable<MonteCarloResult["week"]> }) {
  const t = useT();
  const f = useFormat();
  const hour = (d: number, h: number) => `${t(`day.${DAYS[d]}`)} ${h}–${h + 1} h`;
  return (
    <ChartCard
      title={`${t("week.title")} (${f.unit})`}
      subtitle={t("week.text")}
      table={() => ({
        head: ["", ...Array.from({ length: 24 }, (_, h) => `${h} h`)],
        rows: DAYS.map((d) => [t(`day.${d}`), ...Array.from({ length: 24 }, (_, h) => f.num(week.wait_sec[d * 24 + h] === null ? null : f.durValue(week.wait_sec[d * 24 + h]!)))]),
      })}
    >
      <HeatMap
        rows={DAYS.map((d) => t(`day.${d}`))}
        columns={24}
        value={(d, h) => week.wait_sec[d * 24 + h]}
        format={(v) => f.dur(v)}
        title={hour}
        ticks={[0, 3, 6, 9, 12, 15, 18, 21, 24].map((h) => ({ at: h, label: `${h}` }))}
        label={t("kpi.wait_mean")}
        xTitle={t("week.hour")}
        rowHeight={26}
        extra={(d, h) => [{ label: t("week.entities"), value: f.num(week.entities[d * 24 + h]) }]}
      />
    </ChartCard>
  );
}

/** Use and line of every block along the simulation. */
export function BlocksOverTime({ result: r, scenario }: { result: MonteCarloResult; scenario: Scenario }) {
  const t = useT();
  const f = useFormat();
  const [metric, setMetric] = useState<"utilization" | "waiting">("utilization");
  const nodes = (r.series.nodes ?? []).filter((n) => n[metric].length && scenario.nodes.some((x) => x.id === n.node_id) && (metric === "utilization" || n.waiting.some((v) => v > 0)));
  const name = (id: string) => scenario.nodes.find((n) => n.id === id)?.name ?? id;
  const bucket = r.series.bucket_sec;
  const columns = Math.max(0, ...nodes.map((n) => n[metric].length));
  const days = columns * bucket >= 72 * 3600;
  const unit = days ? 86400 : 3600;
  const at = (c: number) => `${f.plain((c * bucket) / unit, 1)}–${f.plain(((c + 1) * bucket) / unit, 1)} ${days ? "d" : "h"}`;
  const format = (v: number) => (metric === "utilization" ? f.pct(v * 100) : f.num(v));
  return (
    <ChartCard
      title={t("blocks.title")}
      subtitle={t(metric === "utilization" ? "blocks.use_text" : "blocks.queue_text")}
      controls={
        <Segmented
          value={metric}
          options={[
            { value: "utilization", label: t("blocks.use") },
            { value: "waiting", label: t("blocks.queue") },
          ]}
          onChange={setMetric}
        />
      }
      table={() => ({ head: [t(days ? "chart.time_days" : "chart.time_hours"), ...nodes.map((n) => name(n.node_id))], rows: Array.from({ length: columns }, (_, c) => [at(c), ...nodes.map((n) => format(n[metric][c]))]) })}
    >
      {nodes.length ? (
        <HeatMap
          rows={nodes.map((n) => name(n.node_id))}
          columns={columns}
          value={(i, c) => nodes[i][metric][c] ?? null}
          format={format}
          max={metric === "utilization" ? 1 : undefined}
          title={(i, c) => `${name(nodes[i].node_id)} · ${at(c)}`}
          ticks={ticks(0, (columns * bucket) / unit, 7).map((v) => ({ at: (v * unit) / bucket, label: f.plain(v, 1) }))}
          label={t(metric === "utilization" ? "blocks.use" : "blocks.queue")}
          xTitle={t(days ? "chart.time_days" : "chart.time_hours")}
          rowHeight={24}
        />
      ) : (
        <p className="note">{t("blocks.no_queue")}</p>
      )}
    </ChartCard>
  );
}

type PeriodMetric = "arrivals" | "completed" | "wait_mean" | "lead_mean";
export function Periods({ periods }: { periods: Period[] }) {
  const t = useT();
  const f = useFormat();
  const lang = useApp((s) => s.prefs.lang);
  const [metric, setMetric] = useState<PeriodMetric>("wait_mean");
  const time = metric === "wait_mean" || metric === "lead_mean";
  // Months have different lengths, and the first and last may be partial.
  const daily = (p: Period, v: number) => (time ? f.durValue(v) : (v * 86400) / (p.end_sec - p.start_sec));
  const pick = (p: Period, k: "mean" | "ci_low" | "ci_high") => {
    const e = p[metric];
    return e ? daily(p, e[k]) : null;
  };
  const dated = periods.some((p) => p.month);
  const name = (p: Period, i: number, long: boolean) => {
    if (!p.month) return long ? t("periods.weeks", { a: i * 4 + 1, b: i * 4 + 4 }) : `${i * 4 + 1}–${i * 4 + 4}`;
    const [y, m] = p.month.split("-").map(Number);
    return new Date(Date.UTC(y, m - 1, 1)).toLocaleDateString(lang === "es" ? "es-ES" : "en-GB", { month: long ? "long" : "short", year: long ? "numeric" : periods.length > 12 ? "2-digit" : undefined, timeZone: "UTC" });
  };
  const format = (v: number) => (time ? f.dur(v * f.unitSec) : f.num(v));
  const label = t(`periods.${metric}`);
  const every = Math.ceil(periods.length / 12);
  return (
    <ChartCard
      title={t(dated ? "periods.title" : "periods.title_weeks")}
      subtitle={t("periods.text")}
      controls={<Select label={t("mc.indicator")} value={metric} options={(["wait_mean", "lead_mean", "arrivals", "completed"] as const).map((m) => ({ value: m, label: t(`periods.${m}`) }))} onChange={setMetric} />}
      table={() => ({
        head: [t("periods.period"), label, t("mc.ci_low"), t("mc.ci_high")],
        rows: periods.map((p, i) => [name(p, i, true), ...(["mean", "ci_low", "ci_high"] as const).map((k) => (pick(p, k) === null ? "–" : format(pick(p, k)!)))]),
      })}
    >
      <LineChart
        x={periods.map((_, i) => i)}
        series={[{ name: label, color: SERIES[0], y: periods.map((p) => pick(p, "mean")), low: periods.map((p) => pick(p, "ci_low")), high: periods.map((p) => pick(p, "ci_high")) }]}
        format={format}
        axis={f.axis}
        title={(i) => name(periods[i], i, true)}
        label={label}
        xTicks={periods.flatMap((p, i) => (i % every === 0 ? [{ at: i, label: name(p, i, false) }] : []))}
        xTitle={dated ? undefined : t("periods.weeks_axis")}
        dots
      />
    </ChartCard>
  );
}
