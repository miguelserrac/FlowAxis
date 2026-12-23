//! What each block assumes, in words, and the names of the indicators.

use crate::bottleneck::{Level, RootCause};
use crate::dist::Dist;
use crate::model::*;
use crate::text::Text;

/// Magnitude of an indicator, which decides how it is written.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Unit {
    Time,
    Percent,
    Rate,
    Money,
    Number,
}

pub fn unit_of(kpi: &str) -> Unit {
    match kpi {
        k if k.starts_with("lead_") || k.starts_with("wait_") || k.starts_with("unfinished_age") => Unit::Time,
        k if k.ends_with("_pct") => Unit::Percent,
        "throughput_per_hour" | "arrivals_per_hour" => Unit::Rate,
        k if k.ends_with("_per_hour") => Unit::Money,
        _ => Unit::Number,
    }
}

/// Groups of entities, spelled out: a report has no tooltips.
pub fn kpi_name(t: &Text, kpi: &str) -> String {
    let (es, en) = match kpi {
        "throughput_per_hour" => ("Entidades completadas", "Completed entities"),
        "arrivals_per_hour" => ("Llegadas", "Arrivals"),
        "wip_mean" => ("Entidades dentro, de media", "Entities inside, on average"),
        "queue_mean" => ("Entidades en cola, de media", "Entities in queue, on average"),
        "lead_mean" => ("Tiempo total medio", "Mean total time"),
        "lead_p50" => ("Tiempo total, mediana", "Total time, median"),
        "lead_p90" => ("Tiempo total, percentil 90", "Total time, 90th percentile"),
        "lead_p95" => ("Tiempo total, percentil 95", "Total time, 95th percentile"),
        "lead_p99" => ("Tiempo total, percentil 99", "Total time, 99th percentile"),
        "wait_mean" => ("Espera media", "Mean wait"),
        "wait_p50" => ("Espera, mediana", "Wait, median"),
        "wait_p90" => ("Espera, percentil 90", "Wait, 90th percentile"),
        "wait_p95" => ("Espera, percentil 95", "Wait, 95th percentile"),
        "wait_p99" => ("Espera, percentil 99", "Wait, 99th percentile"),
        "sla_pct" => ("Dentro del objetivo (SLA)", "Within the target (SLA)"),
        "out_of_sla_pct" => ("Fuera del objetivo (SLA)", "Out of the target (SLA)"),
        "abandon_pct" => ("Abandonos", "Abandonment"),
        "efficiency_pct" => ("Eficiencia de flujo", "Flow efficiency"),
        "operating_cost_per_hour" => ("Coste operativo", "Operating cost"),
        "holding_cost_per_hour" => ("Coste de espera", "Waiting cost"),
        "penalty_cost_per_hour" => ("Penalizaciones", "Penalties"),
        "total_cost_per_hour" => ("Coste total", "Total cost"),
        "revenue_per_hour" => ("Ingresos", "Revenue"),
        "net_per_hour" => ("Resultado neto", "Net result"),
        "unfinished" => ("Entidades sin terminar", "Unfinished entities"),
        "unfinished_age_mean" => ("Antigüedad media de las que siguen dentro", "Mean age of those still inside"),
        "unfinished_age_max" => ("Antigüedad máxima de las que siguen dentro", "Oldest entity still inside"),
        other => (other, other),
    };
    t.say(es, en)
}

/// Value of an indicator with its unit.
pub fn kpi_value(t: &Text, kpi: &str, v: f64) -> String {
    let hour = |s: String| format!("{s}/h");
    match unit_of(kpi) {
        Unit::Time => t.dur(v),
        Unit::Percent => t.pct(v),
        Unit::Rate => hour(t.num(v)),
        Unit::Money => hour(t.money(v)),
        Unit::Number => t.num(v),
    }
}

pub fn level_name(t: &Text, l: Level) -> String {
    match l {
        Level::Healthy => t.say("Fluido", "Healthy"),
        Level::Pressure => t.say("Presión", "Pressure"),
        Level::Bottleneck => t.say("Cuello de botella", "Bottleneck"),
    }
}
pub fn cause_name(t: &Text, c: RootCause) -> String {
    match c {
        RootCause::CapacitySaturation => t.say("Capacidad saturada", "Saturated capacity"),
        RootCause::HighVariability => t.say("Alta variabilidad", "High variability"),
        RootCause::DownstreamBlocking => t.say("Bloqueo aguas abajo", "Downstream blocking"),
        RootCause::SharedResourceStarvation => t.say("Falta de recursos compartidos", "Shared resource shortage"),
    }
}

pub fn kind_name(t: &Text, k: &NodeKind) -> String {
    let (es, en) = match k {
        NodeKind::Source(_) => ("Entrada", "Source"),
        NodeKind::Queue(_) => ("Cola", "Queue"),
        NodeKind::Server(_) => ("Estación", "Station"),
        NodeKind::Router(_) => ("Enrutador", "Router"),
        NodeKind::ResourcePool(_) => ("Recursos", "Resources"),
        NodeKind::Sink(_) => ("Salida", "Sink"),
        NodeKind::Delay(_) => ("Demora", "Delay"),
        NodeKind::Seize(_) => ("Tomar", "Seize"),
        NodeKind::Release(_) => ("Soltar", "Release"),
        NodeKind::Assign(_) => ("Asignar", "Assign"),
        NodeKind::Batch(_) => ("Agrupar", "Batch"),
        NodeKind::Separate(_) => ("Separar", "Separate"),
        NodeKind::Assembly(_) => ("Ensamblar", "Assembly"),
        NodeKind::Gate(_) => ("Puerta", "Gate"),
    };
    t.say(es, en)
}

/// A distribution of times with its parameters.
pub fn distribution(t: &Text, d: &Distribution) -> String {
    let (time, n) = (|v: f64| t.dur(v), |v: f64| t.num(v));
    match d {
        Distribution::Deterministic { value } => time(*value),
        Distribution::Exponential { mean } => t.say(format!("exponencial, media {}", time(*mean)), format!("exponential, mean {}", time(*mean))),
        Distribution::TruncatedNormal { mean, std_dev } => {
            t.say(format!("normal truncada ({}; desv. {})", time(*mean), time(*std_dev)), format!("truncated normal ({}; s.d. {})", time(*mean), time(*std_dev)))
        }
        Distribution::Lognormal { mean, std_dev } => {
            t.say(format!("lognormal, media {}, desv. {}", time(*mean), time(*std_dev)), format!("lognormal, mean {}, s.d. {}", time(*mean), time(*std_dev)))
        }
        Distribution::Weibull { shape, scale } => {
            t.say(format!("Weibull, forma {}, escala {}", n(*shape), time(*scale)), format!("Weibull, shape {}, scale {}", n(*shape), time(*scale)))
        }
        Distribution::Gamma { shape, scale } => {
            t.say(format!("gamma, forma {}, escala {}", n(*shape), time(*scale)), format!("gamma, shape {}, scale {}", n(*shape), time(*scale)))
        }
        Distribution::Triangular { min, mode, max } => {
            t.say(format!("triangular ({}, {}, {})", time(*min), time(*mode), time(*max)), format!("triangular ({}, {}, {})", time(*min), time(*mode), time(*max)))
        }
        Distribution::Uniform { min, max } => t.say(format!("uniforme entre {} y {}", time(*min), time(*max)), format!("uniform between {} and {}", time(*min), time(*max))),
        Distribution::Empirical { points, .. } => {
            let mean = time(Dist::compile(d).mean());
            t.say(format!("tabla de {} valores, media {mean}", points.len()), format!("table of {} values, mean {mean}", points.len()))
        }
    }
}

fn condition(t: &Text, c: &Condition) -> String {
    let parts: Vec<String> = c
        .clauses
        .iter()
        .map(|x| {
            let op = match x.op {
                CompareOp::Eq => "=",
                CompareOp::Ne => "≠",
                CompareOp::Gt => ">",
                CompareOp::Ge => "≥",
                CompareOp::Lt => "<",
                CompareOp::Le => "≤",
            };
            let value = match &x.value {
                AttrValue::Number(v) => t.num(*v),
                AttrValue::Text(s) => s.clone(),
            };
            format!("{} {op} {value}", field(t, &x.field))
        })
        .collect();
    parts.join(&if c.combine == Combinator::All { t.say(" y ", " and ") } else { t.say(" o ", " or ") })
}

fn field(t: &Text, name: &str) -> String {
    match name {
        "category" => t.say("categoría", "category"),
        "priority" => t.say("prioridad", "priority"),
        other => other.into(),
    }
}

fn constant(t: &Text, v: &AttrInit) -> String {
    match v {
        AttrInit::Number(v) => t.num(*v),
        AttrInit::Text(s) => s.clone(),
        // Attributes are plain numbers, not times: only the shape is named.
        AttrInit::Sampled(d) => t.say(format!("valor al azar, media {}", t.num(Dist::compile(d).mean())), format!("random value, mean {}", t.num(Dist::compile(d).mean()))),
    }
}

/// Where the entities go after a block, when there is a choice.
pub fn exits(t: &Text, sc: &Scenario, n: &Node) -> Option<String> {
    let NodeKind::Router(c) = &n.kind else { return None };
    let ways: Vec<&Edge> = sc.edges.iter().filter(|e| e.from == n.id).collect();
    let total: f64 = ways.iter().map(|e| e.weight).sum();
    let list = ways.iter().map(|e| {
        let to = sc.node(&e.to).map_or(e.to.as_str(), |x| x.name.as_str());
        match (c.rule, &e.condition) {
            (RoutingRule::Probabilistic, _) if total > 0.0 => format!("{to} {}", t.pct(100.0 * e.weight / total)),
            (RoutingRule::Conditional, Some(x)) => t.say(format!("{to} si {}", condition(t, x)), format!("{to} if {}", condition(t, x))),
            (RoutingRule::Conditional, None) => t.say(format!("{to} en otro caso"), format!("{to} otherwise")),
            _ => to.to_string(),
        }
    });
    Some(list.collect::<Vec<_>>().join("; "))
}

/// Everything that a block assumes, as short phrases.
pub fn assumptions(t: &Text, sc: &Scenario, n: &Node) -> Vec<String> {
    let name = |id: &str| sc.node(id).map_or_else(|| id.to_string(), |x| x.name.clone());
    let week = |id: &str| sc.schedule(id).map_or_else(|| id.to_string(), |s| s.name.clone());
    let units = |c: u32, schedule: &Option<String>| match schedule {
        Some(s) => t.say(format!("capacidad según «{}»", week(s)), format!("capacity as in “{}”", week(s))),
        None => t.say(format!("capacidad {c}"), format!("capacity {c}")),
    };
    let needs = |list: &[ResourceNeed]| {
        list.iter()
            .map(|r| format!("{} × {}", r.units, r.options().map(|p| name(p)).collect::<Vec<_>>().join(&t.say(" o ", " or "))))
            .collect::<Vec<_>>()
            .join(", ")
    };
    let mut out: Vec<String> = Vec::new();
    let mut add = |es: String, en: String| out.push(t.say(es, en));
    let dist = |d: &Distribution| distribution(t, d);
    let per_kind = |add: &mut dyn FnMut(String, String), list: &[ServiceOverride]| {
        for o in list {
            add(format!("{}: {}", o.category, dist(&o.distribution)), format!("{}: {}", o.category, dist(&o.distribution)));
        }
    };
    match &n.kind {
        NodeKind::Source(c) => {
            match &c.arrivals {
                ArrivalProcess::Poisson { rate_per_hour } => {
                    let r = t.num(*rate_per_hour);
                    add(format!("llegadas de Poisson, {r}/h"), format!("Poisson arrivals, {r}/h"));
                }
                ArrivalProcess::Interarrival { distribution } => add(format!("entre llegadas: {}", dist(distribution)), format!("between arrivals: {}", dist(distribution))),
                ArrivalProcess::Nhpp { schedule_id, multiplier } => {
                    let times = if *multiplier == 1.0 { String::new() } else { format!(" × {}", t.num(*multiplier)) };
                    add(format!("llegadas de Poisson según «{}»{times}", week(schedule_id)), format!("Poisson arrivals as in “{}”{times}", week(schedule_id)));
                }
                ArrivalProcess::Appointments { schedule_id, lateness_mean_sec, lateness_sd_sec, no_show_pct } => {
                    add(format!("con cita según «{}»", week(schedule_id)), format!("by appointment as in “{}”", week(schedule_id)));
                    if *lateness_sd_sec > 0.0 || *lateness_mean_sec != 0.0 {
                        let (m, s) = (t.dur(*lateness_mean_sec), t.dur(*lateness_sd_sec));
                        add(format!("retraso medio {m}, desv. {s}"), format!("mean delay {m}, s.d. {s}"));
                    }
                    if *no_show_pct > 0.0 {
                        add(format!("no acude el {}", t.pct(*no_show_pct)), format!("{} do not come", t.pct(*no_show_pct)));
                    }
                }
                ArrivalProcess::Trace { times_sec, repeat_every_sec, .. } => {
                    let k = t.fixed(times_sec.len() as f64, 0);
                    add(format!("{k} llegadas registradas"), format!("{k} recorded arrivals"));
                    if let Some(r) = repeat_every_sec {
                        add(format!("se repiten cada {}", t.dur(*r)), format!("repeated every {}", t.dur(*r)));
                    }
                }
            }
            if c.batch_size > 1 {
                add(format!("de {} en {}", c.batch_size, c.batch_size), format!("{} at a time", c.batch_size));
            }
            if let Some(m) = c.max_entities {
                add(format!("{m} como máximo"), format!("{m} at most"));
            }
            let total: f64 = c.classes.iter().map(|k| k.weight).sum();
            if c.classes.len() > 1 && total > 0.0 {
                let mix = c.classes.iter().map(|k| format!("{} {}", k.category, t.pct(100.0 * k.weight / total))).collect::<Vec<_>>().join(", ");
                out.push(mix);
            }
        }
        NodeKind::Queue(c) => {
            let order = match c.discipline {
                Discipline::Fifo => ("por orden de llegada", "first come, first served"),
                Discipline::Lifo => ("último en llegar, primero en salir", "last come, first served"),
                Discipline::Priority => ("por prioridad", "by priority"),
                Discipline::Spt => ("primero el servicio más corto", "shortest service first"),
            };
            add(order.0.into(), order.1.into());
            match (c.capacity, c.full_policy) {
                (None, _) => add("sin límite de sitio".into(), "unlimited room".into()),
                (Some(k), FullPolicy::Blocking) => add(format!("{k} sitios; si se llena, bloquea"), format!("{k} places; blocks when full")),
                (Some(k), FullPolicy::Balking) => match &c.divert_to {
                    Some(d) => add(format!("{k} sitios; si se llena, a {}", name(d)), format!("{k} places; when full, to {}", name(d))),
                    None => add(format!("{k} sitios; si se llena, se van"), format!("{k} places; they leave when it is full")),
                },
            }
            if let Some(r) = &c.reneging {
                add(format!("paciencia: {}", dist(&r.patience)), format!("patience: {}", dist(&r.patience)));
            }
        }
        NodeKind::Server(c) => {
            out.push(units(c.capacity, &c.schedule_id));
            let mut add = |es: String, en: String| out.push(t.say(es, en));
            add(format!("servicio: {}", dist(&c.service)), format!("service: {}", dist(&c.service)));
            per_kind(&mut add, &c.service_overrides);
            if let Some(s) = &c.setup {
                add(format!("preparación: {}", dist(s)), format!("setup: {}", dist(s)));
            }
            if let Some(f) = &c.failures {
                add(format!("entre fallos: {}; reparación: {}", dist(&f.mtbf), dist(&f.mttr)), format!("between failures: {}; repair: {}", dist(&f.mtbf), dist(&f.mttr)));
            }
            if !c.resources.is_empty() {
                add(format!("necesita {}", needs(&c.resources)), format!("needs {}", needs(&c.resources)));
            }
            if c.schedule_id.is_some() && c.shift_policy == ShiftPolicy::PreemptResume {
                add("al cierre, lo que queda se interrumpe y continúa después".into(), "at closing time, running work stops and continues later".into());
            }
            if c.priority_preemption {
                add("lo urgente interrumpe el servicio".into(), "urgent entities interrupt the service".into());
            }
        }
        NodeKind::Router(c) => {
            let rule = match c.rule {
                RoutingRule::Probabilistic => ("al azar", "at random"),
                RoutingRule::Conditional => ("según condiciones", "by conditions"),
                RoutingRule::JoinShortestQueue => ("a la cola más corta", "to the shortest queue"),
                RoutingRule::RoundRobin => ("por turno", "in turns"),
                RoutingRule::Overflow => ("al primero con sitio", "to the first one with room"),
            };
            add(rule.0.into(), rule.1.into());
            out.extend(exits(t, sc, n));
        }
        NodeKind::ResourcePool(c) => out.push(units(c.capacity, &c.schedule_id)),
        NodeKind::Sink(c) => {
            if let Some(s) = c.sla_target_sec {
                add(format!("objetivo: salir en {}", t.dur(s)), format!("target: out in {}", t.dur(s)));
            }
            if !c.counts_as_completed {
                add("no cuenta como completada".into(), "does not count as completed".into());
            }
        }
        NodeKind::Delay(c) => {
            out.push(dist(&c.duration));
            let mut add = |es: String, en: String| out.push(t.say(es, en));
            per_kind(&mut add, &c.overrides);
        }
        NodeKind::Seize(c) => out.push(needs(&c.resources)),
        NodeKind::Release(c) => {
            let list = c.pools.iter().map(|p| name(p)).collect::<Vec<_>>().join(", ");
            if list.is_empty() { add("todo lo que retiene".into(), "everything it holds".into()) } else { out.push(list) }
        }
        NodeKind::Assign(c) => {
            for o in &c.operations {
                let (f, v) = (field(t, &o.target), constant(t, &o.value));
                out.push(match o.op {
                    AssignOp::Set => format!("{f} = {v}"),
                    AssignOp::Add => format!("{f} + {v}"),
                    AssignOp::Multiply => format!("{f} × {v}"),
                });
            }
        }
        NodeKind::Batch(c) => {
            add(format!("lotes de {}", c.size), format!("groups of {}", c.size));
            if let Some(w) = c.max_wait_sec {
                add(format!("espera máxima {}", t.dur(w)), format!("waits {} at most", t.dur(w)));
            }
            if c.by_category {
                add("de la misma categoría".into(), "of the same category".into());
            }
        }
        NodeKind::Separate(c) => match c.mode {
            SeparateMode::Split => add("deshace el lote".into(), "undoes the group".into()),
            SeparateMode::Duplicate => add(format!("añade copias: {}", c.copies), format!("adds copies: {}", c.copies)),
        },
        NodeKind::Assembly(c) => {
            for p in &c.pieces {
                out.push(format!("{} × {}", p.units, name(&p.from)));
            }
            if c.pieces.is_empty() {
                out.push(t.say("una pieza de cada entrada", "one piece from each input"));
            }
            if c.same_origin {
                out.push(t.say("del mismo origen", "of the same origin"));
            }
        }
        NodeKind::Gate(c) => match &c.schedule_id {
            Some(s) => add(format!("abre según «{}»", week(s)), format!("opens as in “{}”", week(s))),
            None => add("siempre abierta".into(), "always open".into()),
        },
    }
    out
}

/// Costs of a block, as short phrases.
pub fn costs(t: &Text, c: &CostConfig) -> Vec<String> {
    let hour = |v: f64| format!("{}/h", t.money(v));
    [
        (c.fixed_per_hour, "fijo", "fixed", true),
        (c.active_per_hour, "en uso", "in use", true),
        (c.idle_per_hour, "parado", "idle", true),
        (c.per_use, "por uso", "per use", false),
        (c.holding_per_hour, "por entidad y hora", "per entity and hour", false),
        (c.abandon_penalty, "por abandono", "per abandonment", false),
        (c.sla_penalty, "por salir fuera del objetivo", "per exit out of the target", false),
        (c.revenue_per_entity, "de ingreso por entidad", "of income per entity", false),
    ]
    .into_iter()
    .filter(|x| x.0 != 0.0)
    .map(|(v, es, en, hourly)| format!("{} {}", if hourly { hour(v) } else { t.money(v) }, t.say(es, en)))
    .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::templates::{build, Lang, Template};

    #[test]
    fn every_block_of_the_templates_is_described() {
        for lang in [Lang::Es, Lang::En] {
            let t = Text { lang, currency: "€" };
            for template in Template::ALL {
                let p = build(template, lang);
                for n in p.scenarios.iter().flat_map(|s| s.nodes.iter().map(move |n| (s, n))) {
                    let text = assumptions(&t, n.0, n.1);
                    assert!(matches!(n.1.kind, NodeKind::Sink(_)) || !text.is_empty(), "{}", n.1.name);
                    // Nobody should read an identifier where a name goes.
                    assert!(text.iter().all(|s| !s.trim().is_empty() && !s.contains("NaN")), "{text:?}");
                }
            }
        }
    }

    #[test]
    fn indicators_have_a_name_in_both_languages() {
        for k in crate::monte_carlo::KPIS {
            let names = [Lang::Es, Lang::En].map(|lang| kpi_name(&Text { lang, currency: "" }, k));
            assert!(names.iter().all(|n| n != k), "{k}");
        }
    }
}
