import type { ReactNode } from "react";
import { useT } from "../lib/i18n";
import { cancelJob, updateSettings, useApp, useSettings } from "../lib/store";
import type { JobKind, KpiName, RunConfig } from "../lib/types";
import { Button, cx, Field, NumberInput, Select } from "../ui/controls";

const PRECISION_KPIS: KpiName[] = ["wait_mean", "wait_p95", "lead_mean", "throughput_per_hour", "abandon_pct", "sla_pct", "total_cost_per_hour"];

/** Replications, horizon, warm-up, seed and threads, shared by every study. */
export function RunConfigBar({ kind, onRun, children, disabled, action }: { kind: JobKind; onRun: () => void; children?: ReactNode; disabled?: boolean; action: string }) {
  const t = useT();
  const settings = useSettings();
  const cores = useApp((s) => s.cores);
  const job = useApp((s) => s.job);
  if (!settings) return null;
  const { run } = settings;
  const set = (change: Partial<RunConfig>) => {
    const next = { ...run, ...change };
    if (!next.auto_warmup) delete next.auto_warmup;
    if (!next.precision) delete next.precision;
    updateSettings({ run: next });
  };
  const running = job?.kind === kind;
  // Only these studies can add replications as they go.
  const adaptive = kind === "monte_carlo" || kind === "compare";
  const precision = adaptive ? run.precision : undefined;
  return (
    <div className="config-bar">
      {children}
      {precision ? (
        <Field label={t("run.max_replications")} hint={t("run.max_replications_hint")}>
          <NumberInput integer min={10} max={10000} value={precision.max_replications} onChange={(max_replications) => set({ precision: { ...precision, max_replications } })} />
        </Field>
      ) : (
        <Field label={t("run.replications")}>
          <NumberInput integer min={kind === "monte_carlo" || kind === "optimize" ? 1 : 2} max={10000} value={run.replications} onChange={(replications) => set({ replications })} />
        </Field>
      )}
      {adaptive && (
        <Field label={t("run.precision")} hint={t("run.precision_hint")}>
          <NumberInput
            min={0.1}
            max={100}
            unit="± %"
            placeholder="–"
            value={precision?.relative_pct}
            onClear={() => set({ precision: undefined })}
            onChange={(relative_pct) => set({ precision: { kpi: "wait_mean", max_replications: Math.max(300, run.replications), ...precision, relative_pct } })}
          />
        </Field>
      )}
      {precision && (
        <Field label={t("run.precision_of")}>
          <Select value={precision.kpi} options={PRECISION_KPIS.map((k) => ({ value: k, label: t(`kpi.${k}`) }))} onChange={(kpi) => set({ precision: { ...precision, kpi } })} />
        </Field>
      )}
      <Field label={t("run.horizon")} hint={kind === "sizing" ? t("run.weeks_hint") : undefined}>
        <NumberInput min={0.01} max={3650} value={run.horizon_sec} scale={86400} unit="d" onChange={(horizon_sec) => set({ horizon_sec })} />
      </Field>
      {kind !== "sizing" && (
        <Field label={t("run.warmup")} hint={t("run.warmup_hint")}>
          <span className="with-auto">
            <NumberInput min={0} max={87600} value={run.auto_warmup ? undefined : run.warmup_sec} placeholder={t("run.auto")} scale={3600} unit="h" onChange={(warmup_sec) => set({ warmup_sec, auto_warmup: undefined })} />
            <button type="button" className={cx(run.auto_warmup && "active")} aria-pressed={!!run.auto_warmup} title={t("run.auto_warmup")} onClick={() => set({ auto_warmup: !run.auto_warmup })}>
              {t("run.auto")}
            </button>
          </span>
        </Field>
      )}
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
