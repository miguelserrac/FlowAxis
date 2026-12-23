import { clockText, useFormat } from "../lib/format";
import { useT, type Translate } from "../lib/i18n";
import { live, useHud } from "../lib/live";
import { useApp, useScenario } from "../lib/store";
import type { NodeType, Scenario } from "../lib/types";
import { SERIES } from "../charts/plot";
import { Button } from "../ui/controls";
import { followEntity, reveal } from "./actions";

/** How a followed entity ended, from the last block where it was seen. */
export function fate(type: NodeType | undefined, t: Translate): string {
  if (type === "sink") return t("follow.completed");
  if (type === "assembly" || type === "batch") return t("follow.joined");
  return t("follow.left");
}

/** State, attributes and route of the entity that is being followed. */
export function FollowCard() {
  const t = useT();
  const f = useFormat();
  const follow = useHud((s) => s.follow);
  const time = useHud((s) => s.time);
  const scenario = useScenario();
  const calendar = useApp((s) => s.project?.settings.calendar);
  const lang = useApp((s) => s.prefs.lang);
  if (!follow || !scenario || !calendar || live.index?.scenario_id !== scenario.id) return null;
  const { now, route } = follow;
  const node = (i: number) => scenario.nodes.find((n) => n.id === live.index?.nodes[i]);
  const last = node(route.at(-1)?.[1] ?? -1);
  const at = now ? node(now.node) : last;
  return (
    <section className="follow acrylic" aria-label={t("follow.title", { id: follow.id })}>
      <header>
        <i style={{ background: now ? (SERIES[now.category] ?? "var(--text-3)") : "var(--text-3)" }} />
        <strong>{t("follow.title", { id: follow.id })}</strong>
        <Button icon="close" kind="ghost" small title={t("follow.stop")} onClick={() => followEntity(null)} />
      </header>
      <p>{now ? t(`doing.${now.doing}`, { block: at?.name ?? "" }) : `${fate(last?.type, t)}${follow.left === null ? "" : ` · ${clockText(follow.left, calendar, lang)}`}`}</p>
      <dl>
        <dt>{t("follow.inside")}</dt>
        <dd>{f.dur((follow.left ?? time) - follow.created_at)}</dd>
        {now && (
          <>
            <dt>{t("follow.waited")}</dt>
            <dd>{f.dur(now.waited)}</dd>
            <dt>{t("follow.worked")}</dt>
            <dd>{f.dur(now.worked)}</dd>
            <dt>{t("field.category")}</dt>
            <dd>{live.index?.categories[now.category] ?? "–"}</dd>
            <dt>{t("field.priority")}</dt>
            <dd>{f.num(now.priority)}</dd>
            {now.group > 0 && (
              <>
                <dt>{t("follow.group")}</dt>
                <dd>{f.int(now.group)}</dd>
              </>
            )}
            {now.attributes.map(([name, value]) => [<dt key={name}>{name}</dt>, <dd key={`${name}=`}>{typeof value === "number" ? f.num(value) : value}</dd>])}
            {now.held.map(([pool, units]) => [<dt key={pool}>{t("follow.holds")}</dt>, <dd key={`${pool}=`}>{`${units} × ${node(pool)?.name ?? ""}`}</dd>])}
          </>
        )}
      </dl>
      <Route route={route} scenario={scenario} />
    </section>
  );
}

function Route({ route, scenario }: { route: [number, number][]; scenario: Scenario }) {
  const t = useT();
  const calendar = useApp((s) => s.project?.settings.calendar);
  const lang = useApp((s) => s.prefs.lang);
  if (!calendar) return null;
  return (
    <ol aria-label={t("follow.route")}>
      {[...route].reverse().map(([at, i], k) => {
        const n = scenario.nodes.find((x) => x.id === live.index?.nodes[i]);
        return (
          <li key={route.length - k}>
            <button type="button" onClick={() => n && reveal(n.id)}>
              <span>{n?.name ?? "–"}</span>
              <time>{clockText(at, calendar, lang).split(" ").at(-1)}</time>
            </button>
          </li>
        );
      })}
    </ol>
  );
}
