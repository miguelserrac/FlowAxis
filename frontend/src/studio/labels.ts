import { formatter } from "../lib/format";
import type { useT } from "../lib/i18n";
import { capacityOf, meanOf } from "../lib/model";
import type { CompareOp, Condition, Node, Scenario } from "../lib/types";

export const OPERATORS: Record<CompareOp, string> = { eq: "=", ne: "≠", gt: ">", ge: "≥", lt: "<", le: "≤" };

export const conditionText = (c: Condition) =>
  c.clauses.map((x) => `${x.field === "category" && x.op === "eq" ? "" : `${x.field} ${OPERATORS[x.op]} `}${x.value}`).join(c.combine === "all" ? " & " : " | ");

/** One-line summary shown under the name of a node. */
export function nodeSubtitle(n: Node, sc: Scenario | null, t: ReturnType<typeof useT>): string {
  const f = formatter();
  switch (n.type) {
    case "source": {
      const a = n.config.arrivals;
      if (a.type === "poisson") return `Poisson · ${f.plain(a.rate_per_hour, 1)}/h`;
      if (a.type === "nhpp") return `NHPP · ${sc?.schedules.find((s) => s.id === a.schedule_id)?.name ?? "?"}`;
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
  }
}
