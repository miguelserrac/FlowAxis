//! Real dates: which weekday, month and special day corresponds to each
//! instant of a simulation.

use crate::model::{Calendar, HOUR, SLOTS};
use std::sync::Arc;

const DAY: f64 = 24.0 * HOUR;
/// Days prepared in advance: twenty-eight years, after which weekdays, months
/// and leap years repeat.
const TABLE_DAYS: usize = 10_227;
/// Largest accepted demand or capacity factor.
pub const MAX_FACTOR: f64 = 20.0;

/// Days since 1970-01-01 of a proleptic Gregorian date.
pub fn days_from_civil(y: i64, m: u32, d: u32) -> i64 {
    let y = if m <= 2 { y - 1 } else { y };
    let era = y.div_euclid(400);
    let yoe = y - era * 400;
    let doy = (153 * i64::from(if m > 2 { m - 3 } else { m + 9 }) + 2) / 5 + i64::from(d) - 1;
    era * 146_097 + yoe * 365 + yoe / 4 - yoe / 100 + doy - 719_468
}

/// Year, month (1-12) and day (1-31) of a number of days since 1970-01-01.
pub fn civil_from_days(z: i64) -> (i64, u32, u32) {
    let z = z + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1_460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let m = if mp < 10 { mp + 3 } else { mp - 9 } as u32;
    (yoe + era * 400 + i64::from(m <= 2), m, (doy - (153 * mp + 2) / 5 + 1) as u32)
}

/// 0 = Monday ... 6 = Sunday.
pub fn weekday(days: i64) -> u8 {
    (days + 3).rem_euclid(7) as u8
}

fn digits(s: &str, len: usize) -> Option<u32> {
    (s.len() == len && s.bytes().all(|b| b.is_ascii_digit())).then(|| s.parse().ok())?
}

/// Reads `YYYY-MM-DD`.
pub fn parse_date(s: &str) -> Option<i64> {
    let mut p = s.splitn(3, '-');
    let (y, m, d) = (i64::from(digits(p.next()?, 4)?), digits(p.next()?, 2)?, digits(p.next()?, 2)?);
    let days = days_from_civil(y, m, d);
    // An impossible date, such as 30 February, comes back as another one.
    ((1..=12).contains(&m) && civil_from_days(days) == (y, m, d)).then_some(days)
}

/// Reads `MM-DD`, a date that repeats every year.
pub fn parse_yearly(s: &str) -> Option<(u32, u32)> {
    let (m, d) = s.split_once('-')?;
    let (m, d) = (digits(m, 2)?, digits(d, 2)?);
    // Any leap year, so that 29 February is accepted.
    parse_date(&format!("2024-{m:02}-{d:02}")).map(|_| (m, d))
}

impl Calendar {
    /// Checks dates and factors.
    pub fn check(&self) -> Result<(), String> {
        if self.start_date.as_deref().is_some_and(|d| parse_date(d).is_none()) {
            return Err("calendar: `start_date` must be a valid YYYY-MM-DD date".into());
        }
        let factor = |f: f64| f.is_finite() && (0.0..=MAX_FACTOR).contains(&f);
        if !(self.monthly.is_empty() || self.monthly.len() == 12) || !self.monthly.iter().all(|f| factor(*f)) {
            return Err("calendar: `monthly` needs 12 factors between 0 and 20".into());
        }
        if self.special_days.len() > 1_000 {
            return Err("calendar: too many special days".into());
        }
        for s in &self.special_days {
            if parse_date(&s.date).is_none() && parse_yearly(&s.date).is_none() {
                return Err(format!("calendar: `{}` is not a date (YYYY-MM-DD or MM-DD)", s.date));
            }
            if !factor(s.demand) || !factor(s.capacity) || s.follows.is_some_and(|d| d > 6) {
                return Err(format!("calendar: invalid factors for {}", s.date));
            }
        }
        Ok(())
    }
}

/// How one day behaves.
#[derive(Debug, Clone, Copy, PartialEq)]
struct Day {
    /// Weekday whose pattern applies.
    pattern: u8,
    demand: f32,
    capacity: f32,
}

/// Position of the simulation clock in the week and in the year.
#[derive(Debug, Clone)]
pub struct Clock {
    /// Seconds between Monday 00:00 and the start of the simulation.
    offset: f64,
    /// Behaviour of each day; absent when every week is the same.
    days: Option<Arc<[Day]>>,
    /// Seconds between midnight and the start of the simulation.
    start: f64,
    pub max_demand: f64,
    pub max_capacity: f64,
}

/// The small bias absorbs rounding at the boundaries between hours.
const BIAS: f64 = 1e-6;

impl Clock {
    pub fn new(c: &Calendar) -> Self {
        let offset = c.offset_sec();
        let first = c.start_date.as_deref().filter(|_| c.enabled).and_then(parse_date);
        let mut clock = Clock { offset, days: None, start: offset % DAY, max_demand: 1.0, max_capacity: 1.0 };
        let Some(first) = first.filter(|_| !c.monthly.is_empty() || !c.special_days.is_empty()) else { return clock };
        let special: Vec<_> = c.special_days.iter().map(|s| (parse_date(&s.date), parse_yearly(&s.date), s)).collect();
        let days: Vec<Day> = (first..first + TABLE_DAYS as i64)
            .map(|z| {
                let (_, m, d) = civil_from_days(z);
                let mut day = Day { pattern: weekday(z), demand: c.monthly.get(m as usize - 1).map_or(1.0, |f| *f as f32), capacity: 1.0 };
                // An exact date is more specific than a yearly one.
                let hit = special.iter().find(|s| s.0 == Some(z)).or_else(|| special.iter().find(|s| s.1 == Some((m, d))));
                if let Some((_, _, s)) = hit {
                    day.pattern = s.follows.unwrap_or(day.pattern);
                    day.demand *= s.demand as f32;
                    day.capacity = s.capacity as f32;
                }
                day
            })
            .collect();
        clock.max_demand = f64::from(days.iter().map(|d| d.demand).fold(0.0, f32::max));
        clock.max_capacity = f64::from(days.iter().map(|d| d.capacity).fold(0.0, f32::max));
        clock.days = Some(days.into());
        clock
    }

    /// True when some day departs from the weekly pattern.
    pub fn varies(&self) -> bool {
        self.days.is_some()
    }
    /// Seconds between Monday 00:00 and the start.
    pub fn offset(&self) -> f64 {
        self.offset
    }
    #[inline]
    fn day(&self, t: f64) -> Option<Day> {
        let days = self.days.as_ref()?;
        Some(days[((t + self.start + BIAS) / DAY) as usize % days.len()])
    }
    /// Hour of the week that applies at an instant.
    #[inline]
    pub fn slot(&self, t: f64) -> usize {
        let hour = ((t + self.offset + BIAS) / HOUR) as u64;
        match self.day(t) {
            Some(d) => usize::from(d.pattern) * 24 + (hour % 24) as usize,
            None => (hour % SLOTS as u64) as usize,
        }
    }
    /// Multiplier of the arrivals at an instant.
    #[inline]
    pub fn demand(&self, t: f64) -> f64 {
        self.day(t).map_or(1.0, |d| f64::from(d.demand))
    }
    /// Units open at an instant for a weekly profile.
    pub fn units(&self, week: &[u32], t: f64) -> u32 {
        let base = week[self.slot(t)];
        scale(base, self.day(t).map_or(1.0, |d| f64::from(d.capacity)))
    }
    /// Start of the `k`-th hour after the one in course.
    pub fn next_hour(&self, t: f64, k: usize) -> f64 {
        (((t + self.offset + BIAS) / HOUR).floor() + k as f64) * HOUR - self.offset
    }
    /// Start of the next day.
    pub fn next_day(&self, t: f64) -> f64 {
        (((t + self.start + BIAS) / DAY).floor() + 1.0) * DAY - self.start
    }
    /// Long-run averages of the demand and capacity factors.
    pub fn averages(&self) -> (f64, f64) {
        self.days.as_ref().map_or((1.0, 1.0), |d| {
            let n = d.len() as f64;
            (d.iter().map(|x| f64::from(x.demand)).sum::<f64>() / n, d.iter().map(|x| f64::from(x.capacity)).sum::<f64>() / n)
        })
    }
}

/// Capacity after applying a factor: what opens keeps at least one unit.
pub fn scale(units: u32, factor: f64) -> u32 {
    if units == 0 || factor <= 0.0 {
        0
    } else {
        ((f64::from(units) * factor).round() as u32).max(1)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::SpecialDay;

    #[test]
    fn dates_round_trip_and_reject_impossible_ones() {
        for z in (-200_000..200_000).step_by(37) {
            let (y, m, d) = civil_from_days(z);
            assert_eq!(days_from_civil(y, m, d), z);
        }
        assert_eq!(parse_date("1970-01-01"), Some(0));
        assert_eq!(parse_date("2026-12-22").map(weekday), Some(1));
        assert_eq!(parse_date("2028-02-29").map(civil_from_days), Some((2028, 2, 29)));
        for bad in ["2026-02-29", "2026-13-01", "26-01-01", "2026-1-01", "", "2026-01-01x"] {
            assert_eq!(parse_date(bad), None, "{bad}");
        }
        assert_eq!(parse_yearly("02-29"), Some((2, 29)));
        assert_eq!(parse_yearly("04-31"), None);
    }

    #[test]
    fn special_days_and_months_change_the_pattern() {
        let c = Calendar {
            start_date: Some("2026-12-24".into()), // Thursday
            start_hour: 6.0,
            monthly: (0..12).map(|m| if m == 0 { 2.0 } else { 1.0 }).collect(),
            special_days: vec![
                SpecialDay { date: "12-25".into(), demand: 0.0, capacity: 0.0, ..Default::default() },
                SpecialDay { date: "2026-12-26".into(), follows: Some(6), demand: 1.5, ..Default::default() },
            ],
            ..Default::default()
        };
        c.check().unwrap();
        let k = Clock::new(&c);
        let at = |day: f64, hour: f64| (day * 24.0 + hour - 6.0) * HOUR;
        assert_eq!(k.slot(at(0.0, 6.0)), 3 * 24 + 6);
        assert_eq!((k.demand(at(1.0, 0.0)), k.units(&[4; SLOTS], at(1.0, 12.0))), (0.0, 0));
        assert_eq!((k.slot(at(2.0, 10.0)), k.demand(at(2.0, 10.0))), (6 * 24 + 10, 1.5));
        assert_eq!(k.demand(at(8.0, 1.0)), 2.0);
        assert_eq!(k.next_day(at(0.0, 7.0)), at(1.0, 0.0));
        // Christmas comes back a year later.
        assert_eq!(k.demand(at(366.0, 5.0)), 0.0);
    }
}
