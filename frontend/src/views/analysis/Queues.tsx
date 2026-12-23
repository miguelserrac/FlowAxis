import { useEffect, useState } from "react";
import { StatesChart } from "../../charts/analysis";
import { ChartCard } from "../../charts/plot";
import { errorText } from "../../lib/errors";
import { useFormat } from "../../lib/format";
import { useT } from "../../lib/i18n";
import { ipc } from "../../lib/ipc";
import { useKept } from "../../lib/kept";
import { runMonteCarlo, useApp, useSettings } from "../../lib/store";
import type { ContrastMetric, QueueModel, QueueReport, QueueRequest, Scenario, TheoryCheck } from "../../lib/types";
import { Button, DurationInput, Field, NumberInput, Select } from "../../ui/controls";
import { Icon } from "../../ui/icons";

const MODELS: QueueModel[] = ["m_mc", "m_mc_k", "erlang_b", "erlang_a", "m_g1"];
const START: QueueRequest = {
  model: "m_mc",
  arrivals_per_hour: 30,
  service_mean_sec: 300,
  service_sd_sec: 300,
  servers: 3,
  capacity: 10,
  patience_mean_sec: 600,
  target_wait_sec: 60,
};

export function Queues({ scenario }: { scenario: Scenario }) {
  const lang = useApp((s) => s.prefs.lang);
  const t = useT();
  const f = useFormat();
  const [r, setR] = useKept<QueueRequest>("queues", START);
  const [out, setOut] = useState<{ report?: QueueReport; error?: string }>({});
  const set = (change: Partial<QueueRequest>) => setR({ ...r, ...change });
  useEffect(() => {
    let alive = true;
    const servers = r.model === "m_g1" ? 1 : r.servers;
    ipc.queue({ ...r, servers, capacity: Math.max(servers, r.capacity) }).then(
      (report) => alive && setOut({ report }),
      (e) => alive && setOut({ error: String(e) }),
    );
    return () => {
      alive = false;
    };
  }, [r]);
  const report = out.report;
  const lossy = r.model === "m_mc_k" || r.model === "erlang_b" || r.model === "erlang_a";
  const servers = r.model === "m_g1" ? 1 : r.servers;
  const figures: [string, string, string?][] = report
    ? [
        [t("calc.utilization"), f.pct(report.utilization * 100), t("calc.utilization_hint")],
        [t("calc.wait_probability"), f.pct(report.wait_probability * 100)],
        [t("calc.wait_mean"), f.dur(report.wait_mean_sec)],
        [t("calc.lead_mean"), f.dur(report.lead_mean_sec)],
        [t("calc.queue_mean"), f.num(report.queue_mean, 2)],
        [t("calc.system_mean"), f.num(report.system_mean, 2)],
        [t("calc.throughput"), `${f.num(report.throughput_per_hour)}/h`],
        ...(lossy ? ([[t(r.model === "erlang_a" ? "calc.abandoned" : "calc.lost"), f.pct(report.lost_pct, 2)]] as [string, string][]) : []),
        ...(report.level_pct !== undefined ? ([[t("calc.level", { wait: f.dur(r.target_wait_sec) }), f.pct(report.level_pct)]] as [string, string][]) : []),
      ]
    : [];
  return (
    <div className="view-scroll optimize">
      <aside className="card">
        <header>
          <h3>{t("calc.title")}</h3>
        </header>
        <div className="aside-form">
          <Field label={t("calc.model")} wide>
            <Select value={r.model} options={MODELS.map((m) => ({ value: m, label: t(`calc.model.${m}`) }))} onChange={(model) => set({ model })} />
          </Field>
          <p className="note">{t(`calc.about.${r.model}`)}</p>
          <div className="grid-2">
            <Field label={t("calc.arrivals")}>
              <NumberInput min={0.0001} unit="/h" value={r.arrivals_per_hour} onChange={(arrivals_per_hour) => set({ arrivals_per_hour })} />
            </Field>
            <Field label={t("calc.service")}>
              <DurationInput min={0.0001} value={r.service_mean_sec} onChange={(service_mean_sec) => set({ service_mean_sec })} />
            </Field>
            {r.model === "m_g1" ? (
              <Field label={t("calc.service_sd")}>
                <DurationInput value={r.service_sd_sec} onChange={(service_sd_sec) => set({ service_sd_sec })} />
              </Field>
            ) : (
              <Field label={t("calc.servers")}>
                <NumberInput integer min={1} max={5000} value={r.servers} onChange={(n) => set({ servers: n, capacity: Math.max(n, r.capacity) })} />
              </Field>
            )}
            {r.model === "m_mc_k" && (
              <Field label={t("calc.capacity")} hint={t("calc.capacity_hint")}>
                <NumberInput integer min={r.servers} max={5000} value={r.capacity} onChange={(capacity) => set({ capacity })} />
              </Field>
            )}
            {r.model === "erlang_a" && (
              <Field label={t("calc.patience")}>
                <DurationInput min={0.0001} value={r.patience_mean_sec} onChange={(patience_mean_sec) => set({ patience_mean_sec })} />
              </Field>
            )}
            {r.model !== "m_g1" && r.model !== "erlang_b" && (
              <>
                <Field label={t("calc.target_wait")}>
                  <DurationInput value={r.target_wait_sec} onChange={(target_wait_sec) => set({ target_wait_sec })} />
                </Field>
                <Field label={t("calc.target_level")} hint={t("calc.target_level_hint")}>
                  <NumberInput
                    min={1}
                    max={99.99}
                    unit="%"
                    placeholder="–"
                    value={r.target_level_pct}
                    onClear={() => {
                      const { target_level_pct: _, ...rest } = r;
                      setR(rest);
                    }}
                    onChange={(target_level_pct) => set({ target_level_pct })}
                  />
                </Field>
              </>
            )}
          </div>
        </div>
      </aside>
      <div className="stack">
        {out.error && <p className="note bad">{errorText(out.error, lang)}</p>}
        {report && (
          <section className="card detail">
            <header>
              <div>
                <h3>{t(`calc.model.${r.model}`)}</h3>
                <p>{t("calc.steady")}</p>
              </div>
            </header>
            {report.stable ? (
              <div className="detail-grid">
                {figures.map(([label, value, hint]) => (
                  <div className="figure" key={label} title={hint}>
                    <span>{label}</span>
                    <b>{value}</b>
                  </div>
                ))}
              </div>
            ) : (
              <p className="note bad padded">{t("calc.unstable", { rho: f.num(report.rho, 2) })}</p>
            )}
            {report.servers_needed !== undefined && r.target_level_pct !== undefined && (
              <div className="apply-row">
                <p className="note">{t("calc.needed", { n: report.servers_needed, level: f.pct(r.target_level_pct), wait: f.dur(r.target_wait_sec) })}</p>
                {report.servers_needed !== r.servers && (
                  <Button small onClick={() => set({ servers: report.servers_needed!, capacity: Math.max(report.servers_needed!, r.capacity) })}>
                    {t("calc.use_needed")}
                  </Button>
                )}
              </div>
            )}
          </section>
        )}
        {report?.stable && report.states.length > 0 && (
          <ChartCard title={t("calc.states")} subtitle={t("calc.states_text")} table={() => ({ head: [t("calc.inside"), t("dist.probability")], rows: report.states.map((p, i) => [i, f.pct(p * 100, 3)]) })}>
            <StatesChart values={report.states} label={t("calc.inside")} mark={{ at: servers, label: t("calc.all_busy") }} />
          </ChartCard>
        )}
        <Contrast scenario={scenario} onUse={(request) => setR({ ...request, target_wait_sec: r.target_wait_sec, ...(r.target_level_pct !== undefined && { target_level_pct: r.target_level_pct }) })} />
      </div>
    </div>
  );
}

const TIMES: ContrastMetric[] = ["wait_mean_sec"];

/** The open model against the formula that describes it, if there is one. */
function Contrast({ scenario, onUse }: { scenario: Scenario; onUse: (r: QueueRequest) => void }) {
  const lang = useApp((s) => s.prefs.lang);
  const t = useT();
  const f = useFormat();
  const settings = useSettings();
  const job = useApp((s) => s.job);
  const revision = useApp((s) => s.project);
  const [check, setCheck] = useState<TheoryCheck | null>(null);
  useEffect(() => {
    let alive = true;
    ipc.checkTheory(scenario.id).then(
      (c) => alive && setCheck(c),
      () => alive && setCheck(null),
    );
    return () => {
      alive = false;
    };
  }, [scenario.id, revision]);
  if (!check || !settings) return null;
  const text = (m: ContrastMetric, v: number) => (TIMES.includes(m) ? f.dur(v, 2) : m === "utilization" ? f.pct(v * 100) : m === "lost_pct" ? f.pct(v, 2) : m === "throughput_per_hour" ? `${f.num(v)}/h` : f.num(v, 2));
  const { found } = check;
  return (
    <section className="card">
      <header>
        <div>
          <h3>{t("contrast.title")}</h3>
          <p>{found ? t("contrast.found", { name: scenario.name, model: t(`calc.model.${found.request.model}`) }) : t("contrast.none", { name: scenario.name })}</p>
        </div>
        {found && (
          <Button icon="clone" onClick={() => onUse(found.request)}>
            {t("contrast.use")}
          </Button>
        )}
      </header>
      {!found && (
        <ul className="reasons">
          {check.obstacles.map((o) => (
            <li key={o}>{t(`obstacle.${o}`)}</li>
          ))}
        </ul>
      )}
      {check.error && <p className="note bad padded">{errorText(check.error, lang)}</p>}
      {check.contrast.length > 0 && (
        <>
          <div className="table-scroll">
            <table className="data">
              <thead>
                <tr>
                  <th>{t("mc.indicator")}</th>
                  <th>{t("contrast.theory")}</th>
                  <th>{t("contrast.simulation")}</th>
                  <th>{t("mc.ci")}</th>
                  <th>{t("contrast.agrees")}</th>
                </tr>
              </thead>
              <tbody>
                {check.contrast.map((c) => (
                  <tr key={c.metric}>
                    <td>{t(`contrast.${c.metric}`)}</td>
                    <td>{text(c.metric, c.theory)}</td>
                    <td>{text(c.metric, c.simulated.mean)}</td>
                    <td>
                      {text(c.metric, c.simulated.ci_low)} – {text(c.metric, c.simulated.ci_high)}
                    </td>
                    <td>
                      <span className={`level ${c.agrees ? "healthy" : "pressure"}`}>
                        <Icon name={c.agrees ? "check" : "warning"} size={13} />
                        {t(c.agrees ? "contrast.yes" : "contrast.no")}
                      </span>
                    </td>
                  </tr>
                ))}
              </tbody>
            </table>
          </div>
          {check.contrast.some((c) => !c.agrees) && <p className="note padded">{t("contrast.why")}</p>}
        </>
      )}
      {found && !check.contrast.length && !check.error && (
        <div className="apply-row">
          <p className="note">{t("contrast.run_first")}</p>
          <Button icon="play" disabled={job !== null} onClick={() => void runMonteCarlo(scenario.id, settings.run)}>
            {t("mc.run")}
          </Button>
        </div>
      )}
    </section>
  );
}
