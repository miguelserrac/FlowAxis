// Mirror of the Rust model. Durations in seconds, rates per hour.

export type TimeUnit = "seconds" | "minutes" | "hours" | "days";

export interface RunConfig {
  horizon_sec: number;
  warmup_sec: number;
  replications: number;
  seed: number;
  max_threads: number;
  /** The warm-up is found in a pilot run; `warmup_sec` is then ignored. */
  auto_warmup?: boolean;
  /** Replications are added until the interval is narrow enough. */
  precision?: { kpi: KpiName; relative_pct: number; max_replications: number };
}
export interface SpecialDay {
  /** YYYY-MM-DD, or MM-DD to repeat it every year. */
  date: string;
  name: string;
  /** Weekday whose pattern applies, 0 = Monday. */
  follows?: number;
  demand: number;
  capacity: number;
}
export interface Calendar {
  enabled: boolean;
  start_day: number;
  start_hour: number;
  start_date?: string;
  monthly?: number[];
  special_days?: SpecialDay[];
}
export interface Settings {
  time_unit: TimeUnit;
  calendar: Calendar;
  currency: string;
  run: RunConfig;
}
export interface Meta {
  name: string;
  description: string;
  author: string;
  created: number;
  modified: number;
}
export interface Project {
  schema_version: number;
  meta: Meta;
  settings: Settings;
  scenarios: Scenario[];
  active_scenario: string;
  studies: Studies;
}
export type ScenarioOrigin = "base" | "user" | "mcp" | "optimizer";
export interface Scenario extends Graph {
  id: string;
  name: string;
  description: string;
  origin: ScenarioOrigin;
  locked: boolean;
  last_result?: MonteCarloResult;
  result_stale: boolean;
}
/** Editable content of a scenario. */
export interface Graph {
  nodes: Node[];
  edges: Edge[];
  schedules: Schedule[];
  notes: Note[];
}
/** Frame or note that organises the diagram without affecting the simulation. */
export interface Note {
  id: string;
  kind: "frame" | "note";
  x: number;
  y: number;
  w: number;
  h: number;
  text: string;
  /** Zero is neutral; 1 to 6 follow the colors of the charts. */
  color: number;
}
export interface Schedule {
  id: string;
  name: string;
  kind: "capacity" | "rate";
  values: number[];
}

export type CompareOp = "eq" | "ne" | "gt" | "ge" | "lt" | "le";
export interface Clause {
  field: string;
  op: CompareOp;
  value: number | string;
}
export interface Condition {
  combine: "all" | "any";
  clauses: Clause[];
}
export interface Edge {
  id: string;
  from: string;
  to: string;
  weight: number;
  condition?: Condition;
}

export interface EmpiricalPoint {
  value: number;
  weight: number;
}
export type Distribution =
  | { type: "deterministic"; value: number }
  | { type: "exponential"; mean: number }
  | { type: "truncated_normal"; mean: number; std_dev: number }
  | { type: "lognormal"; mean: number; std_dev: number }
  | { type: "weibull"; shape: number; scale: number }
  | { type: "gamma"; shape: number; scale: number }
  | { type: "triangular"; min: number; mode: number; max: number }
  | { type: "uniform"; min: number; max: number }
  | { type: "empirical"; points: EmpiricalPoint[]; interpolate: boolean };
export type DistributionType = Distribution["type"];

export type ArrivalProcess =
  | { type: "poisson"; rate_per_hour: number }
  | { type: "interarrival"; distribution: Distribution }
  | { type: "nhpp"; schedule_id: string; multiplier: number }
  | { type: "appointments"; schedule_id: string; lateness_mean_sec: number; lateness_sd_sec: number; no_show_pct: number }
  | { type: "trace"; times_sec: number[]; categories?: string[]; repeat_every_sec?: number };

export type AttrInit = number | string | Distribution;
export interface EntityClass {
  category: string;
  weight: number;
  priority: number;
  attributes?: Record<string, AttrInit>;
}
export interface SourceConfig {
  arrivals: ArrivalProcess;
  batch_size: number;
  max_entities?: number;
  classes: EntityClass[];
}
export type Discipline = "fifo" | "lifo" | "priority" | "spt";
export interface QueueConfig {
  capacity?: number;
  discipline: Discipline;
  full_policy: "balking" | "blocking";
  divert_to?: string;
  reneging?: { patience: Distribution; divert_to?: string };
}
export interface ResourceNeed {
  pool_id: string;
  units: number;
  /** Other pools that can provide the units, in order of preference. */
  alternatives?: string[];
}
export interface ServiceOverride {
  category: string;
  distribution: Distribution;
}
export interface ServerConfig {
  capacity: number;
  schedule_id?: string;
  shift_policy: "finish_current" | "preempt_resume";
  service: Distribution;
  service_overrides?: ServiceOverride[];
  setup?: Distribution;
  failures?: { mtbf: Distribution; mttr: Distribution };
  resources?: ResourceNeed[];
  resource_priority: number;
  priority_preemption?: boolean;
}
export type RoutingRule = "probabilistic" | "conditional" | "join_shortest_queue" | "round_robin" | "overflow";
export interface RouterConfig {
  rule: RoutingRule;
  overflow_threshold?: number;
}
export interface PoolConfig {
  capacity: number;
  schedule_id?: string;
}
export interface SinkConfig {
  sla_target_sec?: number;
  counts_as_completed: boolean;
}
export interface DelayConfig {
  duration: Distribution;
  overrides?: ServiceOverride[];
}
export interface SeizeConfig {
  resources: ResourceNeed[];
  priority: number;
}
export interface ReleaseConfig {
  /** Pools to give back; empty for everything. */
  pools: string[];
}
export type AssignOp = "set" | "add" | "multiply";
export interface Assignment {
  target: string;
  op: AssignOp;
  value: AttrInit;
}
export interface AssignConfig {
  operations: Assignment[];
}
export interface BatchConfig {
  size: number;
  max_wait_sec?: number;
  by_category: boolean;
  category?: string;
}
export interface SeparateConfig {
  mode: "split" | "duplicate";
  copies: number;
}
export interface AssemblyConfig {
  pieces: { from: string; units: number }[];
  main_input?: string;
  same_origin: boolean;
}
export interface GateConfig {
  schedule_id?: string;
}
export interface CostConfig {
  fixed_per_hour: number;
  active_per_hour: number;
  idle_per_hour: number;
  per_use?: number;
  holding_per_hour: number;
  abandon_penalty: number;
  sla_penalty: number;
  revenue_per_entity: number;
}
export type NodeKind =
  | { type: "source"; config: SourceConfig }
  | { type: "queue"; config: QueueConfig }
  | { type: "server"; config: ServerConfig }
  | { type: "router"; config: RouterConfig }
  | { type: "resource_pool"; config: PoolConfig }
  | { type: "sink"; config: SinkConfig }
  | { type: "delay"; config: DelayConfig }
  | { type: "seize"; config: SeizeConfig }
  | { type: "release"; config: ReleaseConfig }
  | { type: "assign"; config: AssignConfig }
  | { type: "batch"; config: BatchConfig }
  | { type: "separate"; config: SeparateConfig }
  | { type: "assembly"; config: AssemblyConfig }
  | { type: "gate"; config: GateConfig };
export type NodeType = NodeKind["type"];
export type Node = { id: string; name: string; x: number; y: number; cost: CostConfig } & NodeKind;
export type NodeOf<T extends NodeType> = Extract<Node, { type: T }>;

export interface Issue {
  severity: "error" | "warning";
  code: string;
  node_id?: string;
  edge_id?: string;
  detail?: string;
  message: string;
}

export interface Estimate {
  mean: number;
  ci_low: number;
  ci_high: number;
  std_dev: number;
  min: number;
  max: number;
  n: number;
}
export type KpiName =
  | "throughput_per_hour"
  | "arrivals_per_hour"
  | "wip_mean"
  | "queue_mean"
  | "lead_mean"
  | "lead_p50"
  | "lead_p90"
  | "lead_p95"
  | "lead_p99"
  | "wait_mean"
  | "wait_p50"
  | "wait_p90"
  | "wait_p95"
  | "wait_p99"
  | "sla_pct"
  | "out_of_sla_pct"
  | "abandon_pct"
  | "efficiency_pct"
  | "operating_cost_per_hour"
  | "holding_cost_per_hour"
  | "penalty_cost_per_hour"
  | "total_cost_per_hour"
  | "revenue_per_hour"
  | "net_per_hour"
  | "unfinished"
  | "unfinished_age_mean"
  | "unfinished_age_max";
export interface NodeStats {
  node_id: string;
  utilization: Estimate;
  occupancy: Estimate;
  waiting: Estimate;
  wait_sec: Estimate;
  served_per_hour: Estimate;
  arrivals_per_hour: number;
  max_waiting: number;
  open: number;
  setup_share: number;
  blocked_share: number;
  starved_share: number;
  down_share: number;
  blocking_upstream: number;
  growth_per_hour: number;
  balked_per_hour: number;
  reneged_per_hour: number;
  lost_per_hour: number;
  cost_per_hour: number;
}
export type Level = "healthy" | "pressure" | "bottleneck";
export type RootCause = "capacity_saturation" | "high_variability" | "downstream_blocking" | "shared_resource_starvation";
export interface Bottleneck {
  node_id: string;
  score: number;
  level: Level;
  cause?: RootCause;
  related_node?: string;
  rho: number;
  queue_growth_per_hour: number;
  wait_share: number;
  blocking_upstream: number;
}
export interface Histogram {
  bin_width: number;
  density: number[];
  cdf: number[];
  count: number;
}
export interface Band {
  p10: number[];
  p50: number[];
  p90: number[];
}
export interface RunWarning {
  code: "deadlock" | "unstable" | "sustained_growth" | "unfinished" | "not_settled" | "imprecise";
  node_id?: string;
  value: number;
}
export interface NodeSeries {
  node_id: string;
  /** Share of the open capacity in use, 0 to 1; empty without capacity. */
  utilization: number[];
  waiting: number[];
}
/** One month, or four weeks when the calendar has no dates. */
export interface Period {
  month?: string;
  start_sec: number;
  end_sec: number;
  arrivals: Estimate;
  completed: Estimate;
  wait_mean?: Estimate;
  lead_mean?: Estimate;
}
export interface Finding {
  tone: "info" | "good" | "warn" | "bad";
  text: string;
  node_id?: string;
}
export interface MonteCarloResult {
  scenario_id: string;
  config: RunConfig;
  kpis: Partial<Record<KpiName, Estimate>>;
  nodes: NodeStats[];
  bottlenecks: Bottleneck[];
  lead_histogram: Histogram;
  wait_histogram: Histogram;
  series: { bucket_sec: number; wip: Band; waiting: Band; throughput_per_hour: Band; wait_sec: Band; nodes?: NodeSeries[] };
  /** Mean wait by hour of the week of arrival, slot 0 = Monday 00:00. */
  week?: { wait_sec: (number | null)[]; entities: number[] };
  periods?: Period[];
  warmup?: { warmup_sec: number; settles: boolean };
  precision?: { reached_pct?: number; met: boolean };
  sla_target_sec?: number;
  events: number;
  unstable_replications: number;
  deadlock?: { replications: number; first_sec: number; mean_sec: number; nodes: string[] };
  warnings: RunWarning[];
  engine_bytes: number;
  elapsed_ms: number;
}

export interface Delta {
  absolute: number;
  percent?: number;
  ci_low: number;
  ci_high: number;
  significant: boolean;
  improves?: boolean;
}
export interface DiffEntry {
  change: "added" | "removed" | "changed";
  object: string;
  name: string;
  field?: string;
  before?: string;
  after?: string;
}
export interface Comparison {
  config: RunConfig;
  items: {
    scenario_id: string;
    name: string;
    result: MonteCarloResult;
    deltas: Partial<Record<KpiName, Delta>>;
    diff: DiffEntry[];
  }[];
}

export type NodeMetric = "utilization" | "waiting" | "wait_sec";
/** Limit on an indicator of the system or, with a block, on one of its own. */
export interface Constraint {
  metric: KpiName | NodeMetric;
  node_id?: string;
  min?: number;
  max?: number;
}
export interface OptimizeRequest {
  variables: { node_id: string; min: number; max: number }[];
  max_budget?: number;
  target_sla_sec?: number;
  min_sla_pct?: number;
  constraints: Constraint[];
  run: RunConfig;
  max_evaluations?: number;
}
export interface Candidate {
  values: Record<string, number>;
  cost_per_hour: number;
  total_cost_per_hour: number;
  wait_mean: number;
  wait_p95: number;
  out_of_sla_pct?: number;
  abandon_pct: number;
  throughput_per_hour: number;
  pareto_wait: boolean;
  pareto_sla: boolean;
  feasible: boolean;
  /** Value of each constraint of the request. */
  measures?: (number | null)[];
  failed_replications: number;
}
export interface OptimizeResult {
  scenario_id: string;
  candidates: Candidate[];
  current: number | null;
  recommended: number | null;
  cost_is_capacity: boolean;
  constraints?: Constraint[];
  evaluations: number;
  elapsed_ms: number;
}

export type Factor = "arrivals" | "service_time" | "capacity" | "patience" | "setup_time" | "time_to_failure" | "repair_time" | "route_share";
export interface Parameter {
  factor: Factor;
  /** Block or connection; empty for every source. */
  target?: string;
  low: number;
  high: number;
  steps: number;
}
export type SensitivityMode = "tornado" | "sweep" | "grid";
export interface SensitivityRequest {
  mode: SensitivityMode;
  parameters: Parameter[];
  run: RunConfig;
}
/** Mean and half-width of its interval. */
export type Reading = [number, number];
export interface SensitivityPoint {
  values: (number | null)[];
  readings: (Reading | null)[];
  changes: (Reading | null)[];
  failed_replications: number;
}
export interface SensitivityResult {
  scenario_id: string;
  mode: SensitivityMode;
  parameters: Parameter[];
  current: number[];
  kpis: KpiName[];
  base: SensitivityPoint;
  points: SensitivityPoint[];
  elapsed_ms: number;
}

export interface SizingRequest {
  node_id: string;
  target_wait_sec: number;
  target_level_pct: number;
  block_hours: number;
  min_units: number;
  max_units: number;
  keep_closed: boolean;
  run: RunConfig;
}
export interface Service {
  level_pct: (number | null)[];
  overall_pct: number;
  wait_mean_sec: number;
  unit_hours: number;
  operating_cost_per_hour: number;
  failed_replications: number;
}
export interface SizingResult {
  scenario_id: string;
  request: SizingRequest;
  units: number[];
  previous: number[];
  demand: number[];
  load: number[];
  before: Service;
  after: Service;
  short: number[];
  simulations: number;
  elapsed_ms: number;
}

export type FitNote = "few_data" | "rounded" | "zeros" | "none_fits" | "constant";
export interface FitCandidate {
  distribution: Distribution;
  log_likelihood: number;
  aic: number;
  ks: number;
  ks_p: number;
  ad: number;
  ad_p: number;
  verdict: "compatible" | "rejected";
  density: number[];
  quantiles: number[];
}
export interface FitReport {
  count: number;
  mean: number;
  std_dev: number;
  min: number;
  p50: number;
  p95: number;
  max: number;
  candidates: FitCandidate[];
  empirical: Distribution;
  notes: FitNote[];
  bin_start: number;
  bin_width: number;
  bins: number[];
  curve_x: number[];
  observed: number[];
}

export type QueueModel = "m_mc" | "m_mc_k" | "erlang_b" | "erlang_a" | "m_g1";
export interface QueueRequest {
  model: QueueModel;
  arrivals_per_hour: number;
  service_mean_sec: number;
  service_sd_sec: number;
  servers: number;
  capacity: number;
  patience_mean_sec: number;
  target_wait_sec: number;
  target_level_pct?: number;
}
export interface QueueReport {
  rho: number;
  stable: boolean;
  utilization: number;
  wait_probability: number;
  queue_mean: number;
  system_mean: number;
  wait_mean_sec: number;
  lead_mean_sec: number;
  lost_pct: number;
  throughput_per_hour: number;
  level_pct?: number;
  states: number[];
  servers_needed?: number;
}
export type Obstacle = "shape" | "arrivals" | "discipline" | "service" | "station" | "patience" | "mixed" | "calendar";
export type ContrastMetric = "utilization" | "queue_mean" | "wait_mean_sec" | "system_mean" | "lost_pct" | "throughput_per_hour";
export interface TheoryCheck {
  found?: { request: QueueRequest; queue_id?: string; station_id: string };
  obstacles: Obstacle[];
  contrast: { metric: ContrastMetric; theory: number; simulated: Estimate; agrees: boolean }[];
  error?: string;
}

export interface NodeFrame {
  q: number;
  b: number;
  o: number;
  blocked: number;
  starved: number;
  down: number;
  h: number;
  u: number;
  n: number;
  l: number;
  w: number;
  /** First entities inside. */
  t: [category: number, id: number][];
}
export interface LiveKpis {
  wip: number;
  throughput_per_hour: number | null;
  wait_mean: number | null;
  wait_p95: number | null;
  lead_mean: number | null;
  sla_pct: number | null;
  abandon_pct: number | null;
  cost_per_hour: number | null;
  completed: number;
  abandoned: number;
  events: number;
  engine_bytes: number;
}
export interface StateFrame {
  epoch: number;
  time: number;
  playing: boolean;
  speed: number;
  warm: boolean;
  unstable: boolean;
  /** Indices of the blocks that wait for each other forever. */
  deadlock: number[] | null;
  nodes: NodeFrame[];
  moves: [edge: number, category: number, priority: number, step: number, entity: number][];
  kpis: LiveKpis;
  follow?: FollowFrame;
  /** Instant at which the playback will stop by itself. */
  until?: number;
}
export type Doing = "waiting" | "waiting_resource" | "setup" | "service" | "stopped" | "interrupted" | "blocked" | "travelling";
/** Entity followed on screen; blocks and pools are positions in the index. */
export interface FollowFrame {
  id: number;
  created_at: number;
  route: [time: number, node: number][];
  left: number | null;
  now: {
    node: number;
    doing: Doing;
    category: number;
    priority: number;
    waited: number;
    worked: number;
    attributes: [name: string, value: number | string][];
    held: [pool: number, units: number][];
    group: number;
  } | null;
}
export interface LiveIndex {
  epoch: number;
  scenario_id: string;
  nodes: string[];
  edges: string[];
  categories: string[];
}

export type Origin = "ui" | "mcp";
export type JobKind = "monte_carlo" | "compare" | "optimize" | "sensitivity" | "sizing";
export type HubEvent =
  | {
      type: "project_changed";
      data: { revision: number; origin: Origin; scenario_id: string; touched: { nodes: string[]; edges: string[] }; status: DocumentStatus };
    }
  | { type: "job_progress"; data: { kind: JobKind; origin: Origin; progress: number } }
  | { type: "job_done"; data: { kind: JobKind; origin: Origin; error: string | null } }
  | { type: "monte_carlo"; data: { origin: Origin; scenario_id: string } }
  | { type: "comparison"; data: { origin: Origin; result: Study<Comparison> } }
  | { type: "optimization"; data: { origin: Origin; result: Study<OptimizeResult> } }
  | { type: "analysis"; data: { origin: Origin; kind: JobKind } }
  | { type: "live_index"; data: LiveIndex }
  | { type: "live_unavailable"; data: { reason: string } }
  | { type: "mcp_activity"; data: { tool: string } };

export interface ProjectView {
  project: Project;
  path: string | null;
  revision: number;
  status: DocumentStatus;
  /** False when there is no project: the start screen is shown. */
  open: boolean;
}
export type ChangeKind = "model" | "layout" | "settings" | "create_scenario" | "delete_scenario" | "scenario_info" | "mcp" | "revert_mcp" | "restore";
export interface DocumentStatus {
  dirty: boolean;
  undo: ChangeKind | null;
  redo: ChangeKind | null;
  mcp_undo: number;
}
/** Outcome of an analysis stored in the document. */
export interface Study<T> {
  at: number;
  stale: boolean;
  models: Record<string, string>;
  result: T;
}
export interface Studies {
  comparison?: Study<Comparison>;
  optimization?: Study<OptimizeResult>;
  sensitivity?: Study<SensitivityResult>;
  sizing?: Study<SizingResult>;
}
export interface Preferences {
  lang: "es" | "en";
  theme: "dark" | "light";
  accent: "steel" | "forest" | "crimson" | "graphite";
  number_format: "es" | "en";
  decimals: number;
  max_threads: number;
  mcp_enabled: boolean;
  mcp_port: number;
  left_width: number;
  right_width: number;
  startup: "home" | "last";
  minimap: boolean;
  /** Evolution of each block drawn behind its figures. */
  sparklines: boolean;
  /** The tour was seen or skipped. */
  tour_done: boolean;
}
export interface McpStatus {
  enabled: boolean;
  running: boolean;
  port: number;
  error: string | null;
  executable: string;
}
export interface AppState {
  view: ProjectView;
  preferences: Preferences;
  mcp: McpStatus;
  live: { playing: boolean; speed: number; time_sec: number; ready: boolean };
  version: string;
  cores: number;
}
export interface HistoryEntry {
  at: number;
  project: string;
  scenario: string;
  replications: number;
  horizon_sec: number;
  seed: number;
  wait_p95: number | null;
  throughput_per_hour: number | null;
  sla_pct: number | null;
  total_cost_per_hour: number | null;
}
export interface DensityPreview {
  mean: number;
  p50: number;
  p95: number;
  discrete: boolean;
  points: [number, number][];
}

export interface Thumbnail {
  nodes: [string, number, number][];
  edges: [number, number][];
}
export interface Recent {
  path: string;
  name: string;
  at: number;
  pinned: boolean;
  exists: boolean;
  thumb: Thumbnail;
}
/** Work that was not saved before the application ended. */
export interface Recovery {
  key: string;
  path: string | null;
  name: string;
  at: number;
  thumb: Thumbnail;
}
export type Sector = "health" | "retail" | "industry" | "logistics" | "services";
export interface TemplateInfo {
  id: string;
  own: boolean;
  name: string;
  description: string;
  sector: Sector | null;
  thumb: Thumbnail;
}
export interface Library {
  recents: Recent[];
  recoveries: Recovery[];
  templates: TemplateInfo[];
}
export interface OpenOutcome {
  view: ProjectView | null;
  recovery: Recovery | null;
}
export interface Version {
  id: number;
  at: number;
  note: string;
  bytes: number;
}
export interface ScenarioChange {
  name: string;
  state: "added" | "removed" | "changed" | "same";
  changes: DiffEntry[];
}

// --------------------------------------------------------- import and export

export interface CsvPreview {
  name: string;
  delimiter: string;
  decimal: string;
  /** Empty when the first row already has data. */
  header: string[];
  columns: number;
  /** Only the first ones. */
  rows: { line: number; cells: string[] }[];
  total: number;
}
type DateOrder = "day_first" | "month_first" | null;
export type ReadRequest =
  | { kind: "samples"; column: number; unit: TimeUnit }
  | { kind: "demand"; layout: { layout: "grid" } | { layout: "rows"; day: number | null; hour: number | null; value: number; order: DateOrder } }
  | { kind: "arrivals"; columns: { date: number; time: number | null; category: number | null; order: DateOrder } };
export interface RowIssue {
  line: number;
  column: number;
  text: string;
  code: "missing" | "not_number" | "negative" | "not_date" | "not_hour" | "not_day";
}
interface ReadOutcome {
  issues: { list: RowIssue[]; total: number };
  problem: "empty" | "grid" | "length" | "too_long" | null;
}
export interface Samples extends ReadOutcome {
  values: number[];
}
export interface Demand extends ReadOutcome {
  week: number[];
  missing: number;
  dates: number;
  order: DateOrder;
  ambiguous: boolean;
}
export interface ArrivalLog extends ReadOutcome {
  start_date: string;
  last_date: string;
  times_sec: number[];
  categories: string[];
  count: number;
  too_many: boolean;
  week: number[];
  repeat_sec: number;
  order: DateOrder;
  ambiguous: boolean;
}
export type CsvReading = ({ kind: "samples" } & Samples) | ({ kind: "demand" } & Demand) | ({ kind: "arrivals" } & ArrivalLog);
export interface ScenarioOffer {
  id: string;
  name: string;
  blocks: number;
  simulated: boolean;
}
export type TableCell = string | number | null;
