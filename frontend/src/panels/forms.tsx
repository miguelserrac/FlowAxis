// Pieces shared by the forms of several blocks.

import { useState } from "react";
import { DistributionEditor } from "../editors/DistributionEditor";
import { ScheduleEditor } from "../editors/ScheduleEditor";
import { parseNumber, useFormat } from "../lib/format";
import { useT, type Key } from "../lib/i18n";
import { categoriesOf, patchNode, poolsOf } from "../lib/model";
import { edit, setView, store, useApp } from "../lib/store";
import type { ArrivalProcess, AttrInit, Distribution, Node, ResourceNeed, Scenario, Schedule, ServiceOverride } from "../lib/types";
import { Button, DurationInput, Field, NumberInput, Select, TextInput } from "../ui/controls";

export const patch = (id: string, f: (n: Node) => Node, merge?: string) => edit((g) => patchNode(g, id, f), { merge: merge && `${id}:${merge}` });
/** Updates the configuration of a node, dropping undefined fields. */
export function setConfig<N extends Node>(node: N, change: Partial<N["config"]>, merge?: string) {
  patch(
    node.id,
    (n) => {
      const config: Record<string, unknown> = { ...n.config, ...change };
      for (const k of Object.keys(config)) if (config[k] === undefined) delete config[k];
      return { ...n, config } as unknown as Node;
    },
    merge,
  );
}

export function AttributeValue({ value, onChange }: { value: AttrInit; onChange: (v: AttrInit) => void }) {
  const t = useT();
  if (typeof value === "object") {
    // Sampled attributes are plain numbers, not durations.
    const params = Object.entries(value).filter((e): e is [string, number] => typeof e[1] === "number");
    return (
      <span className="sampled">
        <span>{t(`dist.${value.type}`)}</span>
        {params.map(([k, v]) => (
          <NumberInput key={k} value={v} label={t(`dist.p.${k}` as Key)} onChange={(x) => onChange({ ...value, [k]: x } as Distribution)} />
        ))}
      </span>
    );
  }
  return <ConstantInput value={value} onChange={onChange} />;
}

/** Accepts a number or a text. */
export function ConstantInput({ value, onChange }: { value: number | string; onChange: (v: number | string) => void }) {
  const t = useT();
  return (
    <TextInput
      value={String(value)}
      label={t("dist.p.value")}
      onChange={(x) => {
        const n = Number(x.replace(",", "."));
        onChange(x.trim() !== "" && Number.isFinite(n) ? n : x);
      }}
    />
  );
}

export function SchedulePicker({ scenario, kind, value, onChange }: { scenario: Scenario; kind: Schedule["kind"]; value: string; onChange: (id: string | undefined) => void }) {
  const t = useT();
  const current = scenario.schedules.find((s) => s.id === value);
  return (
    <>
      <div className="row">
        <Select
          label={t("schedule.title")}
          value={value}
          options={scenario.schedules.filter((s) => s.kind === kind || s.id === value).map((s) => ({ value: s.id, label: s.name }))}
          onChange={onChange}
        />
        <Button
          icon="edit"
          kind="ghost"
          small
          title={t("schedule.open")}
          onClick={() => {
            store.set({ scheduleId: value });
            setView("resources");
          }}
        />
      </div>
      {current && (
        <ScheduleEditor
          compact
          value={current}
          onChange={(values) => edit((g) => ({ ...g, schedules: g.schedules.map((s) => (s.id === value ? { ...s, values } : s)) }))}
        />
      )}
    </>
  );
}

/** A duration, with its own version for some categories. */
export function TimesEditor({
  scenario,
  label,
  value,
  overrides,
  onChange,
  onOverrides,
}: {
  scenario: Scenario;
  label: string;
  value: Distribution;
  overrides: ServiceOverride[];
  onChange: (d: Distribution, merge: string) => void;
  onOverrides: (list: ServiceOverride[], merge?: string) => void;
}) {
  const t = useT();
  const free = categoriesOf(scenario).filter((x) => !overrides.some((o) => o.category === x));
  return (
    <>
      <DistributionEditor label={label} value={value} onChange={(d) => onChange(d, "time")} />
      {overrides.map((o, i) => (
        <div className="sub-card" key={o.category}>
          <div className="row">
            <strong>{o.category}</strong>
            <Button icon="trash" kind="ghost" small title={t("action.remove")} onClick={() => onOverrides(overrides.filter((_, k) => k !== i))} />
          </div>
          <DistributionEditor label={label} value={o.distribution} onChange={(distribution) => onOverrides(overrides.map((x, k) => (k === i ? { ...x, distribution } : x)), `override${i}`)} />
        </div>
      ))}
      {free.length > 0 && (
        <Field label={t("server.override")}>
          <Select
            value=""
            options={[{ value: "", label: t("server.override_add") }, ...free.map((x) => ({ value: x, label: x }))]}
            onChange={(category) => category && onOverrides([...overrides, { category, distribution: structuredClone(value) }])}
          />
        </Field>
      )}
    </>
  );
}

/** Units of shared resources, with alternatives in order of preference. */
export function NeedsEditor({ scenario, value, onChange }: { scenario: Scenario; value: ResourceNeed[]; onChange: (next: ResourceNeed[], merge?: string) => void }) {
  const t = useT();
  const pools = scenario.nodes.filter((n) => n.type === "resource_pool");
  const name = (id: string) => pools.find((p) => p.id === id)?.name ?? id;
  const used = value.flatMap(poolsOf);
  const free = pools.filter((p) => !used.includes(p.id));
  const set = (i: number, change: Partial<ResourceNeed>, merge?: string) =>
    onChange(
      value.map((x, k) => {
        if (k !== i) return x;
        const next = { ...x, ...change };
        if (!next.alternatives?.length) delete next.alternatives;
        return next;
      }),
      merge,
    );
  return (
    <>
      {pools.length === 0 && <p className="note">{t("server.no_pools")}</p>}
      {value.map((r, i) => {
        const others = r.alternatives ?? [];
        return (
          <div className="sub-card" key={i}>
            <div className="attribute need">
              <Select
                label={t("node.resource_pool")}
                value={r.pool_id}
                options={pools.map((p) => ({ value: p.id, label: p.name, disabled: p.id !== r.pool_id && used.includes(p.id) }))}
                onChange={(pool_id) => set(i, { pool_id })}
              />
              <NumberInput integer min={1} max={1000} value={r.units} label={t("server.units")} onChange={(units) => set(i, { units }, `units${i}`)} />
              <Button icon="close" kind="ghost" small title={t("action.remove")} onClick={() => onChange(value.filter((_, k) => k !== i))} />
            </div>
            {others.map((id, k) => (
              <div className="row alternative" key={id}>
                <span>{t("needs.or", { name: name(id) })}</span>
                <Button icon="up" kind="ghost" small title={t("needs.prefer")} onClick={() => set(i, k === 0 ? { pool_id: id, alternatives: [r.pool_id, ...others.slice(1)] } : { alternatives: [...others.slice(0, k - 1), id, others[k - 1], ...others.slice(k + 1)] })} />
                <Button icon="close" kind="ghost" small title={t("action.remove")} onClick={() => set(i, { alternatives: others.filter((x) => x !== id) })} />
              </div>
            ))}
            {free.length > 0 && (
              <Select
                label={t("needs.alternative")}
                value=""
                options={[{ value: "", label: t("needs.alternative") }, ...free.map((p) => ({ value: p.id, label: p.name }))]}
                onChange={(id) => id && set(i, { alternatives: [...others, id] })}
              />
            )}
          </div>
        );
      })}
      {free.length > 0 && (
        <Button icon="plus" small onClick={() => onChange([...value, { pool_id: free[0].id, units: 1 }])}>
          {t("server.add_resource")}
        </Button>
      )}
    </>
  );
}

type Trace = Extract<ArrivalProcess, { type: "trace" }>;
/** Longer records are only replaced as a whole. */
const MAX_LINES = 2000;

/** Recorded arrivals: one per line, with an optional category. */
export function TraceEditor({ value, onChange }: { value: Trace; onChange: (next: Trace, merge?: string) => void }) {
  const t = useT();
  const f = useFormat();
  const point = useApp((s) => (s.prefs.number_format === "es" ? "," : "."));
  const [draft, setDraft] = useState<string | null>(null);
  const [wrong, setWrong] = useState<number[]>([]);
  const n = value.times_sec.length;
  const show = (sec: number) => String(Number((sec / f.unitSec).toPrecision(10))).replace(".", point);
  const text = () => value.times_sec.map((x, i) => (value.categories?.length ? `${show(x)}; ${value.categories[i] ?? ""}` : show(x))).join("\n");
  const apply = (raw: string) => {
    const bad: number[] = [];
    const rows: { at: number; category: string }[] = [];
    raw.split("\n").forEach((line, i) => {
      if (!line.trim()) return;
      const [time, ...rest] = line.split(/[;\t]/);
      const at = parseNumber(time);
      if (at === null || at < 0) bad.push(i + 1);
      else rows.push({ at: at * f.unitSec, category: rest.join(";").trim() });
    });
    setWrong(bad);
    if (bad.length || !rows.length) return;
    rows.sort((a, b) => a.at - b.at);
    const { categories: _, ...rest } = value;
    onChange({ ...rest, times_sec: rows.map((r) => r.at), ...(rows.some((r) => r.category) && { categories: rows.map((r) => r.category) }) });
    setDraft(null);
  };
  return (
    <>
      <p className="note">{t("trace.summary", { n: f.int(n), end: f.dur(value.times_sec[n - 1] ?? 0) })}</p>
      {n <= MAX_LINES && (
        <Field label={t("trace.times", { unit: f.unit })} hint={t("trace.times_hint")} wide>
          <textarea rows={6} spellCheck={false} value={draft ?? text()} onChange={(e) => setDraft(e.target.value)} onBlur={() => draft !== null && apply(draft)} />
        </Field>
      )}
      {wrong.length > 0 && <p className="note bad">{t("trace.wrong", { rows: wrong.slice(0, 8).join(", ") + (wrong.length > 8 ? "…" : "") })}</p>}
      <Field label={t("trace.repeat")} hint={t("trace.repeat_hint")}>
        <DurationInput
          min={0.001}
          placeholder="–"
          value={value.repeat_every_sec}
          onClear={() => {
            const { repeat_every_sec: _, ...rest } = value;
            onChange(rest);
          }}
          onChange={(v) => onChange({ ...value, repeat_every_sec: v }, "repeat")}
        />
      </Field>
    </>
  );
}
