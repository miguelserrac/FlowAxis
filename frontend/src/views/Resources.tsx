import { ScheduleEditor } from "../editors/ScheduleEditor";
import { useFormat } from "../lib/format";
import { useT } from "../lib/i18n";
import { capacityOf, createNode, createSchedule, freshId, freshName, patchNode, removeItems, usersOf } from "../lib/model";
import { edit, select, setView, store, useApp, useScenario } from "../lib/store";
import type { Node, NodeOf, Scenario, Schedule } from "../lib/types";
import { bounds } from "../studio/geometry";
import { Button, cx, Empty, NumberInput, Select, TextInput } from "../ui/controls";
import { Icon } from "../ui/icons";

export function Resources() {
  const scenario = useScenario();
  if (!scenario) return null;
  return (
    <div className="view">
      <div className="view-scroll stack">
        <Pools scenario={scenario} />
        <Schedules scenario={scenario} />
      </div>
    </div>
  );
}

function Pools({ scenario }: { scenario: Scenario }) {
  const t = useT();
  const f = useFormat();
  const pools = scenario.nodes.filter((n): n is NodeOf<"resource_pool"> => n.type === "resource_pool");
  const schedules = scenario.schedules.filter((s) => s.kind === "capacity");
  const patch = (id: string, change: (n: NodeOf<"resource_pool">) => Node, merge?: string) =>
    edit((g) => patchNode(g, id, (n) => (n.type === "resource_pool" ? change(n) : n)), { merge: merge && `${id}:${merge}` });
  const stats = (id: string) => scenario.last_result?.nodes.find((n) => n.node_id === id);
  return (
    <section className="card">
      <header>
        <div>
          <h3>{t("resources.pools")}</h3>
          <p>{t("resources.pools_text")}</p>
        </div>
        <Button
          icon="plus"
          onClick={() =>
            edit((g) => {
              const b = bounds(g.nodes);
              return { ...g, nodes: [...g.nodes, createNode(g, "resource_pool", t("node.resource_pool"), b?.x ?? 0, b ? b.y + b.h + 60 : 0)] };
            })
          }
        >
          {t("resources.add_pool")}
        </Button>
      </header>
      {pools.length === 0 ? (
        <p className="note padded">{t("resources.no_pools")}</p>
      ) : (
        <div className="table-scroll">
          <table className="data form">
            <thead>
              <tr>
                {["field.name", "resources.availability", "pool.units", "cost.fixed_per_hour", "pool.used_by", "telemetry.utilization"].map((k) => (
                  <th key={k}>{t(k as "field.name")}</th>
                ))}
                <th />
              </tr>
            </thead>
            <tbody>
              {pools.map((p) => {
                const users = scenario.nodes.filter((n) => n.type === "server" && n.config.resources?.some((r) => r.pool_id === p.id));
                const u = stats(p.id)?.utilization.mean;
                return (
                  <tr key={p.id}>
                    <td>
                      <TextInput value={p.name} label={t("field.name")} onChange={(name) => patch(p.id, (n) => ({ ...n, name }))} />
                    </td>
                    <td>
                      <Select
                        label={t("resources.availability")}
                        value={p.config.schedule_id ?? ""}
                        options={[{ value: "", label: t("capacity.fixed") }, ...schedules.map((s) => ({ value: s.id, label: s.name }))]}
                        onChange={(id) => patch(p.id, (n) => ({ ...n, config: id ? { ...n.config, schedule_id: id } : { capacity: n.config.capacity } }))}
                      />
                    </td>
                    <td>
                      {p.config.schedule_id ? (
                        <span className="muted">≤ {capacityOf(scenario, p)}</span>
                      ) : (
                        <NumberInput integer max={1000} value={p.config.capacity} label={t("pool.units")} onChange={(capacity) => patch(p.id, (n) => ({ ...n, config: { ...n.config, capacity } }), "cap")} />
                      )}
                    </td>
                    <td>
                      <NumberInput value={p.cost.fixed_per_hour} label={t("cost.fixed_per_hour")} onChange={(v) => patch(p.id, (n) => ({ ...n, cost: { ...n.cost, fixed_per_hour: v } }), "cost")} />
                    </td>
                    <td>{users.map((x) => x.name).join(", ") || <span className="muted">{t("pool.unused")}</span>}</td>
                    <td>{u !== undefined ? f.pct(u * 100) : "–"}</td>
                    <td className="row-buttons">
                      <Button
                        icon="studio"
                        kind="ghost"
                        small
                        title={t("resources.show")}
                        onClick={() => {
                          select({ nodes: [p.id], edges: [] });
                          setView("studio");
                        }}
                      />
                      <Button icon="trash" kind="ghost" small title={t("action.delete")} onClick={() => edit((g) => removeItems(g, [p.id], []))} />
                    </td>
                  </tr>
                );
              })}
            </tbody>
          </table>
        </div>
      )}
    </section>
  );
}

function Schedules({ scenario }: { scenario: Scenario }) {
  const t = useT();
  const id = useApp((s) => s.scheduleId);
  const current = scenario.schedules.find((s) => s.id === id) ?? scenario.schedules[0];
  const open = (scheduleId: string) => store.set({ scheduleId });
  const add = (kind: Schedule["kind"]) => {
    let created = "";
    edit((g) => {
      const s = createSchedule(g, kind, t(kind === "rate" ? "schedule.demand" : "schedule.shift"));
      created = s.id;
      return { ...g, schedules: [...g.schedules, s] };
    });
    if (created) open(created);
  };
  const set = (change: Partial<Schedule>, merge?: string) =>
    current && edit((g) => ({ ...g, schedules: g.schedules.map((s) => (s.id === current.id ? { ...s, ...change } : s)) }), { merge: merge && `${current.id}:${merge}` });
  const users = current ? usersOf(scenario, current.id) : [];
  return (
    <section className="card schedules">
      <header>
        <div>
          <h3>{t("schedule.title")}</h3>
          <p>{t("schedule.text")}</p>
        </div>
        <Button icon="plus" onClick={() => add("capacity")}>
          {t("schedule.shift")}
        </Button>
        <Button icon="plus" onClick={() => add("rate")}>
          {t("schedule.demand")}
        </Button>
      </header>
      {!current ? (
        <Empty icon="resources" title={t("schedule.empty")} />
      ) : (
        <div className="schedules-body">
          <ul>
            {scenario.schedules.map((s) => (
              <li key={s.id}>
                <button type="button" className={cx(s.id === current.id && "active")} onClick={() => open(s.id)}>
                  <Icon name={s.kind === "rate" ? "source" : "server"} size={14} />
                  <span>{s.name}</span>
                  <Strip values={s.values} />
                </button>
              </li>
            ))}
          </ul>
          <div className="schedule-detail">
            <div className="row">
              <TextInput value={current.name} label={t("field.name")} onChange={(name) => set({ name })} />
              <span className="muted">
                {t(current.kind === "rate" ? "schedule.kind_rate" : "schedule.kind_capacity")} · {users.length ? t("schedule.used_by", { names: users.map((n) => n.name).join(", ") }) : t("schedule.unused")}
              </span>
              <Button
                icon="copy"
                kind="ghost"
                small
                title={t("action.duplicate")}
                onClick={() => {
                  let copy = "";
                  edit((g) => {
                    copy = freshId("schedule", g.schedules.map((s) => s.id));
                    return { ...g, schedules: [...g.schedules, { ...current, id: copy, name: freshName(current.name, g.schedules.map((s) => s.name)) }] };
                  });
                  if (copy) open(copy);
                }}
              />
              <Button icon="trash" kind="ghost" small title={t("action.delete")} onClick={() => edit((g) => ({ ...g, schedules: g.schedules.filter((s) => s.id !== current.id) }))} />
            </div>
            <ScheduleEditor key={current.id} value={current} onChange={(values) => set({ values })} />
            <p className="note">{t("schedule.help")}</p>
          </div>
        </div>
      )}
    </section>
  );
}

/** Week at a glance. */
function Strip({ values }: { values: number[] }) {
  const max = Math.max(1, ...values);
  return (
    <svg viewBox="0 0 168 20" preserveAspectRatio="none" aria-hidden="true">
      <path d={`M0 20${values.map((v, i) => `V${(20 - (v / max) * 19).toFixed(1)}H${i + 1}`).join("")}V20z`} fill="var(--s1)" opacity=".7" />
    </svg>
  );
}
