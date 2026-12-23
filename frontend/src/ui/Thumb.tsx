import type { Thumbnail } from "../lib/types";
import { SIZES } from "../studio/geometry";
import { Icon } from "./icons";

const [W, H] = SIZES.queue;

/** Miniature of a diagram, drawn from the position of its blocks. */
export function Thumb({ thumb, height = 74 }: { thumb: Thumbnail; height?: number }) {
  const { nodes, edges } = thumb;
  if (!nodes.length) {
    return (
      <span className="thumb blank" style={{ height }}>
        <Icon name="plus" size={18} />
      </span>
    );
  }
  const [xs, ys] = [nodes.map((n) => n[1]), nodes.map((n) => n[2])];
  const [x, y] = [Math.min(...xs) - 30, Math.min(...ys) - 30];
  const [w, h] = [Math.max(...xs) + W + 30 - x, Math.max(...ys) + H + 30 - y];
  // Blocks and lines keep a visible size however large the model is.
  const stroke = Math.max(5, w / 130);
  return (
    <span className="thumb" style={{ height }}>
      <svg viewBox={`${x} ${y} ${w} ${h}`} preserveAspectRatio="xMidYMid meet" aria-hidden="true">
        {edges.map(([a, b], i) => {
          const [p, q] = [nodes[a], nodes[b]];
          if (!p || !q) return null;
          const [x1, y1, x2, y2] = [p[1] + W, p[2] + H / 2, q[1], q[2] + H / 2];
          const r = Math.max(40, Math.abs(x2 - x1) / 2);
          return <path key={i} d={`M${x1} ${y1}C${x1 + r} ${y1} ${x2 - r} ${y2} ${x2} ${y2}`} strokeWidth={stroke} />;
        })}
        {nodes.map(([type, nx, ny], i) => (
          <rect key={i} className={type} x={nx} y={ny} width={W} height={H} rx={14} />
        ))}
      </svg>
    </span>
  );
}
