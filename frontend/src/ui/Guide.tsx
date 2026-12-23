import { useEffect, useLayoutEffect, useRef, useState } from "react";
import { useT } from "../lib/i18n";
import { closeDialog, endTour, startTour, store, useApp } from "../lib/store";
import { Button, Modal } from "./controls";

const PARTS = ["build", "run", "measure", "decide", "read"] as const;

/** How to work with the application, in one page. */
export function QuickGuide() {
  const t = useT();
  return (
    <Modal
      wide
      title={t("cmd.guide")}
      onClose={closeDialog}
      actions={
        <>
          <Button icon="studio" onClick={startTour} disabled={!store.get().project}>
            {t("cmd.tour")}
          </Button>
          <Button kind="primary" onClick={closeDialog}>
            {t("action.close")}
          </Button>
        </>
      }
    >
      <p>{t("guide.intro")}</p>
      <ol className="guide">
        {PARTS.map((p) => (
          <li key={p}>
            <strong>{t(`guide.${p}`)}</strong>
            <p>{t(`guide.${p}_text`)}</p>
          </li>
        ))}
      </ol>
    </Modal>
  );
}

/** Steps of the tour and the part of the window that each one explains. */
export const TOUR = [
  { id: "blocks", target: ".dock.left .section" },
  { id: "canvas", target: ".studio" },
  { id: "inspector", target: ".dock.right .dock-content" },
  { id: "live", target: ".bar-group.live" },
  { id: "views", target: ".activity-bar" },
  { id: "help", target: ".menu-bar" },
] as const;

const WIDTH = 300;
const HEIGHT = 170;

/** Tour of the window, shown once and always optional. */
export function Tour() {
  const t = useT();
  const step = useApp((s) => s.tour);
  const view = useApp((s) => s.view);
  const card = useRef<HTMLDivElement>(null);
  const [box, setBox] = useState<DOMRect | null>(null);
  const [, resized] = useState(0);
  const item = step === null ? undefined : TOUR[step];
  useLayoutEffect(() => {
    const r = item ? (document.querySelector(item.target)?.getBoundingClientRect() ?? null) : null;
    // Measured after every render: only a real change may start another one.
    setBox((b) => (JSON.stringify(b) === JSON.stringify(r) ? b : r));
  });
  useEffect(() => {
    const f = () => resized((n) => n + 1);
    addEventListener("resize", f);
    return () => removeEventListener("resize", f);
  }, []);
  useEffect(() => card.current?.querySelector<HTMLElement>(".btn.primary")?.focus(), [step, box !== null]);
  // The steps point at the studio: another view ends the tour.
  useEffect(() => {
    if (step !== null && view !== "studio") endTour();
  }, [step, view]);
  if (step === null || !item || !box) return null;
  const go = (n: number) => (n >= TOUR.length ? endTour() : store.set({ tour: Math.max(0, n) }));
  const big = box.width > innerWidth / 2.5 && box.height > innerHeight / 2.5;
  const clamp = (v: number, max: number) => Math.max(10, Math.min(max, v));
  // Beside the part, below it, or inside when it is large.
  const beside = box.right + WIDTH + 24 < innerWidth ? box.right + 12 : box.left - WIDTH - 12;
  const [x, y] = big ? [box.left + (box.width - WIDTH) / 2, box.top + (box.height - HEIGHT) / 2] : box.height < 120 ? [box.left + 12, box.bottom + 12] : [beside, box.top + 12];
  return (
    <div className="tour" role="dialog" aria-modal="true" aria-label={t("cmd.tour")} onKeyDown={(e) => {
        if (e.key === "Escape") endTour();
        else if (e.key === "ArrowRight") go(step + 1);
        else if (e.key === "ArrowLeft") go(step - 1);
        else if (e.key === "Tab") {
          // The focus stays in the card.
          const all = [...(card.current?.querySelectorAll<HTMLElement>("button:not(:disabled)") ?? [])];
          const i = all.indexOf(document.activeElement as HTMLElement);
          all[(i + (e.shiftKey ? all.length - 1 : 1)) % all.length]?.focus();
        } else return;
        e.preventDefault();
        e.stopPropagation();
      }}>
      <div className="tour-hole" style={{ left: box.left - 4, top: box.top - 4, width: box.width + 8, height: box.height + 8 }} />
      <div ref={card} className="tour-card" style={{ width: WIDTH, left: clamp(x, innerWidth - WIDTH - 10), top: clamp(y, innerHeight - HEIGHT - 10) }}>
        <small>{t("tour.step", { n: step + 1, total: TOUR.length })}</small>
        <strong>{t(`tour.${item.id}`)}</strong>
        <p>{t(`tour.${item.id}_text`)}</p>
        <footer>
          <Button kind="ghost" onClick={endTour}>
            {t("tour.skip")}
          </Button>
          <span className="spacer" />
          {step > 0 && <Button onClick={() => go(step - 1)}>{t("tour.back")}</Button>}
          <Button kind="primary" onClick={() => go(step + 1)}>
            {t(step === TOUR.length - 1 ? "tour.end" : "tour.next")}
          </Button>
        </footer>
      </div>
    </div>
  );
}
