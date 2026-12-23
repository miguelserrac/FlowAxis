import { useMemo, useState } from "react";
import { useFormat } from "../lib/format";
import { useT } from "../lib/i18n";
import type { Band, Candidate, DensityPreview, Histogram, OptimizeResult } from "../lib/types";
import { linear, localPoint, niceMax, SERIES, ticks, Tooltip, useSize, XAxis, YAxis, type Tip } from "./plot";

const line = (pts: [number, number][]) => pts.map(([x, y], i) => `${i ? "L" : "M"}${x.toFixed(1)} ${y.toFixed(1)}`).join("");

/** Bins that hold almost every observation; the tail is folded in the last. */
function visibleBins(h: Histogram, q = 0.995): number {
  const i = h.cdf.findIndex((c) => c >= q);
  return Math.max(4, i < 0 ? h.cdf.length : i + 1);
}

export interface Mark {
  label: string;
  value: number;
}

/** Histogram with its cumulative curve below, sharing the horizontal axis. */
export function HistogramChart({ data, marks, label }: { data: Histogram; marks: Mark[]; label: string }) {
  const t = useT();
  const f = useFormat();
  const [ref, width] = useSize();
  const [hover, setHover] = useState<number | null>(null);
  const n = visibleBins(data);
  // Neighbouring bins are merged so that bars keep a readable width.
  const group = Math.max(1, Math.ceil(n / Math.max(8, Math.floor((width - 70) / 7))));
  const bins = useMemo(() => {
    const out: { from: number; to: number; share: number; cdf: number }[] = [];
    for (let i = 0; i < n; i += group) {
      const end = Math.min(n, i + group);
      let share = 0;
      for (let j = i; j < end; j++) share += data.density[j] ?? 0;
      out.push({ from: i * data.bin_width, to: (i + group) * data.bin_width, share, cdf: data.cdf[end - 1] ?? 1 });
    }
    return out;
  }, [data, n, group]);
  const [H1, H2, gap] = [178, 74, 20];
  const top = 34;
  const [left, right] = [46, 12];
  const height = top + H1 + gap + H2 + 36;
  const maxX = bins.length * group * data.bin_width;
  const x = linear([0, maxX || 1], [left, Math.max(left + 1, width - right)]);
  const yMax = niceMax(Math.max(...bins.map((b) => b.share), 0) * 100);
  const y = linear([0, yMax], [top + H1, top]);
  const y2 = linear([0, 100], [top + H1 + gap + H2, top + H1 + gap]);
  const barW = Math.max(1, x(group * data.bin_width) - x(0) - (width > 500 ? 2 : 1));
  const shown = marks.filter((m) => m.value <= maxX && m.value >= 0).sort((a, b) => a.value - b.value);
  const b = hover !== null ? bins[hover] : undefined;
  const tip: Tip | null = b
    ? {
        x: x((b.from + b.to) / 2),
        y: top + 26,
        title: `${f.dur(b.from)} – ${f.dur(b.to)}`,
        rows: [
          { label: t("chart.share"), value: f.pct(b.share * 100, 1), color: SERIES[0] },
          { label: t("chart.cumulative"), value: f.pct(b.cdf * 100, 1), color: "var(--text-2)" },
        ],
      }
    : null;
  // Labels of nearby marks go to alternate rows.
  let lastX = -1e9;
  let row = 0;
  return (
    <div className="chart" ref={ref}>
      {width > 0 && (
        <svg
          width={width}
          height={height}
          role="img"
          aria-label={label}
          onPointerMove={(e) => {
            const i = Math.floor(x.invert(localPoint(e)[0]) / (group * data.bin_width));
            setHover(i >= 0 && i < bins.length ? i : null);
          }}
          onPointerLeave={() => setHover(null)}
        >
          <YAxis y={y} x0={left} x1={width - right} format={(v) => `${f.axis(v)}${f.percent}`} />
          {bins.map((d, i) => {
            const h = Math.max(0, y(0) - y(d.share * 100));
            const r = Math.min(3, h, barW / 2);
            const [bx, by] = [x(d.from) + 1, y(0) - h];
            return (
              <path
                key={i}
                d={`M${bx} ${y(0)}V${by + r}q0 ${-r} ${r} ${-r}h${barW - 2 * r}q${r} 0 ${r} ${r}V${y(0)}z`}
                fill={SERIES[0]}
                opacity={hover === null || hover === i ? 1 : 0.45}
              />
            );
          })}
          <YAxis y={y2} x0={left} x1={width - right} format={(v) => `${f.axis(v)}${f.percent}`} count={2} />
          <path className="curve" stroke="var(--text-2)" d={line([[x(0), y2(0)], ...bins.map((d): [number, number] => [x(d.to), y2(d.cdf * 100)])])} />
          {shown.map((m) => {
            const px = x(m.value);
            const text = `${m.label} ${f.dur(m.value)}`;
            const w = text.length * 5.8;
            row = px - lastX < w + 8 ? (row + 1) % 2 : 0;
            lastX = px;
            const end = px + w > width - right;
            return (
              <g key={m.label}>
                <line className="mark" x1={px} x2={px} y1={14 + row * 13} y2={top + H1 + gap + H2} />
                <text className="mark-label" x={px + (end ? -4 : 4)} y={12 + row * 13} textAnchor={end ? "end" : "start"}>
                  {text}
                </text>
              </g>
            );
          })}
          <XAxis x={linear([0, f.durValue(maxX) || 1], [x(0), x(maxX || 1)])} y={top + H1 + gap + H2} format={f.axis} title={`${label} (${f.unit})`} />
        </svg>
      )}
      <Tooltip tip={tip} width={width} />
    </div>
  );
}

/** Median line with a P10-P90 band across replications. */
export function BandChart({ band, bucketSec, warmupSec, format, axis, label }: { band: Band; bucketSec: number; warmupSec: number; format: (v: number) => string; axis: (v: number) => string; label: string }) {
  const t = useT();
  const f = useFormat();
  const [ref, width] = useSize();
  const [hover, setHover] = useState<number | null>(null);
  const n = band.p50.length;
  const [top, bottom, left, right] = [10, 36, 50, 14];
  const height = 340;
  const hours = (n * bucketSec) / 3600;
  const x = linear([0, hours], [left, Math.max(left + 1, width - right)]);
  const y = linear([0, niceMax(Math.max(...band.p90, 1e-9))], [height - bottom, top]);
  const at = (i: number) => x(((i + 0.5) * bucketSec) / 3600);
  const area = `${line(band.p90.map((v, i) => [at(i), y(v)]))}${band.p10
    .map((v, i) => [at(i), y(v)] as const)
    .reverse()
    .map(([a, b]) => `L${a.toFixed(1)} ${b.toFixed(1)}`)
    .join("")}z`;
  const days = hours >= 72;
  const xs = days ? linear([0, hours / 24], [x(0), x(hours)]) : x;
  const tip: Tip | null =
    hover !== null
      ? {
          x: at(hover),
          y: 30,
          title: `${f.plain((hover * bucketSec) / (days ? 86400 : 3600), 1)}–${f.plain(((hover + 1) * bucketSec) / (days ? 86400 : 3600), 1)} ${days ? "d" : "h"}`,
          rows: [
            { label: "P90", value: format(band.p90[hover]) },
            { label: t("chart.median"), value: format(band.p50[hover]), color: SERIES[0] },
            { label: "P10", value: format(band.p10[hover]) },
          ],
        }
      : null;
  return (
    <div className="chart" ref={ref}>
      {width > 0 && n > 0 && (
        <svg
          width={width}
          height={height}
          role="img"
          aria-label={label}
          onPointerMove={(e) => {
            const i = Math.floor((x.invert(localPoint(e)[0]) * 3600) / bucketSec);
            setHover(i >= 0 && i < n ? i : null);
          }}
          onPointerLeave={() => setHover(null)}
        >
          <YAxis y={y} x0={left} x1={width - right} format={axis} count={5} />
          {warmupSec > 0 && (
            <>
              <rect className="warmup" x={x(0)} y={top} width={x(Math.min(hours, warmupSec / 3600)) - x(0)} height={height - bottom - top} />
              <text className="tick" x={x(0) + 6} y={top + 12}>
                Warm-up
              </text>
            </>
          )}
          <path d={area} fill={SERIES[0]} opacity={0.18} />
          <path className="curve" stroke={SERIES[0]} d={line(band.p50.map((v, i) => [at(i), y(v)]))} />
          {hover !== null && (
            <>
              <line className="crosshair" x1={at(hover)} x2={at(hover)} y1={top} y2={height - bottom} />
              <circle cx={at(hover)} cy={y(band.p50[hover])} r={4} fill={SERIES[0]} className="ring" />
            </>
          )}
          <XAxis x={xs} y={height - bottom} format={(v) => f.plain(v, 1)} title={t(days ? "chart.time_days" : "chart.time_hours")} />
        </svg>
      )}
      <Tooltip tip={tip} width={width} />
    </div>
  );
}

/** Overlaid cumulative waiting distributions. */
export function WaitCurves({ items }: { items: { name: string; data: Histogram }[] }) {
  const t = useT();
  const f = useFormat();
  const [ref, width] = useSize();
  const [hover, setHover] = useState<number | null>(null);
  const [top, bottom, left, right] = [10, 36, 46, 14];
  const height = 270;
  const maxX = Math.max(...items.map((i) => visibleBins(i.data, 0.985) * i.data.bin_width), 1);
  const x = linear([0, maxX], [left, Math.max(left + 1, width - right)]);
  const y = linear([0, 100], [height - bottom, top]);
  const valueAt = (h: Histogram, sec: number) => {
    const p = sec / h.bin_width;
    const i = Math.floor(p);
    if (i >= h.cdf.length) return 100;
    const a = i > 0 ? h.cdf[i - 1] : 0;
    return (a + ((h.cdf[i] ?? 1) - a) * (p - i)) * 100;
  };
  const tip: Tip | null =
    hover !== null
      ? {
          x: x(hover),
          y: 40,
          title: `≤ ${f.dur(hover)}`,
          rows: items.map((i, k) => ({ label: i.name, value: f.pct(valueAt(i.data, hover), 1), color: SERIES[k] })),
        }
      : null;
  return (
    <div className="chart" ref={ref}>
      {width > 0 && (
        <svg
          width={width}
          height={height}
          role="img"
          aria-label={t("compare.waits")}
          onPointerMove={(e) => {
            const v = x.invert(localPoint(e)[0]);
            setHover(v >= 0 && v <= maxX ? v : null);
          }}
          onPointerLeave={() => setHover(null)}
        >
          <YAxis y={y} x0={left} x1={width - right} format={(v) => `${v}${f.percent}`} count={5} />
          {items.map((it, k) => {
            const n = Math.min(it.data.cdf.length, Math.ceil(maxX / it.data.bin_width));
            const pts: [number, number][] = [[x(0), y(0)]];
            for (let i = 0; i < n; i++) pts.push([x(Math.min(maxX, (i + 1) * it.data.bin_width)), y(it.data.cdf[i] * 100)]);
            if (n * it.data.bin_width < maxX) pts.push([x(maxX), y(100)]);
            return <path key={it.name} className="curve" stroke={SERIES[k]} d={line(pts)} />;
          })}
          {hover !== null && (
            <>
              <line className="crosshair" x1={x(hover)} x2={x(hover)} y1={top} y2={height - bottom} />
              {items.map((it, k) => (
                <circle key={it.name} cx={x(hover)} cy={y(valueAt(it.data, hover))} r={4} fill={SERIES[k]} className="ring" />
              ))}
            </>
          )}
          <XAxis x={linear([0, f.durValue(maxX)], [x(0), x(maxX)])} y={height - bottom} format={f.axis} title={`${t("kpi.wait")} (${f.unit})`} />
        </svg>
      )}
      <Tooltip tip={tip} width={width} />
    </div>
  );
}

/** Total cost per scenario split in its components. */
export function CostBars({ items, parts }: { items: { name: string; values: number[] }[]; parts: string[] }) {
  const f = useFormat();
  const [ref, width] = useSize();
  const [hover, setHover] = useState<[number, number] | null>(null);
  const totals = items.map((i) => i.values.reduce((a, b) => a + b, 0));
  const left = Math.min(170, Math.max(80, width * 0.24));
  const right = 92;
  const row = 40;
  const height = items.length * row + 30;
  const x = linear([0, niceMax(Math.max(...totals, 1e-9))], [left, Math.max(left + 1, width - right)]);
  const chars = Math.floor((left - 12) / 6.2);
  let tip: Tip | null = null;
  if (hover) {
    const it = items[hover[0]];
    tip = {
      x: x(totals[hover[0]] / 2),
      y: hover[0] * row + 44,
      title: it.name,
      rows: parts.map((p, k) => ({ label: p, value: `${f.money(it.values[k])}/h`, color: SERIES[k] })),
    };
  }
  return (
    <div className="chart" ref={ref}>
      {width > 0 && (
        <svg width={width} height={height} role="img" aria-label={parts.join(", ")} onPointerLeave={() => setHover(null)}>
          {ticks(0, x.domain[1], 5).map((v) => (
            <g key={v}>
              <line className={v === 0 ? "axis" : "grid"} x1={Math.round(x(v)) + 0.5} x2={Math.round(x(v)) + 0.5} y1={0} y2={height - 24} />
              <text className="tick" x={x(v)} y={height - 8} textAnchor="middle">
                {f.axis(v)}
              </text>
            </g>
          ))}
          {items.map((it, i) => {
            let acc = 0;
            const cy = i * row + row / 2 - 2;
            const last = it.values.reduce((p, v, k) => (v > 0 ? k : p), 0);
            return (
              <g key={i} onPointerMove={() => setHover([i, 0])}>
                <rect x={0} y={i * row} width={width} height={row} fill="transparent" />
                <text className="row-label" x={left - 10} y={cy + 4} textAnchor="end">
                  {it.name.length > chars ? `${it.name.slice(0, chars - 1)}…` : it.name}
                </text>
                {it.values.map((v, k) => {
                  const a = x(acc) + (acc > 0 ? 2 : 0);
                  acc += v;
                  const w = x(acc) - a;
                  if (w <= 0.5) return null;
                  const r = k === last ? Math.min(4, w) : 0;
                  return <path key={k} d={`M${a} ${cy - 10}h${w - r}q${r} 0 ${r} ${r}v${20 - 2 * r}q0 ${r} ${-r} ${r}h${-(w - r)}z`} fill={SERIES[k]} />;
                })}
                <text className="value-label" x={x(totals[i]) + 8} y={cy + 4}>
                  {f.money(totals[i])}/h
                </text>
              </g>
            );
          })}
        </svg>
      )}
      <Tooltip tip={tip} width={width} />
    </div>
  );
}

export type ParetoAxis = "wait" | "sla";
/** Cost against service level for every evaluated configuration. */
export function ParetoChart({ result, axis, selected, onSelect }: { result: OptimizeResult; axis: ParetoAxis; selected: number | null; onSelect: (i: number) => void }) {
  const t = useT();
  const f = useFormat();
  const [ref, width] = useSize();
  const [hover, setHover] = useState<number | null>(null);
  const [top, bottom, left, right] = [14, 40, 56, 20];
  const height = 400;
  const yOf = (c: Candidate) => (axis === "wait" ? f.durValue(c.wait_p95) : (c.out_of_sla_pct ?? 0));
  const frontOf = (c: Candidate) => (axis === "wait" ? c.pareto_wait : c.pareto_sla);
  const cs = result.candidates;
  const costs = cs.map((c) => c.cost_per_hour);
  const [lo, hi] = [Math.min(...costs), Math.max(...costs)];
  const pad = (hi - lo || 1) * 0.05;
  // Overloaded configurations can be orders of magnitude worse than the
  // front; those are drawn on the upper edge of the axis.
  const sorted = cs.map(yOf).sort((a, b) => a - b);
  const front = cs.map((c, i) => ({ c, i })).filter(({ c }) => frontOf(c));
  const typical = sorted[Math.floor(sorted.length * 0.75)] ?? 1;
  const knee = front.length > 2 ? front.map(({ c }) => yOf(c)).sort((a, b) => a - b)[Math.floor(front.length * 0.8)] : 0;
  // What matters happens around the recommended and current configurations.
  const near = Math.max(0, ...[result.recommended, result.current].map((i) => (i !== null && i !== undefined && cs[i] ? yOf(cs[i]) : 0))) * 3;
  const reach = Math.max(typical * 1.3, knee * 1.3);
  const top95 = Math.min(sorted[sorted.length - 1] ?? 1, near > 0 ? Math.min(near, reach) : reach);
  const yMax = niceMax(top95, 5);
  const clipped = cs.some((c) => yOf(c) > yMax);
  const x = linear([Math.max(0, lo - pad), hi + pad], [left, Math.max(left + 1, width - right)]);
  const y = linear([0, yMax], [height - bottom, top]);
  const py = (c: Candidate) => y(Math.min(yOf(c), yMax));
  const px = (c: Candidate) => x(c.cost_per_hour);
  const nearest = (mx: number, my: number) => {
    let best: number | null = null;
    let dist = 24 * 24;
    cs.forEach((c, i) => {
      const d = (px(c) - mx) ** 2 + (py(c) - my) ** 2 - (frontOf(c) ? 30 : 0);
      if (d < dist) [best, dist] = [i, d];
    });
    return best;
  };
  const cost = (v: number) => (result.cost_is_capacity ? f.plain(v, 1) : `${f.money(v)}/h`);
  const h = hover !== null ? cs[hover] : undefined;
  const tip: Tip | null = h
    ? {
        x: px(h),
        y: Math.max(20, py(h) - 20),
        title: hover === result.recommended ? t("optimize.recommended") : hover === result.current ? t("optimize.current") : t("optimize.config"),
        rows: [
          { label: t(result.cost_is_capacity ? "optimize.capacity" : "kpi.operating_cost_per_hour"), value: cost(h.cost_per_hour) },
          { label: t("kpi.wait_p95"), value: f.dur(h.wait_p95) },
          ...(h.out_of_sla_pct !== undefined ? [{ label: t("kpi.out_of_sla_pct"), value: f.pct(h.out_of_sla_pct) }] : []),
        ],
      }
    : null;
  const dot = (i: number, r: number, cls: string) => <circle key={`${cls}${i}`} className={cls} cx={px(cs[i])} cy={py(cs[i])} r={r} />;
  const special = (i: number | null, label: string, dy: number) => {
    if (i === null || !cs[i]) return null;
    const end = px(cs[i]) > width - 130;
    return (
      <text className="point-label" x={px(cs[i]) + (end ? -11 : 11)} y={py(cs[i]) + dy} textAnchor={end ? "end" : "start"}>
        {label}
      </text>
    );
  };
  // Above the frontier there is room, unless the current one is already there.
  const [best, now] = [result.recommended, result.current].map((i) => (i === null ? undefined : cs[i]));
  const crowded = !!best && !!now && best !== now && Math.abs(px(best) - px(now)) < 110 && Math.abs(py(best) - py(now)) < 18;
  return (
    <div className="chart" ref={ref}>
      {width > 0 && (
        <svg
          width={width}
          height={height}
          role="img"
          aria-label={t("optimize.pareto")}
          style={{ cursor: hover !== null ? "pointer" : undefined }}
          onPointerMove={(e) => setHover(nearest(...localPoint(e)))}
          onPointerLeave={() => setHover(null)}
          onClick={() => hover !== null && onSelect(hover)}
        >
          <YAxis y={y} x0={left} x1={width - right} format={(v) => `${v === yMax && clipped ? "≥ " : ""}${f.axis(v)}${axis === "sla" ? f.percent : ""}`} count={5} />
          {cs.map((c, i) => (frontOf(c) ? null : dot(i, 3.5, c.feasible ? "point" : "point out")))}
          <path className="curve" stroke={SERIES[0]} d={line(front.map(({ c }) => [px(c), py(c)]))} />
          {front.map(({ i }) => dot(i, 4.5, "point front"))}
          {result.current !== null && cs[result.current] && dot(result.current, 6, "point current")}
          {result.recommended !== null && cs[result.recommended] && dot(result.recommended, 6.5, "point recommended")}
          {selected !== null && cs[selected] && dot(selected, 10, "point selected")}
          {hover !== null && dot(hover, 9, "point hover")}
          {result.current !== result.recommended && special(result.current, t("optimize.current"), -9)}
          {special(result.recommended, t("optimize.recommended"), crowded ? 18 : -9)}
          <XAxis
            x={x}
            y={height - bottom}
            format={f.axis}
            title={result.cost_is_capacity ? t("optimize.capacity") : `${t("kpi.operating_cost_per_hour")} (${f.currency || "¤"}/h)`}
          />
        </svg>
      )}
      <Tooltip tip={tip} width={width} />
    </div>
  );
}

/** Small density curve of a distribution with its mean and 95th percentile. */
export function DensityChart({ data }: { data: DensityPreview }) {
  const t = useT();
  const f = useFormat();
  const [ref, width] = useSize();
  const [hover, setHover] = useState<number | null>(null);
  const height = 116;
  const pts = data.points;
  const first = pts[0]?.[0] ?? 0;
  const lastX = pts[pts.length - 1]?.[0] ?? 1;
  const single = lastX - first < 1e-9;
  const domain: [number, number] = single ? [0, Math.max(1e-6, first * 2)] : [Math.min(first, 0) || (first < lastX * 0.25 ? 0 : first), Math.max(lastX, data.p95 * 1.02)];
  const x = linear(domain, [8, Math.max(9, width - 8)]);
  const maxY = Math.max(...pts.map((p) => p[1]), 1e-12);
  const y = linear([0, maxY], [height - 20, 26]);
  const tone = "var(--s1)";
  const tip: Tip | null =
    hover !== null && pts[hover]
      ? { x: x(pts[hover][0]), y: 20, title: f.dur(pts[hover][0], 2), rows: data.discrete ? [{ label: t("dist.probability"), value: f.pct(pts[hover][1] * 100, 1) }] : [] }
      : null;
  // Mean reads to the left of its line and P95 to the right, unless there is no room.
  const meanLeft = x(data.mean) > 84;
  const p95Left = x(data.p95) > width - 78;
  const p95Low = p95Left && x(data.p95) - x(data.mean) < 78;
  return (
    <div className="chart density" ref={ref}>
      {width > 0 && pts.length > 0 && (
        <svg
          width={width}
          height={height}
          role="img"
          aria-label={t("dist.preview")}
          onPointerMove={(e) => {
            const v = x.invert(localPoint(e)[0]);
            let best = 0;
            pts.forEach((p, i) => {
              if (Math.abs(p[0] - v) < Math.abs(pts[best][0] - v)) best = i;
            });
            setHover(best);
          }}
          onPointerLeave={() => setHover(null)}
        >
          {data.discrete ? (
            pts.map((p, i) => (
              <g key={i}>
                <line x1={x(p[0])} x2={x(p[0])} y1={y(0)} y2={y(p[1])} stroke={tone} strokeWidth={2} />
                <circle cx={x(p[0])} cy={y(p[1])} r={4} fill={tone} />
              </g>
            ))
          ) : (
            <>
              <path d={`${line(pts.map((p) => [x(p[0]), y(p[1])]))}L${x(lastX)} ${y(0)}L${x(first)} ${y(0)}z`} fill={tone} opacity={0.14} />
              <path className="curve" stroke={tone} d={line(pts.map((p) => [x(p[0]), y(p[1])]))} />
            </>
          )}
          <line className="axis" x1={8} x2={width - 8} y1={y(0) + 0.5} y2={y(0) + 0.5} />
          <line className="mark" x1={x(data.mean)} x2={x(data.mean)} y1={p95Low ? 16 : 2} y2={y(0)} />
          <text className="mark-label" x={x(data.mean) + (p95Low ? 0 : meanLeft ? -5 : 5)} y={11} textAnchor={meanLeft ? "end" : "start"}>
            {t("chart.mean")} {f.plain(f.durValue(data.mean), 2)}
          </text>
          <line className="mark" x1={x(data.p95)} x2={x(data.p95)} y1={p95Low ? 16 : 2} y2={y(0)} />
          <text className="mark-label" x={p95Low ? width - 4 : x(data.p95) + (p95Left ? -5 : 5)} y={11} textAnchor={p95Left ? "end" : "start"}>
            P95 {f.plain(f.durValue(data.p95), 2)}
          </text>
          <text className="tick" x={8} y={height - 6}>
            {f.axis(f.durValue(domain[0]))}
          </text>
          <text className="tick" x={width - 8} y={height - 6} textAnchor="end">
            {f.axis(f.durValue(domain[1]))} {f.unit}
          </text>
        </svg>
      )}
      <Tooltip tip={tip} width={width} />
    </div>
  );
}

/** Recent evolution of a live figure. */
export function Sparkline({ values, height = 34 }: { values: number[]; height?: number }) {
  const [ref, width] = useSize();
  const max = Math.max(...values, 1);
  const pts = values.map((v, i): [number, number] => [(i / Math.max(1, values.length - 1)) * (width - 4) + 2, height - 3 - (v / max) * (height - 8)]);
  return (
    <div className="chart" ref={ref} aria-hidden="true">
      {width > 0 && values.length > 1 && (
        <svg width={width} height={height}>
          <path d={`${line(pts)}L${width - 2} ${height}L2 ${height}z`} fill="var(--s1)" opacity={0.12} />
          <path className="curve thin" stroke="var(--s1)" d={line(pts)} />
        </svg>
      )}
    </div>
  );
}
