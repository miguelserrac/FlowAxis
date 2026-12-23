import { useState } from "react";
import { Sparkline } from "../charts/charts";
import { DistributionEditor } from "../editors/DistributionEditor";
import { useFormat } from "../lib/format";
import { useT, type Key } from "../lib/i18n";
import { hud, trendOf, useHud, useNodeFrame } from "../lib/live";
import { attributesOf, categoriesOf, createSchedule, hasUnits, HOLDS, HOUR, patchEdge, patchNode, removeItems, usersOfPool } from "../lib/model";
import { edit, liveControl, select, updateSettings, useApp, useScenario } from "../lib/store";
import type {
  ArrivalProcess,
  AttrInit,
  Clause,
  CompareOp,
  CostConfig,
  Edge,
  EntityClass,
  Graph,
  Node,
  NodeOf,
  Note,
  Scenario,
} from "../lib/types";
import { SERIES } from "../charts/plot";
import { alignSelection, distributeSelection, frameSelection, removeSelection, sizeOf } from "../studio/actions";
import { conditionText, OPERATORS } from "../studio/labels";
import { ALIGNMENTS, patchNote } from "../studio/organize";
import { issueText } from "../studio/Studio";
import { Button, currencyUnit, cx, DurationInput, Empty, Field, NumberInput, Section, Segmented, Select, TextInput, Toggle } from "../ui/controls";
import { Explain, kpiHelp } from "../ui/Explain";
import { Icon } from "../ui/icons";
import { AssemblyForm, AssignForm, BatchForm, DelayForm, GateForm, ReleaseForm, SeizeForm, SeparateForm } from "./blocks";
import { AttributeValue, ConstantInput, NeedsEditor, patch, SchedulePicker, setConfig, TimesEditor, TraceEditor } from "./forms";

type Tab = "properties" | "costs" | "telemetry";

export function Inspector() {
  const t = useT();
  const [tab, setTab] = useState<Tab>("properties");
  const scenario = useScenario();
  const selection = useApp((s) => s.selection);
  const node = selection.nodes.length === 1 && !selection.edges.length ? scenario?.nodes.find((n) => n.id === selection.nodes[0]) : undefined;
  const edge = selection.edges.length === 1 && !selection.nodes.length ? scenario?.edges.find((e) => e.id === selection.edges[0]) : undefined;
  const count = sizeOf(selection);
  const note = count === 1 && selection.notes?.length ? scenario?.notes.find((n) => n.id === selection.notes?.[0]) : undefined;
  if (!scenario) return null;
  return (
    <>
      <div className="tabs" role="tablist">
        {(["properties", "costs", "telemetry"] as const).map((x) => (
          <button key={x} type="button" role="tab" aria-selected={tab === x} className={cx(tab === x && "active")} onClick={() => setTab(x)}>
            {t(`tab.${x}`)}
          </button>
        ))}
      </div>
      {/* The key restarts field drafts when the selection changes. */}
      <div className="inspector-body" key={node?.id ?? edge?.id ?? note?.id ?? "none"}>
        {count > 1 ? (
          <Empty icon="clone" title={t("inspector.multiple", { n: count })}>
            {selection.nodes.length > 1 && <Arrangement count={selection.nodes.length} />}
            <Button icon="trash" kind="danger" onClick={removeSelection}>
              {t("action.delete")}
            </Button>
          </Empty>
        ) : note ? (
          <NoteForm note={note} />
        ) : node ? (
          <>
            <NodeHeader node={node} scenario={scenario} />
            {tab === "properties" && <NodeProperties node={node} scenario={scenario} />}
            {tab === "costs" && <CostsAndFailures node={node} />}
            {tab === "telemetry" && <NodeTelemetry node={node} scenario={scenario} />}
          </>
        ) : edge ? (
          <EdgeEditor edge={edge} scenario={scenario} />
        ) : tab === "telemetry" || tab === "costs" ? (
          <GlobalTelemetry />
        ) : (
          <ModelProperties scenario={scenario} />
        )}
      </div>
    </>
  );
}

/** Alignment and distribution of the selected blocks. */
function Arrangement({ count }: { count: number }) {
  const t = useT();
  return (
    <div className="arrangement">
      <div>
        {ALIGNMENTS.map((a) => (
          <Button key={a} icon={`align_${a}`} kind="ghost" title={t(`align.${a}`)} onClick={() => alignSelection(a)} />
        ))}
      </div>
      <div>
        {(["horizontal", "vertical"] as const).map((a) => (
          <Button key={a} icon={`spread_${a}`} kind="ghost" title={t(`align.${a}`)} disabled={count < 3} onClick={() => distributeSelection(a)} />
        ))}
        <Button icon="frame" kind="ghost" title={t("cmd.frame")} onClick={() => frameSelection(t("note.new_frame"))} />
      </div>
    </div>
  );
}

function NoteForm({ note }: { note: Note }) {
  const t = useT();
  const [draft, setDraft] = useState<string | null>(null);
  const change = (c: Partial<Note>) => edit((g) => patchNote(g, note.id, c), { layout: true, merge: "note" });
  const text = {
    className: "note-text",
    value: draft ?? note.text,
    "aria-label": t(note.kind === "frame" ? "note.title" : "note.text"),
    onChange: (e: { target: { value: string } }) => setDraft(e.target.value),
    onBlur: () => {
      if (draft !== null && draft !== note.text) change({ text: draft });
      setDraft(null);
    },
  };
  return (
    <>
      <div className="node-header">
        <span className="kind">
          <Icon name={note.kind} size={14} />
          {t(`node.${note.kind}`)}
        </span>
        {note.kind === "frame" ? (
          <span className="input">
            <input type="text" maxLength={200} {...text} onKeyDown={(e) => e.key === "Enter" && e.currentTarget.blur()} />
          </span>
        ) : (
          <textarea rows={7} maxLength={2000} {...text} />
        )}
      </div>
      <Section title={t("note.look")}>
        <div className="note-colors" role="radiogroup" aria-label={t("note.color")}>
          {[0, 1, 2, 3, 4, 5, 6].map((c) => (
            <button
              key={c}
              type="button"
              role="radio"
              aria-checked={note.color === c}
              aria-label={`${t("note.color")} ${c + 1}`}
              className={cx(note.color === c && "active")}
              style={{ background: c ? SERIES[c - 1] : "var(--text-3)" }}
              onClick={() => change({ color: c })}
            />
          ))}
        </div>
        <div className="grid-2">
          <Field label={t("note.width")}>
            <NumberInput integer min={40} max={20000} value={note.w} onChange={(w) => change({ w })} />
          </Field>
          <Field label={t("note.height")}>
            <NumberInput integer min={40} max={20000} value={note.h} onChange={(h) => change({ h })} />
          </Field>
        </div>
        <p className="note">{t(note.kind === "frame" ? "note.frame_text" : "note.note_text")}</p>
      </Section>
    </>
  );
}

function NodeHeader({ node, scenario }: { node: Node; scenario: Scenario }) {
  const t = useT();
  const issues = useApp((s) => s.issues).filter((i) => i.node_id === node.id);
  return (
    <div className="node-header">
      <span className="kind">
        <Icon name={node.type} size={14} />
        {t(`node.${node.type}`)}
        <code>{node.id}</code>
      </span>
      <TextInput value={node.name} label={t("field.name")} onChange={(name) => patch(node.id, (n) => ({ ...n, name }))} />
      {issues.map((i, k) => (
        <p key={k} className={cx("note", i.severity === "error" ? "bad" : "warn")}>
          {issueText({ ...i, node_id: undefined }, scenario, t)}
        </p>
      ))}
    </div>
  );
}

function NodeProperties({ node, scenario }: { node: Node; scenario: Scenario }) {
  switch (node.type) {
    case "source":
      return <SourceForm node={node} scenario={scenario} />;
    case "queue":
      return <QueueForm node={node} scenario={scenario} />;
    case "server":
      return <ServerForm node={node} scenario={scenario} />;
    case "router":
      return <RouterForm node={node} scenario={scenario} />;
    case "resource_pool":
      return <PoolForm node={node} scenario={scenario} />;
    case "sink":
      return <SinkForm node={node} />;
    case "delay":
      return <DelayForm node={node} scenario={scenario} />;
    case "seize":
      return <SeizeForm node={node} scenario={scenario} />;
    case "release":
      return <ReleaseForm node={node} scenario={scenario} />;
    case "assign":
      return <AssignForm node={node} scenario={scenario} />;
    case "batch":
      return <BatchForm node={node} />;
    case "separate":
      return <SeparateForm node={node} />;
    case "assembly":
      return <AssemblyForm node={node} scenario={scenario} />;
    case "gate":
      return <GateForm node={node} scenario={scenario} />;
  }
}

// -------------------------------------------------------------------- source

const ARRIVALS = ["poisson", "interarrival", "nhpp", "appointments", "trace"] as const;

/** Changes the arrival process, creating the weekly profile that it needs. */
function setArrivals(g: Graph, id: string, type: ArrivalProcess["type"], t: ReturnType<typeof useT>): Graph {
  let { schedules } = g;
  const profile = (name: Key) => {
    let s = schedules.find((x) => x.kind === "rate");
    if (!s) {
      s = createSchedule(g, "rate", t(name));
      schedules = [...schedules, s];
    }
    return s.id;
  };
  const make = (): ArrivalProcess => {
    switch (type) {
      case "poisson":
        return { type, rate_per_hour: 12 };
      case "interarrival":
        return { type, distribution: { type: "exponential", mean: 300 } };
      case "nhpp":
        return { type, schedule_id: profile("schedule.demand"), multiplier: 1 };
      case "appointments":
        return { type, schedule_id: profile("schedule.agenda"), lateness_mean_sec: 0, lateness_sd_sec: 0, no_show_pct: 0 };
      case "trace":
        return { type, times_sec: [0] };
    }
  };
  const arrivals = make();
  return patchNode({ ...g, schedules }, id, (n) => (n.type === "source" ? { ...n, config: { ...n.config, arrivals } } : n));
}

function SourceForm({ node, scenario }: { node: NodeOf<"source">; scenario: Scenario }) {
  const t = useT();
  const { arrivals, classes, batch_size, max_entities } = node.config;
  const setClasses = (next: EntityClass[]) => setConfig(node, { classes: next }, "classes");
  const setClass = (i: number, change: Partial<EntityClass>) => setClasses(classes.map((c, k) => (k === i ? { ...c, ...change } : c)));
  return (
    <>
      <Section title={t("source.arrivals")}>
        <Field label={t("source.process")}>
          <Select value={arrivals.type} options={ARRIVALS.map((x) => ({ value: x, label: t(`source.${x}`) }))} onChange={(type) => type !== arrivals.type && edit((g) => setArrivals(g, node.id, type, t))} />
        </Field>
        <p className="note">{t(`source.${arrivals.type}_text`)}</p>
        {arrivals.type === "poisson" && (
          <Field label={t("source.rate")}>
            <NumberInput value={arrivals.rate_per_hour} unit="/h" onChange={(v) => setConfig(node, { arrivals: { type: "poisson", rate_per_hour: v } }, "rate")} />
          </Field>
        )}
        {arrivals.type === "interarrival" && (
          <DistributionEditor label={t("source.interval")} value={arrivals.distribution} onChange={(distribution) => setConfig(node, { arrivals: { type: "interarrival", distribution } }, "arrivals")} />
        )}
        {arrivals.type === "nhpp" && (
          <>
            <SchedulePicker scenario={scenario} kind="rate" value={arrivals.schedule_id} onChange={(id) => id && setConfig(node, { arrivals: { ...arrivals, schedule_id: id } })} />
            <Field label={t("source.multiplier")} hint={t("source.multiplier_hint")}>
              <NumberInput value={arrivals.multiplier} unit="×" step={0.05} onChange={(multiplier) => setConfig(node, { arrivals: { ...arrivals, multiplier } }, "mult")} />
            </Field>
          </>
        )}
        {arrivals.type === "appointments" && (
          <>
            <SchedulePicker scenario={scenario} kind="rate" value={arrivals.schedule_id} onChange={(id) => id && setConfig(node, { arrivals: { ...arrivals, schedule_id: id } })} />
            <div className="grid-2">
              <Field label={t("source.lateness")} hint={t("source.lateness_hint")}>
                <DurationInput min={-1e6} value={arrivals.lateness_mean_sec} onChange={(v) => setConfig(node, { arrivals: { ...arrivals, lateness_mean_sec: v } }, "late")} />
              </Field>
              <Field label={t("dist.p.std_dev")}>
                <DurationInput value={arrivals.lateness_sd_sec} onChange={(v) => setConfig(node, { arrivals: { ...arrivals, lateness_sd_sec: v } }, "late_sd")} />
              </Field>
            </div>
            <Field label={t("source.no_show")}>
              <NumberInput max={100} unit="%" value={arrivals.no_show_pct} onChange={(v) => setConfig(node, { arrivals: { ...arrivals, no_show_pct: v } }, "no_show")} />
            </Field>
          </>
        )}
        {arrivals.type === "trace" && <TraceEditor value={arrivals} onChange={(next, merge) => setConfig(node, { arrivals: next }, merge)} />}
        <div className="grid-2">
          <Field label={t("source.batch")} hint={t("source.batch_hint")}>
            <NumberInput integer min={1} max={10000} value={batch_size} onChange={(v) => setConfig(node, { batch_size: v }, "batch")} />
          </Field>
          <Field label={t("source.limit")}>
            <NumberInput integer min={1} max={4e9} value={max_entities} placeholder="∞" onClear={() => setConfig(node, { max_entities: undefined })} onChange={(v) => setConfig(node, { max_entities: v }, "limit")} />
          </Field>
        </div>
      </Section>
      <Section title={t("source.classes")}>
        {classes.length === 0 && <p className="note">{t("source.classes_empty")}</p>}
        {classes.map((c, i) => (
          <ClassCard key={i} value={c} onChange={(change) => setClass(i, change)} onRemove={() => setClasses(classes.filter((_, k) => k !== i))} />
        ))}
        <Button
          icon="plus"
          small
          onClick={() => {
            const names = classes.map((c) => c.category);
            let k = classes.length + 1;
            while (names.includes(`${t("source.class")} ${k}`)) k++;
            setClasses([...classes, { category: `${t("source.class")} ${k}`, weight: 1, priority: 0 }]);
          }}
        >
          {t("source.add_class")}
        </Button>
      </Section>
    </>
  );
}

function ClassCard({ value: c, onChange, onRemove }: { value: EntityClass; onChange: (c: Partial<EntityClass>) => void; onRemove: () => void }) {
  const t = useT();
  const attributes = Object.entries(c.attributes ?? {});
  const setAttributes = (list: [string, AttrInit][]) => onChange({ attributes: Object.fromEntries(list) });
  return (
    <div className="sub-card">
      <div className="row">
        <TextInput value={c.category} label={t("source.category")} onChange={(category) => onChange({ category })} />
        <Button icon="trash" kind="ghost" small title={t("action.remove")} onClick={onRemove} />
      </div>
      <div className="grid-2">
        <Field label={t("field.weight")}>
          <NumberInput value={c.weight} onChange={(weight) => onChange({ weight })} />
        </Field>
        <Field label={t("field.priority")} hint={t("field.priority_hint")}>
          <NumberInput integer min={-1000} max={1000} value={c.priority} onChange={(priority) => onChange({ priority })} />
        </Field>
      </div>
      {attributes.map(([key, v], i) => (
        <div className="attribute" key={i}>
          <TextInput value={key} label={t("source.attribute")} onChange={(k) => setAttributes(attributes.map((a, j) => (j === i ? [k, a[1]] : a)))} />
          <AttributeValue value={v} onChange={(x) => setAttributes(attributes.map((a, j) => (j === i ? [a[0], x] : a)))} />
          <Button icon="close" kind="ghost" small title={t("action.remove")} onClick={() => setAttributes(attributes.filter((_, j) => j !== i))} />
        </div>
      ))}
      <Button
        icon="plus"
        kind="ghost"
        small
        onClick={() => {
          let k = 1;
          while (attributes.some(([x]) => x === `attr${k}`)) k++;
          setAttributes([...attributes, [`attr${k}`, 1]]);
        }}
      >
        {t("source.add_attribute")}
      </Button>
    </div>
  );
}

// --------------------------------------------------------------------- queue

function QueueForm({ node, scenario }: { node: NodeOf<"queue">; scenario: Scenario }) {
  const t = useT();
  const c = node.config;
  return (
    <>
      <Section title={t("queue.waiting")}>
        <Field label={t("queue.discipline")}>
          <Select
            value={c.discipline}
            options={(["fifo", "lifo", "priority", "spt"] as const).map((d) => ({ value: d, label: t(`discipline.${d}`) }))}
            onChange={(discipline) => setConfig(node, { discipline })}
          />
        </Field>
        <Field label={t("queue.capacity")}>
          <NumberInput integer min={0} max={1e6} value={c.capacity} placeholder="∞" onClear={() => setConfig(node, { capacity: undefined })} onChange={(capacity) => setConfig(node, { capacity }, "cap")} />
        </Field>
        {c.capacity !== undefined && (
          <>
            <Field label={t("queue.when_full")}>
              <Select
                value={c.full_policy}
                options={[
                  { value: "balking", label: t("queue.balking") },
                  { value: "blocking", label: t("queue.blocking") },
                ]}
                onChange={(full_policy) => setConfig(node, { full_policy })}
              />
            </Field>
            {c.full_policy === "balking" && <DivertPicker scenario={scenario} self={node.id} label={t("queue.divert_balking")} value={c.divert_to} onChange={(divert_to) => setConfig(node, { divert_to })} />}
          </>
        )}
      </Section>
      <Section title={t("queue.reneging")}>
        <Toggle
          checked={!!c.reneging}
          label={t("queue.reneging_on")}
          onChange={(on) => setConfig(node, { reneging: on ? { patience: { type: "exponential", mean: 1800 } } : undefined })}
        />
        {c.reneging && (
          <>
            <DistributionEditor label={t("queue.patience")} value={c.reneging.patience} onChange={(patience) => setConfig(node, { reneging: { ...c.reneging, patience } }, "patience")} />
            <DivertPicker
              scenario={scenario}
              self={node.id}
              label={t("queue.divert_reneging")}
              value={c.reneging.divert_to}
              onChange={(divert_to) => c.reneging && setConfig(node, { reneging: divert_to ? { ...c.reneging, divert_to } : { patience: c.reneging.patience } })}
            />
          </>
        )}
      </Section>
    </>
  );
}

function DivertPicker({ scenario, self, label, value, onChange }: { scenario: Scenario; self: string; label: string; value?: string; onChange: (id?: string) => void }) {
  const t = useT();
  const options = scenario.nodes.filter((n) => n.id !== self && n.type !== "source" && n.type !== "resource_pool").map((n) => ({ value: n.id, label: n.name }));
  return (
    <Field label={label}>
      <Select value={value ?? ""} options={[{ value: "", label: t("queue.leaves") }, ...options]} onChange={(v) => onChange(v || undefined)} />
    </Field>
  );
}

// -------------------------------------------------------------------- server

function ServerForm({ node, scenario }: { node: NodeOf<"server">; scenario: Scenario }) {
  const t = useT();
  const c = node.config;
  const resources = c.resources ?? [];
  const overrides = c.service_overrides ?? [];
  return (
    <>
      <Section title={t("server.capacity")}>
        <CapacityFields node={node} scenario={scenario} label={t("server.channels")} />
        {c.schedule_id && (
          <Field label={t("server.shift_end")}>
            <Select
              value={c.shift_policy}
              options={[
                { value: "finish_current", label: t("server.finish_current") },
                { value: "preempt_resume", label: t("server.preempt_resume") },
              ]}
              onChange={(shift_policy) => setConfig(node, { shift_policy })}
            />
          </Field>
        )}
      </Section>
      <Section title={t("server.service")}>
        <TimesEditor
          scenario={scenario}
          label={t("server.service_time")}
          value={c.service}
          overrides={overrides}
          onChange={(service, merge) => setConfig(node, { service }, merge)}
          onOverrides={(service_overrides, merge) => setConfig(node, { service_overrides }, merge)}
        />
        <Toggle
          checked={!!c.priority_preemption}
          label={t("server.preemption")}
          hint={t("server.preemption_hint")}
          onChange={(on) => setConfig(node, { priority_preemption: on || undefined })}
        />
      </Section>
      <Section title={t("server.setup")} initial={!!c.setup}>
        <Toggle checked={!!c.setup} label={t("server.setup_on")} hint={t("server.setup_hint")} onChange={(on) => setConfig(node, { setup: on ? { type: "deterministic", value: 120 } : undefined })} />
        {c.setup && <DistributionEditor label={t("server.setup_time")} value={c.setup} onChange={(setup) => setConfig(node, { setup }, "setup")} />}
      </Section>
      <Section title={t("server.resources")} initial={resources.length > 0}>
        <NeedsEditor scenario={scenario} value={resources} onChange={(next, merge) => setConfig(node, { resources: next }, merge)} />
        {resources.length > 0 && (
          <Field label={t("server.resource_priority")} hint={t("field.priority_hint")}>
            <NumberInput integer min={-1000} max={1000} value={c.resource_priority} onChange={(resource_priority) => setConfig(node, { resource_priority }, "rp")} />
          </Field>
        )}
      </Section>
    </>
  );
}

function CapacityFields({ node, scenario, label }: { node: NodeOf<"server"> | NodeOf<"resource_pool">; scenario: Scenario; label: string }) {
  const t = useT();
  const id = node.config.schedule_id;
  return (
    <>
      <Segmented
        value={id ? "schedule" : "fixed"}
        options={[
          { value: "fixed", label: t("capacity.fixed") },
          { value: "schedule", label: t("capacity.schedule") },
        ]}
        onChange={(mode) => {
          if (mode === "fixed") setConfig(node, { schedule_id: undefined });
          else
            edit((g) => {
              let schedules = g.schedules;
              let s = schedules.find((x) => x.kind === "capacity");
              if (!s) {
                s = createSchedule(g, "capacity", t("schedule.shift"));
                schedules = [...schedules, s];
              }
              const schedule_id = s.id;
              return patchNode({ ...g, schedules }, node.id, (n) => ({ ...n, config: { ...n.config, schedule_id } }) as Node);
            });
        }}
      />
      {id ? (
        <SchedulePicker scenario={scenario} kind="capacity" value={id} onChange={(x) => setConfig(node, { schedule_id: x })} />
      ) : (
        <Field label={label}>
          <NumberInput integer min={0} max={1000} value={node.config.capacity} onChange={(capacity) => setConfig(node, { capacity }, "capacity")} />
        </Field>
      )}
    </>
  );
}

function PoolForm({ node, scenario }: { node: NodeOf<"resource_pool">; scenario: Scenario }) {
  const t = useT();
  const users = usersOfPool(scenario, node.id);
  return (
    <>
      <Section title={t("server.capacity")}>
        <CapacityFields node={node} scenario={scenario} label={t("pool.units")} />
      </Section>
      <Section title={t("pool.used_by")}>
        {users.length === 0 && <p className="note">{t("pool.unused")}</p>}
        {users.map((u) => (
          <button key={u.id} type="button" className="link-row" onClick={() => select({ nodes: [u.id], edges: [] })}>
            <Icon name={u.type} size={14} />
            {u.name}
          </button>
        ))}
      </Section>
    </>
  );
}

function SinkForm({ node }: { node: NodeOf<"sink"> }) {
  const t = useT();
  const c = node.config;
  return (
    <Section title={t("sink.exit")}>
      <Field label={t("sink.sla")} hint={t("sink.sla_hint")}>
        <DurationInput value={c.sla_target_sec} min={0.001} placeholder="–" onClear={() => setConfig(node, { sla_target_sec: undefined })} onChange={(v) => setConfig(node, { sla_target_sec: v }, "sla")} />
      </Field>
      <Toggle checked={c.counts_as_completed} label={t("sink.completed")} hint={t("sink.completed_hint")} onChange={(counts_as_completed) => setConfig(node, { counts_as_completed })} />
    </Section>
  );
}

// -------------------------------------------------------------------- router

function RouterForm({ node, scenario }: { node: NodeOf<"router">; scenario: Scenario }) {
  const t = useT();
  const c = node.config;
  return (
    <Section title={t("router.routing")}>
      <Field label={t("router.rule")}>
        <Select
          value={c.rule}
          options={(["probabilistic", "conditional", "join_shortest_queue", "round_robin", "overflow"] as const).map((r) => ({ value: r, label: t(`rule.${r}`) }))}
          onChange={(rule) => setConfig(node, { rule })}
        />
      </Field>
      <p className="note">{t(`rule.${c.rule}_text`)}</p>
      {c.rule === "overflow" && (
        <Field label={t("router.threshold")} hint={t("router.threshold_hint")}>
          <NumberInput integer min={0} max={1e6} value={c.overflow_threshold} placeholder={t("router.when_full")} onClear={() => setConfig(node, { overflow_threshold: undefined })} onChange={(v) => setConfig(node, { overflow_threshold: v }, "threshold")} />
        </Field>
      )}
      <OutgoingEdges from={node} scenario={scenario} />
    </Section>
  );
}

const copies = (n: Node) => n.type === "separate" && n.config.mode === "duplicate";
const ordered = (r: Node) => copies(r) || (r.type === "router" && (r.config.rule === "conditional" || r.config.rule === "overflow"));

/** Destinations of a node, in evaluation order when it matters. */
function OutgoingEdges({ from, scenario, current }: { from: Node; scenario: Scenario; current?: string }) {
  const t = useT();
  const f = useFormat();
  const out = scenario.edges.filter((e) => e.from === from.id);
  const total = out.reduce((a, e) => a + e.weight, 0);
  const weighted = !copies(from) && (from.type !== "router" || from.config.rule === "probabilistic");
  const swap = (i: number, j: number) =>
    edit((g) => {
      const edges = [...g.edges];
      const [a, b] = [edges.findIndex((e) => e.id === out[i].id), edges.findIndex((e) => e.id === out[j].id)];
      [edges[a], edges[b]] = [edges[b], edges[a]];
      return { ...g, edges };
    });
  if (!out.length) return <p className="note">{t("router.no_outputs")}</p>;
  return (
    <div className="outputs">
      {out.map((e, i) => (
        <div key={e.id} className={cx("output", e.id === current && "current")}>
          <button type="button" className="link-row" onClick={() => select({ nodes: [], edges: [e.id] })}>
            {ordered(from) && <b>{i + 1}</b>}
            <span>{scenario.nodes.find((n) => n.id === e.to)?.name}</span>
          </button>
          {weighted && (
            <>
              <NumberInput value={e.weight} label={t("field.weight")} onChange={(weight) => edit((g) => patchEdge(g, e.id, (x) => ({ ...x, weight })), { merge: `${e.id}:w` })} />
              <em>{total > 0 ? f.plain((e.weight / total) * 100, 1) : 0} %</em>
            </>
          )}
          {from.type === "router" && from.config.rule === "conditional" && <em>{e.condition ? conditionText(e.condition) : t("router.default")}</em>}
          {ordered(from) && (
            <>
              <Button icon="up" kind="ghost" small title={t("action.up")} disabled={i === 0} onClick={() => swap(i, i - 1)} />
              <Button icon="down" kind="ghost" small title={t("action.down")} disabled={i === out.length - 1} onClick={() => swap(i, i + 1)} />
            </>
          )}
        </div>
      ))}
    </div>
  );
}

function EdgeEditor({ edge, scenario }: { edge: Edge; scenario: Scenario }) {
  const t = useT();
  const from = scenario.nodes.find((n) => n.id === edge.from);
  const to = scenario.nodes.find((n) => n.id === edge.to);
  if (!from || !to) return null;
  const conditional = from.type === "router" && from.config.rule === "conditional";
  return (
    <>
      <div className="node-header">
        <span className="kind">
          <Icon name="right" size={14} />
          {t("edge.title")}
          <code>{edge.id}</code>
        </span>
        <p className="route">
          {[from, to].map((n, i) => (
            <button key={n.id} type="button" onClick={() => select({ nodes: [n.id], edges: [] })}>
              {i === 1 && <Icon name="right" size={12} />}
              {n.name}
            </button>
          ))}
        </p>
      </div>
      {conditional && <ConditionEditor edge={edge} scenario={scenario} />}
      <Section title={t("edge.from", { name: from.name })}>
        {from.type === "router" && <p className="note">{t(`rule.${from.config.rule}_text`)}</p>}
        {copies(from) && <p className="note">{t("separate.duplicate_text")}</p>}
        <OutgoingEdges from={from} scenario={scenario} current={edge.id} />
      </Section>
      <div className="padded">
        <Button icon="trash" kind="danger" small onClick={() => edit((g) => removeItems(g, [], [edge.id]))}>
          {t("edge.delete")}
        </Button>
      </div>
    </>
  );
}

function ConditionEditor({ edge, scenario }: { edge: Edge; scenario: Scenario }) {
  const t = useT();
  const c = edge.condition;
  const fields = attributesOf(scenario);
  const categories = categoriesOf(scenario);
  const set = (condition: Edge["condition"]) =>
    edit((g) =>
      patchEdge(g, edge.id, (e) => {
        const next = { ...e, condition };
        if (!condition?.clauses.length) delete next.condition;
        return next;
      }),
    );
  const setClause = (i: number, change: Partial<Clause>) => c && set({ ...c, clauses: c.clauses.map((x, k) => (k === i ? { ...x, ...change } : x)) });
  const fresh = (): Clause => ({ field: "category", op: "eq", value: categories[0] ?? "" });
  return (
    <Section title={t("edge.condition")}>
      {!c && <p className="note">{t("edge.is_default")}</p>}
      {c && c.clauses.length > 1 && (
        <Segmented
          value={c.combine}
          options={[
            { value: "all", label: t("edge.all") },
            { value: "any", label: t("edge.any") },
          ]}
          onChange={(combine) => set({ ...c, combine })}
        />
      )}
      {c?.clauses.map((x, i) => (
        <div className="clause" key={i}>
          <Select
            label={t("edge.field")}
            value={x.field}
            options={[...new Set([...fields, x.field])].map((v) => ({ value: v, label: v === "category" || v === "priority" ? t(`field.${v}`) : v }))}
            onChange={(field) => setClause(i, { field, value: field === "category" ? (categories[0] ?? "") : 0, op: field === "category" ? "eq" : x.op })}
          />
          <Select label={t("edge.operator")} value={x.op} options={(Object.keys(OPERATORS) as CompareOp[]).map((o) => ({ value: o, label: OPERATORS[o] }))} onChange={(op) => setClause(i, { op })} />
          {x.field === "category" && categories.length ? (
            <Select label={t("dist.p.value")} value={String(x.value)} options={[...new Set([...categories, String(x.value)])].map((v) => ({ value: v, label: v }))} onChange={(value) => setClause(i, { value })} />
          ) : (
            <ConstantInput value={x.value} onChange={(value) => setClause(i, { value })} />
          )}
          <Button icon="close" kind="ghost" small title={t("action.remove")} onClick={() => set({ ...c, clauses: c.clauses.filter((_, k) => k !== i) })} />
        </div>
      ))}
      <Button icon="plus" small onClick={() => set(c ? { ...c, clauses: [...c.clauses, fresh()] } : { combine: "all", clauses: [fresh()] })}>
        {t("edge.add_clause")}
      </Button>
    </Section>
  );
}

// ---------------------------------------------------------- costs & failures

function CostsAndFailures({ node }: { node: Node }) {
  const t = useT();
  const channels = hasUnits(node);
  const cost = (key: keyof CostConfig, unit: string) => (
    <Field label={t(`cost.${key}`)} hint={t(`cost.${key}_text`)} key={key}>
      <NumberInput value={node.cost[key] ?? 0} unit={unit} onChange={(v) => patch(node.id, (n) => ({ ...n, cost: { ...n.cost, [key]: v } }), key)} />
    </Field>
  );
  const hour = currencyUnit("h");
  return (
    <>
      <Section title={t("cost.title")}>
        {cost("fixed_per_hour", hour)}
        {channels && [cost("active_per_hour", hour), cost("idle_per_hour", hour)]}
        {node.type !== "source" && node.type !== "sink" && cost("per_use", currencyUnit())}
        {(node.type === "server" || node.type === "delay" || HOLDS.has(node.type)) && cost("holding_per_hour", hour)}
        {node.type === "queue" && cost("abandon_penalty", currencyUnit())}
        {node.type === "sink" && [cost("sla_penalty", currencyUnit()), cost("revenue_per_entity", currencyUnit())]}
        <p className="note">{t(channels ? "cost.note_channels" : "cost.note_node")}</p>
      </Section>
      {node.type === "server" && <FailuresForm node={node} />}
    </>
  );
}

function FailuresForm({ node }: { node: NodeOf<"server"> }) {
  const t = useT();
  const f = node.config.failures;
  return (
    <Section title={t("failures.title")}>
      <Toggle
        checked={!!f}
        label={t("failures.on")}
        onChange={(on) => setConfig(node, { failures: on ? { mtbf: { type: "exponential", mean: 24 * HOUR }, mttr: { type: "exponential", mean: 0.5 * HOUR } } : undefined })}
      />
      {f && (
        <>
          <DistributionEditor label="MTBF" value={f.mtbf} onChange={(mtbf) => setConfig(node, { failures: { ...f, mtbf } }, "mtbf")} />
          <DistributionEditor label="MTTR" value={f.mttr} onChange={(mttr) => setConfig(node, { failures: { ...f, mttr } }, "mttr")} />
          <p className="note">{t("failures.note")}</p>
        </>
      )}
    </Section>
  );
}

// ----------------------------------------------------------------- telemetry

function Figure({ label, value, tone, hint }: { label: string; value: string; tone?: "ok" | "warn" | "bad"; hint?: string }) {
  return (
    <div className="figure">
      <span>
        {tone && <i className={tone} />}
        {hint ? <Explain text={hint}>{label}</Explain> : label}
      </span>
      <b>{value}</b>
    </div>
  );
}
const tone = (u: number) => (u >= 0.85 ? "bad" : u >= 0.65 ? "warn" : "ok") as "bad" | "warn" | "ok";

function NodeTelemetry({ node, scenario }: { node: Node; scenario: Scenario }) {
  const t = useT();
  const f = useFormat();
  const x = useNodeFrame(node.id);
  const time = useHud((s) => s.time);
  const followed = useHud((s) => s.follow?.id);
  const stats = scenario.last_result?.nodes.find((n) => n.node_id === node.id);
  const station = hasUnits(node);
  const waits = station || HOLDS.has(node.type);
  if (!x || time === 0) {
    return (
      <>
        <p className="note padded">{t("telemetry.idle")}</p>
        {stats && <ResultSummary node={node} scenario={scenario} />}
      </>
    );
  }
  return (
    <>
      <Section title={t("telemetry.live")}>
        {station && (
          <>
            <Figure label={t("telemetry.utilization")} hint={t("help.utilization")} value={f.pct(x.u * 100)} tone={tone(x.u)} />
            <Figure label={t(node.type === "server" ? "telemetry.busy" : "telemetry.in_use")} value={`${x.b} / ${x.o}`} />
          </>
        )}
        {node.type === "delay" && <Figure label={t("telemetry.inside")} value={f.int(x.b)} />}
        {waits && <Figure label={t(station ? "telemetry.requests" : "telemetry.waiting")} value={f.int(x.q)} />}
        {waits && <Figure label={t("telemetry.wait")} hint={t("help.block_wait")} value={f.dur(x.w)} />}
        {node.type === "server" && (
          <>
            {x.blocked > 0 && <Figure label={t("telemetry.blocked")} hint={t("help.blocked")} value={f.int(x.blocked)} tone="bad" />}
            {x.starved > 0 && <Figure label={t("telemetry.starved")} hint={t("help.starved")} value={f.int(x.starved)} tone="warn" />}
            {x.down > 0 && <Figure label={t("telemetry.down")} value={f.int(x.down)} tone="bad" />}
          </>
        )}
        <Figure label={t(node.type === "source" ? "telemetry.created" : "telemetry.passed")} value={f.int(x.n)} />
        {x.l > 0 && <Figure label={t("telemetry.lost")} hint={t("help.abandon_pct")} value={f.int(x.l)} tone="warn" />}
        {(waits || node.type === "delay") && node.type !== "resource_pool" && <LiveTrend id={node.id} />}
      </Section>
      {x.t.length > 0 && (
        <Section title={t("follow.here")}>
          <div className="entities">
            {x.t.slice(0, 12).map(([category, id]) => (
              <button key={id} type="button" className={cx(followed === id && "active")} title={t("follow.hint")} onClick={() => liveControl({ follow: followed === id ? null : id })}>
                <i style={{ background: SERIES[category] ?? "var(--text-3)" }} />
                {id}
              </button>
            ))}
          </div>
        </Section>
      )}
      {stats && <ResultSummary node={node} scenario={scenario} />}
    </>
  );
}

/** Queue length over the last minute of playback. */
function LiveTrend({ id }: { id: string | null }) {
  const t = useT();
  // Re-render with every snapshot; the values live in the playback buffer.
  useHud((s) => s.time);
  return (
    <div className="trend">
      <span>{t(id ? "telemetry.trend_inside" : "telemetry.trend_wip")}</span>
      <Sparkline values={trendOf(id ?? "")} />
    </div>
  );
}

function ResultSummary({ node, scenario }: { node: Node; scenario: Scenario }) {
  const t = useT();
  const f = useFormat();
  const r = scenario.last_result;
  const s = r?.nodes.find((n) => n.node_id === node.id);
  const b = r?.bottlenecks.find((x) => x.node_id === node.id);
  if (!r || !s) return null;
  const ci = (e: { mean: number; ci_low: number; ci_high: number }, fmt: (v: number) => string) => `${fmt(e.mean)} ± ${fmt((e.ci_high - e.ci_low) / 2)}`;
  return (
    <Section title={t("telemetry.last_run", { n: r.config.replications })}>
      {scenario.result_stale && <p className="note warn">{t("mc.stale")}</p>}
      {hasUnits(node) && <Figure label={t("telemetry.utilization")} hint={t("help.utilization")} value={ci(s.utilization, (v) => f.num(v * 100)) + f.percent} tone={tone(s.utilization.mean)} />}
      {(hasUnits(node) || HOLDS.has(node.type)) && <Figure label={t("telemetry.wait")} hint={t("help.block_wait")} value={ci(s.wait_sec, (v) => f.num(f.durValue(v))) + ` ${f.unit}`} />}
      <Figure label={t("telemetry.served_rate")} hint={t("help.served_rate")} value={`${f.num(s.served_per_hour.mean)}/h`} />
      {s.cost_per_hour !== 0 && <Figure label={t("telemetry.cost")} value={`${f.money(s.cost_per_hour)}/h`} />}
      {b && <Figure label={t("bottleneck.score")} hint={t("help.score")} value={`${f.num(b.score, 0)} / 100`} tone={b.level === "healthy" ? "ok" : b.level === "pressure" ? "warn" : "bad"} />}
      {b?.cause && b.level !== "healthy" && <Figure label={t("bottleneck.cause")} value={t(`cause.${b.cause}`)} />}
    </Section>
  );
}

function GlobalTelemetry() {
  const t = useT();
  const f = useFormat();
  const k = useHud((s) => s.kpis);
  const time = useHud((s) => s.time);
  const warm = useHud((s) => s.warm);
  if (!k || time === 0) return <Empty icon="play" title={t("telemetry.idle")} />;
  return (
    <Section title={t("telemetry.global")}>
      {!warm && <p className="note">{t("telemetry.warming")}</p>}
      <Figure label="WIP" value={f.int(k.wip)} hint={kpiHelp("wip_mean", t)} />
      <Figure label={t("kpi.throughput")} hint={kpiHelp("throughput_per_hour", t)} value={`${f.num(k.throughput_per_hour)}/h`} />
      <Figure label={t("kpi.wait_mean")} hint={kpiHelp("wait_mean", t)} value={f.dur(k.wait_mean)} />
      <Figure label={t("kpi.wait_p95")} hint={kpiHelp("wait_p95", t)} value={f.dur(k.wait_p95)} />
      <Figure label={t("kpi.lead_mean")} hint={kpiHelp("lead_mean", t)} value={f.dur(k.lead_mean)} />
      <Figure label={t("kpi.total_cost_per_hour")} hint={kpiHelp("total_cost_per_hour", t)} value={k.cost_per_hour === null ? "–" : `${f.money(k.cost_per_hour)}/h`} />
      <Figure label={t("kpi.sla_pct")} hint={kpiHelp("sla_pct", t)} value={f.pct(k.sla_pct)} tone={k.sla_pct === null ? undefined : k.sla_pct >= 95 ? "ok" : k.sla_pct >= 85 ? "warn" : "bad"} />
      <Figure label={t("kpi.abandon_pct")} hint={kpiHelp("abandon_pct", t)} value={f.pct(k.abandon_pct)} />
      <Figure label={t("telemetry.completed")} value={f.int(k.completed)} />
      <Figure label={t("telemetry.events")} value={f.int(k.events)} />
      <LiveTrend id={null} />
    </Section>
  );
}

/** Document properties, shown when nothing is selected. */
function ModelProperties({ scenario }: { scenario: Scenario }) {
  const t = useT();
  const project = useApp((s) => s.project);
  const issues = useApp((s) => s.issues);
  const playing = useHud((s) => s.time > 0);
  if (!project) return null;
  return (
    <>
      {playing && hud.get().kpis && <GlobalTelemetry />}
      <Section title={t("model.title")}>
        <Field label={t("field.name")}>
          <TextInput value={project.meta.name} onChange={(name) => updateSettings({}, { name })} />
        </Field>
        {project.meta.description && <p className="note">{project.meta.description}</p>}
        <Figure label={t("scenario.active")} value={scenario.name} />
        <Figure label={t("left.blocks")} value={String(scenario.nodes.length)} />
        <Figure label={t("model.connections")} value={String(scenario.edges.length)} />
      </Section>
      {issues.length > 0 && (
        <Section title={t("model.validation")}>
          {issues.map((i, k) => (
            <button
              key={k}
              type="button"
              className={cx("note link", i.severity === "error" ? "bad" : "warn")}
              onClick={() => select({ nodes: i.node_id ? [i.node_id] : [], edges: i.edge_id && !i.node_id ? [i.edge_id] : [] })}
            >
              {issueText(i, scenario, t)}
            </button>
          ))}
        </Section>
      )}
      <Section title={t("model.shortcuts")} initial={!playing}>
        <dl className="shortcuts">
          {(
            [
              ["shortcut.pan", "Space"],
              ["shortcut.zoom", t("shortcut.wheel")],
              ["shortcut.multi", "Shift"],
              ["action.duplicate", "Ctrl+D"],
              ["action.delete", "Del"],
              ["action.undo", "Ctrl+Z"],
              ["studio.fit", "F"],
            ] as [Key, string][]
          ).map(([k, s]) => (
            <div key={k}>
              <dt>{t(k)}</dt>
              <dd>
                <kbd>{s}</kbd>
              </dd>
            </div>
          ))}
        </dl>
      </Section>
    </>
  );
}
