// Numbers, durations and calendar positions as text.

import { DICTIONARIES, type Lang } from "./i18n";
import { store, useApp } from "./store";
import type { Calendar, TimeUnit } from "./types";

export const UNIT_SECONDS: Record<TimeUnit, number> = { seconds: 1, minutes: 60, hours: 3600, days: 86400 };
export const UNIT_SYMBOL: Record<TimeUnit, string> = { seconds: "s", minutes: "min", hours: "h", days: "d" };

const formats = new Map<string, Intl.NumberFormat>();
function numberFormat(locale: "es" | "en", min: number, max: number) {
  const key = `${locale}${min}/${max}`;
  let f = formats.get(key);
  if (!f) {
    f = new Intl.NumberFormat(locale === "es" ? "es-ES" : "en-US", {
      minimumFractionDigits: min,
      maximumFractionDigits: max,
      useGrouping: "always" as never,
    });
    formats.set(key, f);
  }
  return f;
}

export interface Formatter {
  /** Fixed number of decimals from the preferences unless given. */
  num: (v: number | null | undefined, decimals?: number) => string;
  /** As many decimals as needed, up to `max`. */
  plain: (v: number, max?: number) => string;
  int: (v: number | null | undefined) => string;
  /** Compact axis label. */
  axis: (v: number) => string;
  /** Value already expressed as a percentage. */
  pct: (v: number | null | undefined, decimals?: number) => string;
  /** Percent sign as written after a number in the chosen format. */
  percent: string;
  /** Duration in the unit of the project. */
  dur: (sec: number | null | undefined, decimals?: number) => string;
  durValue: (sec: number) => number;
  money: (v: number | null | undefined, decimals?: number) => string;
  bytes: (v: number) => string;
  unit: string;
  unitSec: number;
  currency: string;
}

const NONE = "–";

function build(locale: "es" | "en", decimals: number, unit: TimeUnit, currency: string): Formatter {
  const ok = (v: number | null | undefined): v is number => v !== null && v !== undefined && Number.isFinite(v);
  const num: Formatter["num"] = (v, d = decimals) => (ok(v) ? numberFormat(locale, d, d).format(Math.abs(v) < 0.5 * 10 ** -d ? 0 : v) : NONE);
  const plain: Formatter["plain"] = (v, max = 4) => numberFormat(locale, 0, max).format(v);
  const unitSec = UNIT_SECONDS[unit];
  const symbol = UNIT_SYMBOL[unit];
  const percent = locale === "es" ? " %" : "%";
  return {
    num,
    plain,
    int: (v) => num(v, 0),
    axis: (v) => {
      const a = Math.abs(v);
      if (a >= 1e6) return `${plain(v / 1e6, 1)}M`;
      if (a >= 1e4) return `${plain(v / 1e3, 1)}k`;
      return plain(v, a >= 100 ? 0 : a >= 1 ? 2 : 3);
    },
    percent,
    pct: (v, d = decimals) => (ok(v) ? `${num(v, d)}${percent}` : NONE),
    dur: (s, d) => {
      if (!ok(s)) return NONE;
      const v = s / unitSec;
      return `${num(v, d ?? (Math.abs(v) > 0 && Math.abs(v) < 1 ? Math.max(2, decimals) : decimals))} ${symbol}`;
    },
    durValue: (s) => s / unitSec,
    money: (v, d = 2) => {
      if (!ok(v)) return NONE;
      const text = num(Math.abs(v), Math.abs(v) >= 10000 ? 0 : d);
      const sign = v < 0 && /[1-9]/.test(text) ? "−" : "";
      if (!currency) return sign + text;
      return locale === "es" ? `${sign}${text} ${currency}` : `${sign}${currency}${text}`;
    },
    bytes: (v) => (v >= 1048576 ? `${num(v / 1048576, 1)} MB` : `${num(v / 1024, 0)} KB`),
    unit: symbol,
    unitSec,
    currency,
  };
}

let cached: { key: string; f: Formatter } | null = null;
export function formatter(): Formatter {
  const { prefs, project } = store.get();
  const unit = project?.settings.time_unit ?? "minutes";
  const currency = project?.settings.currency ?? "€";
  const key = [prefs.number_format, prefs.decimals, unit, currency].join("|");
  if (cached?.key !== key) cached = { key, f: build(prefs.number_format, prefs.decimals, unit, currency) };
  return cached.f;
}
export const useFormat = (): Formatter => useApp(() => formatter());

const DAY_MS = 86400e3;
/** Midnight UTC of a YYYY-MM-DD date, or null. */
export function dateOf(text: string | undefined): number | null {
  const m = /^(\d{4})-(\d\d)-(\d\d)$/.exec(text ?? "");
  const at = m ? Date.UTC(+m[1], +m[2] - 1, +m[3]) : Number.NaN;
  return m && new Date(at).toISOString().slice(0, 10) === text ? at : null;
}

/** Position of a simulated instant: `Día 02 · Mié 14:22:10`, or its date. */
export function clockText(sec: number, cal: Calendar, lang: Lang): string {
  const d = DICTIONARIES[lang];
  const first = cal.enabled ? dateOf(cal.start_date) : null;
  if (first !== null) {
    const at = Math.floor(cal.start_hour * 3600 + sec);
    const day = new Date(first + Math.floor(at / 86400) * DAY_MS);
    const date = day.toLocaleDateString(lang === "es" ? "es-ES" : "en-GB", { day: "2-digit", month: "short", year: "numeric", timeZone: "UTC" });
    return `${d[`day.${(day.getUTCDay() + 6) % 7}` as "day.0"]} ${date} · ${new Date((at % 86400) * 1000).toISOString().slice(11, 19)}`;
  }
  const offset = cal.enabled ? cal.start_day * 86400 + cal.start_hour * 3600 : 0;
  const at = Math.floor(offset + sec);
  const pad = (n: number) => String(n).padStart(2, "0");
  const time = `${pad(Math.floor(at / 3600) % 24)}:${pad(Math.floor(at / 60) % 60)}:${pad(at % 60)}`;
  const day = Math.floor(at / 86400) - (cal.enabled ? cal.start_day : 0) + 1;
  const label = `${d["clock.day"]} ${pad(day)}`;
  return cal.enabled ? `${label} · ${d[`day.${Math.floor(at / 86400) % 7}` as "day.0"]} ${time}` : `${label} · ${time}`;
}

/** Simulated instant of a day (the first is 1) and a time of day. */
export function instantOf(day: number, hour: number, cal: Calendar): number {
  return Math.max(0, (day - 1) * 86400 + hour * 3600 - (cal.enabled ? cal.start_hour * 3600 : 0));
}
/** Day and time of day of an instant: the inverse of `instantOf`. */
export function dayAndHour(sec: number, cal: Calendar): [day: number, hour: number] {
  const at = sec + (cal.enabled ? cal.start_hour * 3600 : 0);
  return [Math.floor(at / 86400) + 1, (at % 86400) / 3600];
}

/** Parses user input in either decimal convention. */
export function parseNumber(text: string): number | null {
  let s = text.trim().replace(/[\s  ]/g, "").replace("−", "-");
  if (!s) return null;
  const comma = s.lastIndexOf(",");
  const dot = s.lastIndexOf(".");
  if (comma >= 0 && dot >= 0) s = comma > dot ? s.replace(/\./g, "").replace(",", ".") : s.replace(/,/g, "");
  else if (comma >= 0) s = s.replace(",", ".");
  const v = Number(s);
  return Number.isFinite(v) ? v : null;
}

/** Interval that names a common unit once: "4.4 – 6.9 min". */
export function between(low: string, high: string): string {
  const unit = /\D*$/.exec(low)![0];
  return `${unit && high.endsWith(unit) ? low.slice(0, -unit.length) : low} – ${high}`;
}
