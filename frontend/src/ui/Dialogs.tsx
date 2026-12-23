import { useCallback, useEffect, useState } from "react";
import { COMMAND_IDS, COMMANDS, type CommandId } from "../lib/commands";
import { clockText, dateOf, dayAndHour, instantOf, useFormat } from "../lib/format";
import { useT } from "../lib/i18n";
import { ipc } from "../lib/ipc";
import { hud } from "../lib/live";
import { closeDialog, liveControl, manage, resolveLocked, resolveRecovery, restoreVersion, saveProject, store, toast, updateSettings, useApp, useScenario, type Dialog } from "../lib/store";
import type { ScenarioChange, TemplateInfo, TimeUnit, Version } from "../lib/types";
import { DiffList } from "../views/Compare";
import { ago } from "../views/Home";
import { Button, cx, Field, Modal, NumberInput, Select, TextInput } from "./controls";
import { QuickGuide } from "./Guide";
import { Icon, Logo } from "./icons";
import { ImportCsv, ImportScenarios } from "./Import";

export function Dialogs() {
  const dialog = useApp((s) => s.dialog);
  switch (dialog?.type) {
    case undefined:
      return null;
    case "locked":
      return <Locked />;
    case "discard":
      return <Discard dialog={dialog} />;
    case "recovery":
      return <Recovered dialog={dialog} />;
    case "properties":
      return <Properties />;
    case "versions":
      return <Versions />;
    case "template":
      return <Template template={dialog.template} />;
    case "import_csv":
      return <ImportCsv key={dialog.preview.name} kind={dialog.kind} preview={dialog.preview} />;
    case "import_scenarios":
      return <ImportScenarios offers={dialog.offers} />;
    case "guide":
      return <QuickGuide />;
    case "goto":
      return <GoTo />;
    case "shortcuts":
      return <Shortcuts />;
    case "about":
      return <About />;
  }
}

const Cancel = () => (
  <Button kind="ghost" onClick={closeDialog}>
    {useT()("action.cancel")}
  </Button>
);
const Close = () => (
  <Button kind="primary" onClick={closeDialog}>
    {useT()("action.close")}
  </Button>
);

function Locked() {
  const t = useT();
  const scenario = useScenario();
  return (
    <Modal
      title={t("dialog.locked_title", { name: scenario?.name ?? "" })}
      onClose={closeDialog}
      actions={
        <>
          <Cancel />
          <Button icon="unlock" onClick={() => void resolveLocked("unlock")}>
            {t("scenario.unlock")}
          </Button>
          <Button icon="clone" kind="primary" onClick={() => void resolveLocked("clone")}>
            {t("dialog.clone_edit")}
          </Button>
        </>
      }
    >
      {t("dialog.locked_text")}
    </Modal>
  );
}

function Discard({ dialog }: { dialog: Extract<Dialog, { type: "discard" }> }) {
  const t = useT();
  const name = useApp((s) => s.project?.meta.name ?? "");
  const proceed = () => {
    store.set({ dialog: null });
    dialog.proceed();
  };
  return (
    <Modal
      title={t("dialog.discard_title", { name })}
      onClose={closeDialog}
      actions={
        <>
          <Cancel />
          <Button kind="danger" onClick={proceed}>
            {t("dialog.discard")}
          </Button>
          <Button icon="save" kind="primary" onClick={async () => void ((await saveProject()) && proceed())}>
            {t("action.save")}
          </Button>
        </>
      }
    >
      {t("dialog.discard_text")}
    </Modal>
  );
}

function Recovered({ dialog }: { dialog: Extract<Dialog, { type: "recovery" }> }) {
  const t = useT();
  const lang = useApp((s) => s.prefs.lang);
  return (
    <Modal
      title={t("dialog.recovery_title")}
      onClose={closeDialog}
      actions={
        <>
          <Cancel />
          <Button onClick={() => resolveRecovery("file")}>{t("dialog.recovery_file")}</Button>
          <Button kind="primary" onClick={() => resolveRecovery("recover")}>
            {t("home.recover")}
          </Button>
        </>
      }
    >
      {t("dialog.recovery_text", { name: dialog.recovery.name, when: ago(dialog.recovery.at, t, lang) })}
    </Modal>
  );
}

const UNITS: TimeUnit[] = ["seconds", "minutes", "hours", "days"];

function Properties() {
  const t = useT();
  const f = useFormat();
  const lang = useApp((s) => s.prefs.lang);
  const project = useApp((s) => s.project);
  const path = useApp((s) => s.path);
  if (!project) return null;
  const { meta, settings } = project;
  const date = (at: number) => (at ? new Date(at * 1000).toLocaleString(lang === "es" ? "es-ES" : "en-US", { dateStyle: "medium", timeStyle: "short" }) : "–");
  return (
    <Modal title={t("cmd.properties")} onClose={closeDialog} actions={<Close />}>
      <div className="form">
        <Field label={t("properties.name")}>
          <TextInput value={meta.name} onChange={(name) => updateSettings({}, { name })} />
        </Field>
        <label className="field">
          <span className="field-label">{t("properties.description")}</span>
          <TextArea value={meta.description} onChange={(description) => updateSettings({}, { description })} />
        </label>
        <div className="grid-2">
          <Field label={t("properties.author")}>
            <TextInput value={meta.author} empty onChange={(author) => updateSettings({}, { author })} />
          </Field>
          <Field label={t("settings.time_unit")}>
            <Select value={settings.time_unit} options={UNITS.map((u) => ({ value: u, label: t(`unit.${u}`) }))} onChange={(time_unit) => updateSettings({ time_unit })} />
          </Field>
        </div>
        <dl className="facts">
          <dt>{t("properties.path")}</dt>
          <dd className="path">{path ?? t("file.unsaved")}</dd>
          <dt>{t("properties.created")}</dt>
          <dd>{date(meta.created)}</dd>
          <dt>{t("properties.modified")}</dt>
          <dd>{date(meta.modified)}</dd>
          <dt>{t("left.scenarios")}</dt>
          <dd>{f.int(project.scenarios.length)}</dd>
        </dl>
      </div>
    </Modal>
  );
}

/** Text of several lines, stored when it loses the focus. */
export function TextArea({ value, onChange, rows = 3, placeholder }: { value: string; onChange: (v: string) => void; rows?: number; placeholder?: string }) {
  const [text, setText] = useState<string | null>(null);
  return (
    <textarea
      rows={rows}
      value={text ?? value}
      placeholder={placeholder}
      onChange={(e) => setText(e.target.value)}
      onBlur={() => {
        if (text !== null && text !== value) onChange(text);
        setText(null);
      }}
    />
  );
}

function Versions() {
  const t = useT();
  const f = useFormat();
  const lang = useApp((s) => s.prefs.lang);
  const path = useApp((s) => s.path);
  const [list, setList] = useState<Version[] | null>(null);
  const [note, setNote] = useState("");
  const [chosen, setChosen] = useState<number | null>(null);
  const [changes, setChanges] = useState<ScenarioChange[] | null>(null);
  const read = useCallback(() => {
    if (path) ipc.versions().then(setList, (e) => toast(String(e), "error"));
  }, [path]);
  useEffect(read, [read]);
  useEffect(() => {
    setChanges(null);
    if (chosen === null) return;
    let live = true;
    ipc.compareVersion(chosen).then((c) => live && setChanges(c), (e) => toast(String(e), "error"));
    return () => {
      live = false;
    };
  }, [chosen]);
  const act = (p: Promise<unknown>) => void p.then(read, (e) => toast(String(e), "error"));
  const add = () => {
    act(ipc.addVersion(note));
    setNote("");
  };
  return (
    <Modal
      wide
      title={t("cmd.versions")}
      onClose={closeDialog}
      actions={
        <>
          <span className="note grow">{t("versions.limit")}</span>
          <Button
            icon="history"
            disabled={chosen === null}
            onClick={() => {
              if (chosen === null) return;
              closeDialog();
              void restoreVersion(chosen);
            }}
          >
            {t("versions.restore")}
          </Button>
          <Close />
        </>
      }
    >
      {!path ? (
        <p>{t("versions.save_first")}</p>
      ) : (
        <>
          <p>{t("versions.text")}</p>
          <div className="row add-version">
            <span className="input">
              <input type="text" value={note} maxLength={120} placeholder={t("versions.note")} aria-label={t("versions.note")} onChange={(e) => setNote(e.target.value)} onKeyDown={(e) => e.key === "Enter" && note.trim() && add()} />
            </span>
            <Button icon="plus" onClick={add} disabled={!note.trim()}>
              {t("versions.add")}
            </Button>
          </div>
          <div className="versions">
            <ul>
              {list?.map((v) => (
                <li key={v.id} className={cx(chosen === v.id && "active")}>
                  <button type="button" onClick={() => setChosen(v.id)}>
                    <strong>{v.note || t("versions.saved")}</strong>
                    <span>
                      {ago(v.at, t, lang)} · {f.bytes(v.bytes)}
                    </span>
                  </button>
                  <Button
                    icon="trash"
                    kind="ghost"
                    small
                    title={t("action.delete")}
                    onClick={() => {
                      if (chosen === v.id) setChosen(null);
                      act(ipc.deleteVersion(v.id));
                    }}
                  />
                </li>
              ))}
              {list?.length === 0 && <li className="none">{t("versions.empty")}</li>}
            </ul>
            <div className="version-changes">
              {chosen === null && <p className="note">{t("versions.choose")}</p>}
              {changes?.every((c) => c.state === "same") && <p className="note">{t("versions.same")}</p>}
              {changes
                ?.filter((c) => c.state !== "same")
                .map((c, i) => (
                  <section key={i}>
                    <h3>
                      {c.name} <em className="badge">{t(`diff.${c.state as "changed"}`)}</em>
                    </h3>
                    {c.changes.length > 0 && <DiffList diff={c.changes} />}
                  </section>
                ))}
            </div>
          </div>
        </>
      )}
    </Modal>
  );
}

/** Saves the project as a template, or changes the texts of an own one. */
function Template({ template }: { template?: TemplateInfo }) {
  const t = useT();
  const meta = useApp((s) => s.project?.meta);
  const [name, setName] = useState(template?.name ?? meta?.name ?? "");
  const [description, setDescription] = useState(template?.description ?? meta?.description ?? "");
  const save = () => {
    if (!name.trim()) return;
    store.set({ dialog: null });
    void manage(() => (template ? ipc.renameTemplate(template.id, name, description) : ipc.saveTemplate(name, description)).then(() => toast(t("toast.template_saved"))));
  };
  return (
    <Modal
      title={t(template ? "dialog.template_rename" : "cmd.save_template")}
      onClose={closeDialog}
      actions={
        <>
          <Cancel />
          <Button kind="primary" disabled={!name.trim()} onClick={save}>
            {t("action.save")}
          </Button>
        </>
      }
    >
      <div className="form">
        {!template && <p>{t("dialog.template_text")}</p>}
        <Field label={t("properties.name")}>
          <span className="input">
            <input type="text" autoFocus value={name} onChange={(e) => setName(e.target.value)} onKeyDown={(e) => e.key === "Enter" && save()} />
          </span>
        </Field>
        <label className="field">
          <span className="field-label">{t("properties.description")}</span>
          <textarea rows={3} value={description} onChange={(e) => setDescription(e.target.value)} />
        </label>
      </div>
    </Modal>
  );
}

const DAY_MS = 86_400_000;

/** Advances the playback without animation until a chosen instant. */
function GoTo() {
  const t = useT();
  const lang = useApp((s) => s.prefs.lang);
  const settings = useApp((s) => s.project?.settings);
  const [now] = useState(() => hud.get().time);
  const [target, setTarget] = useState<{ day: number; hour: number } | null>(null);
  if (!settings) return null;
  const cal = settings.calendar;
  const first = cal.enabled ? dateOf(cal.start_date) : null;
  // The next full hour is a sensible first proposal.
  const [today, hourNow] = dayAndHour(now, cal);
  const next = Math.floor(hourNow) + 1;
  const { day, hour } = target ?? (next < 24 ? { day: today, hour: next } : { day: today + 1, hour: 0 });
  const at = instantOf(day, hour, cal);
  const end = settings.run.horizon_sec;
  const time = `${String(Math.floor(hour)).padStart(2, "0")}:${String(Math.round((hour % 1) * 60)).padStart(2, "0")}`;
  const go = () => {
    closeDialog();
    liveControl({ until: at });
  };
  const readTime = (v: string) => {
    const [h, m] = v.split(":").map(Number);
    if (Number.isFinite(h + m)) setTarget({ day, hour: h + m / 60 });
  };
  return (
    <Modal
      title={t("cmd.goto")}
      onClose={closeDialog}
      actions={
        <>
          <Cancel />
          <Button icon="play" kind="primary" onClick={go}>
            {t("goto.run")}
          </Button>
        </>
      }
    >
      <div className="form">
        <p>{t("goto.text")}</p>
        <div className="grid-2">
          {first === null ? (
            <Field label={t("clock.day")}>
              <NumberInput integer min={1} max={3650} value={day} onChange={(d) => setTarget({ day: d, hour })} />
            </Field>
          ) : (
            <Field label={t("goto.date")}>
              <span className="input">
                <input
                  type="date"
                  min={new Date(first).toISOString().slice(0, 10)}
                  value={new Date(first + (day - 1) * DAY_MS).toISOString().slice(0, 10)}
                  onChange={(e) => {
                    const d = dateOf(e.target.value);
                    if (d !== null && d >= first) setTarget({ day: Math.round((d - first) / DAY_MS) + 1, hour });
                  }}
                />
              </span>
            </Field>
          )}
          <Field label={t("goto.time")}>
            <span className="input">
              <input type="time" value={time} onChange={(e) => readTime(e.target.value)} onKeyDown={(e) => e.key === "Enter" && go()} />
            </span>
          </Field>
        </div>
        <p className="note">
          {t(at < now ? "goto.back" : "goto.preview", { at: clockText(at, cal, lang) })}
          {at > end && ` ${t("goto.beyond")}`}
        </p>
      </div>
    </Modal>
  );
}

const GROUPS = ["file", "edit", "view", "sim", "help"] as const;

function Shortcuts() {
  const t = useT();
  const row = (id: CommandId) => {
    const c = COMMANDS[id];
    return (
      <div key={id}>
        <span>{t(c.label)}</span>
        <kbd>{c.keys}</kbd>
      </div>
    );
  };
  return (
    <Modal wide title={t("cmd.shortcuts")} onClose={closeDialog} actions={<Close />}>
      <div className="shortcut-table">
        {GROUPS.map((g) => (
          <section key={g}>
            <h3>{t(`group.${g}`)}</h3>
            {COMMAND_IDS.filter((id) => id.startsWith(`${g}.`) && COMMANDS[id].keys).map(row)}
          </section>
        ))}
        <section>
          <h3>{t("group.canvas")}</h3>
          {(["wheel", "pan", "nudge", "add", "menu", "follow", "alt"] as const).map((k) => (
            <div key={k}>
              <span>{t(`canvas.${k}`)}</span>
              <kbd>{t(`canvas.${k}_keys`)}</kbd>
            </div>
          ))}
        </section>
      </div>
    </Modal>
  );
}

function About() {
  const t = useT();
  const version = useApp((s) => s.version);
  return (
    <Modal title={t("cmd.about")} onClose={closeDialog} actions={<Close />}>
      <div className="about-box">
        <Logo size={44} />
        <div>
          <strong>FlowAxis {version}</strong>
          <p>{t("about.text")}</p>
          <p>
            Axis Suite · © Miguel Serra Cortés
            <br />
            {t("about.license")}
          </p>
          <p className="note">
            <Icon name="lock" size={12} /> {t("about.private")}
          </p>
        </div>
      </div>
    </Modal>
  );
}
