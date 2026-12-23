//! Numbers and durations written for people, in the language of the interface.

use crate::calendar;
use crate::model::{Calendar, HOUR};
use crate::templates::Lang;

#[derive(Debug, Clone)]
pub struct Text<'a> {
    pub lang: Lang,
    /// Currency symbol; empty for plain numbers.
    pub currency: &'a str,
}

impl Text<'_> {
    /// Picks the sentence in the current language.
    pub fn say(&self, es: impl Into<String>, en: impl Into<String>) -> String {
        match self.lang {
            Lang::Es => es.into(),
            Lang::En => en.into(),
        }
    }

    /// Fixed decimals with the separators of the language. Like the Spanish
    /// norm, numbers of four figures are not grouped.
    pub fn fixed(&self, v: f64, decimals: usize) -> String {
        if !v.is_finite() {
            return "–".into();
        }
        let raw = format!("{:.decimals$}", v.abs());
        let (int, frac) = raw.split_once('.').unwrap_or((&raw, ""));
        let (group, point) = match self.lang {
            Lang::Es => ('.', ','),
            Lang::En => (',', '.'),
        };
        let mut out = String::new();
        if v < 0.0 && raw.bytes().any(|b| (b'1'..=b'9').contains(&b)) {
            out.push('−');
        }
        let grouped = int.len() > 4 || (int.len() == 4 && self.lang == Lang::En);
        for (i, c) in int.chars().enumerate() {
            if grouped && i > 0 && (int.len() - i) % 3 == 0 {
                out.push(group);
            }
            out.push(c);
        }
        let frac = frac.trim_end_matches('0');
        if !frac.is_empty() {
            out.push(point);
            out.push_str(frac);
        }
        out
    }

    /// About three significant digits.
    pub fn num(&self, v: f64) -> String {
        let a = v.abs();
        self.fixed(v, if a >= 100.0 || a == 0.0 { 0 } else if a >= 10.0 { 1 } else { 2 })
    }

    pub fn pct(&self, v: f64) -> String {
        let sep = if self.lang == Lang::Es { "\u{a0}" } else { "" };
        format!("{}{sep}%", self.fixed(v, usize::from(v.abs() < 10.0)))
    }

    pub fn money(&self, v: f64) -> String {
        let mut n = self.fixed(v, if v.abs() >= 100.0 { 0 } else { 2 });
        // Cents are written with both figures.
        if let Some(at) = n.rfind(if self.lang == Lang::Es { ',' } else { '.' }).filter(|at| v.abs() < 100.0 && n.len() - at == 2) {
            n.insert(at + 2, '0');
        }
        match (self.currency, self.lang) {
            ("", _) => n,
            (c, Lang::Es) => format!("{n}\u{a0}{c}"),
            (c, Lang::En) => format!("{c}{n}"),
        }
    }

    /// Duration with its two largest units.
    pub fn dur(&self, sec: f64) -> String {
        if !sec.is_finite() {
            return "–".into();
        }
        let s = sec.abs();
        if s < 9.95 {
            return format!("{}\u{a0}s", self.fixed(sec, 1));
        }
        const UNITS: [(f64, &str); 4] = [(24.0 * HOUR, "d"), (HOUR, "h"), (60.0, "min"), (1.0, "s")];
        // What rounds to a whole unit is written with it: 59.7 s is 1 min.
        let i = (0..3).find(|i| s >= UNITS[*i].0 - 0.5 * UNITS[*i + 1].0).unwrap_or(3);
        let (unit, name) = UNITS[i];
        let sign = if sec < 0.0 { "−" } else { "" };
        let Some((small, minor)) = UNITS.get(i + 1) else { return format!("{sign}{}\u{a0}s", self.fixed(s, 0)) };
        // Rounds first, so that nothing reads "1 h 60 min".
        let total = (s / small).round();
        let ratio = (unit / small).round();
        let (big, rest) = ((total / ratio).floor(), total % ratio);
        let big = self.fixed(big, 0);
        if rest == 0.0 { format!("{sign}{big}\u{a0}{name}") } else { format!("{sign}{big}\u{a0}{name} {rest:.0}\u{a0}{minor}") }
    }

    pub fn weekday(&self, day: usize) -> &'static str {
        const ES: [&str; 7] = ["lunes", "martes", "miércoles", "jueves", "viernes", "sábado", "domingo"];
        const EN: [&str; 7] = ["Monday", "Tuesday", "Wednesday", "Thursday", "Friday", "Saturday", "Sunday"];
        match self.lang {
            Lang::Es => ES[day % 7],
            Lang::En => EN[day % 7],
        }
    }

    /// Zero is January.
    pub fn month_name(&self, month: usize) -> &'static str {
        const ES: [&str; 12] = ["enero", "febrero", "marzo", "abril", "mayo", "junio", "julio", "agosto", "septiembre", "octubre", "noviembre", "diciembre"];
        const EN: [&str; 12] = ["January", "February", "March", "April", "May", "June", "July", "August", "September", "October", "November", "December"];
        match self.lang {
            Lang::Es => ES[month % 12],
            Lang::En => EN[month % 12],
        }
    }

    /// `YYYY-MM` as a month and its year.
    pub fn month(&self, text: &str) -> String {
        let Some((year, m)) = text.split_once('-').and_then(|(y, m)| Some((y, m.parse::<usize>().ok()?))).filter(|x| (1..=12).contains(&x.1)) else {
            return text.into();
        };
        let name = self.month_name(m - 1);
        self.say(format!("{name} de {year}"), format!("{name} {year}"))
    }

    /// Instant of the simulation: a date, a weekday or an elapsed time.
    pub fn instant(&self, c: &Calendar, t: f64) -> String {
        if !c.enabled {
            return self.dur(t);
        }
        let at = c.start_hour * HOUR + t;
        let day = (at / (24.0 * HOUR)).floor();
        let minutes = ((at - day * 24.0 * HOUR) / 60.0).floor() as u32;
        let clock = format!("{:02}:{:02}", minutes / 60, minutes % 60);
        match c.start_date.as_deref().and_then(calendar::parse_date) {
            Some(first) => {
                let (y, m, d) = calendar::civil_from_days(first + day as i64);
                let date = self.say(format!("{d:02}/{m:02}/{y}"), format!("{y:04}-{m:02}-{d:02}"));
                format!("{date} {clock}")
            }
            None => {
                let k = day as usize + usize::from(c.start_day.min(6));
                self.say(format!("{} de la semana {}, {clock}", self.weekday(k), k / 7 + 1), format!("{} of week {}, {clock}", self.weekday(k), k / 7 + 1))
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn numbers_and_durations_read_well() {
        let (es, en) = (Text { lang: Lang::Es, currency: "€" }, Text { lang: Lang::En, currency: "$" });
        assert_eq!((es.fixed(12345.678, 2), en.fixed(1234.5, 1)), ("12.345,68".into(), "1,234.5".into()));
        assert_eq!((es.fixed(1234.0, 0), es.fixed(-0.001, 2), es.num(-3.456)), ("1234".into(), "0".into(), "−3,46".into()));
        assert_eq!((es.pct(7.25), en.pct(96.4)), ("7,2\u{a0}%".into(), "96%".into()));
        assert_eq!((es.money(12.5), en.money(1500.0)), ("12,50\u{a0}€".into(), "$1,500".into()));
        for (sec, text) in [(3.25, "3,2 s"), (59.7, "1 min"), (3599.8, "1 h"), (200.0, "3 min 20 s"), (5400.0, "1 h 30 min"), (90_000.0, "1 d 1 h"), (0.0, "0 s")] {
            assert_eq!(es.dur(sec).replace('\u{a0}', " "), text, "{sec}");
        }
        assert_eq!((es.month("2026-03"), en.month("2026-03")), ("marzo de 2026".into(), "March 2026".into()));
        let c = Calendar { start_day: 1, start_hour: 8.0, ..Default::default() };
        assert_eq!(en.instant(&c, 6.0 * 24.0 * HOUR + 1800.0), "Monday of week 2, 08:30");
        let c = Calendar { start_date: Some("2026-12-31".into()), ..c };
        assert_eq!(es.instant(&c, 17.0 * HOUR), "01/01/2027 01:00");
    }
}
