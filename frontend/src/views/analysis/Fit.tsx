import { useMemo, useState } from "react";
import { FitChart, QQChart } from "../../charts/analysis";
import { ChartCard, SERIES } from "../../charts/plot";
import { parseSamples, timeSlots, withTimes } from "../../lib/analysis";
import { UNIT_SECONDS, useFormat, type Formatter } from "../../lib/format";
import { useT, type Translate } from "../../lib/i18n";
import { ipc } from "../../lib/ipc";
import { useKept } from "../../lib/kept";
import { patchNode } from "../../lib/model";
import { edit, toast, useSettings } from "../../lib/store";
import type { Distribution, FitReport, Scenario, TimeUnit } from "../../lib/types";
import { Button, cx, Empty, Field, Select } from "../../ui/controls";
import { Icon } from "../../ui/icons";

const MIN_SAMPLES = 5;
const MAX_SAMPLES = 100_000;
const ORDER = ["value", "mean", "std_dev", "shape", "scale", "min", "mode", "max"];

export function parametersText(d: Distribution, t: Translate, f: Formatter): string {
  if (d.type === "empirical") return t("fit.points", { n: d.points.length });
  const own = d as unknown as Record<string, number>;
  return ORDER.filter((k) => k in own)
    .map((k) => `${t(`dist.p.${k}` as "dist.p.mean")} ${k === "shape" ? f.num(own[k], 3) : f.dur(own[k], 3)}`)
    .join(" · ");
}

export function Fit({ scenario }: { scenario: Scenario }) {
  const t = useT();
  const f = useFormat();
  const settings = useSettings();
  const [text, setText] = useKept("fit:text", "");
  const [unit, setUnit] = useKept<TimeUnit>("fit:unit", settings?.time_unit ?? "minutes");
  const [report, setReport] = useKept<FitReport | null>("fit:report", null);
  const [picked, setPicked] = useKept("fit:picked", 0);
  const [slot, setSlot] = useKept("fit:slot", "");
  const [busy, setBusy] = useState(false);
  const { values, wrong } = useMemo(() => parseSamples(text), [text]);
  const slots = timeSlots(scenario);
  const target = slots.find((s) => s.id === slot) ?? slots[0];
  const run = async () => {
    setBusy(true);
    try {
      setReport(await ipc.fit(values.map((v) => v * UNIT_SECONDS[unit])));
      setPicked(0);
    } catch (e) {
      toast(String(e), "error");
    } finally {
      setBusy(false);
    }
  };
  const candidate = report?.candidates[picked];
  const chosen = report && (candidate?.distribution ?? report.empirical);
  return (
    <div className="view-scroll optimize">
      <aside className="card">
        <header>
          <h3>{t("fit.title")}</h3>
        </header>
        <div className="aside-form">
          <p className="note">{t("fit.text")}</p>
          <Field label={t("fit.samples")} hint={t("fit.samples_hint")} wide>
            <textarea rows={11} spellCheck={false} value={text} placeholder={t("fit.placeholder")} onChange={(e) => setText(e.target.value)} />
          </Field>
          <Field label={t("fit.unit")}>
            <Select value={unit} options={(["seconds", "minutes", "hours", "days"] as const).map((u) => ({ value: u, label: t(`unit.${u}`) }))} onChange={setUnit} />
          </Field>
          {wrong.length > 0 ? (
            <p className="note bad">{t("fit.wrong", { rows: wrong.slice(0, 8).join(", ") + (wrong.length > 8 ? "…" : "") })}</p>
          ) : (
            <p className={cx("note", values.length > MAX_SAMPLES && "bad")}>{values.length ? t("fit.read", { n: f.int(values.length) }) : t("fit.need", { n: MIN_SAMPLES })}</p>
          )}
          <Button icon="fit_curve" kind="primary" disabled={busy || values.length < MIN_SAMPLES || values.length > MAX_SAMPLES || wrong.length > 0} onClick={() => void run()}>
            {t(busy ? "fit.running" : "fit.run")}
          </Button>
        </div>
      </aside>
      {report && chosen ? (
        <div className="stack">
          {report.notes.map((n) => (
            <p key={n} className="note warn">
              {t(`fit.note.${n}`)}
            </p>
          ))}
          <section className="card">
            <header>
              <div>
                <h3>{t("fit.candidates")}</h3>
                <p>{t("fit.summary", { n: f.int(report.count), mean: f.dur(report.mean, 2), sd: f.dur(report.std_dev, 2), p95: f.dur(report.p95, 2) })}</p>
              </div>
            </header>
            <Candidates report={report} picked={picked} onPick={setPicked} />
            <p className="note padded">{t("fit.tests")}</p>
          </section>
          <div className="cards">
            <ChartCard
              title={t("fit.histogram")}
              legend={[
                { label: t("fit.data"), color: SERIES[0], shape: "box" },
                ...(candidate ? [{ label: t(`dist.${candidate.distribution.type}`), color: SERIES[1] }] : []),
              ]}
              table={() => ({ head: [`${t("dist.p.value")} (${f.unit})`, t("chart.share")], rows: report.bins.map((d, i) => [f.plain(f.durValue(report.bin_start + (i + 1) * report.bin_width), 3), f.pct(d * report.bin_width * 100, 1)]) })}
            >
              <FitChart report={report} candidate={candidate} label={candidate ? t(`dist.${candidate.distribution.type}`) : ""} />
            </ChartCard>
            {candidate && (
              <ChartCard
                title={t("fit.qq")}
                subtitle={t("fit.qq_text")}
                table={() => ({ head: [t("fit.data"), t(`dist.${candidate.distribution.type}`)], rows: report.observed.map((v, i) => [f.dur(v, 3), f.dur(candidate.quantiles[i], 3)]) })}
              >
                <QQChart report={report} candidate={candidate} label={t(`dist.${candidate.distribution.type}`)} />
              </ChartCard>
            )}
          </div>
          <section className="card">
            <header>
              <div>
                <h3>{t("fit.apply_title", { name: t(`dist.${chosen.type}`) })}</h3>
                <p>{parametersText(chosen, t, f)}</p>
              </div>
            </header>
            <div className="apply-row">
              {target ? (
                <>
                  <Select label={t("fit.apply_to")} value={target.id} options={slots.map((s) => ({ value: s.id, label: `${s.node.name} · ${t(`slot.${s.what}`)}` }))} onChange={setSlot} />
                  <Button
                    icon="check"
                    kind="primary"
                    onClick={() => {
                      edit((g) => patchNode(g, target.node.id, (n) => withTimes(n, target.what, chosen)));
                      if (!scenario.locked) toast(t("fit.applied", { name: target.node.name }));
                    }}
                  >
                    {t("fit.apply")}
                  </Button>
                </>
              ) : (
                <p className="note">{t("fit.no_blocks")}</p>
              )}
            </div>
          </section>
        </div>
      ) : (
        <Empty icon="fit_curve" title={t("fit.empty")}>
          <p>{t("fit.empty_text")}</p>
        </Empty>
      )}
    </div>
  );
}

function Candidates({ report, picked, onPick }: { report: FitReport; picked: number; onPick: (i: number) => void }) {
  const t = useT();
  const f = useFormat();
  const p = (v: number) => (v < 0.01 ? `< ${f.num(0.01, 2)}` : f.num(v, 2));
  const row = (i: number, d: Distribution, cells: (string | null)[], ok: boolean, verdict: string) => (
    <tr key={i} className={cx(picked === i && "selected")} onClick={() => onPick(i)}>
      <td>
        <label className="pick">
          <input type="radio" name="fit" checked={picked === i} onChange={() => onPick(i)} />
          <span>
            {t(`dist.${d.type}`)}
            <small>{parametersText(d, t, f)}</small>
          </span>
        </label>
      </td>
      {cells.map((c, k) => (
        <td key={k}>{c ?? "–"}</td>
      ))}
      <td className="left">
        <span className={cx("level", ok ? "healthy" : "bottleneck")}>
          <Icon name={ok ? "check" : "error"} size={13} />
          {verdict}
        </span>
      </td>
    </tr>
  );
  return (
    <div className="table-scroll">
      <table className="data pickable">
        <thead>
          <tr>
            <th>{t("fit.distribution")}</th>
            <th title={t("fit.ks_hint")}>{t("fit.ks_p")}</th>
            <th title={t("fit.ad_hint")}>{t("fit.ad_p")}</th>
            <th title={t("fit.aic_hint")}>AIC</th>
            <th className="left">{t("fit.verdict")}</th>
          </tr>
        </thead>
        <tbody>
          {report.candidates.map((c, i) => row(i, c.distribution, [p(c.ks_p), p(c.ad_p), f.num(c.aic, 1)], c.verdict === "compatible", t(`fit.${c.verdict}`)))}
          {row(report.candidates.length, report.empirical, [null, null, null], true, t("fit.own_data"))}
        </tbody>
      </table>
    </div>
  );
}
