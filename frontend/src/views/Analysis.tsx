import { useT } from "../lib/i18n";
import { openAnalysis, useApp, useScenario, type AnalysisTab } from "../lib/store";
import { cx } from "../ui/controls";
import { Icon, type IconName } from "../ui/icons";
import { Fit } from "./analysis/Fit";
import { Queues } from "./analysis/Queues";
import { Sensitivity } from "./analysis/Sensitivity";
import { Shifts } from "./analysis/Shifts";

const TABS: [AnalysisTab, IconName][] = [
  ["sensitivity", "analysis"],
  ["shifts", "resources"],
  ["fit", "fit_curve"],
  ["queues", "queue"],
];

export function Analysis() {
  const t = useT();
  const tab = useApp((s) => s.analysis);
  const scenario = useScenario();
  if (!scenario) return null;
  // Forms belong to a scenario: another one starts from its own blocks.
  const props = { key: scenario.id, scenario };
  return (
    <div className="view">
      <div className="view-tabs" role="tablist" aria-label={t("view.analysis")}>
        {TABS.map(([id, icon]) => (
          <button
            key={id}
            type="button"
            role="tab"
            aria-selected={tab === id}
            tabIndex={tab === id ? 0 : -1}
            className={cx(tab === id && "active")}
            onClick={() => openAnalysis(id)}
            onKeyDown={(e) => {
              const step = e.key === "ArrowRight" ? 1 : e.key === "ArrowLeft" ? -1 : 0;
              if (!step) return;
              const next = (TABS.findIndex((x) => x[0] === id) + step + TABS.length) % TABS.length;
              openAnalysis(TABS[next][0]);
              (e.currentTarget.parentElement?.children[next] as HTMLElement | undefined)?.focus();
            }}
          >
            <Icon name={icon} size={14} />
            {t(`analysis.${id}`)}
          </button>
        ))}
      </div>
      {tab === "sensitivity" && <Sensitivity {...props} />}
      {tab === "shifts" && <Shifts {...props} />}
      {tab === "fit" && <Fit {...props} />}
      {tab === "queues" && <Queues {...props} />}
    </div>
  );
}
