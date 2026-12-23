import { useEffect, useState } from "react";
import { CostBars, WaitCurves } from "../charts/charts";
import { ChartCard, SERIES } from "../charts/plot";
import { useFormat } from "../lib/format";
import { useT } from "../lib/i18n";
import { ipc } from "../lib/ipc";
import { runCompare, useApp, useSettings } from "../lib/store";
import type { Comparison, Delta, DiffEntry, KpiName } from "../lib/types";
import { cx, Empty } from "../ui/controls";
import { Explain, kpiHelp } from "../ui/Explain";
import { Icon } from "../ui/icons";
import { kpiText, RunNotices } from "./MonteCarlo";
import { RunConfigBar } from "./RunConfigBar";

const SCORE: KpiName[] = ["throughput_per_hour", "wait_mean", "wait_p95", "lead_mean", "lead_p95", "sla_pct", "abandon_pct", "wip_mean", "efficiency_pct", "operating_cost_per_hour", "total_cost_per_hour", "net_per_hour", "unfinished", "unfinished_age_mean"];

export function Compare() {
  const t = useT();
  const project = useApp((s) => s.project);
  const study = useApp((s) => s.project?.studies.comparison);
  const settings = useSettings();
  const [picked, setPicked] = useState<string[] | null>(null);
  if (!project || !settings) return null;
  const known = new Set(project.scenarios.map((s) => s.id));
  const initial = [project.scenarios[0].id, project.active_scenario !== project.scenarios[0].id ? project.active_scenario : project.scenarios[1]?.id];
  // The order of the project is kept: the first one is the reference.
  const chosen = new Set((picked ?? initial).filter((id): id is string => !!id && known.has(id)));
  const ids = project.scenarios.filter((s) => chosen.has(s.id)).map((s) => s.id);
  const toggle = (id: string) => setPicked(chosen.has(id) ? ids.filter((x) => x !== id) : [...ids, id]);
  const current = study?.result;
  const same = current?.items.map((i) => i.scenario_id).join() === ids.join();
  return (
    <div className="view">
      <RunConfigBar kind="compare" action={t("compare.run")} disabled={ids.length < 2 || ids.length > 8} onRun={() => void runCompare(ids, settings.run)} />
      <div className="picker" role="group" aria-label={t("compare.pick")}>
        <span className="field-label">{t("compare.pick")}</span>
        {project.scenarios.map((s) => (
          <label key={s.id} className={cx("chip", chosen.has(s.id) && "active")}>
            <input type="checkbox" checked={chosen.has(s.id)} onChange={() => toggle(s.id)} />
            {chosen.has(s.id) && <i style={{ background: SERIES[ids.indexOf(s.id)] }} />}
            {s.name}
            {s.id === ids[0] && <em>{t("compare.reference")}</em>}
          </label>
        ))}
      </div>
      <div className="view-scroll">
        {project.scenarios.length < 2 ? (
          <Empty icon="compare" title={t("compare.need_two")}>
            <p>{t("compare.need_two_text")}</p>
          </Empty>
        ) : (
          <>
            {current && study.stale && <p className="note warn">{t("compare.stale")}</p>}
            {current && !same && <p className="note warn">{t("compare.outdated")}</p>}
            {current ? (
              <Results comparison={current} />
            ) : (
              <>
                <Empty icon="compare" title={t("compare.empty")}>
                  <p>{t("compare.empty_text")}</p>
                </Empty>
                {ids.slice(1).map((id) => (
                  <LiveDiff key={id} a={ids[0]} b={id} name={project.scenarios.find((s) => s.id === id)?.name ?? id} />
                ))}
              </>
            )}
          </>
        )}
      </div>
    </div>
  );
}

function Results({ comparison: c }: { comparison: Comparison }) {
  const t = useT();
  const f = useFormat();
  const [base, ...rest] = c.items;
  const parts: KpiName[] = ["operating_cost_per_hour", "holding_cost_per_hour", "penalty_cost_per_hour"];
  const names = c.items.map((i) => i.name);
  const step = Math.max(...c.items.map((i) => i.result.wait_histogram.bin_width)) * 2;
  return (
    <>
      {c.items.map((i) => (
        <RunNotices key={i.scenario_id} result={i.result} title={i.name} />
      ))}
      <section className="card">
        <header>
          <div>
            <h3>{t("compare.score")}</h3>
            <p>{t("compare.score_text", { n: c.config.replications })}</p>
          </div>
        </header>
        <div className="table-scroll">
          <table className="data score-table">
            <thead>
              <tr>
                <th>{t("mc.indicator")}</th>
                {c.items.map((i, k) => (
                  <th key={i.scenario_id}>
                    <span className="series-name">
                      <i style={{ background: SERIES[k] }} />
                      {i.name}
                    </span>
                  </th>
                ))}
              </tr>
            </thead>
            <tbody>
              {SCORE.filter((k) => base.result.kpis[k]).map((k) => (
                <tr key={k}>
                  <td>
                    <Explain text={kpiHelp(k, t)}>{t(`kpi.${k}`)}</Explain>
                  </td>
                  <td>{kpiText(k, base.result.kpis[k]?.mean, f)}</td>
                  {rest.map((i) => (
                    <td key={i.scenario_id}>
                      <span className="cell">
                        {kpiText(k, i.result.kpis[k]?.mean, f)}
                        <DeltaTag kpi={k} delta={i.deltas[k]} />
                      </span>
                    </td>
                  ))}
                </tr>
              ))}
            </tbody>
          </table>
        </div>
      </section>
      <div className="cards">
        <ChartCard
          title={t("compare.waits")}
          subtitle={t("compare.waits_text")}
          legend={names.map((label, k) => ({ label, color: SERIES[k] }))}
          table={() => ({
            head: [`≤ (${f.unit})`, ...names],
            rows: Array.from({ length: 30 }, (_, i) => [
              f.plain(f.durValue((i + 1) * step), 2),
              ...c.items.map((x) => f.pct((x.result.wait_histogram.cdf[Math.min(x.result.wait_histogram.cdf.length - 1, Math.round(((i + 1) * step) / x.result.wait_histogram.bin_width) - 1)] ?? 1) * 100, 1)),
            ]),
          })}
        >
          <WaitCurves items={c.items.map((i) => ({ name: i.name, data: i.result.wait_histogram }))} />
        </ChartCard>
        <ChartCard
          title={t("compare.cost")}
          subtitle={t("compare.cost_text")}
          legend={parts.map((p, k) => ({ label: t(`kpi.${p}`), color: SERIES[k], shape: "box" as const }))}
          table={() => ({
            head: [t("run.scenario"), ...parts.map((p) => t(`kpi.${p}`)), t("kpi.total_cost_per_hour")],
            rows: c.items.map((i) => [i.name, ...[...parts, "total_cost_per_hour" as KpiName].map((p) => kpiText(p, i.result.kpis[p]?.mean ?? 0, f))]),
          })}
        >
          <CostBars parts={parts.map((p) => t(`kpi.${p}`))} items={c.items.map((i) => ({ name: i.name, values: parts.map((p) => i.result.kpis[p]?.mean ?? 0) }))} />
        </ChartCard>
      </div>
      {rest.map((i) => (
        <DiffCard key={i.scenario_id} title={t("compare.changes", { a: base.name, b: i.name })} diff={i.diff} />
      ))}
    </>
  );
}

function DeltaTag({ kpi, delta }: { kpi: KpiName; delta?: Delta }) {
  const t = useT();
  const f = useFormat();
  if (!delta) return null;
  const sign = delta.absolute > 0 ? "+" : "";
  // Percentages change in points; everything else, relative to the reference.
  const text = kpi.endsWith("_pct")
    ? `${sign}${f.num(delta.absolute)} pp`
    : delta.percent !== undefined && Math.abs(delta.percent) < 10000
      ? `${sign}${f.pct(delta.percent)}`
      : `${sign}${kpiText(kpi, delta.absolute, f)}`;
  const tone = !delta.significant || delta.improves === undefined ? "" : delta.improves ? "ok" : "bad";
  const title = `Δ ${kpiText(kpi, delta.absolute, f)} · ${t("mc.ci")} [${kpiText(kpi, delta.ci_low, f)}; ${kpiText(kpi, delta.ci_high, f)}]`;
  return (
    <em className={cx("delta", tone)} title={title}>
      {delta.significant && <Icon name={delta.absolute > 0 ? "up" : "down"} size={11} />}
      {delta.significant ? text : `≈ ${t("compare.no_change")}`}
    </em>
  );
}

function LiveDiff({ a, b, name }: { a: string; b: string; name: string }) {
  const t = useT();
  const project = useApp((s) => s.project);
  const [diff, setDiff] = useState<DiffEntry[] | null>(null);
  useEffect(() => {
    let alive = true;
    ipc.diff(a, b).then(
      (d) => alive && setDiff(d),
      () => alive && setDiff(null),
    );
    return () => {
      alive = false;
    };
  }, [a, b, project]);
  return diff && <DiffCard title={t("compare.changes", { a: project?.scenarios.find((s) => s.id === a)?.name ?? a, b: name })} diff={diff} />;
}

const DIFF_ICON = { added: "plus", removed: "minus", changed: "edit" } as const;

function DiffCard({ title, diff }: { title: string; diff: DiffEntry[] }) {
  const t = useT();
  return (
    <section className="card">
      <header>
        <h3>{title}</h3>
      </header>
      {diff.length === 0 ? (
        <p className="note padded">{t("compare.identical")}</p>
      ) : (
        <DiffList diff={diff} />
      )}
    </section>
  );
}

export function DiffList({ diff }: { diff: DiffEntry[] }) {
  const t = useT();
  return (
    <ul className="diff">
      {diff.map((d, i) => (
        <li key={i} className={d.change}>
          <Icon name={DIFF_ICON[d.change]} size={13} />
          <span className="diff-kind">{t(`diff.${d.change}`)}</span>
          <strong>{d.name}</strong>
          {d.field && <code>{d.field}</code>}
          {(d.before !== undefined || d.after !== undefined) && (
            <span className="diff-values">
              <del>{d.before ?? "–"}</del>
              <Icon name="right" size={11} />
              <ins>{d.after ?? "–"}</ins>
            </span>
          )}
        </li>
      ))}
    </ul>
  );
}
