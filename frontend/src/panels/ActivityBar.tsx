import { useT } from "../lib/i18n";
import { setView, useApp, type View } from "../lib/store";
import { cx } from "../ui/controls";
import { Icon } from "../ui/icons";

const TOP: View[] = ["studio", "monte_carlo", "compare", "optimize", "analysis", "resources"];

export function ActivityBar() {
  const t = useT();
  const view = useApp((s) => s.view);
  const job = useApp((s) => s.job?.kind);
  const item = (v: View) => (
    <button
      key={v}
      type="button"
      className={cx(view === v && "active")}
      title={t(`view.${v}`)}
      aria-label={t(`view.${v}`)}
      aria-current={view === v ? "page" : undefined}
      onClick={() => setView(v)}
    >
      <Icon name={v} size={20} />
      {(job === v || (v === "analysis" && (job === "sensitivity" || job === "sizing"))) && <i className="busy" />}
    </button>
  );
  return (
    <nav className="activity-bar">
      {TOP.map(item)}
      <span className="spacer" />
      {item("settings")}
    </nav>
  );
}
