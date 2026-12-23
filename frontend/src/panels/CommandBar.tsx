import { useEffect, useState } from "react";
import { clockText } from "../lib/format";
import { useT } from "../lib/i18n";
import { useHud } from "../lib/live";
import { cloneScenario, liveControl, openProject, saveProject, selectScenario, setView, undoMcp, useApp, useScenario } from "../lib/store";
import { Button, cx, Select } from "../ui/controls";
import { Icon, Logo } from "../ui/icons";

const SPEEDS = [1, 5, 20, 100, 0];

export function CommandBar() {
  const t = useT();
  const project = useApp((s) => s.project);
  const path = useApp((s) => s.path);
  const dirty = useApp((s) => s.status.dirty);
  const scenario = useScenario();
  const file = path?.split(/[\\/]/).pop() ?? project?.meta.name ?? "";
  return (
    <header className="command-bar">
      <div className="bar-group">
        <span className="brand">
          <Logo />
          FlowAxis
        </span>
        <span className="file" title={path ?? t("file.unsaved")}>
          {file}
          {dirty && <i className="dirty" title={t("file.modified")} />}
        </span>
        <Button icon="open" kind="ghost" title={`${t("action.open")} (Ctrl+O)`} onClick={() => openProject()} />
        <Button icon="save" kind="ghost" title={`${t("action.save")} (Ctrl+S)`} onClick={() => void saveProject()} />
        <Button icon="save_as" kind="ghost" title={`${t("action.save_as")} (Ctrl+Shift+S)`} onClick={() => void saveProject(true)} />
        <span className="divider" />
        {project && scenario && (
          <>
            {scenario.locked && (
              <span className="lock" title={t("scenario.locked")}>
                <Icon name="lock" size={13} />
              </span>
            )}
            <Select
              label={t("scenario.active")}
              value={scenario.id}
              options={project.scenarios.map((s) => ({ value: s.id, label: s.name }))}
              onChange={(id) => void selectScenario(id)}
            />
            <Button className="clone-ab" icon="clone" kind="ghost" title={t("scenario.clone_hint")} onClick={() => void cloneScenario(scenario.id)}>
              {t("scenario.clone_ab")}
            </Button>
          </>
        )}
      </div>
      <LiveControls />
      <div className="bar-group end">
        <McpPill />
        <Button icon="settings" kind="ghost" title={t("view.settings")} onClick={() => setView("settings")} />
      </div>
    </header>
  );
}

function LiveControls() {
  const t = useT();
  const { playing, speed, ready } = useHud((s) => s);
  const toggle = () => liveControl(playing ? "pause" : "play");
  return (
    <div className="bar-group live">
      <Button icon={playing ? "pause" : "play"} kind="primary" disabled={!ready} onClick={toggle}>
        {t(playing ? "live.pause" : "live.play")}
      </Button>
      <Button icon="step" kind="ghost" title={t("live.step")} disabled={!ready} onClick={() => liveControl("step")} />
      <Button icon="reset" kind="ghost" title={t("live.reset")} disabled={!ready} onClick={() => liveControl("reset")} />
      <div className="segmented" role="radiogroup" aria-label={t("live.speed")}>
        {SPEEDS.map((s) => (
          <button
            key={s}
            type="button"
            role="radio"
            aria-checked={speed === s}
            className={cx(speed === s && "active")}
            onClick={() => liveControl({ speed: s })}
            title={s === 0 ? t("live.max_hint") : t("live.speed_hint", { n: s })}
          >
            {s === 0 ? "Max" : `x${s}`}
          </button>
        ))}
      </div>
      <Clock />
    </div>
  );
}

function Clock() {
  const t = useT();
  const time = useHud((s) => s.time);
  const warm = useHud((s) => s.warm);
  const ready = useHud((s) => s.ready);
  const lang = useApp((s) => s.prefs.lang);
  const settings = useApp((s) => s.project?.settings);
  if (!settings) return null;
  const left = settings.run.warmup_sec > 0 ? Math.min(1, time / settings.run.warmup_sec) : 1;
  return (
    <span className="clock" title={ready && !warm ? t("live.warmup_hint") : undefined}>
      <time>{clockText(time, settings.calendar, lang)}</time>
      {ready && !warm && <em>{t("live.warmup", { n: Math.floor(left * 100) })}</em>}
    </span>
  );
}

function McpPill() {
  const t = useT();
  const mcp = useApp((s) => s.mcp);
  const pulse = useApp((s) => s.mcpPulse);
  const undo = useApp((s) => s.status.mcp_undo);
  const [active, setActive] = useState(false);
  useEffect(() => {
    if (!pulse) return;
    setActive(true);
    const id = setTimeout(() => setActive(false), 1600);
    return () => clearTimeout(id);
  }, [pulse]);
  const state = mcp.error ? "error" : mcp.running ? "on" : "off";
  return (
    <>
      {undo > 0 && (
        <Button icon="undo" kind="mcp" title={t("mcp.undo_hint", { n: undo })} onClick={() => void undoMcp()}>
          {t("mcp.undo")}
        </Button>
      )}
      <button type="button" className={cx("mcp-pill", state, active && "pulse")} title={mcp.error ?? t("mcp.pill_hint")} onClick={() => setView("settings")}>
        <i />
        MCP :{mcp.port}
        <span>{t(`mcp.${state}`)}</span>
      </button>
    </>
  );
}
