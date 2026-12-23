//! The outcome of a run in plain language, written by fixed rules: the same
//! result always gives the same sentences.

use crate::bottleneck::{Level, RootCause};
use crate::model::*;
use crate::monte_carlo::{MonteCarloResult, WarningCode};
use crate::templates::Lang;
use crate::text::Text;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum Tone {
    Info,
    Good,
    Warn,
    Bad,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Finding {
    pub tone: Tone,
    pub text: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub node_id: Option<String>,
}

/// Use below which a station is idle most of the time.
const IDLE: f64 = 0.35;

/// Describes a result, the most serious first.
pub fn summarize(sc: &Scenario, settings: &ProjectSettings, r: &MonteCarloResult, lang: Lang) -> Vec<Finding> {
    let t = Text { lang, currency: &settings.currency };
    let mut out: Vec<Finding> = Vec::new();
    let mut add = |tone, node_id: Option<&str>, text: String| out.push(Finding { tone, text, node_id: node_id.map(Into::into) });
    let name = |id: &str| sc.node(id).map_or_else(|| id.to_string(), |n| n.name.clone());
    let k = |n: &str| r.kpi(n);
    let warned = |c: WarningCode| r.warnings.iter().find(|w| w.code == c);
    let n = r.config.replications;

    if let Some(d) = &r.deadlock {
        let nodes = d.nodes.iter().map(|x| format!("«{}»", name(x))).collect::<Vec<_>>().join(", ");
        let at = t.instant(&settings.calendar, d.first_sec);
        add(
            Tone::Bad,
            d.nodes.first().map(String::as_str),
            t.say(
                format!("El sistema se bloquea en {} de {n} réplicas, la primera vez el {at}: {nodes} se esperan entre sí y nada puede avanzar. Dé más sitio a esas colas o permita que quien no cabe se marche.", d.replications),
                format!("The system locks up in {} of {n} replications, the first time on {at}: {nodes} wait for each other and nothing can move. Give those queues more room, or let whoever does not fit leave.", d.replications),
            ),
        );
    }
    if let Some(w) = warned(WarningCode::Unstable) {
        add(
            Tone::Bad,
            None,
            t.say(
                format!("{} de {n} réplicas se detuvieron porque el trabajo acumulado crecía sin límite.", t.num(w.value)),
                format!("{} of {n} replications stopped because the accumulated work grew without limit.", t.num(w.value)),
            ),
        );
    }
    for w in r.warnings.iter().filter(|w| w.code == WarningCode::SustainedGrowth) {
        let id = w.node_id.as_deref().unwrap_or("");
        add(
            Tone::Bad,
            Some(id),
            t.say(
                format!("La cola de «{}» no deja de crecer: {} entidades más cada hora. Llega más trabajo del que se puede atender, así que las esperas dependen de cuánto dure la simulación.", name(id), t.num(w.value)),
                format!("The line at “{}” keeps growing: {} more entities every hour. More work arrives than can be done, so waits depend on how long the simulation lasts.", name(id), t.num(w.value)),
            ),
        );
    }

    // What the system achieves.
    if let Some(done) = k("throughput_per_hour") {
        let base = t.say(format!("Se completan {} entidades por hora", t.num(done)), format!("{} entities are completed per hour", t.num(done)));
        let rest = match (k("wait_mean"), k("wait_p90"), k("lead_mean")) {
            (Some(w), _, Some(l)) if w < 0.5 => t.say(format!(", casi sin esperas, y pasan dentro {} de media.", t.dur(l)), format!(", with almost no waiting, and they spend {} inside on average.", t.dur(l))),
            (Some(w), Some(p), Some(l)) => t.say(
                format!(". Esperan {} de media (9 de cada 10, menos de {}) y pasan dentro {}.", t.dur(w), t.dur(p), t.dur(l)),
                format!(". They wait {} on average (9 out of 10, less than {}) and spend {} inside.", t.dur(w), t.dur(p), t.dur(l)),
            ),
            _ => ".".into(),
        };
        add(Tone::Info, None, base + &rest);
    }
    if let (Some(ok), Some(target)) = (k("sla_pct"), r.sla_target_sec) {
        let tone = if ok >= 95.0 { Tone::Good } else if ok >= 80.0 { Tone::Warn } else { Tone::Bad };
        add(
            tone,
            None,
            t.say(
                format!("El {} cumple el objetivo de salir en {}.", t.pct(ok), t.dur(target)),
                format!("{} meet the target of leaving within {}.", t.pct(ok), t.dur(target)),
            ),
        );
    }
    if let Some(a) = k("abandon_pct").filter(|a| *a >= 0.5) {
        let worst = r.nodes.iter().max_by(|a, b| a.lost_per_hour.total_cmp(&b.lost_per_hour)).filter(|w| w.lost_per_hour > 0.0);
        let at = worst.map_or(String::new(), |w| t.say(format!(", sobre todo en «{}»", name(&w.node_id)), format!(", mostly at “{}”", name(&w.node_id))));
        add(
            if a >= 5.0 { Tone::Bad } else { Tone::Warn },
            worst.map(|w| w.node_id.as_str()),
            t.say(format!("El {} se marcha sin ser atendido{at}.", t.pct(a)), format!("{} leave without being served{at}.", t.pct(a))),
        );
    }

    // Where and when.
    let growing = |id: &str| r.warnings.iter().any(|w| w.code == WarningCode::SustainedGrowth && w.node_id.as_deref() == Some(id));
    match r.bottlenecks.first().filter(|b| b.level != Level::Healthy && !growing(&b.node_id)) {
        Some(b) => {
            let who = name(&b.node_id);
            let use_pct = t.pct(100.0 * b.rho.min(1.0));
            let other = b.related_node.as_deref().map(|x| format!(" («{}»)", name(x))).unwrap_or_default();
            let text = match b.cause {
                Some(RootCause::HighVariability) => t.say(
                    format!("El punto más delicado es «{who}»: su ocupación es moderada ({use_pct}), pero las llegadas o los tiempos irregulares forman cola. Regularlos ayudaría tanto como añadir capacidad."),
                    format!("The weakest point is “{who}”: its load is moderate ({use_pct}), but irregular arrivals or times create a line. Smoothing them would help as much as adding capacity."),
                ),
                Some(RootCause::DownstreamBlocking) => t.say(
                    format!("El punto más delicado es «{who}»: termina su trabajo, pero el paso siguiente{other} no tiene sitio. El problema está allí."),
                    format!("The weakest point is “{who}”: it finishes its work, but the next step{other} has no room. The problem is there."),
                ),
                Some(RootCause::SharedResourceStarvation) => t.say(
                    format!("El punto más delicado es «{who}»: espera a recursos compartidos{other}. Añadir unidades allí le ayudaría más que ampliar la estación."),
                    format!("The weakest point is “{who}”: it waits for shared resources{other}. More units there would help more than enlarging the station."),
                ),
                _ => t.say(
                    format!("El punto más delicado es «{who}»: está ocupado el {use_pct} del tiempo y concentra el {} de la espera. Es donde más se nota añadir capacidad.", t.pct(100.0 * b.wait_share)),
                    format!("The weakest point is “{who}”: it is busy {use_pct} of the time and gathers {} of the waiting. Extra capacity shows the most there.", t.pct(100.0 * b.wait_share)),
                ),
            };
            add(if b.level == Level::Bottleneck { Tone::Bad } else { Tone::Warn }, Some(&b.node_id), text);
        }
        None if r.warnings.is_empty() && !r.bottlenecks.is_empty() => {
            add(Tone::Good, None, t.say("Ninguna estación está saturada.", "No station is saturated."));
        }
        None => {}
    }
    if let (Some(w), Some(mean)) = (&r.week, k("wait_mean").filter(|m| *m >= 1.0)) {
        let all: f64 = w.entities.iter().sum();
        // An hour with hardly anyone says little.
        let busy = |h: usize| w.entities[h] >= 0.2 * all / SLOTS as f64;
        let worst = (0..w.wait_sec.len()).filter(|h| busy(*h)).filter_map(|h| Some((h, w.wait_sec[h]?))).max_by(|a, b| a.1.total_cmp(&b.1));
        if let Some((h, v)) = worst.filter(|x| x.1 >= 1.5 * mean) {
            let (day, hour, times) = (t.weekday(h / 24), h % 24, t.fixed(v / mean, 1));
            add(
                Tone::Warn,
                None,
                t.say(
                    format!("La peor hora para llegar es el {day} de {hour} a {}: se esperan {} de media, {times} veces lo habitual.", hour + 1, t.dur(v)),
                    format!("The worst time to arrive is {day} from {hour}:00 to {}:00: the mean wait is {}, {times} times the usual one.", hour + 1, t.dur(v)),
                ),
            );
        }
    }
    let waits: Vec<(&str, f64)> = r.periods.iter().filter(|p| !p.month.is_empty()).filter_map(|p| Some((p.month.as_str(), p.wait_mean?.mean))).collect();
    let (hi, lo) = (waits.iter().max_by(|a, b| a.1.total_cmp(&b.1)), waits.iter().min_by(|a, b| a.1.total_cmp(&b.1)));
    if let (Some(hi), Some(lo)) = (hi, lo) {
        if hi.1 >= 1.0 && hi.1 > 1.25 * lo.1 {
            add(
                Tone::Info,
                None,
                t.say(
                    format!("El mes con más espera es {} ({}) y el que menos, {} ({}).", t.month(hi.0), t.dur(hi.1), t.month(lo.0), t.dur(lo.1)),
                    format!("The month with the longest waits is {} ({}) and the one with the shortest, {} ({}).", t.month(hi.0), t.dur(hi.1), t.month(lo.0), t.dur(lo.1)),
                ),
            );
        }
    }
    let staffed = |id: &str| sc.node(id).is_some_and(|n| matches!(n.kind, NodeKind::Server(_) | NodeKind::ResourcePool(_)) && n.cost.fixed_per_hour + n.cost.idle_per_hour > 0.0);
    let mut idle: Vec<_> = r.nodes.iter().filter(|n| staffed(&n.node_id) && n.open > 1.2 && n.occupancy.mean < IDLE).collect();
    idle.sort_by(|a, b| a.occupancy.mean.total_cmp(&b.occupancy.mean));
    if let Some(i) = idle.first() {
        add(
            Tone::Info,
            Some(&i.node_id),
            t.say(
                format!("«{}» solo trabaja el {} del tiempo que está abierto: quizá le sobre capacidad en algunas horas.", name(&i.node_id), t.pct(100.0 * i.occupancy.mean)),
                format!("“{}” only works {} of the time it is open: it may have capacity to spare at some hours.", name(&i.node_id), t.pct(100.0 * i.occupancy.mean)),
            ),
        );
    }
    if let Some(total) = k("total_cost_per_hour").filter(|c| *c > 0.0) {
        let parts = [
            (k("operating_cost_per_hour").unwrap_or(0.0), t.say("funcionamiento", "operation")),
            (k("holding_cost_per_hour").unwrap_or(0.0), t.say("tener entidades dentro", "entities inside")),
            (k("penalty_cost_per_hour").unwrap_or(0.0), t.say("penalizaciones", "penalties")),
        ];
        let most = parts.iter().max_by(|a, b| a.0.total_cmp(&b.0));
        let net = k("net_per_hour").filter(|_| k("revenue_per_hour").unwrap_or(0.0) > 0.0);
        let net = net.map_or(String::new(), |v| t.say(format!(" El resultado, con los ingresos, es de {} por hora.", t.money(v)), format!(" With the income, the net result is {} per hour.", t.money(v))));
        if let Some((v, what)) = most {
            let text = t.say(
                format!("Cuesta {} por hora; la mayor parte ({}) es {what}.{net}", t.money(total), t.pct(100.0 * v / total)),
                format!("It costs {} per hour; most of it ({}) is {what}.{net}", t.money(total), t.pct(100.0 * v / total)),
            );
            add(Tone::Info, None, text);
        }
    }

    // How far the figures can be trusted.
    if let Some(w) = warned(WarningCode::Unfinished) {
        let (mean, max) = (k("unfinished_age_mean").unwrap_or(0.0), r.kpis.get("unfinished_age_max").map_or(0.0, |e| e.max));
        add(
            Tone::Warn,
            None,
            t.say(
                format!("Al terminar quedan dentro {} entidades, que llevan {} de media y hasta {}. Las esperas solo cuentan a quien salió: las reales son mayores.", t.num(w.value), t.dur(mean), t.dur(max)),
                format!("{} entities are still inside at the end, after {} on average and up to {}. Waits only count those who left: the real ones are longer.", t.num(w.value), t.dur(mean), t.dur(max)),
            ),
        );
    }
    if warned(WarningCode::NotSettled).is_some() {
        add(
            Tone::Warn,
            None,
            t.say(
                "El sistema no llega a estabilizarse, así que no se pudo elegir el calentamiento: se usó el configurado.",
                "The system never settles, so no warm-up could be chosen: the configured one was used.",
            ),
        );
    }
    let wait = r.kpis.get("wait_mean").filter(|e| e.n > 1 && e.mean >= 1.0).map(|e| 50.0 * (e.ci_high - e.ci_low) / e.mean);
    if let Some(p) = r.precision.as_ref().filter(|p| !p.met) {
        let reached = p.reached_pct.map_or("–".into(), |v| t.pct(v));
        add(
            Tone::Warn,
            None,
            t.say(
                format!("Tras {n} réplicas no se alcanzó la precisión pedida: el margen es de ±{reached}. Sube el máximo de réplicas o alarga la simulación."),
                format!("After {n} replications the requested precision was not reached: the margin is ±{reached}. Raise the maximum or simulate for longer."),
            ),
        );
    } else if let Some(p) = wait.filter(|p| *p > 15.0) {
        add(
            Tone::Warn,
            None,
            t.say(
                format!("Con {n} réplicas, la espera media tiene un margen de ±{}: usa más réplicas antes de decidir.", t.pct(p)),
                format!("With {n} replications the mean wait has a margin of ±{}: use more replications before deciding.", t.pct(p)),
            ),
        );
    } else if n < 2 {
        add(Tone::Warn, None, t.say("Con una sola réplica no se puede saber cuánto influye el azar.", "A single replication cannot tell how much is due to chance."));
    }
    out
}
