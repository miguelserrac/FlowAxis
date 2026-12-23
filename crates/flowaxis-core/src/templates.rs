//! Ready-to-run example projects, available offline in Spanish and English.

use crate::edit::set_capacity;
use crate::model::*;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

mod services;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum Template {
    Blank,
    Clinic,
    Supermarket,
    Factory,
    Warehouse,
    CallCenter,
    Restaurant,
    Appointments,
    AssemblyLine,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum Lang {
    #[default]
    Es,
    En,
}

/// Kind of business a template belongs to.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum Sector {
    Health,
    Retail,
    Industry,
    Logistics,
    Services,
}

impl Template {
    /// Every template except the blank project.
    pub const ALL: [Template; 8] = [
        Template::Clinic,
        Template::Supermarket,
        Template::Factory,
        Template::Warehouse,
        Template::CallCenter,
        Template::Restaurant,
        Template::Appointments,
        Template::AssemblyLine,
    ];

    pub fn sector(self) -> Option<Sector> {
        match self {
            Template::Blank => None,
            Template::Clinic | Template::Appointments => Some(Sector::Health),
            Template::Supermarket => Some(Sector::Retail),
            Template::Factory | Template::AssemblyLine => Some(Sector::Industry),
            Template::Warehouse => Some(Sector::Logistics),
            Template::CallCenter | Template::Restaurant => Some(Sector::Services),
        }
    }
}

const MIN: f64 = 60.0;

struct Builder {
    s: Scenario,
    lang: Lang,
}

impl Builder {
    fn new(lang: Lang) -> Self {
        let mut s = Scenario::empty("base", "Base");
        s.origin = ScenarioOrigin::Base;
        s.locked = true;
        Self { s, lang }
    }
    fn t(&self, es: &str, en: &str) -> String {
        if self.lang == Lang::Es { es } else { en }.to_string()
    }
    fn node(&mut self, id: &str, name: (&str, &str), at: (f64, f64), kind: NodeKind, cost: CostConfig) {
        let name = self.t(name.0, name.1);
        self.s.nodes.push(Node { id: id.into(), name, x: at.0, y: at.1, kind, cost });
    }
    fn edge(&mut self, from: &str, to: &str, weight: f64, condition: Option<Condition>) {
        let id = format!("e{}", self.s.edges.len() + 1);
        self.s.edges.push(Edge { id, from: from.into(), to: to.into(), weight, condition });
    }
    fn chain(&mut self, ids: &[&str]) {
        ids.windows(2).for_each(|w| self.edge(w[0], w[1], 1.0, None));
    }
    /// `day(d, h)` gives the value for day `d` (0 = Monday) and hour `h`.
    fn schedule(&mut self, id: &str, name: (&str, &str), kind: ScheduleKind, day: impl Fn(usize, usize) -> f64) {
        let name = self.t(name.0, name.1);
        let values = (0..SLOTS).map(|i| day(i / 24, i % 24)).collect();
        self.s.schedules.push(Schedule { id: id.into(), name, kind, values });
    }
}

fn queue(discipline: Discipline) -> QueueConfig {
    QueueConfig { discipline, ..Default::default() }
}

fn server(capacity: u32, service: Distribution) -> ServerConfig {
    ServerConfig {
        capacity,
        schedule_id: None,
        shift_policy: ShiftPolicy::FinishCurrent,
        service,
        service_overrides: vec![],
        setup: None,
        failures: None,
        resources: vec![],
        resource_priority: 0,
        priority_preemption: false,
    }
}

fn class(category: String, weight: f64, priority: i32) -> EntityClass {
    EntityClass { category, weight, priority, attributes: Default::default() }
}

fn lognormal(mean_min: f64, sd_min: f64) -> Distribution {
    Distribution::Lognormal { mean: mean_min * MIN, std_dev: sd_min * MIN }
}

fn staffed(fixed: f64) -> CostConfig {
    CostConfig { fixed_per_hour: fixed, ..Default::default() }
}

fn need(pool: &str) -> Vec<ResourceNeed> {
    vec![ResourceNeed { pool_id: pool.into(), units: 1, alternatives: vec![] }]
}

fn is_category(category: &str) -> Option<Condition> {
    Some(Condition {
        combine: Combinator::All,
        clauses: vec![Clause { field: "category".into(), op: CompareOp::Eq, value: AttrValue::Text(category.into()) }],
    })
}

/// Creates a new project from a template.
pub fn build(template: Template, lang: Lang) -> Project {
    let mut b = Builder::new(lang);
    let (name, text, unit, run, change) = match template {
        Template::Blank => {
            b.s.locked = false;
            (b.t("Proyecto sin título", "Untitled project"), String::new(), TimeUnit::Minutes, RunConfig::default(), None)
        }
        Template::Clinic => clinic(&mut b),
        Template::Supermarket => supermarket(&mut b),
        Template::Factory => factory(&mut b),
        Template::Warehouse => warehouse(&mut b),
        Template::CallCenter => services::call_center(&mut b),
        Template::Restaurant => services::restaurant(&mut b),
        Template::Appointments => services::appointments(&mut b),
        Template::AssemblyLine => services::assembly_line(&mut b),
    };
    let mut scenarios = vec![b.s.clone()];
    if let Some((node, value, title)) = change {
        let mut v = b.s.clone();
        v.id = "variant-1".into();
        v.name = title;
        v.origin = ScenarioOrigin::User;
        v.locked = false;
        // Template nodes always accept a capacity change.
        if set_capacity(&mut v, node, value).is_ok() {
            scenarios.push(v);
        }
    }
    Project {
        schema_version: SCHEMA_VERSION,
        meta: ProjectMeta { name, description: text, ..Default::default() },
        settings: ProjectSettings { time_unit: unit, run, ..Default::default() },
        scenarios,
        active_scenario: "base".into(),
        studies: Default::default(),
    }
}

type Recipe = (String, String, TimeUnit, RunConfig, Option<(&'static str, u32, String)>);

fn week_run() -> RunConfig {
    RunConfig { horizon_sec: WEEK, warmup_sec: 24.0 * HOUR, ..Default::default() }
}

fn clinic(b: &mut Builder) -> Recipe {
    const DAY: [f64; 24] = [
        4.0, 3.0, 2.5, 2.0, 2.0, 2.5, 4.0, 7.0, 11.0, 14.5, 16.5, 16.0, 14.0, 12.0, 11.0, 11.5, 13.0, 14.5, 15.5, 15.0, 12.0, 9.0, 7.0, 5.0,
    ];
    b.schedule("demand", ("Demanda de urgencias", "Emergency demand"), ScheduleKind::Rate, |d, h| {
        DAY[h] * [1.1, 1.0, 0.95, 0.95, 1.0, 1.05, 1.1][d]
    });
    b.schedule("shift-med", ("Turnos médicos", "Medical shifts"), ScheduleKind::Capacity, |_, h| match h {
        8..=21 => 6.0,
        _ => 3.0,
    });
    let (critical, urgent, minor) = (b.t("Crítico", "Critical"), b.t("Urgente", "Urgent"), b.t("Leve", "Minor"));
    b.node(
        "patients",
        ("Llegada de pacientes", "Patient arrivals"),
        (60.0, 200.0),
        NodeKind::Source(SourceConfig {
            arrivals: ArrivalProcess::Nhpp { schedule_id: "demand".into(), multiplier: 1.0 },
            batch_size: 1,
            max_entities: None,
            classes: vec![class(critical.clone(), 6.0, 3), class(urgent.clone(), 28.0, 2), class(minor, 66.0, 1)],
        }),
        CostConfig::default(),
    );
    b.node("triage-q", ("Espera de triaje", "Triage queue"), (260.0, 200.0), NodeKind::Queue(queue(Discipline::Fifo)), CostConfig::default());
    b.node("triage", ("Triaje", "Triage"), (460.0, 200.0), NodeKind::Server(server(2, lognormal(5.0, 2.0))), staffed(28.0));
    b.node(
        "box-q",
        ("Sala de espera", "Waiting room"),
        (660.0, 200.0),
        NodeKind::Queue(QueueConfig {
            discipline: Discipline::Priority,
            reneging: Some(Reneging {
                patience: Distribution::Triangular { min: 120.0 * MIN, mode: 240.0 * MIN, max: 420.0 * MIN },
                divert_to: None,
            }),
            ..Default::default()
        }),
        CostConfig { holding_per_hour: 6.0, abandon_penalty: 80.0, ..Default::default() },
    );
    let mut boxes = server(8, lognormal(18.0, 9.0));
    boxes.service_overrides = vec![
        ServiceOverride { category: critical.clone(), distribution: Distribution::Gamma { shape: 4.0, scale: 13.0 * MIN } },
        ServiceOverride { category: urgent, distribution: lognormal(28.0, 12.0) },
    ];
    boxes.resources = need("doctors");
    b.node("boxes", ("Boxes de atención", "Treatment rooms"), (860.0, 200.0), NodeKind::Server(boxes), staffed(9.0));
    b.node(
        "doctors",
        ("Personal médico", "Medical staff"),
        (860.0, 400.0),
        NodeKind::ResourcePool(PoolConfig { capacity: 6, schedule_id: Some("shift-med".into()) }),
        staffed(46.0),
    );
    b.node(
        "decision",
        ("¿Pruebas?", "Tests needed?"),
        (1060.0, 200.0),
        NodeKind::Router(RouterConfig { rule: RoutingRule::Probabilistic, overflow_threshold: None }),
        CostConfig::default(),
    );
    b.node("imaging-q", ("Cola de imagen", "Imaging queue"), (1060.0, 400.0), NodeKind::Queue(queue(Discipline::Priority)), CostConfig::default());
    b.node(
        "imaging",
        ("Diagnóstico por imagen", "Imaging"),
        (1260.0, 400.0),
        NodeKind::Server(server(2, Distribution::Triangular { min: 8.0 * MIN, mode: 14.0 * MIN, max: 35.0 * MIN })),
        staffed(34.0),
    );
    b.node(
        "discharge",
        ("Alta", "Discharge"),
        (1460.0, 200.0),
        NodeKind::Sink(SinkConfig { sla_target_sec: Some(120.0 * MIN), counts_as_completed: true }),
        CostConfig { sla_penalty: 12.0, ..Default::default() },
    );
    b.chain(&["patients", "triage-q", "triage", "box-q", "boxes", "decision"]);
    b.edge("decision", "discharge", 72.0, None);
    b.edge("decision", "imaging-q", 28.0, None);
    b.chain(&["imaging-q", "imaging", "discharge"]);
    (
        b.t("Clínica / Urgencias", "Clinic / Emergency"),
        b.t(
            "Demanda horaria con picos, triaje por prioridad y médicos compartidos entre boxes.",
            "Hourly demand peaks, priority triage and doctors shared between treatment rooms.",
        ),
        TimeUnit::Minutes,
        week_run(),
        Some(("doctors", 7, b.t("Refuerzo médico", "Extra doctor"))),
    )
}

fn supermarket(b: &mut Builder) -> Recipe {
    b.schedule("customers", ("Afluencia de clientes", "Customer flow"), ScheduleKind::Rate, |d, h| {
        let base = match h {
            9 => 35.0,
            10..=11 => 62.0,
            12..=13 => 84.0,
            14..=16 => 50.0,
            17 => 74.0,
            18..=19 => 98.0,
            20 => 70.0,
            21 => 25.0,
            _ => 0.0,
        };
        base * [0.9, 0.85, 0.9, 0.95, 1.1, 1.25, 0.8][d]
    });
    let open = |from: usize, to: usize| move |_: usize, h: usize| f64::from(u8::from((from..to).contains(&h)));
    b.schedule("till-1", ("Caja 1 · jornada completa", "Till 1 · all day"), ScheduleKind::Capacity, open(9, 23));
    b.schedule("till-2", ("Caja 2 · jornada completa", "Till 2 · all day"), ScheduleKind::Capacity, open(9, 23));
    b.schedule("till-3", ("Caja 3 · mediodía y tarde", "Till 3 · midday and evening"), ScheduleKind::Capacity, |_, h| {
        f64::from(u8::from((11..14).contains(&h) || (17..22).contains(&h)))
    });
    b.schedule("till-4", ("Caja 4 · hora punta", "Till 4 · rush hour"), ScheduleKind::Capacity, |d, h| {
        f64::from(u8::from((18..21).contains(&h) || (d >= 4 && (12..14).contains(&h))))
    });
    let (basket, trolley) = (b.t("Cesta", "Basket"), b.t("Carro", "Trolley"));
    b.node(
        "shoppers",
        ("Clientes a caja", "Shoppers to tills"),
        (60.0, 290.0),
        NodeKind::Source(SourceConfig {
            arrivals: ArrivalProcess::Nhpp { schedule_id: "customers".into(), multiplier: 1.0 },
            batch_size: 1,
            max_entities: None,
            classes: vec![class(basket, 62.0, 0), class(trolley.clone(), 38.0, 0)],
        }),
        CostConfig::default(),
    );
    b.node(
        "choice",
        ("Elige la cola más corta", "Joins the shortest queue"),
        (260.0, 290.0),
        NodeKind::Router(RouterConfig { rule: RoutingRule::JoinShortestQueue, overflow_threshold: None }),
        CostConfig::default(),
    );
    b.edge("shoppers", "choice", 1.0, None);
    b.node(
        "paid",
        ("Compra pagada", "Purchase paid"),
        (1010.0, 290.0),
        NodeKind::Sink(SinkConfig { sla_target_sec: Some(8.0 * MIN), counts_as_completed: true }),
        CostConfig { sla_penalty: 0.5, revenue_per_entity: 6.0, ..Default::default() },
    );
    for i in 1..=4 {
        let (q, s, y) = (format!("line-{i}"), format!("cashier-{i}"), 80.0 + 140.0 * f64::from(i - 1));
        b.node(
            &q,
            (&format!("Cola {i}"), &format!("Line {i}")),
            (540.0, y),
            NodeKind::Queue(QueueConfig {
                capacity: Some(12),
                reneging: Some(Reneging { patience: Distribution::Weibull { shape: 2.5, scale: 15.0 * MIN }, divert_to: None }),
                ..Default::default()
            }),
            CostConfig { holding_per_hour: 4.0, abandon_penalty: 9.0, ..Default::default() },
        );
        let mut cfg = server(1, lognormal(1.5, 0.8));
        cfg.service_overrides = vec![ServiceOverride { category: trolley.clone(), distribution: lognormal(3.6, 1.6) }];
        cfg.schedule_id = Some(format!("till-{i}"));
        b.node(&s, (&format!("Caja {i}"), &format!("Till {i}")), (770.0, y), NodeKind::Server(cfg), staffed(15.0));
        b.edge("choice", &q, 1.0, None);
        b.chain(&[&q, &s, "paid"]);
    }
    (
        b.t("Cajas de supermercado", "Supermarket tills"),
        b.t(
            "Horario comercial, turnos de caja, elección de la cola más corta y abandono por impaciencia.",
            "Opening hours, till shifts, shortest-queue choice and impatient customers.",
        ),
        TimeUnit::Minutes,
        RunConfig { warmup_sec: 0.0, ..week_run() },
        // Two tellers per till at peak time is unrealistic; the variant doubles
        // the busiest one to represent an assisted self-checkout.
        Some(("cashier-1", 2, b.t("Autocobro en caja 1", "Self-checkout at till 1"))),
    )
}

fn factory(b: &mut Builder) -> Recipe {
    let (a, bb, c) = (b.t("Pieza A", "Part A"), b.t("Pieza B", "Part B"), b.t("Pieza C", "Part C"));
    b.node(
        "blanks",
        ("Entrada de material", "Material input"),
        (60.0, 200.0),
        NodeKind::Source(SourceConfig {
            arrivals: ArrivalProcess::Interarrival { distribution: Distribution::Gamma { shape: 3.0, scale: 1.54 * MIN } },
            batch_size: 1,
            max_entities: None,
            classes: vec![class(a.clone(), 50.0, 0), class(bb, 30.0, 0), class(c.clone(), 20.0, 0)],
        }),
        CostConfig::default(),
    );
    let buffer = |n: u32| QueueConfig { capacity: Some(n), full_policy: FullPolicy::Blocking, ..Default::default() };
    let wip = CostConfig { holding_per_hour: 3.5, ..Default::default() };
    b.node("stock", ("Almacén de entrada", "Input stock"), (260.0, 200.0), NodeKind::Queue(queue(Discipline::Fifo)), wip.clone());
    let mut cut = server(2, Distribution::Triangular { min: 4.0 * MIN, mode: 6.0 * MIN, max: 9.0 * MIN });
    cut.failures = Some(Failures {
        mtbf: Distribution::Exponential { mean: 14.0 * HOUR },
        mttr: lognormal(35.0, 20.0),
    });
    b.node("cutting", ("Corte", "Cutting"), (460.0, 200.0), NodeKind::Server(cut), staffed(32.0));
    b.node("buffer-1", ("Buffer de mecanizado", "Machining buffer"), (660.0, 200.0), NodeKind::Queue(buffer(6)), wip.clone());
    let mut cnc = server(3, Distribution::TruncatedNormal { mean: 9.5 * MIN, std_dev: 1.4 * MIN });
    cnc.setup = Some(Distribution::Uniform { min: 2.0 * MIN, max: 5.0 * MIN });
    cnc.service_overrides =
        vec![ServiceOverride { category: c, distribution: Distribution::TruncatedNormal { mean: 12.0 * MIN, std_dev: 2.0 * MIN } }];
    cnc.failures = Some(Failures {
        mtbf: Distribution::Weibull { shape: 1.6, scale: 20.0 * HOUR },
        mttr: Distribution::Gamma { shape: 2.0, scale: 25.0 * MIN },
    });
    b.node("machining", ("Mecanizado CNC", "CNC machining"), (860.0, 200.0), NodeKind::Server(cnc), CostConfig { active_per_hour: 8.0, ..staffed(41.0) });
    b.node("rework-q", ("Cola de retrabajo", "Rework queue"), (660.0, 400.0), NodeKind::Queue(queue(Discipline::Fifo)), wip.clone());
    b.node("buffer-2", ("Buffer de inspección", "Inspection buffer"), (1060.0, 200.0), NodeKind::Queue(buffer(4)), wip);
    b.node(
        "inspection",
        ("Inspección", "Inspection"),
        (1260.0, 200.0),
        NodeKind::Server(server(1, Distribution::Empirical {
            points: [(2.0, 25.0), (3.0, 45.0), (4.0, 22.0), (6.0, 8.0)]
                .iter()
                .map(|(v, w)| EmpiricalPoint { value: v * MIN, weight: *w })
                .collect(),
            interpolate: false,
        })),
        staffed(24.0),
    );
    b.node(
        "quality",
        ("Control de calidad", "Quality gate"),
        (1460.0, 200.0),
        NodeKind::Router(RouterConfig { rule: RoutingRule::Probabilistic, overflow_threshold: None }),
        CostConfig::default(),
    );
    b.node(
        "finished",
        ("Producto terminado", "Finished goods"),
        (1720.0, 130.0),
        NodeKind::Sink(SinkConfig { sla_target_sec: Some(120.0 * MIN), counts_as_completed: true }),
        CostConfig { revenue_per_entity: 38.0, sla_penalty: 2.0, ..Default::default() },
    );
    b.node(
        "scrap",
        ("Chatarra", "Scrap"),
        (1720.0, 290.0),
        NodeKind::Sink(SinkConfig { sla_target_sec: None, counts_as_completed: false }),
        CostConfig::default(),
    );
    b.chain(&["blanks", "stock", "cutting", "buffer-1", "machining", "buffer-2", "inspection", "quality"]);
    b.edge("quality", "finished", 92.0, None);
    b.edge("quality", "rework-q", 6.0, None);
    b.edge("quality", "scrap", 2.0, None);
    b.edge("rework-q", "machining", 1.0, None);
    (
        b.t("Línea de producción industrial", "Industrial production line"),
        b.t(
            "Buffers finitos con bloqueo, averías, cambios de formato y retrabajo.",
            "Finite buffers with blocking, breakdowns, changeovers and rework.",
        ),
        TimeUnit::Minutes,
        week_run(),
        Some(("machining", 4, b.t("Cuarta CNC", "Fourth CNC"))),
    )
}

fn warehouse(b: &mut Builder) -> Recipe {
    b.schedule("orders", ("Pedidos por hora", "Orders per hour"), ScheduleKind::Rate, |d, h| {
        let v = match h {
            6..=8 => 14.0,
            9..=12 => 24.0,
            13..=15 => 18.0,
            16..=19 => 27.0,
            20..=21 => 12.0,
            _ => 3.0,
        };
        if d >= 5 { v * 0.45 } else { v }
    });
    b.schedule("trucks", ("Camiones por hora", "Trucks per hour"), ScheduleKind::Rate, |d, h| match (d, h) {
        (0..=4, 6..=13) => 0.95,
        (0..=4, 14..=18) => 0.45,
        (5, 7..=11) => 0.5,
        _ => 0.0,
    });
    b.schedule("fleet", ("Carretillas disponibles", "Available forklifts"), ScheduleKind::Capacity, |d, h| match (d, h) {
        (0..=4, 6..=21) => 6.0,
        (5..=6, 6..=21) => 3.0,
        _ => 2.0,
    });
    let (urgent, standard, pallet) = (b.t("Exprés", "Express"), b.t("Estándar", "Standard"), b.t("Palé", "Pallet"));
    b.node(
        "inbound",
        ("Camiones de recepción", "Inbound trucks"),
        (60.0, 110.0),
        NodeKind::Source(SourceConfig {
            arrivals: ArrivalProcess::Nhpp { schedule_id: "trucks".into(), multiplier: 1.0 },
            batch_size: 18,
            max_entities: None,
            classes: vec![class(pallet, 1.0, 0)],
        }),
        CostConfig::default(),
    );
    let holding = CostConfig { holding_per_hour: 1.2, ..Default::default() };
    b.node("dock-q", ("Muelle de entrada", "Inbound dock"), (260.0, 110.0), NodeKind::Queue(queue(Discipline::Fifo)), holding.clone());
    let mut unload = server(3, lognormal(3.0, 1.0));
    unload.resources = need("forklifts");
    b.node("unload", ("Descarga", "Unloading"), (460.0, 110.0), NodeKind::Server(unload), staffed(4.0));
    b.node("putaway-q", ("Playa de recepción", "Staging area"), (660.0, 110.0), NodeKind::Queue(queue(Discipline::Spt)), holding.clone());
    let mut put = server(3, Distribution::Gamma { shape: 5.0, scale: 1.0 * MIN });
    put.resources = need("forklifts");
    b.node("putaway", ("Ubicación en estantería", "Put-away"), (860.0, 110.0), NodeKind::Server(put), staffed(4.0));
    b.node("stored", ("Stock ubicado", "Stored"), (1260.0, 110.0), NodeKind::Sink(SinkConfig::default()), CostConfig::default());
    b.node(
        "forklifts",
        ("Carretillas", "Forklifts"),
        (660.0, 290.0),
        NodeKind::ResourcePool(PoolConfig { capacity: 6, schedule_id: Some("fleet".into()) }),
        staffed(27.0),
    );
    b.node(
        "orders-in",
        ("Pedidos de expedición", "Outbound orders"),
        (60.0, 470.0),
        NodeKind::Source(SourceConfig {
            arrivals: ArrivalProcess::Nhpp { schedule_id: "orders".into(), multiplier: 1.0 },
            batch_size: 1,
            max_entities: None,
            classes: vec![class(urgent, 20.0, 5), class(standard, 80.0, 1)],
        }),
        CostConfig::default(),
    );
    b.node("pick-q", ("Pedidos pendientes", "Open orders"), (260.0, 470.0), NodeKind::Queue(queue(Discipline::Priority)), holding.clone());
    let mut pick = server(5, lognormal(8.0, 3.0));
    pick.resources = need("forklifts");
    pick.resource_priority = 1;
    b.node("picking", ("Preparación", "Picking"), (460.0, 470.0), NodeKind::Server(pick), staffed(6.0));
    b.node(
        "load-q",
        ("Playa de carga", "Loading bay"),
        (660.0, 470.0),
        NodeKind::Queue(QueueConfig { capacity: Some(10), full_policy: FullPolicy::Blocking, discipline: Discipline::Priority, ..Default::default() }),
        holding,
    );
    let mut load = server(2, lognormal(3.5, 1.2));
    load.resources = need("forklifts");
    load.resource_priority = 2;
    b.node("loading", ("Carga de camión", "Truck loading"), (860.0, 470.0), NodeKind::Server(load), staffed(5.0));
    b.node(
        "express",
        ("¿Exprés?", "Express?"),
        (1060.0, 470.0),
        NodeKind::Router(RouterConfig { rule: RoutingRule::Conditional, overflow_threshold: None }),
        CostConfig::default(),
    );
    let sla = |m: f64| NodeKind::Sink(SinkConfig { sla_target_sec: Some(m * MIN), counts_as_completed: true });
    b.node("ship-fast", ("Expedido exprés", "Shipped express"), (1330.0, 400.0), sla(45.0), CostConfig { sla_penalty: 9.0, ..Default::default() });
    b.node("ship", ("Expedido", "Shipped"), (1330.0, 540.0), sla(120.0), CostConfig { sla_penalty: 3.0, ..Default::default() });
    b.chain(&["inbound", "dock-q", "unload", "putaway-q", "putaway", "stored"]);
    b.chain(&["orders-in", "pick-q", "picking", "load-q", "loading", "express"]);
    let express = b.t("Exprés", "Express");
    b.edge("express", "ship-fast", 1.0, is_category(&express));
    b.edge("express", "ship", 1.0, None);
    (
        b.t("Almacén logístico", "Logistics warehouse"),
        b.t(
            "Recepción por lotes y expedición que compiten por la misma flota de carretillas.",
            "Batch inbound and outbound flows competing for the same forklift fleet.",
        ),
        TimeUnit::Minutes,
        week_run(),
        Some(("forklifts", 7, b.t("Una carretilla más", "One more forklift"))),
    )
}
