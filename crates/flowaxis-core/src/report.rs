//! The project as a document: one HTML file without scripts or outside
//! resources, ready to print or to save as PDF, and its results as CSV.

use crate::compare::Comparison;
use crate::describe::*;
use crate::diagram::{self, escape, FONT};
use crate::model::*;
use crate::monte_carlo::{higher_is_better, MonteCarloResult, KPIS};
use crate::summary::{summarize, Tone};
use crate::templates::Lang;
use crate::text::Text;
use serde::{Deserialize, Serialize};
use std::fmt::Write;

const BLUE: &str = "#257de0";
const DAY: f64 = 24.0 * HOUR;

const STYLE: &str = "
*{box-sizing:border-box}
body{margin:0;background:#fff;color:#1b222b;font:13px/1.5 Inter,'Segoe UI',system-ui,sans-serif;-webkit-print-color-adjust:exact;print-color-adjust:exact}
main{max-width:1000px;margin:0 auto;padding:36px 32px 60px}
h1{font-size:25px;line-height:1.25;margin:0 0 6px}h2{font-size:17px;margin:34px 0 10px;padding-bottom:5px;border-bottom:2px solid #24476b}h3{font-size:13px;margin:18px 0 6px}
p{margin:0 0 10px}.lead{font-size:14px;color:#3d4754;white-space:pre-line}.meta,.note{color:#5b6675;font-size:12px}
.warn{border-left:3px solid #a86a08;background:#fbf5ea;padding:8px 12px}
ul.points{list-style:none;padding:0;margin:0}ul.points li{padding:4px 0 4px 22px;position:relative}ul.points li:before{content:'•';position:absolute;left:6px;color:#5b6675}
ul.points .good:before{content:'✓';color:#1d7a4c}ul.points .warn-item:before{content:'!';font-weight:700;color:#a86a08}ul.points .bad:before{content:'×';font-weight:700;color:#b3372f}
table{border-collapse:collapse;width:100%;font-size:12px;font-variant-numeric:tabular-nums}th{color:#5b6675;font-weight:600;text-align:left;border-bottom:1px solid #9aa6b5}
th,td{padding:5px 8px;vertical-align:top}td{border-bottom:1px solid #e3e8ee}.n{text-align:right;white-space:nowrap}
.scroll{overflow-x:auto;margin-bottom:10px}figure{margin:0 0 16px;break-inside:avoid}figure svg{display:block;width:100%;height:auto}figure.diagram{border:1px solid #d5dbe3;border-radius:6px;overflow:hidden}figure.diagram svg{max-height:640px}
figcaption{font-weight:600;margin-bottom:4px}figcaption small{display:block;font-weight:400;color:#5b6675}
.pair{display:grid;grid-template-columns:1fr 1fr;gap:0 26px}.up{color:#1d7a4c}.down{color:#b3372f}tr{break-inside:avoid}h2,h3{break-after:avoid}
@media print{main{max-width:none;padding:0}@page{size:A4;margin:14mm}}
@media (max-width:760px){.pair{grid-template-columns:1fr}}
";

// ------------------------------------------------------------------- charts

/// Plot of 480 × 240 units with its axes.
struct Plot<'a> {
    t: &'a Text<'a>,
    body: String,
    x: [f64; 2],
    y: [f64; 2],
}

const PW: f64 = 480.0;
const PH: f64 = 240.0;
const LEFT: f64 = 46.0;
const RIGHT: f64 = 12.0;
const TOP: f64 = 22.0;
const BOTTOM: f64 = 38.0;

fn ticks(lo: f64, hi: f64, count: f64) -> Vec<f64> {
    let raw = (hi - lo) / count;
    if raw <= 0.0 || !raw.is_finite() {
        return vec![lo];
    }
    let mag = 10f64.powf(raw.log10().floor());
    let step = [1.0, 2.0, 2.5, 5.0, 10.0].into_iter().map(|m| m * mag).find(|s| *s >= raw * 0.999).unwrap_or(raw);
    let first = (lo / step - 1e-9).ceil() as i64;
    (first..first + 40).map(|i| i as f64 * step).take_while(|v| *v <= hi + step * 1e-6).collect()
}

impl<'a> Plot<'a> {
    /// The vertical axis starts at zero and ends in a round value.
    fn new(t: &'a Text<'a>, x: [f64; 2], top: f64, title: &str, mark: &str) -> Self {
        let top = if top > 0.0 && top.is_finite() { top } else { 1.0 };
        let step = ticks(0.0, top, 4.0).get(1).copied().unwrap_or(top);
        let mut p = Self { t, body: String::new(), x, y: [0.0, (top / step - 1e-9).ceil() * step] };
        for v in ticks(0.0, p.y[1], 4.0) {
            let y = p.py(v);
            let _ = write!(p.body, r##"<line x1="{LEFT}" x2="{}" y1="{y:.1}" y2="{y:.1}" stroke="{}"/>"##, PW - RIGHT, if v == 0.0 { "#9aa6b5" } else { "#e3e8ee" });
            let label = format!("{}{mark}", p.tick(v));
            p.text(LEFT - 6.0, y + 3.5, "end", &label);
        }
        for v in ticks(x[0], x[1], 6.0) {
            let (at, label) = (p.px(v), p.tick(v));
            p.text(at, PH - BOTTOM + 15.0, "middle", &label);
        }
        p.text((LEFT + PW - RIGHT) / 2.0, PH - 6.0, "middle", title);
        p
    }
    fn tick(&self, v: f64) -> String {
        self.t.fixed(v, if v.abs() >= 100.0 { 0 } else { 2 })
    }
    fn px(&self, v: f64) -> f64 {
        LEFT + (v - self.x[0]) / (self.x[1] - self.x[0]).max(1e-12) * (PW - LEFT - RIGHT)
    }
    fn py(&self, v: f64) -> f64 {
        PH - BOTTOM - (v / self.y[1]) * (PH - BOTTOM - TOP)
    }
    fn text(&mut self, x: f64, y: f64, anchor: &str, s: &str) {
        let _ = write!(self.body, r##"<text x="{x:.1}" y="{y:.1}" font-size="10" fill="#5b6675" text-anchor="{anchor}">{}</text>"##, escape(s));
    }
    fn line(&mut self, points: impl Iterator<Item = (f64, f64)>, color: &str) {
        let d: Vec<String> = points.map(|(x, y)| format!("{:.1} {:.1}", self.px(x), self.py(y))).collect();
        if !d.is_empty() {
            let _ = write!(self.body, r##"<path d="M{}" fill="none" stroke="{color}" stroke-width="1.8" stroke-linejoin="round"/>"##, d.join("L"));
        }
    }
    fn band(&mut self, low: &[(f64, f64)], high: &[(f64, f64)]) {
        let d: Vec<String> = low.iter().chain(high.iter().rev()).map(|(x, y)| format!("{:.1} {:.1}", self.px(*x), self.py(*y))).collect();
        if !d.is_empty() {
            let _ = write!(self.body, r##"<path d="M{}Z" fill="{BLUE}" fill-opacity=".2"/>"##, d.join("L"));
        }
    }
    /// Vertical dashed reference with its label.
    fn mark(&mut self, v: f64, label: &str, row: f64) {
        if v < self.x[0] || v > self.x[1] {
            return;
        }
        let x = self.px(v);
        let _ = write!(self.body, r##"<line x1="{x:.1}" x2="{x:.1}" y1="{:.1}" y2="{}" stroke="#3d4754" stroke-dasharray="4 3"/>"##, 5.0 + row * 12.0, PH - BOTTOM);
        let left = x > PW * 0.72;
        self.text(if left { x - 4.0 } else { x + 4.0 }, 12.0 + row * 12.0, if left { "end" } else { "start" }, label);
    }
    fn figure(self, title: &str, note: &str) -> String {
        figure(PW, PH, &self.body, title, note)
    }
}

fn figure(w: f64, h: f64, body: &str, title: &str, note: &str) -> String {
    let caption = if note.is_empty() { String::new() } else { format!("<small>{}</small>", escape(note)) };
    format!(
        r##"<figure><figcaption>{}{caption}</figcaption><svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 {w} {h:.0}" font-family="{FONT}" role="img" aria-label="{}">{body}</svg></figure>"##,
        escape(title),
        escape(title)
    )
}

fn unit_name(t: &Text, u: TimeUnit) -> String {
    match u {
        TimeUnit::Seconds => t.say("s", "s"),
        TimeUnit::Minutes => t.say("min", "min"),
        TimeUnit::Hours => t.say("h", "h"),
        TimeUnit::Days => t.say("días", "days"),
    }
}

/// Colour between white and the blue of the series.
fn shade(k: f64) -> String {
    let k = k.clamp(0.0, 1.0);
    let mix = |a: f64, b: f64| (a + (b - a) * k).round() as u8;
    format!("#{:02x}{:02x}{:02x}", mix(238.0, 37.0), mix(243.0, 105.0), mix(249.0, 200.0))
}

/// Days in rows and hours in columns.
fn week_map(t: &Text, value: impl Fn(usize) -> Option<f64>, show: impl Fn(f64) -> String, title: &str, note: &str) -> String {
    let (left, cell_w, cell_h) = (34.0, 18.2, 18.0);
    let top = (0..SLOTS).filter_map(&value).fold(0.0, f64::max);
    let mut b = String::new();
    for d in 0..7 {
        let name: String = t.weekday(d).chars().take(3).collect();
        let _ = write!(b, r##"<text x="{}" y="{:.1}" font-size="10" fill="#5b6675" text-anchor="end">{name}</text>"##, left - 6.0, d as f64 * cell_h + 13.0);
        for h in 0..24 {
            let v = value(d * 24 + h);
            let fill = v.map_or("#ffffff".into(), |v| shade(if top > 0.0 { v / top } else { 0.0 }));
            let tip = v.map_or(String::new(), |v| format!("<title>{} {h}:00 · {}</title>", t.weekday(d), escape(&show(v))));
            let _ = write!(b, r##"<rect x="{:.1}" y="{:.1}" width="{}" height="{}" rx="2" fill="{fill}">{tip}</rect>"##, left + h as f64 * cell_w, d as f64 * cell_h + 1.0, cell_w - 1.6, cell_h - 2.0);
        }
    }
    let base = 7.0 * cell_h;
    for h in (0..=24).step_by(3) {
        let _ = write!(b, r##"<text x="{:.1}" y="{:.1}" font-size="10" fill="#5b6675" text-anchor="middle">{h}</text>"##, left + f64::from(h) * cell_w, base + 13.0);
    }
    let _ = write!(b, r##"<text x="{:.1}" y="{:.1}" font-size="10" fill="#5b6675" text-anchor="end">0 – {}</text>"##, left + 24.0 * cell_w - 54.0, base + 30.0, escape(&show(top)));
    for i in 0..8 {
        let _ = write!(b, r##"<rect x="{:.1}" y="{:.1}" width="6" height="8" fill="{}"/>"##, left + 24.0 * cell_w - 48.0 + f64::from(i) * 6.0, base + 23.0, shade(f64::from(i) / 7.0));
    }
    figure(PW, base + 36.0, &b, title, note)
}

fn charts(t: &Text, sc: &Scenario, s: &ProjectSettings, r: &MonteCarloResult) -> String {
    let mut out = String::from("<div class=\"pair\">");
    let (unit, u) = (s.time_unit.seconds(), unit_name(t, s.time_unit));
    let h = &r.lead_histogram;
    if h.bin_width > 0.0 {
        let end = h.bin_width * h.density.len() as f64 / unit;
        let tallest = h.density.iter().copied().fold(0.0, f64::max) * 100.0;
        let mut p = Plot::new(t, [0.0, end], tallest, &t.say(format!("Tiempo total ({u})"), format!("Total time ({u})")), "%");
        for (i, d) in h.density.iter().enumerate().filter(|x| *x.1 > 0.0) {
            let (a, b) = (p.px(i as f64 * h.bin_width / unit), p.px((i + 1) as f64 * h.bin_width / unit));
            let y = p.py(d * 100.0);
            let _ = write!(p.body, r##"<rect x="{:.1}" y="{y:.1}" width="{:.1}" height="{:.1}" fill="{BLUE}"/>"##, a + 0.4, (b - a - 0.8).max(0.4), PH - BOTTOM - y);
        }
        if let Some(m) = r.kpi("lead_mean") {
            p.mark(m / unit, &t.say(format!("media {}", t.dur(m)), format!("mean {}", t.dur(m))), 0.0);
        }
        if let Some(m) = r.sla_target_sec {
            p.mark(m / unit, &t.say(format!("objetivo {}", t.dur(m)), format!("target {}", t.dur(m))), 1.0);
        }
        out += &p.figure(&t.say("Cuánto tardan en salir", "How long they take to leave"), &t.say("Porcentaje de entidades en cada intervalo", "Percentage of entities in each interval"));
    }
    let b = &r.series.wip;
    if b.p50.len() > 1 {
        let end = b.p50.len() as f64 * r.series.bucket_sec;
        let (scale, name) = if end > 3.0 * DAY { (DAY, unit_name(t, TimeUnit::Days)) } else { (HOUR, unit_name(t, TimeUnit::Hours)) };
        let at = |list: &[f64]| -> Vec<(f64, f64)> { list.iter().enumerate().map(|(i, v)| ((i as f64 + 0.5) * r.series.bucket_sec / scale, *v)).collect() };
        let mut p = Plot::new(t, [0.0, end / scale], b.p90.iter().copied().fold(0.0, f64::max), &t.say(format!("Tiempo simulado ({name})"), format!("Simulated time ({name})")), "");
        p.band(&at(&b.p10), &at(&b.p90));
        p.line(at(&b.p50).into_iter(), BLUE);
        out += &p.figure(&t.say("Entidades dentro del sistema", "Entities inside the system"), &t.say("Mediana de las réplicas y banda entre los percentiles 10 y 90", "Median of the replications and band between the 10th and 90th percentiles"));
    }
    if let Some(w) = r.week.as_ref().filter(|w| w.wait_sec.len() == SLOTS) {
        out += &week_map(
            t,
            |i| w.wait_sec[i],
            |v| t.dur(v),
            &t.say("Espera según la hora de llegada", "Wait by hour of arrival"),
            &t.say("Media de quienes llegaron en cada hora de la semana", "Mean of those who arrived in each hour of the week"),
        );
    }
    let used: Vec<(&str, f64)> = r.nodes.iter().filter(|n| n.open > 0.0).filter_map(|n| Some((sc.node(&n.node_id)?.name.as_str(), n.utilization.mean))).take(24).collect();
    if !used.is_empty() {
        let mut b = String::new();
        for (i, (name, v)) in used.iter().enumerate() {
            let y = i as f64 * 19.0;
            let w = 230.0 * v.clamp(0.0, 1.0);
            let _ = write!(
                b,
                r##"<text x="182" y="{:.1}" font-size="10" fill="#3d4754" text-anchor="end">{}</text><rect x="190" y="{:.1}" width="230" height="11" rx="2" fill="#eef1f5"/><rect x="190" y="{:.1}" width="{w:.1}" height="11" rx="2" fill="{BLUE}"/><text x="428" y="{:.1}" font-size="10" fill="#3d4754">{}</text>"##,
                y + 12.0,
                escape(&diagram::clip(name, 176.0, 10.0)),
                y + 3.0,
                y + 3.0,
                y + 12.0,
                t.pct(v * 100.0)
            );
        }
        out += &figure(PW, used.len() as f64 * 19.0 + 4.0, &b, &t.say("Utilización", "Utilization"), &t.say("Parte de la capacidad abierta que trabaja", "Share of the open capacity at work"));
    }
    out + "</div>"
}

// ------------------------------------------------------------------- tables

/// `n` marks the columns with numbers.
fn table(head: &[(String, bool)], rows: &[Vec<String>]) -> String {
    let mut out = String::from("<div class=\"scroll\"><table><thead><tr>");
    let class = |i: usize| if head[i].1 { " class=\"n\"" } else { "" };
    for (i, (h, _)) in head.iter().enumerate() {
        let _ = write!(out, "<th{}>{}</th>", class(i), escape(h));
    }
    out += "</tr></thead><tbody>";
    for r in rows {
        out += "<tr>";
        // Cells are already escaped: some carry their own markup.
        for (i, c) in r.iter().enumerate() {
            let _ = write!(out, "<td{}>{c}</td>", class(i));
        }
        out += "</tr>";
    }
    out + "</tbody></table></div>"
}

fn indicators(t: &Text, r: &MonteCarloResult) -> String {
    let head = [(t.say("Indicador", "Indicator"), false), (t.say("Media", "Mean"), true), (t.say("Intervalo del 95 %", "95% interval"), true), (t.say("Mínimo", "Minimum"), true), (t.say("Máximo", "Maximum"), true)];
    let rows: Vec<Vec<String>> = KPIS
        .iter()
        .filter_map(|k| Some((*k, r.kpis.get(*k)?)))
        // Money that nobody configured is noise.
        .filter(|(k, e)| unit_of(k) != Unit::Money || e.mean != 0.0)
        .map(|(k, e)| {
            let v = |x: f64| escape(&kpi_value(t, k, x));
            let interval = if e.n > 1 { format!("{} – {}", v(e.ci_low), v(e.ci_high)) } else { "–".into() };
            vec![escape(&kpi_name(t, k)), v(e.mean), interval, v(e.min), v(e.max)]
        })
        .collect();
    table(&head, &rows)
}

fn bottlenecks(t: &Text, sc: &Scenario, r: &MonteCarloResult) -> String {
    let head = [
        (t.say("Bloque", "Block"), false),
        (t.say("Índice (0 a 100)", "Index (0 to 100)"), true),
        (t.say("Estado", "State"), false),
        (t.say("Ocupación", "Occupancy"), true),
        (t.say("Parte de la espera", "Share of the wait"), true),
        (t.say("Causa", "Cause"), false),
    ];
    let name = |id: &str| sc.node(id).map_or_else(|| id.to_string(), |n| n.name.clone());
    let rows: Vec<Vec<String>> = r
        .bottlenecks
        .iter()
        .take(12)
        .map(|b| {
            let cause = b.cause.filter(|_| b.level != crate::bottleneck::Level::Healthy).map_or("–".into(), |c| {
                let from = b.related_node.as_deref().map_or(String::new(), |n| format!(" ({})", name(n)));
                cause_name(t, c) + &from
            });
            vec![escape(&name(&b.node_id)), t.fixed(b.score, 0), escape(&level_name(t, b.level)), t.pct(b.rho * 100.0), t.pct(b.wait_share * 100.0), escape(&cause)]
        })
        .collect();
    table(&head, &rows)
}

fn comparison(t: &Text, c: &Comparison) -> String {
    let mut head = vec![(t.say("Indicador", "Indicator"), false)];
    head.extend(c.items.iter().map(|i| (i.name.clone(), true)));
    let rows: Vec<Vec<String>> = KPIS
        .iter()
        .filter(|k| c.items.iter().any(|i| i.result.kpi(k).is_some_and(|v| unit_of(k) != Unit::Money || v != 0.0)))
        .map(|k| {
            let mut row = vec![escape(&kpi_name(t, k))];
            row.extend(c.items.iter().map(|i| {
                let Some(v) = i.result.kpi(k) else { return "–".into() };
                let text = escape(&kpi_value(t, k, v));
                let Some(d) = i.deltas.get(*k).filter(|d| d.significant) else { return text };
                let class = match d.improves.or(higher_is_better(k).map(|up| up == (d.absolute > 0.0))) {
                    Some(true) => "up",
                    Some(false) => "down",
                    None => "",
                };
                // A percentage of a percentage would be misread.
                let change = match d.percent {
                    _ if unit_of(k) == Unit::Percent => t.say(format!("{} puntos", t.num(d.absolute)), format!("{} points", t.num(d.absolute))),
                    Some(p) => t.pct(p),
                    None => kpi_value(t, k, d.absolute),
                };
                format!("{text} <span class=\"{class}\">({}{})</span>", if d.absolute > 0.0 { "+" } else { "" }, escape(&change))
            }));
            row
        })
        .collect();
    table(&head, &rows)
        + &format!(
            "<p class=\"note\">{}</p>",
            t.say(
                "Entre paréntesis, la diferencia con el primer escenario cuando es significativa al 95 %. Todos se simularon con las mismas llegadas.",
                "In brackets, the difference with the first scenario when it is significant at 95%. All of them were simulated with the same arrivals.",
            )
        )
}

fn run_text(t: &Text, c: &RunConfig) -> String {
    let (h, w) = (t.dur(c.horizon_sec), t.dur(c.warmup_sec));
    t.say(
        format!("{} réplicas de {h}, después de un periodo inicial de {w} que no cuenta. Semilla {}.", c.replications, c.seed),
        format!("{} replications of {h}, after an initial period of {w} that does not count. Seed {}.", c.replications, c.seed),
    )
}

fn calendar_text(t: &Text, c: &Calendar) -> Vec<String> {
    let mut out = Vec::new();
    if !c.enabled {
        return out;
    }
    let at = t.instant(c, 0.0);
    out.push(match &c.start_date {
        Some(_) => t.say(format!("La simulación empieza el {at}."), format!("The simulation starts on {at}.")),
        None => {
            let day = t.weekday(usize::from(c.start_day));
            let hour = t.dur(c.start_hour * HOUR);
            if c.start_hour > 0.0 { t.say(format!("La simulación empieza un {day}, {hour} después de medianoche."), format!("The simulation starts on a {day}, {hour} after midnight.")) } else { t.say(format!("La simulación empieza un {day} a las 0:00."), format!("The simulation starts on a {day} at 0:00.")) }
        }
    });
    if c.monthly.len() == 12 && c.monthly.iter().any(|v| *v != 1.0) {
        let list: Vec<String> = c.monthly.iter().enumerate().filter(|x| *x.1 != 1.0).map(|(i, v)| format!("{} × {}", t.month_name(i), t.num(*v))).collect();
        out.push(t.say(format!("Demanda por meses: {}.", list.join(", ")), format!("Demand by month: {}.", list.join(", "))));
    }
    for d in &c.special_days {
        let name = if d.name.is_empty() { d.date.clone() } else { format!("{} ({})", d.name, d.date) };
        let mut parts = Vec::new();
        if let Some(f) = d.follows {
            parts.push(t.say(format!("como un {}", t.weekday(usize::from(f))), format!("as a {}", t.weekday(usize::from(f)))));
        }
        if d.demand != 1.0 {
            parts.push(t.say(format!("demanda × {}", t.num(d.demand)), format!("demand × {}", t.num(d.demand))));
        }
        if d.capacity != 1.0 {
            parts.push(if d.capacity == 0.0 { t.say("cerrado", "closed") } else { t.say(format!("capacidad × {}", t.num(d.capacity)), format!("capacity × {}", t.num(d.capacity))) });
        }
        out.push(format!("{name}: {}.", if parts.is_empty() { t.say("día normal", "normal day") } else { parts.join(", ") }));
    }
    out
}

/// Report of a scenario. `date` is the day written on it.
pub fn html(p: &Project, scenario: &str, lang: Lang, date: &str) -> Result<String, String> {
    let sc = p.scenarios.iter().find(|s| s.id == scenario).ok_or("unknown scenario")?;
    let t = Text { lang, currency: &p.settings.currency };
    let title = if p.meta.name.trim().is_empty() { sc.name.clone() } else { p.meta.name.clone() };
    let mut o = String::new();
    let mut meta = vec![t.say(format!("Escenario: {}", sc.name), format!("Scenario: {}", sc.name))];
    if !p.meta.author.trim().is_empty() {
        meta.push(p.meta.author.trim().into());
    }
    meta.push(date.chars().take(60).collect());
    let _ = write!(
        o,
        "<!DOCTYPE html><html lang=\"{}\"><head><meta charset=\"utf-8\"><meta name=\"viewport\" content=\"width=device-width\"><meta name=\"generator\" content=\"FlowAxis {}\"><title>{}</title><style>{STYLE}</style></head><body><main><h1>{}</h1><p class=\"meta\">{}</p>",
        if lang == Lang::Es { "es" } else { "en" },
        env!("CARGO_PKG_VERSION"),
        escape(&title),
        escape(&title),
        escape(&meta.join(" · "))
    );
    let paragraph = |o: &mut String, class: &str, s: &str| {
        // Line breaks written by the user are kept.
        let lines: Vec<String> = s.lines().map(escape).collect();
        let _ = write!(o, "<p class=\"{class}\">{}</p>", lines.join("\n"));
    };
    let section = |o: &mut String, es: &str, en: &str| {
        let _ = write!(o, "<h2>{}</h2>", t.say(es, en));
    };
    for text in [p.meta.description.trim(), sc.description.trim()] {
        if !text.is_empty() {
            paragraph(&mut o, "lead", text);
        }
    }
    let result = sc.last_result.as_deref();
    match result {
        None => paragraph(&mut o, "warn", &t.say("Este escenario no se ha simulado todavía: el informe solo describe el modelo.", "This scenario has not been simulated yet: the report only describes the model.")),
        Some(r) => {
            if sc.result_stale {
                paragraph(&mut o, "warn", &t.say("El modelo ha cambiado después de simularlo: los resultados corresponden a la versión anterior.", "The model has changed after its simulation: the results belong to the previous version."));
            }
            section(&mut o, "En pocas palabras", "In a few words");
            o += "<ul class=\"points\">";
            for f in summarize(sc, &p.settings, r, lang) {
                let class = match f.tone {
                    Tone::Info => "",
                    Tone::Good => "good",
                    Tone::Warn => "warn-item",
                    Tone::Bad => "bad",
                };
                let _ = write!(o, "<li class=\"{class}\">{}</li>", escape(&f.text));
            }
            o += "</ul>";
        }
    }
    section(&mut o, "Modelo", "Model");
    let _ = write!(o, "<figure class=\"diagram\">{}</figure>", diagram::svg(sc, &t));
    if let Some(r) = result {
        section(&mut o, "Resultados", "Results");
        paragraph(&mut o, "note", &run_text(&t, &r.config));
        o += &indicators(&t, r);
        o += "<h3></h3>";
        o += &charts(&t, sc, &p.settings, r);
        if !r.bottlenecks.is_empty() {
            section(&mut o, "Cuellos de botella", "Bottlenecks");
            o += &bottlenecks(&t, sc, r);
        }
    }
    if let Some(c) = &p.studies.comparison {
        section(&mut o, "Comparativa de escenarios", "Comparison of scenarios");
        if c.stale {
            paragraph(&mut o, "warn", &t.say("Algún escenario ha cambiado después de esta comparación.", "Some scenario has changed after this comparison."));
        }
        paragraph(&mut o, "note", &run_text(&t, &c.result.config));
        o += &comparison(&t, &c.result);
    }
    section(&mut o, "Supuestos", "Assumptions");
    for line in calendar_text(&t, &p.settings.calendar) {
        paragraph(&mut o, "", &line);
    }
    let priced = sc.nodes.iter().any(|n| !costs(&t, &n.cost).is_empty());
    let mut head = vec![(t.say("Bloque", "Block"), false), (t.say("Tipo", "Type"), false), (t.say("Supuestos", "Assumptions"), false)];
    if priced {
        head.push((t.say("Costes", "Costs"), false));
    }
    let list = |v: Vec<String>| if v.is_empty() { "–".into() } else { v.iter().map(|s| escape(s)).collect::<Vec<_>>().join("<br>") };
    let rows: Vec<Vec<String>> = sc
        .nodes
        .iter()
        .map(|n| {
            let mut row = vec![escape(&n.name), escape(&kind_name(&t, &n.kind)), list(assumptions(&t, sc, n))];
            if priced {
                row.push(list(costs(&t, &n.cost)));
            }
            row
        })
        .collect();
    o += &table(&head, &rows);
    let used: Vec<&Schedule> = sc.schedules.iter().filter(|s| sc.nodes.iter().any(|n| n.kind.schedule_id() == Some(&s.id))).collect();
    if !used.is_empty() {
        let _ = write!(o, "<h3>{}</h3><div class=\"pair\">", t.say("Horarios", "Schedules"));
        for s in used {
            let (rate, note) = (s.kind == ScheduleKind::Rate, if s.kind == ScheduleKind::Rate { t.say("Por hora", "Per hour") } else { t.say("Unidades abiertas", "Open units") });
            o += &week_map(&t, |i| s.values.get(i).copied(), |v| if rate { format!("{}/h", t.num(v)) } else { t.num(v) }, &s.name, &note);
        }
        o += "</div>";
    }
    let _ = write!(o, "<p class=\"meta\">FlowAxis {}</p></main></body></html>", env!("CARGO_PKG_VERSION"));
    Ok(o)
}

// ---------------------------------------------------------------------- csv

/// Rows as a CSV that the spreadsheets of each language open directly.
pub fn csv(lang: Lang, rows: &[Vec<Cell>]) -> String {
    let (delimiter, decimal) = match lang {
        Lang::Es => (';', ','),
        Lang::En => (',', '.'),
    };
    // The mark tells the spreadsheet that the text is UTF-8.
    let mut out = String::from("\u{feff}");
    for r in rows {
        for (i, c) in r.iter().enumerate() {
            if i > 0 {
                out.push(delimiter);
            }
            match c {
                Cell::Number(v) if v.is_finite() => out += &format!("{}", (v * 1e6).round() / 1e6).replace('.', &decimal.to_string()),
                Cell::Number(_) | Cell::Empty => {}
                Cell::Text(s) => {
                    // A leading sign would be run as a formula, except in a number.
                    let number = s.chars().all(|c| c.is_ascii_digit() || "+-., %".contains(c));
                    let s = if s.starts_with(['=', '+', '-', '@', '\t']) && !number { format!("'{s}") } else { s.clone() };
                    if s.contains([delimiter, '"', '\n', '\r']) { out += &format!("\"{}\"", s.replace('"', "\"\"")) } else { out += &s }
                }
            }
        }
        out += "\r\n";
    }
    out
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(untagged)]
pub enum Cell {
    Text(String),
    Number(f64),
    Empty,
}

impl From<String> for Cell {
    fn from(s: String) -> Self {
        Cell::Text(s)
    }
}
impl From<f64> for Cell {
    fn from(v: f64) -> Self {
        Cell::Number(v)
    }
}

/// Indicators of every simulated scenario and of its blocks, one per row, with
/// the times in the unit of the project.
pub fn results(p: &Project, lang: Lang) -> Vec<Vec<Cell>> {
    let t = Text { lang, currency: &p.settings.currency };
    let (scale, time) = (p.settings.time_unit.seconds(), unit_name(&t, p.settings.time_unit));
    let head = [
        t.say("Escenario", "Scenario"),
        t.say("Bloque", "Block"),
        t.say("Indicador", "Indicator"),
        t.say("Unidad", "Unit"),
        t.say("Media", "Mean"),
        t.say("IC 95 % inferior", "95% CI low"),
        t.say("IC 95 % superior", "95% CI high"),
        t.say("Desviación típica", "Standard deviation"),
        t.say("Mínimo", "Minimum"),
        t.say("Máximo", "Maximum"),
        t.say("Réplicas", "Replications"),
        t.say("Al día", "Up to date"),
    ];
    let mut out = vec![head.into_iter().map(Cell::from).collect::<Vec<_>>()];
    for sc in &p.scenarios {
        let Some(r) = &sc.last_result else { continue };
        let fresh = if sc.result_stale { t.say("no", "no") } else { t.say("sí", "yes") };
        let mut add = |block: &str, name: String, unit: String, k: f64, e: &crate::stats::Estimate| {
            let n = |v: f64| Cell::from(v * k);
            out.push(vec![sc.name.clone().into(), block.to_string().into(), name.into(), unit.into(), n(e.mean), n(e.ci_low), n(e.ci_high), n(e.std_dev), n(e.min), n(e.max), f64::from(e.n).into(), fresh.clone().into()]);
        };
        for k in KPIS {
            let Some(e) = r.kpis.get(k) else { continue };
            let (unit, factor) = match unit_of(k) {
                Unit::Time => (time.clone(), 1.0 / scale),
                Unit::Percent => ("%".into(), 1.0),
                Unit::Rate => ("1/h".into(), 1.0),
                Unit::Money => (format!("{}/h", t.currency), 1.0),
                Unit::Number => (String::new(), 1.0),
            };
            add("", kpi_name(&t, k), unit, factor, e);
        }
        for n in &r.nodes {
            let Some(name) = sc.node(&n.node_id).map(|x| x.name.as_str()) else { continue };
            if n.open > 0.0 {
                add(name, t.say("Utilización", "Utilization"), "%".into(), 100.0, &n.utilization);
                add(name, t.say("Ocupación", "Occupancy"), "%".into(), 100.0, &n.occupancy);
            }
            add(name, t.say("Entidades en espera, de media", "Entities waiting, on average"), String::new(), 1.0, &n.waiting);
            add(name, t.say("Espera media", "Mean wait"), time.clone(), 1.0 / scale, &n.wait_sec);
            add(name, t.say("Atendidas", "Served"), "1/h".into(), 1.0, &n.served_per_hour);
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::compare::compare_scenarios;
    use crate::monte_carlo::{run_monte_carlo, Control};
    use crate::study::{fingerprint, Study};
    use crate::templates::{build, Template};

    fn simulated(lang: Lang) -> Project {
        let mut p = build(Template::Clinic, lang);
        let cfg = RunConfig { replications: 3, horizon_sec: 7.0 * DAY, ..p.settings.run.clone() };
        let r = run_monte_carlo(&p.scenarios[0], &p.settings.calendar, &cfg, &Control::default()).unwrap();
        let c = compare_scenarios(&p.scenarios.iter().collect::<Vec<_>>(), &p.settings.calendar, &cfg, &Control::default()).unwrap();
        p.studies.comparison = Some(Study::new(0, &p.scenarios, &p.settings.calendar, c));
        assert_eq!(r.model, fingerprint(&p.scenarios[0], &p.settings.calendar));
        p.scenarios[0].last_result = Some(Box::new(r));
        p
    }

    /// Every element is closed in order, as XML requires.
    fn balanced(s: &str) {
        let mut open: Vec<&str> = Vec::new();
        for tag in s.split('<').skip(1) {
            let tag = tag.split('>').next().unwrap();
            let name = tag.trim_start_matches('/').split([' ', '/']).next().unwrap();
            if tag.starts_with('/') {
                assert_eq!(open.pop(), Some(name), "{tag}");
            } else if !tag.ends_with('/') && !["!DOCTYPE", "meta", "br"].contains(&name) {
                open.push(name);
            }
        }
        assert!(open.is_empty(), "{open:?}");
    }

    #[test]
    fn the_report_is_complete_safe_and_self_contained() {
        for lang in [Lang::Es, Lang::En] {
            let mut p = simulated(lang);
            p.meta.name = "<script>alert(1)</script> & \"Clínica\"".into();
            p.scenarios[0].nodes[0].name = "<img src=x onerror=alert(1)>".into();
            let h = html(&p, "base", lang, "23/12/2026").unwrap();
            balanced(&h);
            for bad in ["<script", "<img", "NaN", "inf", "href=", "src=\"", "@import", "url("] {
                assert!(!h.contains(bad), "{bad}");
            }
            assert_eq!(h.matches("<h2>").count(), 6);
            assert!(h.matches("<figure").count() >= 6);
            assert!(h.contains(&p.scenarios[1].name));
        }
    }

    #[test]
    fn a_model_without_results_only_describes_itself() {
        for template in Template::ALL {
            let p = build(template, Lang::En);
            let h = html(&p, &p.active_scenario, Lang::En, "today").unwrap();
            balanced(&h);
            assert!(h.contains("has not been simulated yet") && !h.contains("Results"));
        }
        assert!(html(&build(Template::Clinic, Lang::Es), "nope", Lang::Es, "").is_err());
    }

    #[test]
    fn results_open_in_the_spreadsheet_of_each_language() {
        let p = simulated(Lang::Es);
        let rows = results(&p, Lang::Es);
        assert!(rows.len() > 30 && rows.iter().all(|r| r.len() == rows[0].len()));
        let text = csv(Lang::Es, &rows);
        let read = crate::import::read_table(text.trim_start_matches('\u{feff}'), None);
        assert_eq!((read.delimiter, read.decimal, read.columns, read.rows.len()), (';', ',', rows[0].len(), rows.len() - 1));
        let row = vec!["=1+1".to_string().into(), "a;\"b\"".to_string().into(), "-3 %".to_string().into(), (-1234.5).into(), f64::NAN.into(), Cell::Empty];
        assert_eq!(csv(Lang::Es, std::slice::from_ref(&row)), "\u{feff}'=1+1;\"a;\"\"b\"\"\";-3 %;-1234,5;;\r\n");
        assert_eq!(csv(Lang::En, &[row]), "\u{feff}'=1+1,\"a;\"\"b\"\"\",-3 %,-1234.5,,\r\n");
    }
}
