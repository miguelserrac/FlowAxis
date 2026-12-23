// Dialogs that turn a file into data of the project: which column is what, what
// was understood, which rows were left out and where the data goes.

import { useEffect, useMemo, useState } from "react";
import { HeatMap } from "../charts/analysis";
import {
  applyDemand,
  applyLog,
  applySamples,
  applyScenarios,
  cancelImport,
  guessRoles,
  MAX_SAMPLES,
  readCsv,
  readRequest,
  type DateOrder,
  type ImportKind,
  type Roles,
} from "../lib/exchange";
import { useFormat } from "../lib/format";
import { useT, type Key } from "../lib/i18n";
import { ipc } from "../lib/ipc";
import { toast, useApp, useScenario, useSettings } from "../lib/store";
import type { CsvPreview, CsvReading, RowIssue, ScenarioOffer, TimeUnit } from "../lib/types";
import { Button, cx, Field, Modal, Segmented, Select, TextInput, Toggle } from "./controls";

const UNITS: TimeUnit[] = ["seconds", "minutes", "hours", "days"];
const DAYS = [0, 1, 2, 3, 4, 5, 6] as const;
/** Roles that each kind of file asks for; the second value says if it can be missing. */
const ASKED: Record<ImportKind, [Exclude<keyof Roles, "grid">, boolean][]> = {
  samples: [["value", false]],
  demand: [
    ["day", true],
    ["hour", true],
    ["value", false],
  ],
  arrivals: [
    ["date", false],
    ["time", true],
    ["category", true],
  ],
};

export function ImportCsv({ kind, preview: first }: { kind: ImportKind; preview: CsvPreview }) {
  const t = useT();
  const f = useFormat();
  const settings = useSettings();
  const scenario = useScenario();
  const lang = useApp((s) => s.prefs.lang);
  const [preview, setPreview] = useState(first);
  const [roles, setRoles] = useState(() => guessRoles(first, kind));
  const [unit, setUnit] = useState<TimeUnit>(settings?.time_unit ?? "minutes");
  const [order, setOrder] = useState<DateOrder | null>(null);
  const [read, setRead] = useState<CsvReading | null>(null);
  const sources = scenario?.nodes.filter((n) => n.type === "source") ?? [];
  const [source, setSource] = useState(sources[0]?.id ?? "");
  const [name, setName] = useState(() => first.name.replace(/\.[^.]+$/, ""));
  const [exact, setExact] = useState(sources.length > 0);
  const [repeat, setRepeat] = useState(true);
  const [calendar, setCalendar] = useState(true);

  useEffect(() => {
    let current = true;
    readCsv(readRequest(kind, roles, unit, order)).then(
      (r) => current && setRead(r),
      (e) => current && toast(String(e), "error"),
    );
    return () => {
      current = false;
    };
  }, [kind, roles, unit, order, preview]);

  const split = async (delimiter: string) => {
    try {
      const next = await ipc.splitCsv(delimiter);
      setRead(null);
      setPreview(next);
      setRoles(guessRoles(next, kind));
    } catch (e) {
      toast(String(e), "error");
    }
  };
  const column = (i: number) => preview.header[i]?.trim() || t("import.column", { n: i + 1 });
  const columns = Array.from({ length: preview.columns }, (_, i) => ({ value: String(i), label: column(i) }));
  const asked = kind === "demand" && roles.grid ? [] : ASKED[kind];
  const used = new Set(asked.map(([r]) => roles[r]));
  const wrong = useMemo(() => new Map((read?.issues.list ?? []).map((i) => [`${i.line}:${i.column}`, i])), [read]);
  const why = (i: RowIssue) => t(`import.issue.${i.code}`, { text: i.text });
  const dates = read && read.kind !== "samples" ? read : null;
  const log = read?.kind === "arrivals" ? read : null;
  const week = read && read.kind !== "samples" && read.week.length === 168 ? read.week : null;
  const replay = exact && !!log && !log.too_many && !!source;
  const day = (iso: string) => (iso ? new Date(`${iso}T12:00:00`).toLocaleDateString(lang === "es" ? "es-ES" : "en-US", { dateStyle: "medium" }) : "–");

  const summary = () => {
    if (!read) return null;
    if (read.problem) return <p className="note bad">{t(`import.problem.${read.problem}`)}</p>;
    if (read.kind === "samples") {
      const n = read.values.length;
      const mean = read.values.reduce((a, v) => a + v, 0) / n;
      const [min, max] = read.values.reduce(([a, b], v) => [Math.min(a, v), Math.max(b, v)], [Infinity, 0]);
      return (
        <>
          <p>{t("import.samples_read", { n: f.int(n), mean: f.dur(mean), min: f.dur(min), max: f.dur(max) })}</p>
          {n > MAX_SAMPLES && <p className="note warn">{t("import.samples_many", { n: f.int(MAX_SAMPLES) })}</p>}
        </>
      );
    }
    const total = f.num(read.week.reduce((a, v) => a + v, 0));
    return (
      <>
        {read.kind === "demand" ? (
          <p>{read.dates > 0 ? t("import.demand_dates", { total, n: f.int(read.dates) }) : t("import.demand_read", { total })}</p>
        ) : (
          <p>{t("import.arrivals_read", { n: f.int(read.count), from: day(read.start_date), to: day(read.last_date) })}</p>
        )}
        {read.kind === "demand" && read.missing > 0 && <p className="note warn">{t("import.demand_missing", { n: f.int(read.missing) })}</p>}
        {read.kind === "arrivals" && read.too_many && <p className="note warn">{t("import.arrivals_many")}</p>}
      </>
    );
  };
  const ready = !!read && !read.problem && (kind !== "samples" || (read.kind === "samples" && read.values.length > 0));
  const go = () => {
    if (!read) return;
    if (read.kind === "samples") applySamples(read, unit);
    else if (replay && log) applyLog(log, source, { repeat, calendar });
    else applyDemand(read.week, name.trim() || t("import.default_name"), source);
  };

  return (
    <Modal
      wide
      title={t(`import.${kind}`)}
      onClose={cancelImport}
      actions={
        <>
          <Button kind="ghost" onClick={cancelImport}>
            {t("action.cancel")}
          </Button>
          <Button kind="primary" disabled={!ready} onClick={go}>
            {t(kind === "samples" ? "import.to_fit" : "import.apply")}
          </Button>
        </>
      }
    >
      <div className="import">
        <p className="note">{t(`import.${kind}_text`)}</p>
        <div className="import-roles">
          {kind === "demand" && (
            <Field label={t("import.shape")}>
              <Select
                value={roles.grid ? "grid" : "rows"}
                options={[
                  { value: "rows", label: t("import.shape_rows") },
                  { value: "grid", label: t("import.shape_grid") },
                ]}
                onChange={(v) => setRoles({ ...roles, grid: v === "grid" })}
              />
            </Field>
          )}
          {asked.map(([role, optional]) => (
            <Field key={role} label={t(`import.role.${kind}.${role}` as Key)}>
              <Select
                value={String(roles[role])}
                options={[...(optional ? [{ value: "-1", label: t(`import.none.${role}` as Key) }] : []), ...columns]}
                onChange={(v) => setRoles({ ...roles, [role]: Number(v) })}
              />
            </Field>
          ))}
          {kind === "samples" && (
            <Field label={t("fit.unit")}>
              <Select value={unit} options={UNITS.map((u) => ({ value: u, label: t(`unit.${u}`) }))} onChange={setUnit} />
            </Field>
          )}
          {dates?.order && (
            <Field label={t("import.date_order")}>
              <Select
                value={order ?? dates.order}
                options={(["day_first", "month_first"] as const).map((o) => ({ value: o, label: t(`import.${o}`) }))}
                onChange={setOrder}
              />
            </Field>
          )}
          <Field label={t("import.delimiter")}>
            <Select
              value={preview.delimiter}
              options={[
                { value: ";", label: t("import.semicolon") },
                { value: ",", label: t("import.comma") },
                { value: "\t", label: t("import.tab") },
              ]}
              onChange={(v) => void split(v)}
            />
          </Field>
        </div>
        {dates?.ambiguous && order === null && <p className="note warn">{t("import.ambiguous")}</p>}
        <div className={cx("import-columns", kind === "samples" && "single")}>
          <div>
            <div className="table-scroll">
              <table className="data import-rows">
                <thead>
                  <tr>
                    <th>{t("import.line")}</th>
                    {columns.map((c, i) => (
                      <th key={c.value} className={cx(used.has(i) && "used")}>
                        {c.label}
                      </th>
                    ))}
                  </tr>
                </thead>
                <tbody>
                  {preview.rows.map((r) => (
                    <tr key={r.line}>
                      <td>{r.line}</td>
                      {columns.map((c, i) => {
                        const issue = wrong.get(`${r.line}:${i}`);
                        return (
                          <td key={c.value} className={cx(used.has(i) && "used", issue && "bad")} title={issue && why(issue)}>
                            {r.cells[i] ?? ""}
                          </td>
                        );
                      })}
                    </tr>
                  ))}
                </tbody>
              </table>
            </div>
            <p className="note">
              {t(preview.total > preview.rows.length ? "import.first_rows" : "import.all_rows", { shown: f.int(preview.rows.length), n: f.int(preview.total) })} {t("import.decimal", { mark: preview.decimal })}
            </p>
            {read && read.issues.total > 0 && (
              <details className="import-issues" open={read.issues.total <= 4}>
                <summary>{t(read.issues.total === 1 ? "import.one_issue" : "import.issues", { n: f.int(read.issues.total) })}</summary>
                <ul>
                  {read.issues.list.slice(0, 50).map((i) => (
                    <li key={`${i.line}:${i.column}`}>{t("import.issue_line", { line: i.line, column: column(i.column), why: why(i) })}</li>
                  ))}
                  {read.issues.total > 50 && <li>{t("import.issues_more", { n: f.int(read.issues.total - Math.min(50, read.issues.list.length)) })}</li>}
                </ul>
              </details>
            )}
            {kind === "samples" && <div className="import-result">{summary()}</div>}
          </div>
          {kind !== "samples" && (
            <div>
              <div className="import-result">
                {summary()}
                {week && !read?.problem && (
                  <HeatMap
                    rows={DAYS.map((d) => t(`day.${d}`))}
                    columns={24}
                    value={(d, h) => week[d * 24 + h]}
                    format={(v) => `${f.num(v)}/h`}
                    title={(d, h) => `${t(`day.${DAYS[d]}`)} ${h}–${h + 1} h`}
                    ticks={[0, 3, 6, 9, 12, 15, 18, 21, 24].map((h) => ({ at: h, label: `${h}` }))}
                    label={t("import.per_hour")}
                    rowHeight={15}
                  />
                )}
              </div>
              {ready && (
                <div className="import-target">
                  {kind === "arrivals" && (
                    <Segmented
                      label={t("import.use")}
                      value={replay ? "exact" : "week"}
                      options={[
                        { value: "exact", label: t("import.exact"), title: t("import.exact_text"), disabled: !sources.length || log?.too_many },
                        { value: "week", label: t("import.week"), title: t("import.week_text") },
                      ]}
                      onChange={(v) => setExact(v === "exact")}
                    />
                  )}
                  <div className="import-roles">
                    <Field label={t("import.source")}>
                      <Select
                        value={source}
                        options={[...sources.map((n) => ({ value: n.id, label: n.name })), ...(replay ? [] : [{ value: "", label: t("import.only_schedule") }])]}
                        onChange={setSource}
                      />
                    </Field>
                    {!replay && (
                      <Field label={t("import.schedule_name")}>
                        <TextInput value={name} onChange={setName} />
                      </Field>
                    )}
                  </div>
                  {replay && log && (
                    <>
                      <Toggle checked={repeat} onChange={setRepeat} label={t(log.repeat_sec > 604800 ? "import.repeat" : "import.repeat_week", { n: f.int(log.repeat_sec / 604800) })} />
                      <Toggle checked={calendar} onChange={setCalendar} label={t("import.calendar", { date: day(log.start_date) })} />
                    </>
                  )}
                </div>
              )}
            </div>
          )}
        </div>
      </div>
    </Modal>
  );
}

export function ImportScenarios({ offers }: { offers: ScenarioOffer[] }) {
  const t = useT();
  const taken = useApp((s) => s.project?.scenarios.map((x) => x.name).join("\n") ?? "").split("\n");
  const [off, setOff] = useState<string[]>([]);
  const ids = offers.map((o) => o.id).filter((id) => !off.includes(id));
  return (
    <Modal
      title={t("import.scenarios")}
      onClose={cancelImport}
      actions={
        <>
          <Button kind="ghost" onClick={cancelImport}>
            {t("action.cancel")}
          </Button>
          <Button kind="primary" disabled={!ids.length} onClick={() => void applyScenarios(ids)}>
            {t("import.apply")}
          </Button>
        </>
      }
    >
      <p>{t("import.scenarios_text")}</p>
      <ul className="offers">
        {offers.map((o) => (
          <li key={o.id}>
            <label>
              <input type="checkbox" checked={!off.includes(o.id)} onChange={(e) => setOff(e.target.checked ? off.filter((x) => x !== o.id) : [...off, o.id])} />
              <span>{o.name}</span>
              <small>
                {t("import.blocks", { n: o.blocks })}
                {o.simulated && ` · ${t("import.simulated")}`}
              </small>
            </label>
          </li>
        ))}
      </ul>
      {offers.some((o) => taken.includes(o.name) && !off.includes(o.id)) && <p className="note">{t("import.renamed")}</p>}
    </Modal>
  );
}
