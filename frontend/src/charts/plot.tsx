// Shared chart scaffolding: size, scales, axes, tooltip and table view.

import { useCallback, useRef, useState, type PointerEvent, type ReactNode } from "react";
import { exportChart, exportTable } from "../lib/exchange";
import { useT } from "../lib/i18n";
import { cx, Menu } from "../ui/controls";
import { Icon } from "../ui/icons";

export function useSize(): [(el: HTMLElement | null) => (() => void) | undefined, number] {
  const [width, setWidth] = useState(0);
  const ref = useCallback((el: HTMLElement | null) => {
    if (!el) return;
    const o = new ResizeObserver(([e]) => setWidth(Math.floor(e.contentRect.width)));
    o.observe(el);
    return () => o.disconnect();
  }, []);
  return [ref, width];
}

/** Round tick positions covering [min, max]. */
export function ticks(min: number, max: number, count = 5): number[] {
  const span = max - min;
  if (!(span > 0)) return [min];
  const raw = span / count;
  const mag = 10 ** Math.floor(Math.log10(raw));
  const step = [1, 2, 2.5, 5, 10].map((m) => m * mag).find((s) => s >= raw * 0.999) ?? raw;
  const out: number[] = [];
  for (let i = Math.ceil(min / step - 1e-9); i * step <= max + step * 1e-6; i++) out.push(Number((i * step).toPrecision(12)));
  return out;
}
/** Upper limit rounded up to the next tick. */
export function niceMax(max: number, count = 4): number {
  if (!(max > 0)) return 1;
  const t = ticks(0, max, count);
  const step = t[1] ?? max;
  return Math.ceil(max / step - 1e-9) * step;
}

export interface Margins {
  top: number;
  right: number;
  bottom: number;
  left: number;
}
export interface Scale {
  (v: number): number;
  invert: (p: number) => number;
  domain: [number, number];
}
export function linear(domain: [number, number], range: [number, number]): Scale {
  const k = (range[1] - range[0]) / (domain[1] - domain[0] || 1);
  const f = ((v: number) => range[0] + (v - domain[0]) * k) as Scale;
  f.invert = (p) => domain[0] + (p - range[0]) / (k || 1);
  f.domain = domain;
  return f;
}

export function YAxis({ y, x0, x1, format, count = 4 }: { y: Scale; x0: number; x1: number; format: (v: number) => string; count?: number }) {
  return (
    <g>
      {ticks(y.domain[0], y.domain[1], count).map((v) => (
        <g key={v}>
          <line className={v === y.domain[0] ? "axis" : "grid"} x1={x0} x2={x1} y1={Math.round(y(v)) + 0.5} y2={Math.round(y(v)) + 0.5} />
          <text className="tick" x={x0 - 7} y={y(v) + 3.5} textAnchor="end">
            {format(v)}
          </text>
        </g>
      ))}
    </g>
  );
}
export function XAxis({ x, y, format, title, count = 6 }: { x: Scale; y: number; format: (v: number) => string; title?: string; count?: number }) {
  const [a, b] = [x(x.domain[0]), x(x.domain[1])];
  return (
    <g>
      <line className="axis" x1={a} x2={b} y1={Math.round(y) + 0.5} y2={Math.round(y) + 0.5} />
      {ticks(x.domain[0], x.domain[1], count).map((v) => (
        <text key={v} className="tick" x={x(v)} y={y + 15} textAnchor="middle">
          {format(v)}
        </text>
      ))}
      {title && (
        <text className="axis-title" x={(a + b) / 2} y={y + 31} textAnchor="middle">
          {title}
        </text>
      )}
    </g>
  );
}

export interface TipRow {
  label: string;
  value: string;
  color?: string;
}
export interface Tip {
  x: number;
  y: number;
  title: string;
  rows: TipRow[];
}
export function Tooltip({ tip, width }: { tip: Tip | null; width: number }) {
  if (!tip) return null;
  const flip = tip.x > width * 0.6;
  return (
    <div className={cx("tip acrylic", flip && "flip")} style={{ left: tip.x, top: tip.y }}>
      <strong>{tip.title}</strong>
      {tip.rows.map((r) => (
        <div key={r.label}>
          {r.color && <i style={{ background: r.color }} />}
          <span>{r.label}</span>
          <b>{r.value}</b>
        </div>
      ))}
    </div>
  );
}

/** Pointer position relative to the SVG element. */
export const localPoint = (e: PointerEvent<SVGElement>): [number, number] => {
  const r = (e.currentTarget.ownerSVGElement ?? e.currentTarget).getBoundingClientRect();
  return [e.clientX - r.left, e.clientY - r.top];
};

export interface TableData {
  head: string[];
  rows: (string | number)[][];
}
export function ChartCard({
  title,
  subtitle,
  legend,
  controls,
  table,
  children,
  className,
}: {
  title: string;
  subtitle?: string;
  legend?: { label: string; color: string; shape?: "line" | "box" | "dot" }[];
  controls?: ReactNode;
  table?: () => TableData;
  children: ReactNode;
  className?: string;
}) {
  const t = useT();
  const [asTable, setAsTable] = useState(false);
  const data = asTable ? table?.() : undefined;
  const card = useRef<HTMLElement>(null);
  const [menu, setMenu] = useState<{ x: number; y: number } | null>(null);
  const picture = (kind: "svg" | "png") => () => card.current && void exportChart(card.current, title, kind);
  return (
    <section ref={card} className={cx("card chart-card", className)}>
      <header>
        <div>
          <h3>{title}</h3>
          {subtitle && <p>{subtitle}</p>}
        </div>
        <div className="card-actions">
          {controls}
          {table && (
            <button
              type="button"
              className={cx("btn ghost square small", asTable && "active")}
              title={t(asTable ? "chart.as_chart" : "chart.as_table")}
              aria-pressed={asTable}
              onClick={() => setAsTable(!asTable)}
            >
              <Icon name="table" size={14} />
            </button>
          )}
          <button
            type="button"
            className={cx("btn ghost square small", menu && "active")}
            title={t("chart.export")}
            aria-haspopup="menu"
            onClick={(e) => {
              const r = e.currentTarget.getBoundingClientRect();
              setMenu({ x: r.left, y: r.bottom + 4 });
            }}
          >
            <Icon name="export" size={14} />
          </button>
          {menu && (
            <Menu
              {...menu}
              items={[
                { label: t("chart.export_png"), disabled: !!data, run: picture("png") },
                { label: t("chart.export_svg"), disabled: !!data, run: picture("svg") },
                ...(table ? [{ label: t("chart.export_csv"), run: () => void exportTable(title, [table().head, ...table().rows]) }] : []),
              ]}
              onClose={() => setMenu(null)}
            />
          )}
        </div>
      </header>
      {legend && !data && (
        <div className="legend">
          {legend.map((l) => (
            <span key={l.label}>
              <i className={l.shape ?? "line"} style={{ background: l.color }} />
              {l.label}
            </span>
          ))}
        </div>
      )}
      {data ? (
        <div className="table-scroll">
          <table className="data">
            <thead>
              <tr>
                {data.head.map((h) => (
                  <th key={h}>{h}</th>
                ))}
              </tr>
            </thead>
            <tbody>
              {data.rows.map((r, i) => (
                <tr key={i}>
                  {r.map((c, j) => (
                    <td key={j}>{c}</td>
                  ))}
                </tr>
              ))}
            </tbody>
          </table>
        </div>
      ) : (
        children
      )}
    </section>
  );
}

export const SERIES = ["var(--s1)", "var(--s2)", "var(--s3)", "var(--s4)", "var(--s5)", "var(--s6)", "var(--s7)", "var(--s8)"];
