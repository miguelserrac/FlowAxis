import type { ReactNode } from "react";
import { useT } from "../lib/i18n";
import { cancelJob, updateSettings, useApp, useSettings } from "../lib/store";
import type { JobKind, RunConfig } from "../lib/types";
import { Button, Field, NumberInput } from "../ui/controls";

/** Replications, horizon, warm-up, seed and threads, shared by every study. */
export function RunConfigBar({ kind, onRun, children, disabled, action }: { kind: JobKind; onRun: () => void; children?: ReactNode; disabled?: boolean; action: string }) {
  const t = useT();
  const settings = useSettings();
  const cores = useApp((s) => s.cores);
  const job = useApp((s) => s.job);
  if (!settings) return null;
  const { run } = settings;
  const set = (change: Partial<RunConfig>) => updateSettings({ run: { ...run, ...change } });
  const running = job?.kind === kind;
  return (
    <div className="config-bar">
      {children}
      <Field label={t("run.replications")}>
        <NumberInput integer min={kind === "compare" ? 2 : 1} max={10000} value={run.replications} onChange={(replications) => set({ replications })} />
      </Field>
      <Field label={t("run.horizon")}>
        <NumberInput min={0.01} max={3650} value={run.horizon_sec} scale={86400} unit="d" onChange={(horizon_sec) => set({ horizon_sec })} />
      </Field>
      <Field label={t("run.warmup")} hint={t("run.warmup_hint")}>
        <NumberInput min={0} max={3650} value={run.warmup_sec} scale={3600} unit="h" onChange={(warmup_sec) => set({ warmup_sec })} />
      </Field>
      <Field label={t("run.seed")} hint={t("status.seed_hint")}>
        <NumberInput integer min={0} max={Number.MAX_SAFE_INTEGER} value={run.seed} onChange={(seed) => set({ seed })} />
      </Field>
      <Field label={t("run.threads")} hint={t("run.threads_hint", { n: cores })}>
        <NumberInput integer min={0} max={cores} value={run.max_threads || undefined} placeholder={t("run.auto")} onClear={() => set({ max_threads: 0 })} onChange={(max_threads) => set({ max_threads })} />
      </Field>
      <div className="run">
        {running ? (
          <>
            <progress value={job.progress} max={1} />
            <span className="percent">{Math.round(job.progress * 100)} %</span>
            <Button icon="close" onClick={cancelJob}>
              {t("action.cancel")}
            </Button>
          </>
        ) : (
          <Button icon="play" kind="primary" disabled={disabled || job !== null} onClick={onRun}>
            {action}
          </Button>
        )}
      </div>
    </div>
  );
}
