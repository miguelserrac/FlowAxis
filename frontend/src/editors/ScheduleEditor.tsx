import { useMemo, useRef, useState } from "react";
import { useFormat } from "../lib/format";
import { useT } from "../lib/i18n";
import type { Schedule } from "../lib/types";
import { Button, cx, NumberInput } from "../ui/controls";

const DAYS = [0, 1, 2, 3, 4, 5, 6] as const;

/**
 * Weekly grid painted with the pointer: every cell is one hour. `compact` is
 * the version of the inspector.
 */
export function ScheduleEditor({ value, onChange, compact }: { value: Schedule; onChange: (values: number[]) => void; compact?: boolean }) {
  const t = useT();
  const f = useFormat();
  const peak = Math.max(1, ...value.values);
  const [brush, setBrush] = useState(() => Math.max(1, ...value.values));
  const [draft, setDraft] = useState<number[] | null>(null);
  const [hover, setHover] = useState<number | null>(null);
  const stroke = useRef<{ from: number; values: number[]; paint: number } | null>(null);
  const values = draft ?? value.values;
  const levels = useMemo(() => {
    const seen = [...new Set(value.values)].sort((a, b) => a - b);
    return seen.length <= 8 ? seen : [0, ...seen.slice(1).filter((_, i, a) => i % Math.ceil(a.length / 6) === 0)];
  }, [value.values]);

  /** Fills the rectangle between two cells. */
  const fill = (to: number) => {
    const s = stroke.current;
    if (!s) return;
    const [d0, h0, d1, h1] = [Math.floor(s.from / 24), s.from % 24, Math.floor(to / 24), to % 24];
    const next = [...s.values];
    for (let d = Math.min(d0, d1); d <= Math.max(d0, d1); d++) for (let h = Math.min(h0, h1); h <= Math.max(h0, h1); h++) next[d * 24 + h] = s.paint;
    setDraft(next);
  };
  const cellAt = (e: React.PointerEvent): number | null => {
    const el = document.elementFromPoint(e.clientX, e.clientY);
    const i = el instanceof HTMLElement ? el.dataset.slot : undefined;
    return i === undefined ? null : Number(i);
  };
  const end = () => {
    if (stroke.current && draft) onChange(draft);
    stroke.current = null;
    setDraft(null);
  };
  const copyDay = (day: number, to: readonly number[]) => {
    const row = value.values.slice(day * 24, day * 24 + 24);
    const next = [...value.values];
    for (const d of to) next.splice(d * 24, 24, ...row);
    onChange(next);
  };
  return (
    <div className={cx("schedule", compact && "compact")}>
      <div className="schedule-tools">
        <span className="field-label">{t("schedule.brush")}</span>
        <NumberInput value={brush} max={value.kind === "rate" ? 1e6 : 1000} integer={value.kind === "capacity"} label={t("schedule.brush")} unit={value.kind === "rate" ? "/h" : undefined} onChange={setBrush} />
        <div className="levels">
          {levels.map((l) => (
            <button key={l} type="button" className={cx(l === brush && "active")} onClick={() => setBrush(l)}>
              {f.plain(l, 1)}
            </button>
          ))}
        </div>
      </div>
      <div
        className="schedule-grid"
        role="grid"
        aria-label={value.name}
        onPointerDown={(e) => {
          const i = cellAt(e);
          if (i === null || e.button > 0) return;
          e.currentTarget.setPointerCapture(e.pointerId);
          // Painting over the same value clears it.
          stroke.current = { from: i, values: [...value.values], paint: value.values[i] === brush ? 0 : brush };
          fill(i);
        }}
        onPointerMove={(e) => {
          const i = cellAt(e);
          setHover(i);
          if (i !== null) fill(i);
        }}
        onPointerUp={end}
        onPointerCancel={end}
        onPointerLeave={() => !stroke.current && setHover(null)}
      >
        {!compact && (
          <>
            <span />
            {Array.from({ length: 24 }, (_, h) => (
              <span key={h} className="hour">
                {h % 2 === 0 ? h : ""}
              </span>
            ))}
            <span />
          </>
        )}
        {DAYS.map((d) => (
          <div className="schedule-row" key={d}>
            <span className="day">{t(`day.${d}`)}</span>
            {Array.from({ length: 24 }, (_, h) => {
              const i = d * 24 + h;
              const v = values[i];
              const share = v / Math.max(peak, brush);
              return (
                <i
                  key={h}
                  data-slot={i}
                  className={cx(h % 6 === 0 && "major")}
                  style={v > 0 ? { background: `color-mix(in srgb, var(--s1) ${Math.round(22 + 68 * share)}%, var(--raised))` } : undefined}
                >
                  {!compact && v > 0 ? f.plain(v, value.kind === "rate" ? 0 : 1) : ""}
                </i>
              );
            })}
            {!compact && (
              <span className="row-actions">
                <Button icon="down" kind="ghost" small title={t("schedule.copy_week")} onClick={() => copyDay(d, DAYS)} />
              </span>
            )}
          </div>
        ))}
      </div>
      <p className="schedule-info">
        {hover !== null
          ? `${t(`day.${Math.floor(hover / 24)}` as "day.0")} ${hover % 24}:00–${(hover % 24) + 1}:00 · ${f.plain(values[hover], 2)}${value.kind === "rate" ? "/h" : ""}`
          : value.kind === "rate"
            ? t("schedule.sum_rate", { n: f.plain(values.reduce((a, b) => a + b, 0), 0) })
            : t("schedule.sum_capacity", { n: f.plain(values.reduce((a, b) => a + b, 0), 0) })}
      </p>
    </div>
  );
}
