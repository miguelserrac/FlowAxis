import { useEffect, useState } from "react";
import { dateOf, useFormat } from "../lib/format";
import { useT } from "../lib/i18n";
import { ipc } from "../lib/ipc";
import { setPreferences, toast, updateSettings, useApp } from "../lib/store";
import type { HistoryEntry, Preferences, TimeUnit } from "../lib/types";
import { YearSettings } from "./YearSettings";
import { Button, cx, Field, NumberInput, Segmented, Select, Toggle } from "../ui/controls";

const ACCENTS: Preferences["accent"][] = ["steel", "forest", "crimson", "graphite"];

export function SettingsView() {
  const t = useT();
  const prefs = useApp((s) => s.prefs);
  const cores = useApp((s) => s.cores);
  const version = useApp((s) => s.version);
  const project = useApp((s) => s.project);
  const set = (p: Partial<Preferences>) => void setPreferences(p);
  const cal = project?.settings.calendar;
  const first = dateOf(cal?.start_date);
  const weekday = first === null ? null : (new Date(first).getUTCDay() + 6) % 7;
  return (
    <div className="view">
      <div className="view-scroll settings">
        <section className="card">
          <header>
            <h3>{t("settings.appearance")}</h3>
          </header>
          <div className="settings-grid">
            <Field label={t("settings.language")}>
              <Segmented
                value={prefs.lang}
                options={[
                  { value: "es", label: "Español" },
                  { value: "en", label: "English" },
                ]}
                onChange={(lang) => set({ lang, number_format: lang })}
              />
            </Field>
            <Field label={t("settings.theme")}>
              <Segmented
                value={prefs.theme}
                options={[
                  { value: "dark", label: t("settings.dark") },
                  { value: "light", label: t("settings.light") },
                ]}
                onChange={(theme) => set({ theme })}
              />
            </Field>
            <div className="field">
              <span className="field-label">{t("settings.accent")}</span>
              <div className="accents" role="radiogroup" aria-label={t("settings.accent")}>
                {ACCENTS.map((a) => (
                  <button key={a} type="button" role="radio" aria-checked={prefs.accent === a} data-swatch={a} className={cx(prefs.accent === a && "active")} onClick={() => set({ accent: a })}>
                    <i />
                    {t(`accent.${a}`)}
                  </button>
                ))}
              </div>
            </div>
            <Field label={t("settings.startup")}>
              <Segmented
                value={prefs.startup}
                options={[
                  { value: "home", label: t("settings.startup_home") },
                  { value: "last", label: t("settings.startup_last") },
                ]}
                onChange={(startup) => set({ startup })}
              />
            </Field>
            <Field label={t("settings.numbers")}>
              <Segmented
                value={prefs.number_format}
                options={[
                  { value: "es", label: "1.234,5" },
                  { value: "en", label: "1,234.5" },
                ]}
                onChange={(number_format) => set({ number_format })}
              />
            </Field>
            <Field label={t("settings.decimals")}>
              <NumberInput integer min={0} max={4} value={prefs.decimals} onChange={(decimals) => set({ decimals })} />
            </Field>
            <Field label={t("settings.threads")} hint={t("run.threads_hint", { n: cores })}>
              <NumberInput integer min={0} max={cores} value={prefs.max_threads || undefined} placeholder={t("run.auto")} onClear={() => set({ max_threads: 0 })} onChange={(max_threads) => set({ max_threads })} />
            </Field>
          </div>
        </section>
        {project && cal && (
          <section className="card">
            <header>
              <div>
                <h3>{t("settings.project")}</h3>
                <p>{t("settings.project_text")}</p>
              </div>
            </header>
            <div className="settings-grid">
              <Field label={t("settings.currency")}>
                <Select
                  value={project.settings.currency}
                  options={[...new Set(["€", "$", "£", "MX$", "S/", "¥", "CHF", "", project.settings.currency])].map((c) => ({ value: c, label: c || t("settings.no_currency") }))}
                  onChange={(currency) => updateSettings({ currency })}
                />
              </Field>
              <Field label={t("settings.time_unit")}>
                <Select value={project.settings.time_unit} options={(["seconds", "minutes", "hours", "days"] as TimeUnit[]).map((u) => ({ value: u, label: t(`unit.${u}`) }))} onChange={(time_unit) => updateSettings({ time_unit })} />
              </Field>
              <Field label={t("settings.start_day")}>
                <Select
                  value={String(weekday ?? cal.start_day)}
                  disabled={!cal.enabled || cal.start_date !== undefined}
                  options={[0, 1, 2, 3, 4, 5, 6].map((d) => ({ value: String(d), label: t(`day.${d}` as "day.0") }))}
                  onChange={(d) => updateSettings({ calendar: { ...cal, start_day: Number(d) } })}
                />
              </Field>
              <Field label={t("settings.start_hour")}>
                <NumberInput min={0} max={23.75} step={1} disabled={!cal.enabled} value={cal.start_hour} unit="h" onChange={(start_hour) => updateSettings({ calendar: { ...cal, start_hour } })} />
              </Field>
              <Toggle checked={cal.enabled} label={t("settings.calendar")} hint={t("settings.calendar_hint")} onChange={(enabled) => updateSettings({ calendar: { ...cal, enabled } })} />
            </div>
            {cal.enabled && <YearSettings calendar={cal} />}
          </section>
        )}
        <McpSection />
        <HistorySection />
        <p className="about">FlowAxis {version} · Axis Suite · © Miguel Serra Cortés · MIT</p>
      </div>
    </div>
  );
}

function McpSection() {
  const t = useT();
  const prefs = useApp((s) => s.prefs);
  const mcp = useApp((s) => s.mcp);
  const state = mcp.error ? "error" : mcp.running ? "on" : "off";
  const url = `http://127.0.0.1:${mcp.port}/mcp`;
  const configs = {
    http: JSON.stringify({ mcpServers: { flowaxis: { type: "http", url } } }, null, 2),
    stdio: JSON.stringify({ mcpServers: { flowaxis: { command: mcp.executable, args: ["--mcp-bridge"] } } }, null, 2),
  };
  const [shown, setShown] = useState<"http" | "stdio">("http");
  const copy = async () => {
    try {
      await navigator.clipboard.writeText(configs[shown]);
      toast(t("toast.copied"));
    } catch {
      toast(t("toast.copy_failed"), "error");
    }
  };
  return (
    <section className="card">
      <header>
        <div>
          <h3>{t("mcp.title")}</h3>
          <p>{t("mcp.text")}</p>
        </div>
        <span className={cx("mcp-pill", state)}>
          <i />
          {t(`mcp.${state}`)}
        </span>
      </header>
      <div className="settings-grid">
        <Toggle checked={prefs.mcp_enabled} label={t("mcp.enable")} onChange={(mcp_enabled) => void setPreferences({ mcp_enabled })} />
        <Field label={t("mcp.port")}>
          <NumberInput integer min={1024} max={65535} value={prefs.mcp_port} onChange={(mcp_port) => void setPreferences({ mcp_port })} />
        </Field>
        <Field label={t("mcp.address")}>
          <code className="address">{url}</code>
        </Field>
      </div>
      {mcp.error && <p className="note bad padded">{mcp.error}</p>}
      <div className="config-copy">
        <div className="row">
          <Segmented
            value={shown}
            label={t("mcp.transport")}
            options={[
              { value: "http", label: "Streamable HTTP" },
              { value: "stdio", label: "stdio (--mcp-bridge)" },
            ]}
            onChange={setShown}
          />
          <Button icon="copy" onClick={() => void copy()}>
            {t("mcp.copy")}
          </Button>
        </div>
        <pre>{configs[shown]}</pre>
        <p className="note">{t(shown === "http" ? "mcp.http_note" : "mcp.stdio_note")}</p>
      </div>
    </section>
  );
}

function HistorySection() {
  const t = useT();
  const f = useFormat();
  const lang = useApp((s) => s.prefs.lang);
  const [rows, setRows] = useState<HistoryEntry[]>([]);
  useEffect(() => {
    ipc.history().then(setRows, () => setRows([]));
  }, []);
  return (
    <section className="card">
      <header>
        <div>
          <h3>{t("history.title")}</h3>
          <p>{t("history.text")}</p>
        </div>
        <Button
          icon="trash"
          disabled={!rows.length}
          onClick={() => {
            void ipc.clearHistory().then(() => setRows([]));
          }}
        >
          {t("history.clear")}
        </Button>
      </header>
      {rows.length === 0 ? (
        <p className="note padded">{t("history.empty")}</p>
      ) : (
        <div className="table-scroll">
          <table className="data">
            <thead>
              <tr>
                {["history.date", "settings.project", "run.scenario", "run.replications", "run.seed", "kpi.throughput", "kpi.wait_p95", "kpi.sla_pct", "kpi.total_cost_per_hour"].map((k) => (
                  <th key={k}>{t(k as "history.date")}</th>
                ))}
              </tr>
            </thead>
            <tbody>
              {rows.map((h, i) => (
                <tr key={i}>
                  <td>{new Date(h.at * 1000).toLocaleString(lang === "es" ? "es-ES" : "en-US", { dateStyle: "short", timeStyle: "short" })}</td>
                  <td>{h.project}</td>
                  <td>{h.scenario}</td>
                  <td>{h.replications}</td>
                  <td>{h.seed}</td>
                  <td>{h.throughput_per_hour === null ? "–" : `${f.num(h.throughput_per_hour)}/h`}</td>
                  <td>{f.dur(h.wait_p95)}</td>
                  <td>{f.pct(h.sla_pct)}</td>
                  <td>{h.total_cost_per_hour === null ? "–" : `${f.money(h.total_cost_per_hour)}/h`}</td>
                </tr>
              ))}
            </tbody>
          </table>
        </div>
      )}
    </section>
  );
}
