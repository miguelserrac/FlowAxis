// Charts of the analysis views and of the detailed results.

import { useState } from "react";
import { useFormat } from "../lib/format";
import { useT } from "../lib/i18n";
import type { FitCandidate, FitReport } from "../lib/types";
import { linear, localPoint, niceMax, SERIES, ticks, Tooltip, useSize, XAxis, YAxis, type Tip } from "./plot";

const path = (pts: [number, number][]) => pts.map(([x, y], i) => `${i ? "L" : "M"}${x.toFixed(1)} ${y.toFixed(1)}`).join("");
const clip = (s: string, chars: number) => (s.length > chars ? `${s.slice(0, Math.max(1, chars - 1))}…` : s);
const CHAR = 6;

// ------------------------------------------------------------------- heat map

export interface HeatProps {
  rows: string[];
  columns: number;
  /** By row and column; null where there is nothing to show. */
  value: (row: number, col: number) => number | null;
  format: (v: number) => string;
  title: (row: number, col: number) => string;
  /** Labels under the columns, at a column boundary or centre. */
  ticks: { at: number; label: string }[];
  label: string;
  xTitle?: string;
  yTitle?: string;
  /** Top of the scale; the largest value by default. */
  max?: number;
  min?: number;
  /** Starts at the smallest value instead of zero. */
  tight?: boolean;
  /** Writes the value inside each cell. */
  text?: (v: number) => string;
  rowHeight?: number;
  /** Cell to outline. */
  mark?: [number, number];
  extra?: (row: number, col: number) => { label: string; value: string }[];
}
/** Matrix with one hue: the stronger, the higher the value. */
export function HeatMap({ rows, columns, value, format, title, ticks: xs, label, xTitle, yTitle, max, min, tight, text, rowHeight = 22, mark, extra }: HeatProps) {
  const [ref, width] = useSize();
  const [hover, setHover] = useState<[number, number] | null>(null);
  const all = rows.flatMap((_, r) => Array.from({ length: columns }, (_, c) => value(r, c))).filter((v): v is number => v !== null);
  const lo = tight && all.length ? Math.min(...all) : (min ?? 0);
  const hi = max ?? Math.max(...all, lo + 1e-12);
  const left = Math.min(150, Math.max(30, ...rows.map((r) => r.length * CHAR + 12)), Math.max(60, width * 0.3)) + (yTitle ? 16 : 0);
  // The last label is centred on the end of the axis.
  const [top, right] = [4, Math.max(6, ...xs.filter((k) => k.at === columns).map((k) => (k.label.length * CHAR) / 2 + 1))];
  const height = top + rows.length * rowHeight + 44;
  const x = linear([0, columns], [left, Math.max(left + 1, width - right)]);
  const cell = x(1) - x(0);
  const gap = cell > 9 ? 2 : cell > 5 ? 1 : 0;
  const strength = (v: number) => Math.round(8 + (text ? 57 : 92) * Math.min(1, Math.max(0, (v - lo) / (hi - lo || 1))));
  const paint = (v: number) => `color-mix(in srgb, var(--s1) ${strength(v)}%, var(--raised))`;
  const v = hover ? value(...hover) : null;
  const tip: Tip | null = hover
    ? {
        x: x(hover[1] + 0.5),
        y: top + hover[0] * rowHeight + (hover[0] < rows.length / 2 ? rowHeight + 34 : -4),
        title: title(...hover),
        rows: [{ label, value: v === null ? "–" : format(v), color: v === null ? undefined : paint(v) }, ...(extra?.(...hover) ?? [])],
      }
    : null;
  const bottom = top + rows.length * rowHeight;
  return (
    <div className="chart" ref={ref}>
      {width > 0 && (
        <svg
          width={width}
          height={height}
          role="img"
          aria-label={label}
          onPointerMove={(e) => {
            const [px, py] = localPoint(e);
            const [r, c] = [Math.floor((py - top) / rowHeight), Math.floor(x.invert(px))];
            setHover(r >= 0 && r < rows.length && c >= 0 && c < columns ? [r, c] : null);
          }}
          onPointerLeave={() => setHover(null)}
        >
          {rows.map((name, r) => (
            <g key={r}>
              <text className="tick" x={left - 7} y={top + (r + 0.5) * rowHeight + 3.5} textAnchor="end">
                {clip(name, Math.floor((left - 12 - (yTitle ? 16 : 0)) / CHAR))}
              </text>
              {Array.from({ length: columns }, (_, c) => {
                const v = value(r, c);
                return (
                  <g key={c}>
                    <rect
                      x={x(c)}
                      y={top + r * rowHeight}
                      width={Math.max(0.5, cell - gap)}
                      height={rowHeight - 2}
                      rx={gap === 2 ? 2 : 0}
                      fill={v === null ? "var(--bg)" : paint(v)}
                      stroke={hover?.[0] === r && hover[1] === c ? "var(--text)" : mark?.[0] === r && mark[1] === c ? "var(--text-2)" : "none"}
                    />
                    {v !== null && text && (
                      <text className="cell-value" x={x(c) + (cell - gap) / 2} y={top + (r + 0.5) * rowHeight + 2.5} textAnchor="middle">
                        {text(v)}
                      </text>
                    )}
                  </g>
                );
              })}
            </g>
          ))}
          {xs.map((k) => (
            <text key={k.at} className="tick" x={x(k.at)} y={bottom + 12} textAnchor="middle">
              {k.label}
            </text>
          ))}
          {yTitle && (
            <text className="axis-title" transform={`translate(10 ${top + (rows.length * rowHeight) / 2}) rotate(-90)`} textAnchor="middle">
              {yTitle}
            </text>
          )}
          {xTitle && (
            <text className="axis-title" x={left} y={height - 8}>
              {xTitle}
            </text>
          )}
          <g transform={`translate(${width - right - 90} ${height - 16})`}>
            <text className="tick" x={-6} y={8} textAnchor="end">
              {format(lo)}
            </text>
            {Array.from({ length: 10 }, (_, i) => (
              <rect key={i} x={i * 4} width={4} height={9} fill={paint(lo + ((hi - lo) * i) / 9)} />
            ))}
            <text className="tick" x={46} y={8}>
              {format(hi)}
            </text>
          </g>
        </svg>
      )}
      <Tooltip tip={tip} width={width} />
    </div>
  );
}

// ---------------------------------------------------------------------- lines

export interface LineSeries {
  name: string;
  color: string;
  y: (number | null)[];
  /** Interval around each point. */
  low?: (number | null)[];
  high?: (number | null)[];
  /** Each value holds until the next one. */
  step?: boolean;
}
export interface LineProps {
  x: number[];
  series: LineSeries[];
  format: (v: number) => string;
  axis: (v: number) => string;
  title: (i: number) => string;
  label: string;
  xTitle?: string;
  /** Own ticks instead of round numbers. */
  xTicks?: { at: number; label: string }[];
  xFormat?: (v: number) => string;
  marks?: { at: number; label: string }[];
  dots?: boolean;
  height?: number;
  /** The last value also holds for one more step. */
  until?: number;
}
export function LineChart({ x: xs, series, format, axis, title, label, xTitle, xTicks, xFormat, marks = [], dots, height = 270, until }: LineProps) {
  const [ref, width] = useSize();
  const [hover, setHover] = useState<number | null>(null);
  const [top, bottom, left, right] = [marks.length ? 22 : 10, xTitle ? 38 : 24, 54, 16];
  const values = series.flatMap((s) => [...s.y, ...(s.low ?? []), ...(s.high ?? [])]).filter((v): v is number => v !== null && v !== undefined);
  const [lo, hi] = [Math.min(...values, Infinity), Math.max(...values, -Infinity)];
  // Zero is part of the axis unless it would flatten the curve.
  const from = !Number.isFinite(lo) ? 0 : lo >= 0 ? (lo > 0.6 * hi ? lo - (hi - lo || hi) * 0.15 : 0) : lo * 1.05;
  const to = !Number.isFinite(hi) || hi === from ? from + 1 : from === 0 ? niceMax(hi) : hi + (hi - from) * 0.08;
  const end = until ?? xs[xs.length - 1] ?? 1;
  const first = xs[0] ?? 0;
  const x = linear([first, end > first ? end : first + 1], [left, Math.max(left + 1, width - right)]);
  const y = linear([from, to], [height - bottom, top]);
  const curve = (ys: (number | null)[], step?: boolean) => {
    let d = "";
    let on = false;
    ys.forEach((v, i) => {
      if (v === null || v === undefined) {
        on = false;
        return;
      }
      const at = x(xs[i]).toFixed(1);
      const h = y(v).toFixed(1);
      d += on ? (step ? `H${at}V${h}` : `L${at} ${h}`) : `M${at} ${h}`;
      if (step && i === ys.length - 1) d += `H${x(end).toFixed(1)}`;
      on = true;
    });
    return d;
  };
  const band = (s: LineSeries) => {
    const ok = xs.map((_, i) => i).filter((i) => s.low?.[i] != null && s.high?.[i] != null);
    if (ok.length < 2) return null;
    const line = (ys: (number | null)[]) => ok.map((i): [number, number] => [x(xs[i]), y(ys[i] as number)]);
    return `${path(line(s.high ?? []))}${path(line(s.low ?? []).reverse()).replace("M", "L")}z`;
  };
  const tip: Tip | null =
    hover !== null
      ? {
          x: x(xs[hover]),
          y: 32,
          title: title(hover),
          rows: series.map((s) => {
            const v = s.y[hover];
            const half = s.high?.[hover] != null && v != null ? ` ± ${format((s.high[hover] as number) - v)}` : "";
            return { label: s.name, value: v == null ? "–" : format(v) + half, color: s.color };
          }),
        }
      : null;
  return (
    <div className="chart" ref={ref}>
      {width > 0 && xs.length > 0 && (
        <svg
          width={width}
          height={height}
          role="img"
          aria-label={label}
          onPointerMove={(e) => {
            const at = x.invert(localPoint(e)[0]);
            let best = 0;
            xs.forEach((v, i) => {
              if (series[0]?.step ? v <= at : Math.abs(v - at) < Math.abs(xs[best] - at)) best = i;
            });
            setHover(best);
          }}
          onPointerLeave={() => setHover(null)}
        >
          <YAxis y={y} x0={left} x1={width - right} format={axis} count={4} />
          {series.map((s) => {
            const area = band(s);
            return area && <path key={s.name} d={area} fill={s.color} opacity={0.16} />;
          })}
          {marks.map((m) => {
            const px = x(m.at);
            const late = px > width - 110;
            return (
              <g key={m.label}>
                <line className="mark" x1={px} x2={px} y1={8} y2={height - bottom} />
                <text className="mark-label" x={px + (late ? -5 : 5)} y={14} textAnchor={late ? "end" : "start"}>
                  {m.label}
                </text>
              </g>
            );
          })}
          {series.map((s) => (
            <path key={s.name} className="curve" stroke={s.color} d={curve(s.y, s.step)} />
          ))}
          {dots && series.map((s) => s.y.map((v, i) => v !== null && <circle key={`${s.name}${i}`} className="ring" cx={x(xs[i])} cy={y(v)} r={4} fill={s.color} />))}
          {hover !== null && (
            <>
              <line className="crosshair" x1={x(xs[hover])} x2={x(xs[hover])} y1={top} y2={height - bottom} />
              {series.map((s) => {
                const v = s.y[hover];
                return v != null && <circle key={s.name} className="ring" cx={x(xs[hover])} cy={y(v)} r={4.5} fill={s.color} />;
              })}
            </>
          )}
          {xTicks ? (
            <g>
              {xTicks.map((k) => (
                <text key={k.at} className="tick" x={x(k.at)} y={height - bottom + 15} textAnchor="middle">
                  {k.label}
                </text>
              ))}
              {xTitle && (
                <text className="axis-title" x={(left + width - right) / 2} y={height - 6} textAnchor="middle">
                  {xTitle}
                </text>
              )}
            </g>
          ) : (
            <XAxis x={x} y={height - bottom} format={xFormat ?? axis} title={xTitle} />
          )}
        </svg>
      )}
      <Tooltip tip={tip} width={width} />
    </div>
  );
}

// -------------------------------------------------------------------- tornado

export interface TornadoRow {
  label: string;
  /** Indicator with the parameter at each end, and the end itself as text. */
  low: number | null;
  high: number | null;
  lowText: string;
  highText: string;
  /** False when chance explains the difference. */
  lowReal: boolean;
  highReal: boolean;
}
/** How far each assumption moves an indicator from its current value. */
export function TornadoChart({ rows, base, format, axis, names, label }: { rows: TornadoRow[]; base: number; format: (v: number) => string; axis: (v: number) => string; names: [string, string]; label: string }) {
  const t = useT();
  const [ref, width] = useSize();
  const [hover, setHover] = useState<number | null>(null);
  const left = Math.min(250, Math.max(110, width * 0.3));
  const right = 18;
  const rowH = 30;
  const top = 22;
  const height = top + rows.length * rowH + 26;
  const ends = rows.flatMap((r) => [r.low, r.high]).filter((v): v is number => v !== null);
  const [lo, hi] = [Math.min(base, ...ends), Math.max(base, ...ends)];
  const pad = (hi - lo || Math.abs(base) || 1) * 0.06;
  const x = linear([lo >= 0 ? Math.max(0, lo - pad) : lo - pad, hi + pad], [left, Math.max(left + 1, width - right)]);
  const bar = (v: number | null, color: string, real: boolean, y: number) => {
    if (v === null) return null;
    const [a, b] = [Math.min(x(base), x(v)), Math.max(x(base), x(v))];
    return <rect x={a} y={y} width={Math.max(1, b - a)} height={10} rx={2} fill={color} opacity={real ? 1 : 0.35} />;
  };
  const r = hover !== null ? rows[hover] : undefined;
  const row = (v: number | null, at: string, color: string, real: boolean) => ({ label: at, value: v === null ? "–" : `${format(v)}${real ? "" : ` (${t("sens.noise")})`}`, color });
  const tip: Tip | null = r
    ? { x: x(base), y: top + (hover ?? 0) * rowH + rowH + 26, title: r.label, rows: [row(r.low, r.lowText, SERIES[0], r.lowReal), row(r.high, r.highText, SERIES[1], r.highReal)] }
    : null;
  return (
    <div className="chart" ref={ref}>
      {width > 0 && (
        <svg width={width} height={height} role="img" aria-label={`${label}: ${names.join(", ")}`} onPointerLeave={() => setHover(null)}>
          {ticks(x.domain[0], x.domain[1], 5).map((v) => (
            <g key={v}>
              <line className="grid" x1={Math.round(x(v)) + 0.5} x2={Math.round(x(v)) + 0.5} y1={top} y2={height - 24} />
              <text className="tick" x={x(v)} y={height - 8} textAnchor="middle">
                {axis(v)}
              </text>
            </g>
          ))}
          {rows.map((r, i) => {
            const y = top + i * rowH;
            return (
              <g key={i} onPointerMove={() => setHover(i)}>
                <rect x={0} y={y} width={width} height={rowH} fill={hover === i ? "var(--hover)" : "transparent"} opacity={0.5} />
                <text className="row-label" x={left - 10} y={y + rowH / 2 + 4} textAnchor="end">
                  {clip(r.label, Math.floor((left - 14) / 5.9))}
                </text>
                {bar(r.low, SERIES[0], r.lowReal, y + 4)}
                {bar(r.high, SERIES[1], r.highReal, y + 16)}
              </g>
            );
          })}
          <line className="mark" x1={x(base)} x2={x(base)} y1={14} y2={height - 24} />
          <text className="mark-label" x={x(base)} y={10} textAnchor={x(base) > width - 80 ? "end" : x(base) < left + 50 ? "start" : "middle"}>
            {t("sens.now", { v: format(base) })}
          </text>
        </svg>
      )}
      <Tooltip tip={tip} width={width} />
    </div>
  );
}

// ------------------------------------------------------------------------ fit

/** Histogram of the data with the density of a candidate on top. */
export function FitChart({ report: r, candidate: c, label }: { report: FitReport; candidate?: FitCandidate; label: string }) {
  const t = useT();
  const f = useFormat();
  const [ref, width] = useSize();
  const [hover, setHover] = useState<number | null>(null);
  const [top, bottom, left, right, height] = [10, 38, 50, 14, 270];
  // Areas are compared as percentages of the observations in each bin.
  const share = (d: number) => d * r.bin_width * 100;
  const end = Math.max(r.bin_start + r.bins.length * r.bin_width, r.curve_x[r.curve_x.length - 1] ?? 0);
  const start = Math.min(r.bin_start, r.curve_x[0] ?? r.bin_start);
  const x = linear([start, end > start ? end : start + 1], [left, Math.max(left + 1, width - right)]);
  // A density that peaks at zero would flatten the bars.
  const tallest = Math.max(...r.bins.map(share), 1e-9);
  const yMax = niceMax(Math.max(tallest, Math.min(tallest * 1.35, ...(c ? [Math.max(...c.density.map(share))] : [0]))));
  const y = linear([0, yMax], [height - bottom, top]);
  const theory = (a: number, b: number) => {
    if (!c) return null;
    const inside = r.curve_x.map((v, i) => [v, c.density[i]]).filter(([v]) => v >= a && v <= b);
    return inside.length ? share(inside.reduce((s, p) => s + p[1], 0) / inside.length) : null;
  };
  const bin = hover !== null ? r.bins[hover] : undefined;
  const [a, b] = hover !== null ? [r.bin_start + hover * r.bin_width, r.bin_start + (hover + 1) * r.bin_width] : [0, 0];
  const fitted = hover !== null ? theory(a, b) : null;
  const tip: Tip | null =
    bin !== undefined
      ? {
          x: x((a + b) / 2),
          y: 32,
          title: `${f.dur(a, 2)} – ${f.dur(b, 2)}`,
          rows: [{ label: t("fit.data"), value: f.pct(share(bin), 1), color: SERIES[0] }, ...(fitted !== null ? [{ label, value: f.pct(fitted, 1), color: SERIES[1] }] : [])],
        }
      : null;
  return (
    <div className="chart" ref={ref}>
      {width > 0 && (
        <svg
          width={width}
          height={height}
          role="img"
          aria-label={`${t("fit.histogram")}: ${label}`}
          onPointerMove={(e) => {
            const i = Math.floor((x.invert(localPoint(e)[0]) - r.bin_start) / r.bin_width);
            setHover(i >= 0 && i < r.bins.length ? i : null);
          }}
          onPointerLeave={() => setHover(null)}
        >
          <YAxis y={y} x0={left} x1={width - right} format={(v) => `${f.axis(v)}${f.percent}`} />
          {r.bins.map((d, i) => {
            const [px, w] = [x(r.bin_start + i * r.bin_width) + 1, Math.max(1, x(r.bin_width) - x(0) - 2)];
            return <rect key={i} x={px} y={y(share(d))} width={w} height={Math.max(0, y(0) - y(share(d)))} rx={Math.min(2, w / 3)} fill={SERIES[0]} opacity={hover === null || hover === i ? 0.85 : 0.45} />;
          })}
          {c && <path className="curve" stroke={SERIES[1]} d={path(r.curve_x.map((v, i): [number, number] => [x(v), Math.max(top, y(share(c.density[i])))]))} />}
          <XAxis x={linear([f.durValue(x.domain[0]), f.durValue(x.domain[1])], [x(x.domain[0]), x(x.domain[1])])} y={height - bottom} format={f.axis} title={`${t("dist.p.value")} (${f.unit})`} />
        </svg>
      )}
      <Tooltip tip={tip} width={width} />
    </div>
  );
}

/** Quantiles of the data against those of a candidate: a match is a line. */
export function QQChart({ report: r, candidate: c, label }: { report: FitReport; candidate: FitCandidate; label: string }) {
  const t = useT();
  const f = useFormat();
  const [ref, width] = useSize();
  const [hover, setHover] = useState<number | null>(null);
  const [top, bottom, left, right, height] = [10, 38, 54, 14, 270];
  const top99 = Math.max(...r.observed, ...c.quantiles, 1e-9);
  const low = Math.min(...r.observed, ...c.quantiles);
  const from = low > 0.4 * top99 ? low * 0.95 : 0;
  const x = linear([from, top99 * 1.02], [left, Math.max(left + 1, width - right)]);
  const y = linear([from, top99 * 1.02], [height - bottom, top]);
  const own = (s: typeof x) => linear([f.durValue(s.domain[0]), f.durValue(s.domain[1])], [s(s.domain[0]), s(s.domain[1])]);
  const tip: Tip | null =
    hover !== null
      ? {
          x: x(c.quantiles[hover]),
          y: Math.max(30, y(r.observed[hover]) - 16),
          title: `P${f.plain((100 * (hover + 0.5)) / r.observed.length, 1)}`,
          rows: [
            { label: t("fit.data"), value: f.dur(r.observed[hover], 2) },
            { label, value: f.dur(c.quantiles[hover], 2) },
          ],
        }
      : null;
  return (
    <div className="chart" ref={ref}>
      {width > 0 && (
        <svg
          width={width}
          height={height}
          role="img"
          aria-label={`Q-Q: ${label}`}
          onPointerMove={(e) => {
            const [px, py] = localPoint(e);
            let best: number | null = null;
            let dist = 26 * 26;
            c.quantiles.forEach((q, i) => {
              const d = (x(q) - px) ** 2 + (y(r.observed[i]) - py) ** 2;
              if (d < dist) [best, dist] = [i, d];
            });
            setHover(best);
          }}
          onPointerLeave={() => setHover(null)}
        >
          <YAxis y={own(y)} x0={left} x1={width - right} format={f.axis} />
          <line className="mark" x1={x(from)} y1={y(from)} x2={x(x.domain[1])} y2={y(y.domain[1])} />
          {c.quantiles.map((q, i) => (
            <circle key={i} cx={x(q)} cy={y(r.observed[i])} r={hover === i ? 5 : 3} fill={SERIES[0]} opacity={hover === null || hover === i ? 0.8 : 0.45} />
          ))}
          <XAxis x={own(x)} y={height - bottom} format={f.axis} title={`${label} (${f.unit})`} />
        </svg>
      )}
      <Tooltip tip={tip} width={width} />
    </div>
  );
}

// -------------------------------------------------------------------- columns

/** Probability of each whole number. */
export function StatesChart({ values, mark, label }: { values: number[]; mark?: { at: number; label: string }; label: string }) {
  const t = useT();
  const f = useFormat();
  const [ref, width] = useSize();
  const [hover, setHover] = useState<number | null>(null);
  const [top, bottom, left, right, height] = [mark ? 22 : 10, 38, 50, 14, 230];
  const n = values.length;
  const x = linear([-0.5, n - 0.5], [left, Math.max(left + 1, width - right)]);
  const y = linear([0, niceMax(Math.max(...values, 1e-9) * 100)], [height - bottom, top]);
  const w = Math.max(1, Math.min(26, x(1) - x(0) - 2));
  const beyond = hover !== null ? values.slice(hover).reduce((a, b) => a + b, 0) : 0;
  const tip: Tip | null =
    hover !== null
      ? {
          x: x(hover),
          y: 32,
          title: t("calc.n_inside", { n: hover }),
          rows: [
            { label: t("dist.probability"), value: f.pct(values[hover] * 100, 2), color: SERIES[0] },
            { label: t("calc.at_least"), value: f.pct(Math.min(1, beyond) * 100, 2) },
          ],
        }
      : null;
  const at = mark ? x(mark.at + 0.5) : 0;
  return (
    <div className="chart" ref={ref}>
      {width > 0 && (
        <svg
          width={width}
          height={height}
          role="img"
          aria-label={label}
          onPointerMove={(e) => {
            const i = Math.round(x.invert(localPoint(e)[0]));
            setHover(i >= 0 && i < n ? i : null);
          }}
          onPointerLeave={() => setHover(null)}
        >
          <YAxis y={y} x0={left} x1={width - right} format={(v) => `${f.axis(v)}${f.percent}`} />
          {values.map((v, i) => {
            const h = Math.max(0, y(0) - y(v * 100));
            return <rect key={i} x={x(i) - w / 2} y={y(0) - h} width={w} height={h} rx={Math.min(2, w / 3)} fill={SERIES[0]} opacity={hover === null || hover === i ? 1 : 0.45} />;
          })}
          {mark && mark.at < n - 0.5 && (
            <g>
              <line className="mark" x1={at} x2={at} y1={8} y2={height - bottom} />
              <text className="mark-label" x={at + (at > width - 120 ? -5 : 5)} y={14} textAnchor={at > width - 120 ? "end" : "start"}>
                {mark.label}
              </text>
            </g>
          )}
          <g>
            {ticks(0, n - 1, 10)
              .filter(Number.isInteger)
              .map((v) => (
                <text key={v} className="tick" x={x(v)} y={height - bottom + 15} textAnchor="middle">
                  {v}
                </text>
              ))}
            <text className="axis-title" x={(left + width - right) / 2} y={height - 6} textAnchor="middle">
              {label}
            </text>
          </g>
        </svg>
      )}
      <Tooltip tip={tip} width={width} />
    </div>
  );
}
