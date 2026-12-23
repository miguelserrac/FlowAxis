import { useEffect, useState } from "react";
import { DensityChart } from "../charts/charts";
import { errorText } from "../lib/errors";
import { useT } from "../lib/i18n";
import { ipc } from "../lib/ipc";
import { convertDistribution, DISTRIBUTIONS } from "../lib/model";
import { useApp } from "../lib/store";
import type { DensityPreview, Distribution } from "../lib/types";
import { Button, DurationInput, Field, NumberInput, Select, Toggle } from "../ui/controls";

/** Family, parameters and density of a duration. */
export function DistributionEditor({ value, onChange, label, preview = true }: { value: Distribution; onChange: (d: Distribution) => void; label: string; preview?: boolean }) {
  const t = useT();
  const d = value;
  const dur = (key: string, v: number, min = 0) => (
    <Field label={t(`dist.p.${key}` as "dist.p.mean")} key={key}>
      <DurationInput value={v} min={min} onChange={(x) => onChange({ ...d, [key]: x } as Distribution)} />
    </Field>
  );
  const shape = (v: number) => (
    <Field label={t("dist.p.shape")} key="shape" hint={d.type === "gamma" ? t("dist.erlang") : undefined}>
      <NumberInput value={v} min={0.05} max={500} onChange={(x) => onChange({ ...d, shape: x } as Distribution)} />
    </Field>
  );
  return (
    <div className="distribution">
      <Field label={label} wide>
        <Select value={d.type} options={DISTRIBUTIONS.map((x) => ({ value: x, label: t(`dist.${x}`) }))} onChange={(type) => onChange(convertDistribution(d, type))} />
      </Field>
      <div className="grid-2">
        {d.type === "deterministic" && dur("value", d.value)}
        {(d.type === "exponential" || d.type === "truncated_normal" || d.type === "lognormal") && dur("mean", d.mean)}
        {(d.type === "truncated_normal" || d.type === "lognormal") && dur("std_dev", d.std_dev)}
        {(d.type === "weibull" || d.type === "gamma") && [shape(d.shape), dur("scale", d.scale)]}
        {(d.type === "triangular" || d.type === "uniform") && dur("min", d.min)}
        {d.type === "triangular" && dur("mode", d.mode)}
        {(d.type === "triangular" || d.type === "uniform") && dur("max", d.max)}
      </div>
      {d.type === "empirical" && <EmpiricalTable value={d} onChange={onChange} />}
      {preview && <Preview value={d} />}
    </div>
  );
}

function EmpiricalTable({ value, onChange }: { value: Extract<Distribution, { type: "empirical" }>; onChange: (d: Distribution) => void }) {
  const t = useT();
  const set = (i: number, patch: Partial<{ value: number; weight: number }>) => onChange({ ...value, points: value.points.map((p, k) => (k === i ? { ...p, ...patch } : p)) });
  const last = value.points[value.points.length - 1];
  return (
    <div className="mini-table">
      <div className="mini-row head">
        <span>{t("dist.p.value")}</span>
        <span>{t("field.weight")}</span>
        <span />
      </div>
      {value.points.map((p, i) => (
        <div className="mini-row" key={i}>
          <DurationInput value={p.value} label={t("dist.p.value")} onChange={(v) => set(i, { value: v })} />
          <NumberInput value={p.weight} label={t("field.weight")} onChange={(v) => set(i, { weight: v })} />
          <Button icon="close" kind="ghost" small title={t("action.remove")} disabled={value.points.length < 2} onClick={() => onChange({ ...value, points: value.points.filter((_, k) => k !== i) })} />
        </div>
      ))}
      <Button icon="plus" small onClick={() => onChange({ ...value, points: [...value.points, { value: (last?.value ?? 60) * 1.25, weight: 1 }] })}>
        {t("dist.add_point")}
      </Button>
      <Toggle checked={value.interpolate} label={t("dist.interpolate")} hint={t("dist.interpolate_hint")} onChange={(interpolate) => onChange({ ...value, interpolate })} />
    </div>
  );
}

function Preview({ value }: { value: Distribution }) {
  const lang = useApp((s) => s.prefs.lang);
  const [state, setState] = useState<{ data?: DensityPreview; error?: string }>({});
  useEffect(() => {
    let alive = true;
    ipc.preview(value).then(
      (data) => alive && setState({ data }),
      (e) => alive && setState({ error: String(e) }),
    );
    return () => {
      alive = false;
    };
  }, [value]);
  if (state.error) return <p className="note bad">{errorText(state.error, lang)}</p>;
  return state.data ? <DensityChart data={state.data} /> : <div className="chart density" />;
}
