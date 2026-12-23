import { useApp, updateSettings } from "../lib/store";
import { dateOf } from "../lib/format";
import { useT } from "../lib/i18n";
import type { Calendar, SpecialDay } from "../lib/types";
import { Button, Field, NumberInput, Select, TextInput, Toggle } from "../ui/controls";

const MONTHS = Array.from({ length: 12 }, (_, i) => i);

/** The picker needs a year, also for a date that repeats. */
const shown = (date: string, first: string) => {
  const own = `${first.slice(0, 4)}-${date}`;
  return !yearly(date) ? date : dateOf(own) === null ? `2024-${date}` : own;
};
const yearly = (date: string) => date.length === 5;

/** Start date, months and special days. */
export function YearSettings({ calendar: cal }: { calendar: Calendar }) {
  const t = useT();
  const lang = useApp((s) => s.prefs.lang);
  const set = (change: Partial<Calendar>) => {
    const next = { ...cal, ...change };
    if (!next.start_date) delete next.start_date;
    if (!next.monthly?.length) delete next.monthly;
    if (!next.special_days?.length) delete next.special_days;
    updateSettings({ calendar: next });
  };
  const days = cal.special_days ?? [];
  const setDay = (i: number, change: Partial<SpecialDay>) =>
    set({
      special_days: days.map((d, k) => {
        if (k !== i) return d;
        const next = { ...d, ...change };
        if (next.follows === undefined) delete next.follows;
        return next;
      }),
    });
  const month = (i: number) => new Date(Date.UTC(2024, i, 1)).toLocaleDateString(lang === "es" ? "es-ES" : "en-GB", { month: "short", timeZone: "UTC" });
  const today = () => new Date().toLocaleDateString("sv-SE");
  return (
    <div className="year">
      <div className="settings-grid">
        <Toggle checked={!!cal.start_date} label={t("year.dates")} hint={t("year.dates_hint")} onChange={(on) => set({ start_date: on ? today() : undefined })} />
        {cal.start_date && (
          <Field label={t("year.start_date")}>
            <DateInput value={cal.start_date} label={t("year.start_date")} onChange={(start_date) => set({ start_date })} />
          </Field>
        )}
        {cal.start_date && (
          <Toggle checked={!!cal.monthly?.length} label={t("year.monthly")} hint={t("year.monthly_hint")} onChange={(on) => set({ monthly: on ? MONTHS.map(() => 1) : undefined })} />
        )}
      </div>
      {cal.start_date && !!cal.monthly?.length && (
        <div className="months">
          {MONTHS.map((i) => (
            <Field key={i} label={month(i)}>
              <NumberInput max={20} step={0.05} unit="×" value={cal.monthly?.[i] ?? 1} onChange={(v) => set({ monthly: MONTHS.map((k) => (k === i ? v : (cal.monthly?.[k] ?? 1))) })} />
            </Field>
          ))}
        </div>
      )}
      {cal.start_date && (
        <div className="special-days">
          <p className="note">{t("year.special_text")}</p>
          {days.length > 0 && (
            <div className="table-scroll">
              <table className="data form">
                <thead>
                  <tr>
                    <th>{t("year.date")}</th>
                    <th>{t("year.every_year")}</th>
                    <th>{t("field.name")}</th>
                    <th>{t("year.follows")}</th>
                    <th>{t("year.demand")}</th>
                    <th>{t("year.capacity")}</th>
                    <th />
                  </tr>
                </thead>
                <tbody>
                  {days.map((d, i) => (
                    <tr key={i}>
                      <td>
                        <DateInput value={shown(d.date, cal.start_date ?? "2024")} label={t("year.date")} onChange={(date) => setDay(i, { date: yearly(d.date) ? date.slice(5) : date })} />
                      </td>
                      <td>
                        <input
                          type="checkbox"
                          aria-label={t("year.every_year")}
                          checked={yearly(d.date)}
                          onChange={(e) => setDay(i, { date: e.target.checked ? d.date.slice(5) : `${cal.start_date?.slice(0, 4)}-${d.date === "02-29" ? "02-28" : d.date}` })}
                        />
                      </td>
                      <td>
                        <TextInput empty value={d.name} label={t("field.name")} onChange={(name) => setDay(i, { name })} />
                      </td>
                      <td>
                        <Select
                          label={t("year.follows")}
                          value={d.follows === undefined ? "" : String(d.follows)}
                          options={[{ value: "", label: t("year.own_day") }, ...[0, 1, 2, 3, 4, 5, 6].map((x) => ({ value: String(x), label: t(`day.${x}` as "day.0") }))]}
                          onChange={(x) => setDay(i, { follows: x === "" ? undefined : Number(x) })}
                        />
                      </td>
                      <td>
                        <NumberInput max={20} step={0.05} unit="×" label={t("year.demand")} value={d.demand} onChange={(demand) => setDay(i, { demand })} />
                      </td>
                      <td>
                        <NumberInput max={20} step={0.05} unit="×" label={t("year.capacity")} value={d.capacity} onChange={(capacity) => setDay(i, { capacity })} />
                      </td>
                      <td className="row-buttons">
                        <Button icon="trash" kind="ghost" small title={t("action.remove")} onClick={() => set({ special_days: days.filter((_, k) => k !== i) })} />
                      </td>
                    </tr>
                  ))}
                </tbody>
              </table>
            </div>
          )}
          <Button icon="plus" small onClick={() => set({ special_days: [...days, { date: cal.start_date ?? today(), name: t("year.holiday"), demand: 0, capacity: 0 }] })}>
            {t("year.add_day")}
          </Button>
        </div>
      )}
    </div>
  );
}

function DateInput({ value, label, onChange }: { value: string; label: string; onChange: (v: string) => void }) {
  return <input className="date" type="date" min="1900-01-01" max="2200-12-31" value={value} aria-label={label} onChange={(e) => dateOf(e.target.value) !== null && onChange(e.target.value)} />;
}
