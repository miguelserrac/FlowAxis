import { useEffect, useId, useLayoutEffect, useRef, useState, type ReactNode } from "react";
import { createPortal } from "react-dom";
import { formatter, parseNumber, useFormat } from "../lib/format";
import { useApp } from "../lib/store";
import { Icon, type IconName } from "./icons";

export const cx = (...c: (string | false | null | undefined)[]) => c.filter(Boolean).join(" ");

/** The element edits text, so the shortcuts of the application must wait. */
export const isTyping = (el: EventTarget | null) =>
  el instanceof HTMLElement && (el.isContentEditable || el.tagName === "SELECT" || el.tagName === "TEXTAREA" || (el.tagName === "INPUT" && (el as HTMLInputElement).type === "text"));

export function Button({
  icon,
  children,
  kind = "plain",
  title,
  active,
  disabled,
  onClick,
  small,
  className,
}: {
  icon?: IconName;
  children?: ReactNode;
  kind?: "plain" | "primary" | "ghost" | "danger" | "mcp";
  title?: string;
  active?: boolean;
  disabled?: boolean;
  onClick?: () => void;
  small?: boolean;
  className?: string;
}) {
  return (
    <button
      type="button"
      className={cx("btn", kind, active && "active", small && "small", !children && "square", className)}
      title={title}
      aria-label={children ? undefined : title}
      aria-pressed={active}
      disabled={disabled}
      onClick={onClick}
    >
      {icon && <Icon name={icon} size={small ? 14 : 15} />}
      {children && <span>{children}</span>}
    </button>
  );
}

export function Field({ label, hint, children, wide }: { label: string; hint?: string; children: ReactNode; wide?: boolean }) {
  return (
    <label className={cx("field", wide && "wide")} title={hint}>
      <span className="field-label">{label}</span>
      {children}
    </label>
  );
}

const inputText = (v: number, locale: string) => {
  const s = String(Number(v.toPrecision(10)));
  return locale === "es" ? s.replace(".", ",") : s;
};

interface NumberProps {
  value: number | null | undefined;
  onChange: (v: number) => void;
  /** Makes an empty field valid. */
  onClear?: () => void;
  min?: number;
  max?: number;
  step?: number;
  integer?: boolean;
  unit?: string;
  /** Stored value for one displayed unit. */
  scale?: number;
  placeholder?: string;
  disabled?: boolean;
  label?: string;
}

/** Numeric field: commits on blur, Enter and the arrow keys. */
export function NumberInput({
  value,
  onChange,
  onClear,
  min = 0,
  max = 1e12,
  step,
  integer,
  unit,
  scale = 1,
  placeholder,
  disabled,
  label,
}: NumberProps) {
  const locale = useApp((s) => s.prefs.number_format);
  const shown = value === null || value === undefined ? "" : inputText(value / scale, locale);
  const [text, setText] = useState<string | null>(null);
  const invalid = text !== null && text.trim() !== "" && parseNumber(text) === null;

  const commit = (raw: string) => {
    setText(null);
    if (!raw.trim()) {
      if (onClear && value !== undefined && value !== null) onClear();
      return;
    }
    let v = parseNumber(raw);
    if (v === null) return;
    if (integer) v = Math.round(v);
    v = Math.min(max, Math.max(min, v));
    if (inputText(v, locale) !== shown) onChange(v * scale);
  };
  const nudge = (dir: number, big: boolean) => {
    const base = parseNumber(text ?? shown) ?? 0;
    const auto = integer ? 1 : Math.abs(base) >= 10 ? 1 : Math.abs(base) >= 1 ? 0.1 : 0.01;
    commit(inputText(base + dir * (step ?? auto) * (big ? 10 : 1), locale));
  };
  return (
    <span className={cx("input", invalid && "invalid", disabled && "disabled")}>
      <input
        type="text"
        inputMode="decimal"
        spellCheck={false}
        value={text ?? shown}
        placeholder={placeholder}
        disabled={disabled}
        aria-label={label}
        onChange={(e) => setText(e.target.value)}
        onFocus={(e) => e.target.select()}
        onBlur={(e) => text !== null && commit(e.target.value)}
        onKeyDown={(e) => {
          if (e.key === "Enter") commit(e.currentTarget.value);
          else if (e.key === "Escape") setText(null);
          else if (e.key === "ArrowUp" || e.key === "ArrowDown") {
            e.preventDefault();
            nudge(e.key === "ArrowUp" ? 1 : -1, e.shiftKey);
          }
        }}
      />
      {unit && <span className="input-unit">{unit}</span>}
    </span>
  );
}

/** Duration stored in seconds and edited in the unit of the project. */
export function DurationInput(p: Omit<NumberProps, "unit" | "scale">) {
  const f = useFormat();
  return <NumberInput {...p} unit={f.unit} scale={f.unitSec} />;
}

export function TextInput({
  value,
  onChange,
  placeholder,
  autoFocus,
  label,
  onDone,
}: {
  value: string;
  onChange: (v: string) => void;
  placeholder?: string;
  autoFocus?: boolean;
  label?: string;
  onDone?: () => void;
}) {
  const [text, setText] = useState<string | null>(null);
  const cancelled = useRef(false);
  const commit = () => {
    if (!cancelled.current && text !== null && text.trim() && text !== value) onChange(text.trim());
    cancelled.current = false;
    setText(null);
    onDone?.();
  };
  return (
    <span className="input">
      <input
        type="text"
        spellCheck={false}
        value={text ?? value}
        placeholder={placeholder}
        autoFocus={autoFocus}
        aria-label={label}
        onChange={(e) => setText(e.target.value)}
        onFocus={(e) => autoFocus && e.target.select()}
        onBlur={commit}
        onKeyDown={(e) => {
          e.stopPropagation();
          if (e.key === "Enter") e.currentTarget.blur();
          if (e.key === "Escape") {
            cancelled.current = true;
            e.currentTarget.blur();
          }
        }}
      />
    </span>
  );
}

export interface Option<T extends string> {
  value: T;
  label: string;
  disabled?: boolean;
}
export function Select<T extends string>({
  value,
  options,
  onChange,
  disabled,
  label,
}: {
  value: T;
  options: Option<T>[];
  onChange: (v: T) => void;
  disabled?: boolean;
  label?: string;
}) {
  return (
    <span className="select">
      <select value={value} disabled={disabled} aria-label={label} onChange={(e) => onChange(e.target.value as T)}>
        {options.map((o) => (
          <option key={o.value} value={o.value} disabled={o.disabled}>
            {o.label}
          </option>
        ))}
      </select>
      <Icon name="chevron" size={12} />
    </span>
  );
}

export function Segmented<T extends string>({
  value,
  options,
  onChange,
  label,
}: {
  value: T;
  options: (Option<T> & { title?: string })[];
  onChange: (v: T) => void;
  label?: string;
}) {
  return (
    <div className="segmented" role="radiogroup" aria-label={label}>
      {options.map((o) => (
        <button
          key={o.value}
          type="button"
          role="radio"
          aria-checked={o.value === value}
          className={cx(o.value === value && "active")}
          title={o.title}
          disabled={o.disabled}
          onClick={() => onChange(o.value)}
        >
          {o.label}
        </button>
      ))}
    </div>
  );
}

export function Toggle({ checked, onChange, label, hint }: { checked: boolean; onChange: (v: boolean) => void; label: string; hint?: string }) {
  return (
    <label className="toggle" title={hint}>
      <input type="checkbox" role="switch" checked={checked} onChange={(e) => onChange(e.target.checked)} />
      <span className="toggle-track" />
      <span>{label}</span>
    </label>
  );
}

export function Section({
  title,
  children,
  actions,
  initial = true,
}: {
  title: string;
  children: ReactNode;
  actions?: ReactNode;
  initial?: boolean;
}) {
  const [open, setOpen] = useState(initial);
  const id = useId();
  return (
    <section className={cx("section", open && "open")}>
      <header>
        <button type="button" className="section-title" aria-expanded={open} aria-controls={id} onClick={() => setOpen(!open)}>
          <Icon name="chevron" size={12} />
          {title}
        </button>
        {actions}
      </header>
      {open && (
        <div className="section-body" id={id}>
          {children}
        </div>
      )}
    </section>
  );
}

export interface MenuItem {
  label: string;
  icon?: IconName;
  shortcut?: string;
  danger?: boolean;
  disabled?: boolean;
  run: () => void;
}
export type MenuEntry = MenuItem | "separator";

/** Floating menu kept inside the window. */
export function Menu({ x, y, items, onClose }: { x: number; y: number; items: MenuEntry[]; onClose: () => void }) {
  const ref = useRef<HTMLDivElement>(null);
  const [at, setAt] = useState({ x, y });
  useLayoutEffect(() => {
    const r = ref.current?.getBoundingClientRect();
    if (r) setAt({ x: Math.min(x, innerWidth - r.width - 6), y: Math.min(y, innerHeight - r.height - 6) });
    ref.current?.focus();
  }, [x, y]);
  useEffect(() => {
    const close = (e: Event) => {
      if (!ref.current?.contains(e.target as globalThis.Node)) onClose();
    };
    const key = (e: KeyboardEvent) => e.key === "Escape" && onClose();
    addEventListener("pointerdown", close, true);
    addEventListener("keydown", key);
    addEventListener("blur", onClose);
    return () => {
      removeEventListener("pointerdown", close, true);
      removeEventListener("keydown", key);
      removeEventListener("blur", onClose);
    };
  }, [onClose]);
  return createPortal(
    <div className="menu acrylic" role="menu" ref={ref} tabIndex={-1} style={{ left: at.x, top: at.y }}>
      {items.map((m, i) =>
        m === "separator" ? (
          <hr key={i} />
        ) : (
          <button
            key={i}
            type="button"
            role="menuitem"
            className={cx(m.danger && "danger")}
            disabled={m.disabled}
            onClick={() => {
              onClose();
              m.run();
            }}
          >
            {m.icon ? <Icon name={m.icon} size={14} /> : <span className="icon-gap" />}
            <span>{m.label}</span>
            {m.shortcut && <kbd>{m.shortcut}</kbd>}
          </button>
        ),
      )}
    </div>,
    document.body,
  );
}

export function Modal({ title, children, actions, onClose }: { title: string; children: ReactNode; actions: ReactNode; onClose: () => void }) {
  const ref = useRef<HTMLDialogElement>(null);
  useEffect(() => {
    ref.current?.showModal();
  }, []);
  return (
    <dialog ref={ref} className="modal" onCancel={onClose} onClick={(e) => e.target === ref.current && onClose()}>
      <div className="modal-content">
        <h2>{title}</h2>
        <div className="modal-body">{children}</div>
        <footer>{actions}</footer>
      </div>
    </dialog>
  );
}

export function Empty({ icon, title, children }: { icon: IconName; title: string; children?: ReactNode }) {
  return (
    <div className="empty">
      <Icon name={icon} size={30} />
      <strong>{title}</strong>
      {children}
    </div>
  );
}

/** Vertical handle that resizes a docked panel. */
export function Resizer({ side, width, onChange, onDone }: { side: "left" | "right"; width: number; onChange: (w: number) => void; onDone: (w: number) => void }) {
  return (
    <div
      className={cx("resizer", side)}
      role="separator"
      aria-orientation="vertical"
      onPointerDown={(e) => {
        const [x, w] = [e.clientX, width];
        let last = w;
        const el = e.currentTarget;
        el.setPointerCapture(e.pointerId);
        const move = (m: PointerEvent) => {
          last = Math.round(w + (side === "left" ? m.clientX - x : x - m.clientX));
          onChange(last);
        };
        const up = () => {
          el.removeEventListener("pointermove", move);
          el.removeEventListener("lostpointercapture", up);
          if (last !== w) onDone(last);
        };
        el.addEventListener("pointermove", move);
        el.addEventListener("lostpointercapture", up);
      }}
    />
  );
}

export const currencyUnit = (per?: string) => {
  const c = formatter().currency || "¤";
  return per ? `${c}/${per}` : c;
};
