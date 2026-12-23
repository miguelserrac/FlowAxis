import { formatter } from "../lib/format";
import type { useT } from "../lib/i18n";
import { capacityOf, meanOf, poolsOf } from "../lib/model";
import type { Assignment, CompareOp, Condition, Node, Scenario } from "../lib/types";

export const OPERATORS: Record<CompareOp, string> = { eq: "=", ne: "≠", gt: ">", ge: "≥", lt: "<", le: "≤" };

export const conditionText = (c: Condition) =>
  c.clauses.map((x) => `${x.field === "category" && x.op === "eq" ? "" : `${x.field} ${OPERATORS[x.op]} `}${x.value}`).join(c.combine === "all" ? " & " : " | ");

export function assignmentText(o: Assignment, t: ReturnType<typeof useT>): string {
  const target = o.target === "category" || o.target === "priority" ? t(`field.${o.target}`) : o.target;
  const value = typeof o.value === "object" ? t(`dist.${o.value.type}`) : String(o.value);
  if (o.op === "set") return `${target} = ${value}`;
  return `${target} ${o.op === "multiply" ? "×" : typeof o.value === "number" && o.value < 0 ? "" : "+"}${value}`;
}

/** One-line summary shown under the name of a node. */
export function nodeSubtitle(n: Node, sc: Scenario | null, t: ReturnType<typeof useT>): string {
  const f = formatter();
  const name = (id: string) => sc?.nodes.find((x) => x.id === id)?.name ?? "?";
  const schedule = (id?: string) => sc?.schedules.find((s) => s.id === id)?.name ?? "?";
  switch (n.type) {
    case "source": {
      const a = n.config.arrivals;
      if (a.type === "poisson") return `Poisson · ${f.plain(a.rate_per_hour, 1)}/h`;
      if (a.type === "nhpp") return `NHPP · ${schedule(a.schedule_id)}`;
      if (a.type === "appointments") return `${t("source.appointments")} · ${schedule(a.schedule_id)}`;
      if (a.type === "trace") return `${t("source.trace")} · ${f.int(a.times_sec.length)}`;
      return `${t(`dist.${a.distribution.type}`)} · ${f.dur(meanOf(a.distribution))}`;
    }
    case "queue":
      return [
        t(`discipline.${n.config.discipline}_short`),
        n.config.capacity !== undefined ? t(n.config.full_policy === "blocking" ? "queue.blocks" : "queue.rejects") : "∞",
        n.config.reneging ? t("queue.impatient") : "",
      ]
        .filter(Boolean)
        .join(" · ");
    case "server": {
      const c = sc ? capacityOf(sc, n) : n.config.capacity;
      return `${n.config.schedule_id ? "c(t)≤" : "c="}${c} · ${f.dur(meanOf(n.config.service))}`;
    }
    case "router":
      return t(`rule.${n.config.rule}`);
    case "resource_pool": {
      const c = sc ? capacityOf(sc, n) : n.config.capacity;
      return `${n.config.schedule_id ? "R(t)≤" : "R="}${c}`;
    }
    case "sink":
      return n.config.sla_target_sec !== undefined ? `SLA ${f.dur(n.config.sla_target_sec)}` : t(n.config.counts_as_completed ? "sink.exit" : "sink.loss");
    case "delay":
      return f.dur(meanOf(n.config.duration));
    case "seize":
      return n.config.resources.map((r) => `${r.units > 1 ? `${r.units} × ` : ""}${poolsOf(r).map(name).join(" / ")}`).join(" + ") || "–";
    case "release":
      return n.config.pools.map(name).join(", ") || t("release.all");
    case "assign":
      return n.config.operations.map((o) => assignmentText(o, t)).join(", ") || "–";
    case "batch":
      return `${t("batch.of", { n: n.config.size })}${n.config.max_wait_sec !== undefined ? ` · ≤ ${f.dur(n.config.max_wait_sec)}` : ""}`;
    case "separate":
      return n.config.mode === "split" ? t("separate.split_short") : t("separate.copies_short", { n: n.config.copies });
    case "assembly":
      return t(n.config.same_origin ? "assembly.same_short" : "assembly.any_short");
    case "gate":
      return n.config.schedule_id ? schedule(n.config.schedule_id) : t("gate.always");
  }
}
