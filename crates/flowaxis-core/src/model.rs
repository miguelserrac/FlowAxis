//! Editable project model: what is stored in a `.flowaxis` file, edited in the
//! workbench and exchanged through the MCP server.
//!
//! Conventions shared by the whole application:
//! * every duration is expressed in **seconds**, every rate **per hour**;
//! * a **higher** `priority` number is always served first;
//! * weekly schedules have 168 hourly slots, slot 0 being Monday 00:00-01:00.

use crate::monte_carlo::MonteCarloResult;
use crate::study::Studies;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

/// Version of the `.flowaxis` document format.
pub const SCHEMA_VERSION: u32 = 2;
/// Number of hourly slots in a weekly schedule.
pub const SLOTS: usize = 168;
/// Seconds in one hour.
pub const HOUR: f64 = 3600.0;
/// Seconds in one week.
pub const WEEK: f64 = 168.0 * HOUR;
/// Largest accepted number of parallel channels in a station.
pub const MAX_CHANNELS: u32 = 1_000;
/// Largest accepted seed: every integer up to here is exact in JSON clients.
pub const MAX_SEED: u64 = (1 << 53) - 1;

fn one_u32() -> u32 {
    1
}
fn one_f64() -> f64 {
    1.0
}

/// A complete FlowAxis document.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Project {
    pub schema_version: u32,
    pub meta: ProjectMeta,
    #[serde(default)]
    pub settings: ProjectSettings,
    pub scenarios: Vec<Scenario>,
    /// Identifier of the scenario shown in the workbench.
    pub active_scenario: String,
    /// Latest outcome of the analyses that involve several runs.
    #[serde(default)]
    pub studies: Studies,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(default)]
pub struct ProjectMeta {
    pub name: String,
    pub description: String,
    pub author: String,
    /// Seconds since 1970-01-01; zero when unknown.
    pub created: i64,
    pub modified: i64,
}

/// Unit used to display (never to store) durations.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum TimeUnit {
    Seconds,
    #[default]
    Minutes,
    Hours,
    Days,
}

impl TimeUnit {
    pub fn seconds(self) -> f64 {
        match self {
            TimeUnit::Seconds => 1.0,
            TimeUnit::Minutes => 60.0,
            TimeUnit::Hours => HOUR,
            TimeUnit::Days => 24.0 * HOUR,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(default)]
pub struct ProjectSettings {
    pub time_unit: TimeUnit,
    pub calendar: Calendar,
    /// Currency symbol; empty for plain numbers.
    pub currency: String,
    pub run: RunConfig,
}

impl Default for ProjectSettings {
    fn default() -> Self {
        Self {
            time_unit: TimeUnit::Minutes,
            calendar: Calendar::default(),
            currency: "€".into(),
            run: RunConfig::default(),
        }
    }
}

fn is_zero(v: &f64) -> bool {
    *v == 0.0
}

/// A date that departs from its weekly pattern.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(default, deny_unknown_fields)]
pub struct SpecialDay {
    /// `YYYY-MM-DD`, or `MM-DD` for a date that repeats every year.
    pub date: String,
    pub name: String,
    /// Behaves like another day of the week, 0 = Monday ... 6 = Sunday.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub follows: Option<u8>,
    /// Multiplier of the arrivals; zero when nobody comes.
    pub demand: f64,
    /// Multiplier of the capacities that follow a schedule; zero to close.
    /// Blocks without a schedule are always open.
    pub capacity: f64,
}

impl Default for SpecialDay {
    fn default() -> Self {
        Self { date: String::new(), name: String::new(), follows: None, demand: 1.0, capacity: 1.0 }
    }
}

/// Position of the simulation in the week and, with a start date, in the year.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(default)]
pub struct Calendar {
    /// When false the clock is shown as elapsed time and starts on Monday 00:00.
    pub enabled: bool,
    /// 0 = Monday ... 6 = Sunday. Ignored when there is a start date.
    pub start_day: u8,
    /// Hour of the day, 0 to 23.99.
    pub start_hour: f64,
    /// Date of the first day, `YYYY-MM-DD`. Months and special days need it.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub start_date: Option<String>,
    /// Multiplier of the arrivals in each month, January first; empty when
    /// every month is the same.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub monthly: Vec<f64>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub special_days: Vec<SpecialDay>,
}

impl Default for Calendar {
    fn default() -> Self {
        Self { enabled: true, start_day: 0, start_hour: 0.0, start_date: None, monthly: Vec::new(), special_days: Vec::new() }
    }
}

impl Calendar {
    /// Seconds between Monday 00:00 and the simulation start.
    pub fn offset_sec(&self) -> f64 {
        if self.enabled {
            let date = self.start_date.as_deref().and_then(crate::calendar::parse_date);
            let day = date.map_or(self.start_day.min(6), crate::calendar::weekday);
            f64::from(day) * 24.0 * HOUR + self.start_hour.clamp(0.0, 23.999) * HOUR
        } else {
            0.0
        }
    }
}

/// Replications added until an indicator is known well enough.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(default, deny_unknown_fields)]
pub struct Precision {
    /// Name of the system indicator.
    pub kpi: String,
    /// Half-width of its 95% confidence interval, as a percentage of its mean.
    pub relative_pct: f64,
    /// Replications after which the run ends anyway.
    pub max_replications: u32,
}

impl Default for Precision {
    fn default() -> Self {
        Self { kpi: "wait_mean".into(), relative_pct: 5.0, max_replications: 300 }
    }
}

/// Monte Carlo run configuration.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(default)]
pub struct RunConfig {
    /// Measured time after the warm-up, in seconds.
    pub horizon_sec: f64,
    /// Transient period simulated before statistics are collected, in seconds.
    pub warmup_sec: f64,
    /// Chooses the warm-up from pilot runs instead (MSER-5 rule).
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub auto_warmup: bool,
    /// Replications to run, or to start with when there is a target precision.
    pub replications: u32,
    /// Only for the runs and comparisons of scenarios.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub precision: Option<Precision>,
    /// Master seed. The same seed always reproduces the same result.
    pub seed: u64,
    /// Upper bound of worker threads; 0 uses every logical core.
    pub max_threads: u32,
}

impl Default for RunConfig {
    fn default() -> Self {
        Self {
            horizon_sec: 7.0 * 24.0 * HOUR,
            warmup_sec: 24.0 * HOUR,
            auto_warmup: false,
            replications: 30,
            precision: None,
            seed: 20_260,
            max_threads: 0,
        }
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum ScenarioOrigin {
    Base,
    #[default]
    User,
    Mcp,
    Optimizer,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum AnnotationKind {
    /// Titled area drawn behind the blocks that it surrounds.
    #[default]
    Frame,
    /// Free text.
    Note,
}

/// Frame or note that organises the diagram. It never affects the simulation.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Annotation {
    pub id: String,
    #[serde(default)]
    pub kind: AnnotationKind,
    /// Top left corner. A block takes 162 × 72 from its own.
    pub x: f64,
    pub y: f64,
    pub w: f64,
    pub h: f64,
    /// Title of a frame or content of a note.
    #[serde(default)]
    pub text: String,
    /// Zero is neutral; 1 to 6 are the colors of the interface.
    #[serde(default)]
    pub color: u8,
}

/// One variant of the operation: a graph plus its weekly schedules.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Scenario {
    pub id: String,
    pub name: String,
    #[serde(default)]
    pub description: String,
    #[serde(default)]
    pub origin: ScenarioOrigin,
    /// Locked scenarios reject edits until they are explicitly unlocked.
    #[serde(default)]
    pub locked: bool,
    pub nodes: Vec<Node>,
    pub edges: Vec<Edge>,
    #[serde(default)]
    pub schedules: Vec<Schedule>,
    /// Frames and notes of the diagram.
    #[serde(default)]
    pub notes: Vec<Annotation>,
    /// Aggregated summary of the latest Monte Carlo run (never raw traces).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schemars(skip)]
    pub last_result: Option<Box<MonteCarloResult>>,
    /// True when the model changed after `last_result` was computed.
    #[serde(default)]
    pub result_stale: bool,
}

impl Scenario {
    pub fn empty(id: impl Into<String>, name: impl Into<String>) -> Self {
        Self {
            id: id.into(),
            name: name.into(),
            description: String::new(),
            origin: ScenarioOrigin::User,
            locked: false,
            nodes: Vec::new(),
            edges: Vec::new(),
            schedules: Vec::new(),
            notes: Vec::new(),
            last_result: None,
            result_stale: false,
        }
    }
    pub fn node(&self, id: &str) -> Option<&Node> {
        self.nodes.iter().find(|n| n.id == id)
    }
    pub fn node_mut(&mut self, id: &str) -> Option<&mut Node> {
        self.nodes.iter_mut().find(|n| n.id == id)
    }
    pub fn schedule(&self, id: &str) -> Option<&Schedule> {
        self.schedules.iter().find(|s| s.id == id)
    }
    /// True when both scenarios would simulate identically (layout ignored).
    pub fn same_dynamics(&self, other: &Self) -> bool {
        self.edges == other.edges
            && self.schedules == other.schedules
            && self.nodes.len() == other.nodes.len()
            && self
                .nodes
                .iter()
                .zip(&other.nodes)
                .all(|(a, b)| a.id == b.id && a.kind == b.kind && a.cost == b.cost)
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum ScheduleKind {
    /// Slot values are parallel channels or resource units.
    #[default]
    Capacity,
    /// Slot values are arrivals per hour.
    Rate,
}

/// Reusable weekly profile with one value per hour.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Schedule {
    pub id: String,
    pub name: String,
    #[serde(default)]
    pub kind: ScheduleKind,
    /// 168 hourly values starting on Monday 00:00. A list of 24 values is also
    /// accepted by editing operations and repeated for the seven days.
    pub values: Vec<f64>,
}

impl Schedule {
    pub fn peak(&self) -> f64 {
        self.values.iter().copied().fold(0.0, f64::max)
    }
    /// Expands a 24-value daily pattern to the whole week.
    pub fn normalize(&mut self) {
        if self.values.len() == 24 {
            self.values = self.values.iter().copied().cycle().take(SLOTS).collect();
        }
    }
}

/// Directed connection between two nodes.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Edge {
    pub id: String,
    pub from: String,
    pub to: String,
    /// Relative weight for probabilistic routing.
    #[serde(default = "one_f64")]
    pub weight: f64,
    /// Rule evaluated by conditional routers. The first match wins; an edge
    /// without condition is the default path.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub condition: Option<Condition>,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum Combinator {
    #[default]
    All,
    Any,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Condition {
    #[serde(default)]
    pub combine: Combinator,
    pub clauses: Vec<Clause>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Clause {
    /// `category`, `priority` or the name of a custom attribute.
    pub field: String,
    pub op: CompareOp,
    pub value: AttrValue,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum CompareOp {
    Eq,
    Ne,
    Gt,
    Ge,
    Lt,
    Le,
}

impl CompareOp {
    /// Outcome of a comparison between numbers; `None` is "not comparable".
    pub fn test(self, o: Option<std::cmp::Ordering>) -> bool {
        use std::cmp::Ordering::{Equal, Greater, Less};
        match self {
            CompareOp::Eq => o == Some(Equal),
            CompareOp::Ne => o != Some(Equal),
            CompareOp::Gt => o == Some(Greater),
            CompareOp::Ge => matches!(o, Some(Greater | Equal)),
            CompareOp::Lt => o == Some(Less),
            CompareOp::Le => matches!(o, Some(Less | Equal)),
        }
    }
}

/// Constant attribute value.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(untagged)]
pub enum AttrValue {
    Number(f64),
    Text(String),
}

/// Initial attribute value of an entity: a constant or a random draw.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(untagged)]
pub enum AttrInit {
    Number(f64),
    Text(String),
    Sampled(Distribution),
}

/// One operational block.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Node {
    pub id: String,
    pub name: String,
    #[serde(default)]
    pub x: f64,
    #[serde(default)]
    pub y: f64,
    #[serde(flatten)]
    pub kind: NodeKind,
    #[serde(default)]
    pub cost: CostConfig,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(tag = "type", content = "config", rename_all = "snake_case")]
pub enum NodeKind {
    Source(SourceConfig),
    Queue(QueueConfig),
    Server(ServerConfig),
    Router(RouterConfig),
    ResourcePool(PoolConfig),
    Sink(SinkConfig),
    Delay(DelayConfig),
    Seize(SeizeConfig),
    Release(ReleaseConfig),
    Assign(AssignConfig),
    Batch(BatchConfig),
    Separate(SeparateConfig),
    Assembly(AssemblyConfig),
    Gate(GateConfig),
}

impl NodeKind {
    pub fn label(&self) -> &'static str {
        match self {
            NodeKind::Source(_) => "source",
            NodeKind::Queue(_) => "queue",
            NodeKind::Server(_) => "server",
            NodeKind::Router(_) => "router",
            NodeKind::ResourcePool(_) => "resource_pool",
            NodeKind::Sink(_) => "sink",
            NodeKind::Delay(_) => "delay",
            NodeKind::Seize(_) => "seize",
            NodeKind::Release(_) => "release",
            NodeKind::Assign(_) => "assign",
            NodeKind::Batch(_) => "batch",
            NodeKind::Separate(_) => "separate",
            NodeKind::Assembly(_) => "assembly",
            NodeKind::Gate(_) => "gate",
        }
    }
    /// Identifier of the weekly schedule used by the node, if any.
    pub fn schedule_id(&self) -> Option<&str> {
        match self {
            NodeKind::Source(c) => match &c.arrivals {
                ArrivalProcess::Nhpp { schedule_id, .. } | ArrivalProcess::Appointments { schedule_id, .. } => Some(schedule_id),
                _ => None,
            },
            NodeKind::Server(c) => c.schedule_id.as_deref(),
            NodeKind::ResourcePool(c) => c.schedule_id.as_deref(),
            NodeKind::Gate(c) => c.schedule_id.as_deref(),
            _ => None,
        }
    }
    /// Shared resources that the block takes.
    pub fn needs(&self) -> &[ResourceNeed] {
        match self {
            NodeKind::Server(c) => &c.resources,
            NodeKind::Seize(c) => &c.resources,
            _ => &[],
        }
    }
    /// Removes every reference to a node that no longer exists.
    pub fn forget(&mut self, id: &str) {
        let needs = match self {
            NodeKind::Server(c) => &mut c.resources,
            NodeKind::Seize(c) => &mut c.resources,
            NodeKind::Queue(c) => {
                c.divert_to.take_if(|d| d == id);
                if let Some(r) = &mut c.reneging {
                    r.divert_to.take_if(|d| d == id);
                }
                return;
            }
            NodeKind::Release(c) => return c.pools.retain(|p| p != id),
            NodeKind::Assembly(c) => {
                c.main_input.take_if(|d| d == id);
                return c.pieces.retain(|p| p.from != id);
            }
            _ => return,
        };
        for r in needs.iter_mut() {
            r.alternatives.retain(|a| a != id);
            // The next best option takes the place of a deleted pool.
            if r.pool_id == id && !r.alternatives.is_empty() {
                r.pool_id = r.alternatives.remove(0);
            }
        }
        needs.retain(|r| r.pool_id != id);
    }
}

/// Probability distributions. Time parameters are in seconds.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(tag = "type", rename_all = "snake_case", deny_unknown_fields)]
pub enum Distribution {
    Deterministic { value: f64 },
    Exponential { mean: f64 },
    /// Normal truncated to values above zero; `mean` and `std_dev` describe the
    /// underlying normal distribution.
    TruncatedNormal { mean: f64, std_dev: f64 },
    /// `mean` and `std_dev` are those of the resulting (not the log) variable.
    Lognormal { mean: f64, std_dev: f64 },
    Weibull { shape: f64, scale: f64 },
    /// An integer `shape` yields an Erlang distribution.
    Gamma { shape: f64, scale: f64 },
    Triangular { min: f64, mode: f64, max: f64 },
    Uniform { min: f64, max: f64 },
    /// Weighted points. With `interpolate`, values are drawn uniformly between
    /// consecutive points, i.e. the table is read as a histogram whose bins
    /// start at each point and carry that point's weight.
    Empirical {
        points: Vec<EmpiricalPoint>,
        #[serde(default)]
        interpolate: bool,
    },
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct EmpiricalPoint {
    pub value: f64,
    pub weight: f64,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(tag = "type", rename_all = "snake_case", deny_unknown_fields)]
pub enum ArrivalProcess {
    /// Homogeneous Poisson process.
    Poisson { rate_per_hour: f64 },
    /// Renewal process with any inter-arrival distribution.
    Interarrival { distribution: Distribution },
    /// Non-homogeneous Poisson process driven by a weekly rate schedule
    /// (Lewis-Shedler thinning).
    Nhpp {
        schedule_id: String,
        #[serde(default = "one_f64")]
        multiplier: f64,
    },
    /// Agenda: the schedule says how many appointments start in each hour,
    /// evenly spread.
    Appointments {
        schedule_id: String,
        /// Mean delay with respect to the appointment, in seconds; negative
        /// when people come early.
        #[serde(default)]
        lateness_mean_sec: f64,
        /// Standard deviation of that delay, in seconds.
        #[serde(default)]
        lateness_sd_sec: f64,
        /// Share of appointments that nobody attends, 0 to 100.
        #[serde(default)]
        no_show_pct: f64,
    },
    /// Recorded arrivals, the same in every replication.
    Trace {
        /// Seconds since the start of the simulation, in increasing order.
        times_sec: Vec<f64>,
        /// Category of each arrival; empty to draw it from the classes.
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        categories: Vec<String>,
        /// Starts again after this time, in seconds.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        repeat_every_sec: Option<f64>,
    },
}

/// Largest accepted number of recorded arrivals.
pub const MAX_TRACE: usize = 50_000;

/// Class of entities produced by a source.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct EntityClass {
    pub category: String,
    #[serde(default = "one_f64")]
    pub weight: f64,
    /// Higher numbers are served first.
    #[serde(default)]
    pub priority: i32,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub attributes: BTreeMap<String, AttrInit>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct SourceConfig {
    pub arrivals: ArrivalProcess,
    /// Entities created by each arrival.
    #[serde(default = "one_u32")]
    pub batch_size: u32,
    /// Total entities to generate; unlimited when absent.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max_entities: Option<u32>,
    /// Entity classes and their relative weights. Empty means one generic class.
    #[serde(default)]
    pub classes: Vec<EntityClass>,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum Discipline {
    #[default]
    Fifo,
    Lifo,
    /// Highest entity priority first, FIFO within a priority.
    Priority,
    /// Shortest processing time first.
    Spt,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum FullPolicy {
    /// The entity leaves (or is diverted to `divert_to`).
    #[default]
    Balking,
    /// The upstream server stays blocked until a slot is free. Entities coming
    /// straight from a source wait outside the queue.
    Blocking,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Reneging {
    /// Maximum time an entity accepts to wait in this queue.
    pub patience: Distribution,
    /// Node that receives impatient entities; they leave the system if absent.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub divert_to: Option<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(default, deny_unknown_fields)]
pub struct QueueConfig {
    /// Maximum entities waiting; unlimited when absent.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub capacity: Option<u32>,
    pub discipline: Discipline,
    pub full_policy: FullPolicy,
    /// Alternative destination for balking entities.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub divert_to: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub reneging: Option<Reneging>,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum ShiftPolicy {
    /// Running services end before the channel closes.
    #[default]
    FinishCurrent,
    /// Running services pause and resume when a channel reopens.
    PreemptResume,
}

/// Random breakdowns, applied independently to every channel in calendar time.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Failures {
    /// Time between the end of a repair and the next failure.
    pub mtbf: Distribution,
    pub mttr: Distribution,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ResourceNeed {
    pub pool_id: String,
    #[serde(default = "one_u32")]
    pub units: u32,
    /// Other pools that can provide the units, in order of preference, when
    /// the first one has none free.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub alternatives: Vec<String>,
}

impl ResourceNeed {
    /// Every pool that can meet the need, the preferred one first.
    pub fn options(&self) -> impl Iterator<Item = &String> {
        std::iter::once(&self.pool_id).chain(&self.alternatives)
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ServiceOverride {
    pub category: String,
    pub distribution: Distribution,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ServerConfig {
    /// Parallel channels when no schedule is assigned.
    #[serde(default = "one_u32")]
    pub capacity: u32,
    /// Weekly capacity schedule c(t). Overrides `capacity`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub schedule_id: Option<String>,
    #[serde(default)]
    pub shift_policy: ShiftPolicy,
    pub service: Distribution,
    /// Category-specific service times.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub service_overrides: Vec<ServiceOverride>,
    /// Preparation time when the category differs from the previous entity.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub setup: Option<Distribution>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub failures: Option<Failures>,
    /// Shared resources seized during setup and service.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub resources: Vec<ResourceNeed>,
    /// Priority of this station when competing for shared resources.
    #[serde(default)]
    pub resource_priority: i32,
    /// A more urgent entity interrupts the least urgent service, which later
    /// continues where it was.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub priority_preemption: bool,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum RoutingRule {
    /// Random choice proportional to the weight of each edge.
    #[default]
    Probabilistic,
    /// First edge whose condition matches.
    Conditional,
    /// Destination with the lowest effective load.
    JoinShortestQueue,
    RoundRobin,
    /// First edge whose load is below the threshold; the last edge is the fallback.
    Overflow,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(default, deny_unknown_fields)]
pub struct RouterConfig {
    pub rule: RoutingRule,
    /// Entities waiting at a destination that trigger the overflow. When absent
    /// only a full destination overflows.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub overflow_threshold: Option<u32>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct PoolConfig {
    #[serde(default = "one_u32")]
    pub capacity: u32,
    /// Weekly capacity schedule R(t). Overrides `capacity`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub schedule_id: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(default, deny_unknown_fields)]
pub struct SinkConfig {
    /// Lead-time target in seconds; not measured when absent.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub sla_target_sec: Option<f64>,
    /// Whether exits count as completed work (false for waste or referrals).
    pub counts_as_completed: bool,
}

impl Default for SinkConfig {
    fn default() -> Self {
        Self { sla_target_sec: None, counts_as_completed: true }
    }
}

/// Time that passes without a limit of places: transport, drying, walking.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct DelayConfig {
    pub duration: Distribution,
    /// Category-specific durations.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub overrides: Vec<ServiceOverride>,
}

/// Takes shared resources and keeps them until a `release` block, or until the
/// entity leaves the system. Entities wait in the queue connected before it or,
/// without one, in the block itself.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(default, deny_unknown_fields)]
pub struct SeizeConfig {
    pub resources: Vec<ResourceNeed>,
    /// Priority when competing for the resources with other blocks.
    pub priority: i32,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(default, deny_unknown_fields)]
pub struct ReleaseConfig {
    /// Pools to give back; empty for everything that the entity holds.
    pub pools: Vec<String>,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum AssignOp {
    #[default]
    Set,
    /// Adds to the current number; a missing attribute counts as zero.
    Add,
    Multiply,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Assignment {
    /// `category`, `priority` or the name of an attribute.
    pub target: String,
    #[serde(default)]
    pub op: AssignOp,
    pub value: AttrInit,
}

/// Changes the category, the priority or the attributes, in order. Adding one
/// to an attribute at each pass gives a counter of repetitions.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(default, deny_unknown_fields)]
pub struct AssignConfig {
    pub operations: Vec<Assignment>,
}

/// Groups entities that continue together as one until a `separate` block.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct BatchConfig {
    pub size: u32,
    /// An incomplete group leaves this long after its first entity arrived.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max_wait_sec: Option<f64>,
    /// Only groups entities of the same category.
    #[serde(default)]
    pub by_category: bool,
    /// Category of the group; that of its first entity when absent.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub category: Option<String>,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum SeparateMode {
    /// Undoes a group; other entities pass unchanged.
    #[default]
    Split,
    /// Adds copies. With several outputs, the original follows the first one
    /// and each copy the next.
    Duplicate,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(default, deny_unknown_fields)]
pub struct SeparateConfig {
    pub mode: SeparateMode,
    /// Copies added to the original when duplicating.
    pub copies: u32,
}

impl Default for SeparateConfig {
    fn default() -> Self {
        Self { mode: SeparateMode::Split, copies: 1 }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct AssemblyPiece {
    /// Block connected to the assembly.
    pub from: String,
    pub units: u32,
}

/// Waits for a piece from every connected block and joins them. The main piece
/// continues; the others become part of it.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(default, deny_unknown_fields)]
pub struct AssemblyConfig {
    /// Units needed from each input; one from those not listed.
    pub pieces: Vec<AssemblyPiece>,
    /// Input that provides the main piece; the first connection when absent.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub main_input: Option<String>,
    /// Only joins copies of the same original entity.
    pub same_origin: bool,
}

/// Lets entities through while its schedule is above zero.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(default, deny_unknown_fields)]
pub struct GateConfig {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub schedule_id: Option<String>,
}

/// Economic parameters of a node. Unused fields are zero.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(default, deny_unknown_fields)]
pub struct CostConfig {
    /// Per open channel (or resource unit) and hour; per hour for other nodes.
    pub fixed_per_hour: f64,
    /// Extra cost per channel-hour or unit-hour while busy.
    pub active_per_hour: f64,
    /// Extra cost per channel-hour or unit-hour while open but not busy.
    pub idle_per_hour: f64,
    /// Cost of each service, resource use or passage.
    #[serde(skip_serializing_if = "is_zero")]
    pub per_use: f64,
    /// Holding cost per entity-hour spent in the node.
    pub holding_per_hour: f64,
    /// Penalty for each entity that abandons at this node.
    pub abandon_penalty: f64,
    /// Penalty for each entity that leaves outside the SLA (sinks).
    pub sla_penalty: f64,
    /// Income per completed entity (sinks).
    pub revenue_per_entity: f64,
}
