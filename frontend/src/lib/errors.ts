// Errors of the core and of the system, in the words of the person who reads
// them: what happened and what can be done.

import { translate, type Key, type Lang } from "./i18n";

/** Failures of the system end with its code: `C:\a.flowaxis: ... (os error 5)`. */
const SYSTEM: [codes: number[], key: Key][] = [
  [[2, 3], "error.not_found"],
  [[5, 13, 19], "error.denied"],
  [[32, 33], "error.in_use"],
  [[28, 39, 112], "error.disk_full"],
];

const KNOWN: [pattern: RegExp, key: Key, ...names: string[]][] = [
  [/uses format (\d+)/, "error.newer", "format"],
  [/(?:^|([^\\/]+): )not a valid FlowAxis document/, "error.not_flowaxis", "file"],
  [/(?:^|([^\\/]+): )the document has no scenarios/, "error.not_flowaxis", "file"],
  [/scenario `(.+?)`: /, "error.damaged", "name"],
  [/only \.flowaxis files/, "error.only_flowaxis"],
  [/that is the file you are working on/, "error.same_file"],
  [/^cancelled$/, "error.cancelled"],
  [/^the scenario is locked/, "error.locked"],
  [/already has that name/, "error.repeated_name"],
  [/at least one scenario/, "error.last_scenario"],
  [/another calculation is running/, "error.busy"],
  [/^unknown (?:scenario|file|template)/, "error.gone"],
  [/worker threads/, "error.threads"],
  [/^`horizon_sec`/, "error.horizon"],
  [/^`warmup_sec`/, "error.warmup"],
  [/^`replications`/, "error.replications"],
  [/^`max_replications`/, "error.max_replications"],
  [/^`relative_pct`/, "error.precision"],
  [/needs at least 2 replications/, "error.two_replications"],
  [/between 2 and 8 scenarios/, "error.choose_scenarios"],
  [/between 1 and 12 variables/, "error.choose_variables"],
  [/^invalid range|^the range of|^the units must go up/, "error.range"],
  [/^the limit of/, "error.limit"],
  [/^`target_sla_sec`/, "error.target"],
  [/^`target_level_pct`/, "error.level"],
  [/select between 1 and (\d+) parameters/, "error.choose_parameters", "n"],
  [/two parameters must be different/, "error.same_parameter"],
  [/^nobody waits for/, "error.nobody_waits"],
  [/at least (\d+) values are needed/, "error.few_values", "n"],
  [/at most (\d+) values are accepted/, "error.many_values", "n"],
  [/^value (\d+) is not a time/, "error.not_time", "n"],
  [/^`capacity` must be between the number of servers/, "error.system_capacity"],
  [/^`servers` must be/, "error.servers"],
  [/^(.+?): invalid distribution in (\w+)/, "error.distribution", "name", "field"],
  [/^`(\w+)` must be a positive number/, "error.positive", "field"],
  [/^`(\w+)` must be zero or a positive number/, "error.not_negative", "field"],
  [/too far below zero for a truncated normal/, "error.normal"],
  [/^a triangular distribution/, "error.triangular"],
  [/^a uniform distribution/, "error.uniform"],
  [/empirical/, "error.empirical"],
];

const nameOf = (path: string) => path.trim().split(/[\\/]/).pop() ?? path;

/** Understandable text of an error; unknown ones stay as they came. */
export function errorText(raw: string, lang: Lang): string {
  const code = Number(/\(os error (\d+)\)/.exec(raw)?.[1]);
  const system = SYSTEM.find(([codes]) => codes.includes(code));
  if (system) return translate(lang, system[1], { file: nameOf(/^(.*?): /.exec(raw.replace(/^([A-Za-z]):/, "$1\u0000"))?.[1].replace("\u0000", ":") ?? "") });
  for (const [pattern, key, ...names] of KNOWN) {
    const m = pattern.exec(raw);
    if (!m) continue;
    const label = (name: string, v = "") => {
      if (name !== "field") return v;
      const text = translate(lang, `part.${v}` as Key);
      return text.startsWith("part.") ? v : text;
    };
    return translate(lang, key, Object.fromEntries(names.map((n, i) => [n, label(n, m[i + 1])])));
  }
  return raw;
}
