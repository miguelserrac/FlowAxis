//! Templates built on resources kept across steps, appointments, assemblies
//! and groups.

use super::*;

fn rate(b: &mut Builder, id: &str, name: (&str, &str), per_hour: impl Fn(usize, usize) -> f64) {
    b.schedule(id, name, ScheduleKind::Rate, per_hour);
}

fn staff(b: &mut Builder, id: &str, name: (&str, &str), units: impl Fn(usize, usize) -> f64) {
    b.schedule(id, name, ScheduleKind::Capacity, units);
}

fn source(arrivals: ArrivalProcess, classes: Vec<EntityClass>) -> NodeKind {
    NodeKind::Source(SourceConfig { arrivals, batch_size: 1, max_entities: None, classes })
}

fn demand(schedule: &str) -> ArrivalProcess {
    ArrivalProcess::Nhpp { schedule_id: schedule.into(), multiplier: 1.0 }
}

fn pool(capacity: u32, schedule: Option<&str>) -> NodeKind {
    NodeKind::ResourcePool(PoolConfig { capacity, schedule_id: schedule.map(Into::into) })
}

/// One unit of the first pool or, if none is free, of the next ones.
fn seize(pools: &[&str]) -> NodeKind {
    let alternatives = pools[1..].iter().map(|p| (*p).to_string()).collect();
    NodeKind::Seize(SeizeConfig { resources: vec![ResourceNeed { pool_id: pools[0].into(), units: 1, alternatives }], priority: 0 })
}

fn delay(duration: Distribution) -> NodeKind {
    NodeKind::Delay(DelayConfig { duration, overrides: vec![] })
}

fn router(rule: RoutingRule) -> NodeKind {
    NodeKind::Router(RouterConfig { rule, overflow_threshold: None })
}

fn sink(sla_min: Option<f64>, completed: bool) -> NodeKind {
    NodeKind::Sink(SinkConfig { sla_target_sec: sla_min.map(|m| m * MIN), counts_as_completed: completed })
}

fn waits(discipline: Discipline, patience: Option<Distribution>, divert_to: Option<&str>) -> NodeKind {
    let reneging = patience.map(|patience| Reneging { patience, divert_to: divert_to.map(Into::into) });
    NodeKind::Queue(QueueConfig { discipline, reneging, ..Default::default() })
}

fn free() -> CostConfig {
    CostConfig::default()
}

pub(super) fn call_center(b: &mut Builder) -> Recipe {
    rate(b, "calls", ("Llamadas por hora", "Calls per hour"), |d, h| {
        let v = match h {
            8 => 45.0,
            9 => 95.0,
            10..=12 => 125.0,
            13..=15 => 80.0,
            16..=18 => 110.0,
            19 => 60.0,
            _ => 0.0,
        };
        [1.15, 1.0, 1.0, 0.95, 1.05, 0.0, 0.0][d] * v
    });
    let shift = |peak: f64, base: f64| move |d: usize, h: usize| match h {
        9..=12 | 16..=18 if d < 5 => peak,
        8..=20 if d < 5 => base,
        _ => 0.0,
    };
    staff(b, "shift-sales", ("Turnos de ventas", "Sales shifts"), shift(5.0, 3.0));
    staff(b, "shift-support", ("Turnos de soporte", "Support shifts"), shift(6.0, 4.0));
    staff(b, "shift-multi", ("Turnos polivalentes", "Multi-skilled shifts"), shift(3.0, 2.0));
    let (sales, support) = (b.t("Ventas", "Sales"), b.t("Soporte", "Support"));
    b.node("calls-in", ("Llamadas entrantes", "Incoming calls"), (60.0, 200.0), source(demand("calls"), vec![class(sales.clone(), 55.0, 0), class(support, 45.0, 0)]), free());
    b.node("menu", ("Menú de voz", "Voice menu"), (260.0, 200.0), delay(lognormal(0.6, 0.25)), free());
    b.node("topic", ("Motivo", "Topic"), (460.0, 200.0), router(RoutingRule::Conditional), free());
    let patience = || Some(Distribution::Weibull { shape: 1.3, scale: 4.0 * MIN });
    for (id, name, y, own, minutes) in [("sales", ("ventas", "sales"), 80.0, "agents-sales", 4.5), ("support", ("soporte", "support"), 320.0, "agents-support", 7.0)] {
        let (q, s, talk) = (format!("{id}-q"), format!("{id}-agent"), format!("{id}-call"));
        let queue = waits(Discipline::Fifo, patience(), Some("again"));
        b.node(&q, (&format!("Espera de {}", name.0), &format!("Waiting for {}", name.1)), (660.0, y), queue, CostConfig { abandon_penalty: 3.0, ..free() });
        b.node(&s, (&format!("Agente de {}", name.0), &format!("Agent for {}", name.1)), (860.0, y), seize(&[own, "agents-multi"]), free());
        b.node(&talk, (&format!("Llamada de {}", name.0), &format!("Call to {}", name.1)), (1060.0, y), NodeKind::Server(server(40, lognormal(minutes, minutes * 0.6))), free());
        b.edge("topic", &q, 1.0, is_category(&sales).filter(|_| id == "sales"));
        b.chain(&[&q, &s, &talk, "done"]);
    }
    b.node("agents-sales", ("Agentes de ventas", "Sales agents"), (760.0, 560.0), pool(5, Some("shift-sales")), staffed(17.0));
    b.node("agents-multi", ("Agentes polivalentes", "Multi-skilled agents"), (960.0, 560.0), pool(3, Some("shift-multi")), staffed(20.0));
    b.node("agents-support", ("Agentes de soporte", "Support agents"), (1160.0, 560.0), pool(6, Some("shift-support")), staffed(18.0));
    b.node("again", ("¿Vuelve a llamar?", "Calls again?"), (660.0, 440.0), router(RoutingRule::Probabilistic), free());
    b.node("later", ("Rato hasta rellamar", "Time before calling again"), (360.0, 440.0), delay(Distribution::Exponential { mean: 12.0 * MIN }), free());
    b.node("done", ("Llamada atendida", "Call answered"), (1300.0, 200.0), sink(Some(12.0), true), CostConfig { sla_penalty: 0.5, ..free() });
    b.node("lost", ("Llamada perdida", "Call lost"), (1300.0, 440.0), sink(None, false), free());
    b.chain(&["calls-in", "menu", "topic"]);
    b.edge("again", "later", 40.0, None);
    b.edge("again", "lost", 60.0, None);
    b.edge("later", "topic", 1.0, None);
    (
        b.t("Centro de llamadas", "Call centre"),
        b.t(
            "Agentes especializados con apoyo de polivalentes, abandono por impaciencia y clientes que vuelven a llamar.",
            "Specialised agents backed by multi-skilled ones, impatient callers and people who call again.",
        ),
        TimeUnit::Minutes,
        RunConfig { warmup_sec: 0.0, ..week_run() },
        Some(("agents-multi", 5, b.t("Dos polivalentes más", "Two more multi-skilled agents"))),
    )
}

pub(super) fn restaurant(b: &mut Builder) -> Recipe {
    rate(b, "parties", ("Grupos por hora", "Parties per hour"), |d, h| {
        let v = match h {
            13 => 11.0,
            14 => 13.0,
            15 => 5.0,
            20 => 8.0,
            21 => 15.0,
            22 => 9.0,
            _ => 0.0,
        };
        1.35 * v * [0.6, 0.65, 0.75, 0.9, 1.15, 1.25, 1.0][d]
    });
    let service = |lunch: f64, dinner: f64| move |_: usize, h: usize| match h {
        12..=17 => lunch,
        19..=23 | 0..=1 => dinner,
        _ => 0.0,
    };
    staff(b, "shift-waiters", ("Turnos de sala", "Floor shifts"), service(3.0, 3.0));
    staff(b, "shift-kitchen", ("Turnos de cocina", "Kitchen shifts"), service(5.0, 6.0));
    let (small, large) = (b.t("Mesa de 2", "Party of 2"), b.t("Mesa de 4", "Party of 4"));
    b.node("parties-in", ("Llegada de clientes", "Guest arrivals"), (60.0, 200.0), source(demand("parties"), vec![class(small.clone(), 60.0, 0), class(large, 40.0, 0)]), free());
    b.node("size", ("Tamaño del grupo", "Party size"), (260.0, 200.0), router(RoutingRule::Conditional), free());
    let patience = || Some(Distribution::Triangular { min: 8.0 * MIN, mode: 20.0 * MIN, max: 40.0 * MIN });
    let cost = CostConfig { abandon_penalty: 30.0, ..free() };
    b.node("small-q", ("Espera mesa de 2", "Waiting for a table for 2"), (460.0, 100.0), waits(Discipline::Fifo, patience(), None), cost.clone());
    b.node("large-q", ("Espera mesa de 4", "Waiting for a table for 4"), (460.0, 300.0), waits(Discipline::Fifo, patience(), None), cost);
    b.node("seat-small", ("Sentar a 2", "Seat 2"), (660.0, 100.0), seize(&["tables-2", "tables-4"]), free());
    b.node("seat-large", ("Sentar a 4", "Seat 4"), (660.0, 300.0), seize(&["tables-4"]), free());
    b.edge("size", "small-q", 1.0, is_category(&small));
    b.edge("size", "large-q", 1.0, None);
    let step = |b: &mut Builder, id: &str, wait: (&str, &str), name: (&str, &str), at: (f64, f64), cfg: ServerConfig, cost: CostConfig| {
        let q = format!("{id}-q");
        b.node(&q, wait, at, waits(Discipline::Fifo, None, None), CostConfig::default());
        b.node(id, name, (at.0 + 200.0, at.1), NodeKind::Server(cfg), cost);
        b.edge(&q, id, 1.0, None);
    };
    let waiter = |minutes: f64, sd: f64| ServerConfig { resources: need("waiters"), ..server(4, lognormal(minutes, sd)) };
    step(b, "order", ("Listos para pedir", "Ready to order"), ("Toma de nota", "Order taking"), (860.0, 200.0), waiter(3.0, 1.2), free());
    let kitchen = ServerConfig { schedule_id: Some("shift-kitchen".into()), ..server(6, Distribution::Gamma { shape: 6.0, scale: 2.7 * MIN }) };
    step(b, "kitchen", ("Comandas", "Order tickets"), ("Cocina", "Kitchen"), (1260.0, 200.0), kitchen, staffed(19.0));
    step(b, "serve", ("Pase", "Pass"), ("Servir platos", "Serve dishes"), (260.0, 460.0), waiter(2.0, 0.8), free());
    b.node("eat", ("Comida", "Meal"), (660.0, 460.0), delay(lognormal(38.0, 12.0)), free());
    step(b, "bill", ("Piden la cuenta", "Ask for the bill"), ("Cobro", "Payment"), (860.0, 460.0), waiter(3.0, 1.0), free());
    b.node("free-table", ("Dejar la mesa", "Leave the table"), (1260.0, 460.0), NodeKind::Release(ReleaseConfig::default()), free());
    b.node("bye", ("Grupo atendido", "Party served"), (1460.0, 460.0), sink(Some(100.0), true), CostConfig { revenue_per_entity: 52.0, ..free() });
    b.node("tables-2", ("Mesas de 2", "Tables for 2"), (560.0, 600.0), pool(11, None), free());
    b.node("tables-4", ("Mesas de 4", "Tables for 4"), (760.0, 600.0), pool(8, None), free());
    b.node("waiters", ("Camareros", "Waiters"), (960.0, 600.0), pool(3, Some("shift-waiters")), staffed(15.0));
    b.chain(&["parties-in", "size"]);
    b.chain(&["small-q", "seat-small", "order-q"]);
    b.chain(&["large-q", "seat-large", "order-q"]);
    b.chain(&["order", "kitchen-q"]);
    b.chain(&["kitchen", "serve-q"]);
    b.chain(&["serve", "eat", "bill-q"]);
    b.chain(&["bill", "free-table", "bye"]);
    (
        b.t("Restaurante", "Restaurant"),
        b.t(
            "Cada grupo ocupa su mesa desde que se sienta hasta que paga, con camareros y cocina compartidos.",
            "Each party keeps its table from sitting down to paying, with shared waiters and kitchen.",
        ),
        TimeUnit::Minutes,
        RunConfig { warmup_sec: 0.0, ..week_run() },
        Some(("waiters", 4, b.t("Un camarero más", "One more waiter"))),
    )
}

pub(super) fn appointments(b: &mut Builder) -> Recipe {
    rate(b, "agenda", ("Citas por hora", "Appointments per hour"), |d, h| match h {
        9..=12 if d < 5 => 8.0,
        16..=18 if d < 4 => 7.0,
        _ => 0.0,
    });
    rate(b, "walk-ins", ("Sin cita por hora", "Walk-ins per hour"), |d, h| match h {
        9..=12 if d < 5 => 1.5,
        16..=18 if d < 4 => 1.0,
        _ => 0.0,
    });
    let hours = |units: f64| move |d: usize, h: usize| match h {
        9..=14 if d < 5 => units,
        16..=20 if d < 4 => units,
        _ => 0.0,
    };
    staff(b, "hours-doctor", ("Horario de consulta", "Consulting hours"), hours(1.0));
    staff(b, "hours-staff", ("Horario del personal", "Staff hours"), hours(1.0));
    let (review, first, urgent) = (b.t("Revisión", "Follow-up"), b.t("Primera visita", "First visit"), b.t("Sin cita", "Walk-in"));
    let agenda = ArrivalProcess::Appointments { schedule_id: "agenda".into(), lateness_mean_sec: -4.0 * MIN, lateness_sd_sec: 7.0 * MIN, no_show_pct: 9.0 };
    b.node("booked", ("Pacientes citados", "Booked patients"), (60.0, 120.0), source(agenda, vec![class(review, 70.0, 1), class(first.clone(), 30.0, 1)]), free());
    b.node("walk-in", ("Pacientes sin cita", "Walk-in patients"), (60.0, 290.0), source(demand("walk-ins"), vec![class(urgent, 1.0, 0)]), free());
    b.node("desk-q", ("Cola de recepción", "Reception queue"), (260.0, 200.0), waits(Discipline::Fifo, None, None), free());
    b.node("desk", ("Recepción", "Reception"), (460.0, 200.0), NodeKind::Server(ServerConfig { schedule_id: Some("hours-staff".into()), ..server(1, lognormal(1.5, 0.6)) }), staffed(16.0));
    b.node("room", ("Sala de espera", "Waiting room"), (660.0, 200.0), waits(Discipline::Priority, None, None), CostConfig { holding_per_hour: 5.0, ..free() });
    b.node("enter", ("Entrar a consulta", "Enter the surgery"), (860.0, 200.0), seize(&["doctor-a", "doctor-b"]), free());
    let mut visit = server(2, lognormal(10.0, 3.5));
    visit.service_overrides = vec![ServiceOverride { category: first, distribution: lognormal(19.0, 5.0) }];
    b.node("visit", ("Consulta", "Consultation"), (1060.0, 200.0), NodeKind::Server(visit), free());
    b.node("leave", ("Salir de consulta", "Leave the surgery"), (1260.0, 200.0), NodeKind::Release(ReleaseConfig::default()), free());
    b.node("doctor-a", ("Médico A", "Doctor A"), (860.0, 420.0), pool(1, Some("hours-doctor")), staffed(48.0));
    b.node("doctor-b", ("Médico B", "Doctor B"), (1060.0, 420.0), pool(1, Some("hours-doctor")), staffed(48.0));
    b.node("care", ("¿Enfermería?", "Nurse needed?"), (1460.0, 200.0), router(RoutingRule::Probabilistic), free());
    b.node("nurse-q", ("Espera de enfermería", "Waiting for the nurse"), (1460.0, 420.0), waits(Discipline::Fifo, None, None), free());
    b.node("nurse", ("Enfermería", "Nurse"), (1660.0, 420.0), NodeKind::Server(ServerConfig { schedule_id: Some("hours-staff".into()), ..server(1, lognormal(9.0, 3.0)) }), staffed(24.0));
    b.node("end", ("Visita terminada", "Visit finished"), (1860.0, 200.0), sink(Some(45.0), true), CostConfig { revenue_per_entity: 40.0, sla_penalty: 5.0, ..free() });
    b.chain(&["booked", "desk-q", "desk", "room", "enter", "visit", "leave", "care"]);
    b.edge("walk-in", "desk-q", 1.0, None);
    b.edge("care", "end", 70.0, None);
    b.edge("care", "nurse-q", 30.0, None);
    b.chain(&["nurse-q", "nurse", "end"]);
    (
        b.t("Consulta con cita previa", "Appointment clinic"),
        b.t(
            "Agenda con puntualidad variable y ausencias, pacientes sin cita y dos médicos que se reparten las visitas.",
            "Agenda with variable punctuality and no-shows, walk-ins and two doctors who share the visits.",
        ),
        TimeUnit::Minutes,
        RunConfig { warmup_sec: 0.0, ..week_run() },
        Some(("nurse", 2, b.t("Segunda enfermera", "Second nurse"))),
    )
}

pub(super) fn assembly_line(b: &mut Builder) -> Recipe {
    staff(b, "dock-hours", ("Horario del muelle", "Dock hours"), |_, h| f64::from(u8::from((7..21).contains(&h))));
    let tries = "intentos";
    let wip = || CostConfig { holding_per_hour: 2.5, ..CostConfig::default() };
    let fifo = || waits(Discipline::Fifo, None, None);
    let order = b.t("Equipo", "Unit");
    b.node(
        "orders",
        ("Órdenes de fabricación", "Production orders"),
        (60.0, 200.0),
        source(ArrivalProcess::Interarrival { distribution: Distribution::Gamma { shape: 4.0, scale: 1.5 * MIN } }, vec![class(order, 1.0, 0)]),
        free(),
    );
    b.node("launch", ("Lanzar cuerpo y kit", "Launch body and kit"), (260.0, 200.0), NodeKind::Separate(SeparateConfig { mode: SeparateMode::Duplicate, copies: 1 }), free());
    b.node("body-q", ("Cuerpos por fabricar", "Bodies to make"), (460.0, 100.0), fifo(), wip());
    b.node("body", ("Fabricar cuerpo", "Make body"), (660.0, 100.0), NodeKind::Server(server(2, lognormal(10.0, 2.5))), staffed(30.0));
    b.node("kit-q", ("Kits por preparar", "Kits to prepare"), (460.0, 300.0), fifo(), wip());
    b.node("kit", ("Preparar kit", "Prepare kit"), (660.0, 300.0), NodeKind::Server(server(1, Distribution::Triangular { min: 3.0 * MIN, mode: 4.5 * MIN, max: 7.0 * MIN })), staffed(21.0));
    b.node("join", ("Unir cuerpo y kit", "Join body and kit"), (860.0, 200.0), NodeKind::Assembly(AssemblyConfig { same_origin: true, ..Default::default() }), wip());
    b.node("mount-q", ("Pendiente de montaje", "Waiting for assembly"), (1060.0, 200.0), fifo(), wip());
    b.node("mount", ("Montaje", "Assembly"), (1260.0, 200.0), NodeKind::Server(server(2, lognormal(9.0, 2.0))), staffed(28.0));
    b.node("cure", ("Curado del adhesivo", "Adhesive curing"), (1460.0, 200.0), delay(Distribution::Uniform { min: 22.0 * MIN, max: 28.0 * MIN }), wip());
    b.node("test-q", ("Pendiente de prueba", "Waiting for the test"), (460.0, 460.0), fifo(), wip());
    b.node("test", ("Prueba final", "Final test"), (660.0, 460.0), NodeKind::Server(server(1, Distribution::TruncatedNormal { mean: 4.4 * MIN, std_dev: 0.8 * MIN })), staffed(26.0));
    b.node("ok", ("¿Correcto?", "Passed?"), (860.0, 460.0), router(RoutingRule::Probabilistic), free());
    let count = Assignment { target: tries.into(), op: AssignOp::Add, value: AttrInit::Number(1.0) };
    b.node("count", ("Anotar el fallo", "Record the failure"), (1060.0, 600.0), NodeKind::Assign(AssignConfig { operations: vec![count] }), free());
    b.node("retry", ("¿Segundo intento?", "Second try?"), (1260.0, 600.0), router(RoutingRule::Conditional), free());
    b.node("scrap", ("Desguace", "Scrap"), (1460.0, 600.0), sink(None, false), free());
    b.node("pallet", ("Palé de 8", "Pallet of 8"), (1060.0, 460.0), NodeKind::Batch(BatchConfig { size: 8, max_wait_sec: Some(3.0 * HOUR), by_category: false, category: None }), wip());
    b.node("dock", ("Muelle de salida", "Outbound dock"), (1260.0, 460.0), NodeKind::Gate(GateConfig { schedule_id: Some("dock-hours".into()) }), wip());
    b.node("truck", ("Transporte", "Transport"), (1460.0, 460.0), delay(lognormal(45.0, 10.0)), free());
    b.node("client", ("Entregado", "Delivered"), (1660.0, 460.0), sink(Some(8.0 * 60.0), true), CostConfig { revenue_per_entity: 95.0, sla_penalty: 4.0, ..free() });
    b.chain(&["orders", "launch", "body-q", "body", "join", "mount-q", "mount", "cure", "test-q", "test", "ok"]);
    b.chain(&["launch", "kit-q", "kit", "join"]);
    b.edge("ok", "pallet", 93.0, None);
    b.edge("ok", "count", 7.0, None);
    b.edge("count", "retry", 1.0, None);
    let first = Clause { field: tries.into(), op: CompareOp::Le, value: AttrValue::Number(1.0) };
    b.edge("retry", "mount-q", 1.0, Some(Condition { combine: Combinator::All, clauses: vec![first] }));
    b.edge("retry", "scrap", 1.0, None);
    b.chain(&["pallet", "dock", "truck", "client"]);
    (
        b.t("Montaje con ensamblaje", "Assembly line"),
        b.t(
            "Cuerpo y kit se preparan en paralelo y se unen; reproceso limitado, palés y muelle con horario.",
            "Body and kit are prepared in parallel and joined; limited rework, pallets and a dock with opening hours.",
        ),
        TimeUnit::Minutes,
        week_run(),
        Some(("kit", 2, b.t("Segundo puesto de kits", "Second kitting station"))),
    )
}
