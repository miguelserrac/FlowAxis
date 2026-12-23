// Forms of the blocks that transform the flow or keep shared resources.

import { useT } from "../lib/i18n";
import { attributesOf, categoriesOf, createSchedule, patchNode } from "../lib/model";
import { edit } from "../lib/store";
import type { AssignConfig, AssignOp, Assignment, NodeOf, Scenario } from "../lib/types";
import { Button, DurationInput, Field, NumberInput, Section, Segmented, Select, TextInput, Toggle } from "../ui/controls";
import { AttributeValue, NeedsEditor, SchedulePicker, setConfig, TimesEditor } from "./forms";

type Form<T extends Parameters<typeof setConfig>[0]["type"]> = { node: NodeOf<T>; scenario: Scenario };

export function DelayForm({ node, scenario }: Form<"delay">) {
  const t = useT();
  const c = node.config;
  return (
    <Section title={t("node.delay")}>
      <p className="note">{t("delay.text")}</p>
      <TimesEditor
        scenario={scenario}
        label={t("delay.duration")}
        value={c.duration}
        overrides={c.overrides ?? []}
        onChange={(duration, merge) => setConfig(node, { duration }, merge)}
        onOverrides={(list, merge) => setConfig(node, { overrides: list.length ? list : undefined }, merge)}
      />
    </Section>
  );
}

export function SeizeForm({ node, scenario }: Form<"seize">) {
  const t = useT();
  const c = node.config;
  return (
    <Section title={t("seize.title")}>
      <p className="note">{t("seize.text")}</p>
      <NeedsEditor scenario={scenario} value={c.resources} onChange={(resources, merge) => setConfig(node, { resources }, merge)} />
      <Field label={t("server.resource_priority")} hint={t("field.priority_hint")}>
        <NumberInput integer min={-1000} max={1000} value={c.priority} onChange={(priority) => setConfig(node, { priority }, "priority")} />
      </Field>
    </Section>
  );
}

export function ReleaseForm({ node, scenario }: Form<"release">) {
  const t = useT();
  const { pools } = node.config;
  const all = scenario.nodes.filter((n) => n.type === "resource_pool");
  return (
    <Section title={t("release.title")}>
      <p className="note">{t(pools.length ? "release.some_text" : "release.all_text")}</p>
      {all.map((p) => (
        <Toggle key={p.id} checked={pools.includes(p.id)} label={p.name} onChange={(on) => setConfig(node, { pools: on ? [...pools, p.id] : pools.filter((x) => x !== p.id) })} />
      ))}
    </Section>
  );
}

const SIGNS: Record<AssignOp, string> = { set: "=", add: "+", multiply: "×" };

export function AssignForm({ node, scenario }: Form<"assign">) {
  const t = useT();
  const { operations } = node.config;
  const categories = categoriesOf(scenario);
  const names = attributesOf(scenario);
  const set = (next: Assignment[], merge?: string) => setConfig(node, { operations: next } satisfies AssignConfig, merge);
  const change = (i: number, x: Partial<Assignment>, merge?: string) => set(operations.map((o, k) => (k === i ? { ...o, ...x } : o)), merge);
  const kind = (o: Assignment) => (o.target === "category" || o.target === "priority" ? o.target : "attribute");
  return (
    <Section title={t("assign.title")}>
      <p className="note">{t("assign.text")}</p>
      {operations.map((o, i) => (
        <div className="sub-card" key={i}>
          <div className="row">
            <Select
              label={t("assign.target")}
              value={kind(o)}
              options={[
                { value: "category", label: t("field.category") },
                { value: "priority", label: t("field.priority") },
                { value: "attribute", label: t("source.attribute") },
              ]}
              onChange={(v) => {
                if (v === "category") change(i, { target: v, op: "set", value: categories[0] ?? t("source.class") });
                else if (v === "priority") change(i, { target: v, op: "set", value: 1 });
                else change(i, { target: names.find((x) => x !== "category" && x !== "priority") ?? t("assign.counter"), op: "add", value: 1 });
              }}
            />
            <Button icon="trash" kind="ghost" small title={t("action.remove")} onClick={() => set(operations.filter((_, k) => k !== i))} />
          </div>
          {kind(o) === "attribute" && (
            <Field label={t("field.name")}>
              <TextInput value={o.target} label={t("source.attribute")} onChange={(target) => change(i, { target })} />
            </Field>
          )}
          <div className="assignment">
            {kind(o) === "category" ? (
              <TextInput value={String(o.value)} label={t("field.category")} onChange={(value) => change(i, { value })} />
            ) : (
              <>
                <Select label={t("assign.op")} value={o.op} options={(["set", "add", "multiply"] as const).map((x) => ({ value: x, label: SIGNS[x] }))} onChange={(op) => change(i, { op })} />
                <AttributeValue value={o.value} onChange={(value) => change(i, { value })} />
              </>
            )}
          </div>
        </div>
      ))}
      <Button icon="plus" small onClick={() => set([...operations, { target: t("assign.counter"), op: "add", value: 1 }])}>
        {t("assign.add")}
      </Button>
      <p className="note">{t("assign.counter_text")}</p>
    </Section>
  );
}

export function BatchForm({ node }: { node: NodeOf<"batch"> }) {
  const t = useT();
  const c = node.config;
  return (
    <Section title={t("batch.title")}>
      <p className="note">{t("batch.text")}</p>
      <Field label={t("batch.size")}>
        <NumberInput integer min={1} max={10000} value={c.size} onChange={(size) => setConfig(node, { size }, "size")} />
      </Field>
      <Field label={t("batch.max_wait")} hint={t("batch.max_wait_hint")}>
        <DurationInput min={0.001} placeholder="∞" value={c.max_wait_sec} onClear={() => setConfig(node, { max_wait_sec: undefined })} onChange={(max_wait_sec) => setConfig(node, { max_wait_sec }, "wait")} />
      </Field>
      <Toggle checked={c.by_category} label={t("batch.by_category")} onChange={(by_category) => setConfig(node, { by_category })} />
      <Field label={t("batch.category")} hint={t("batch.category_hint")}>
        <TextInput empty value={c.category ?? ""} placeholder={t("batch.category_same")} onChange={(v) => setConfig(node, { category: v.trim() || undefined })} />
      </Field>
    </Section>
  );
}

export function SeparateForm({ node }: { node: NodeOf<"separate"> }) {
  const t = useT();
  const c = node.config;
  return (
    <Section title={t("node.separate")}>
      <Segmented
        value={c.mode}
        options={[
          { value: "split", label: t("separate.split") },
          { value: "duplicate", label: t("separate.duplicate") },
        ]}
        onChange={(mode) => setConfig(node, { mode })}
      />
      <p className="note">{t(`separate.${c.mode}_text`)}</p>
      {c.mode === "duplicate" && (
        <Field label={t("separate.copies")}>
          <NumberInput integer min={1} max={1000} value={c.copies} onChange={(copies) => setConfig(node, { copies }, "copies")} />
        </Field>
      )}
    </Section>
  );
}

export function AssemblyForm({ node, scenario }: Form<"assembly">) {
  const t = useT();
  const c = node.config;
  const inputs = scenario.edges.filter((e) => e.to === node.id).map((e) => e.from);
  const name = (id: string) => scenario.nodes.find((n) => n.id === id)?.name ?? id;
  const units = (from: string) => c.pieces.find((p) => p.from === from)?.units ?? 1;
  const setUnits = (from: string, value: number) => setConfig(node, { pieces: inputs.map((x) => ({ from: x, units: x === from ? value : units(x) })).filter((p) => p.units !== 1) }, `units:${from}`);
  return (
    <Section title={t("assembly.title")}>
      <p className="note">{t("assembly.text")}</p>
      {inputs.length === 0 && <p className="note">{t("assembly.no_inputs")}</p>}
      {inputs.map((from) => (
        <Field key={from} label={name(from)}>
          <NumberInput integer min={1} max={10000} value={units(from)} label={t("assembly.units", { name: name(from) })} onChange={(v) => setUnits(from, v)} />
        </Field>
      ))}
      {inputs.length > 1 && (
        <Field label={t("assembly.main")} hint={t("assembly.main_hint")}>
          <Select value={c.main_input ?? inputs[0]} options={inputs.map((x) => ({ value: x, label: name(x) }))} onChange={(x) => setConfig(node, { main_input: x === inputs[0] ? undefined : x })} />
        </Field>
      )}
      <Toggle checked={c.same_origin} label={t("assembly.same_origin")} hint={t("assembly.same_origin_hint")} onChange={(same_origin) => setConfig(node, { same_origin })} />
    </Section>
  );
}

export function GateForm({ node, scenario }: Form<"gate">) {
  const t = useT();
  const id = node.config.schedule_id;
  return (
    <Section title={t("node.gate")}>
      <p className="note">{t("gate.text")}</p>
      <Toggle
        checked={!!id}
        label={t("gate.by_schedule")}
        onChange={(on) => {
          if (!on) setConfig(node, { schedule_id: undefined });
          else
            edit((g) => {
              // Its own schedule: sharing the shift of a station would be a surprise.
              const s = createSchedule(g, "capacity", t("schedule.opening"));
              s.values = s.values.map((v) => Math.min(1, v));
              return patchNode({ ...g, schedules: [...g.schedules, s] }, node.id, (n) => (n.type === "gate" ? { ...n, config: { schedule_id: s.id } } : n));
            });
        }}
      />
      {id && <SchedulePicker scenario={scenario} kind="capacity" value={id} onChange={(schedule_id) => setConfig(node, { schedule_id })} />}
    </Section>
  );
}
