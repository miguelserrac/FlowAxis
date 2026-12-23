import { useEffect, useId, useRef, useState, type ReactNode } from "react";
import { createPortal } from "react-dom";
import type { Translate } from "../lib/i18n";
import type { KpiName } from "../lib/types";

/** What an indicator means and how to read it. */
export function kpiHelp(k: KpiName, t: Translate): string {
  const percentile = /^(lead|wait)_p(\d+)$/.exec(k);
  return percentile ? t(`help.${percentile[1] as "lead"}_p`, { n: percentile[2] }) : t(`help.${k as "sla_pct"}`);
}

const WIDTH = 250;

/** Name with an explanation on hover and on keyboard focus. */
export function Explain({ text, children }: { text: string; children: ReactNode }) {
  const id = useId();
  const ref = useRef<HTMLSpanElement>(null);
  const [at, setAt] = useState<{ left: number; top?: number; bottom?: number } | null>(null);
  const timer = useRef(0);
  const show = () => {
    const r = ref.current?.getBoundingClientRect();
    if (!r) return;
    const left = Math.max(8, Math.min(innerWidth - WIDTH - 8, r.left));
    setAt(r.bottom + 130 > innerHeight ? { left, bottom: innerHeight - r.top + 6 } : { left, top: r.bottom + 6 });
  };
  const hide = () => {
    clearTimeout(timer.current);
    setAt(null);
  };
  useEffect(() => () => clearTimeout(timer.current), []);
  // The text would stay behind when its name scrolls away.
  useEffect(() => {
    if (!at) return;
    addEventListener("scroll", hide, true);
    return () => removeEventListener("scroll", hide, true);
  }, [at]);
  return (
    <span
      ref={ref}
      className="explain"
      tabIndex={0}
      aria-describedby={at ? id : undefined}
      onPointerEnter={() => {
        clearTimeout(timer.current);
        timer.current = window.setTimeout(show, 280);
      }}
      onPointerLeave={hide}
      onFocus={(e) => e.currentTarget.matches(":focus-visible") && show()}
      onBlur={hide}
      onKeyDown={(e) => e.key === "Escape" && hide()}
    >
      {children}
      {at &&
        createPortal(
          <span id={id} role="tooltip" className="explanation" style={{ ...at, width: WIDTH }}>
            {text}
          </span>,
          document.body,
        )}
    </span>
  );
}
