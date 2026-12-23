import { useFormat } from "../lib/format";
import { useT } from "../lib/i18n";
import { useHud } from "../lib/live";
import { select, setView, updateSettings, useApp, useScenario } from "../lib/store";
import type { TimeUnit } from "../lib/types";
import { Explain, kpiHelp } from "../ui/Explain";
import { Icon } from "../ui/icons";
import { issueText } from "../studio/Studio";

export function StatusBar() {
  const t = useT();
  const f = useFormat();
  const view = useApp((s) => s.view);
  const scenario = useScenario();
  const settings = useApp((s) => s.project?.settings);
  const issues = useApp((s) => s.issues);
  const kpis = useHud((s) => s.kpis);
  const errors = issues.filter((i) => i.severity === "error").length;
  const first = issues.find((i) => i.severity === "error") ?? issues[0];
  return (
    <footer className="status-bar">
      <span>{t(`view.${view}`)}</span>
      <span>{t("status.counts", { nodes: scenario?.nodes.length ?? 0, edges: scenario?.edges.length ?? 0 })}</span>
      <button
        type="button"
        title={issues.map((i) => issueText(i, scenario, t)).join("\n") || undefined}
        onClick={() => {
          if (!first) return;
          setView("studio");
          select({ nodes: first.node_id ? [first.node_id] : [], edges: first.edge_id ? [first.edge_id] : [] });
        }}
      >
        <Icon name={errors ? "error" : issues.length ? "warning" : "check"} size={13} />
        {errors ? t("status.errors", { n: errors }) : issues.length ? t("status.warnings", { n: issues.length }) : t("status.valid")}
      </button>
      <span title={t("status.seed_hint")}>
        {t("run.seed")} <b>{settings?.run.seed}</b>
      </span>
      <span className="spacer" />
      <span>
        <Explain text={kpiHelp("wip_mean", t)}>WIP</Explain> <b>{f.int(kpis?.wip)}</b>
      </span>
      <span>
        <Explain text={kpiHelp("throughput_per_hour", t)}>{t("kpi.throughput")}</Explain> <b>{f.num(kpis?.throughput_per_hour)}/h</b>
      </span>
      <span>
        <Explain text={kpiHelp("wait_p95", t)}>{t("kpi.wait_p95")}</Explain> <b>{f.dur(kpis?.wait_p95)}</b>
      </span>
      <span title={t("status.memory_hint")}>
        {t("status.memory")} <b>{kpis ? f.bytes(kpis.engine_bytes) : "–"}</b>
      </span>
      {settings && (
        <select aria-label={t("settings.time_unit")} title={t("settings.time_unit")} value={settings.time_unit} onChange={(e) => updateSettings({ time_unit: e.target.value as TimeUnit })}>
          {(["seconds", "minutes", "hours", "days"] as const).map((u) => (
            <option key={u} value={u}>
              {t(`unit.${u}`)}
            </option>
          ))}
        </select>
      )}
    </footer>
  );
}
