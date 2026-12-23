//! Reads the tables that people already have: a spreadsheet saved as CSV with
//! measured times, the demand of each hour or a log of arrivals.
//!
//! Nothing is guessed in silence: every row that cannot be read is reported
//! with its line, its column and the reason.

use crate::calendar;
use crate::model::{TimeUnit, HOUR, MAX_TRACE, SLOTS, WEEK};
use serde::{Deserialize, Serialize};

/// Largest accepted file, in bytes.
pub const MAX_BYTES: usize = 32 << 20;
const MAX_ROWS: usize = 400_000;
/// Problems described one by one; the rest are only counted.
const MAX_ISSUES: usize = 200;
const DAY: f64 = 24.0 * HOUR;
const DELIMITERS: [char; 3] = [';', '\t', ','];

/// A table as text, before knowing what it means.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Table {
    pub delimiter: char,
    /// Decimal mark of its numbers.
    pub decimal: char,
    /// Names of the columns; empty when the first row already has data.
    pub header: Vec<String>,
    pub rows: Vec<Row>,
    pub columns: usize,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize)]
pub struct Row {
    /// Line of the file, starting at 1.
    pub line: usize,
    pub cells: Vec<String>,
}

/// Text of a file in UTF-8, UTF-16 or the usual encoding of spreadsheets in
/// Western Europe.
pub fn decode(bytes: &[u8]) -> String {
    let wide = |f: fn([u8; 2]) -> u16| {
        let units: Vec<u16> = bytes[2..].chunks_exact(2).map(|c| f([c[0], c[1]])).collect();
        String::from_utf16_lossy(&units)
    };
    match bytes {
        [0xff, 0xfe, ..] => wide(u16::from_le_bytes),
        [0xfe, 0xff, ..] => wide(u16::from_be_bytes),
        [0xef, 0xbb, 0xbf, rest @ ..] => String::from_utf8_lossy(rest).into_owned(),
        _ => match std::str::from_utf8(bytes) {
            Ok(s) => s.into(),
            Err(_) => bytes.iter().map(|b| if *b == 0x80 { '€' } else { char::from(*b) }).collect(),
        },
    }
}

/// Records of a delimited text, with quotes as in RFC 4180.
fn records(text: &str, delimiter: char, limit: usize) -> Vec<Row> {
    let mut out = Vec::new();
    let (mut cells, mut cell) = (Vec::new(), String::new());
    let (mut line, mut start, mut quoted) = (1, 1, false);
    let mut chars = text.chars().peekable();
    let mut close = |cells: &mut Vec<String>, cell: &mut String, start: usize| {
        cells.push(std::mem::take(cell).trim().to_string());
        let cells = std::mem::take(cells);
        if cells.iter().any(|c| !c.is_empty()) {
            out.push(Row { line: start, cells });
        }
        out.len() < limit
    };
    while let Some(c) = chars.next() {
        match c {
            '"' if quoted && chars.peek() == Some(&'"') => {
                chars.next();
                cell.push('"');
            }
            '"' if quoted => quoted = false,
            '"' if cell.trim().is_empty() => {
                cell.clear();
                quoted = true;
            }
            '\n' => {
                line += 1;
                if quoted {
                    cell.push(c);
                } else {
                    if !close(&mut cells, &mut cell, start) {
                        return out;
                    }
                    start = line;
                }
            }
            '\r' if !quoted => {}
            c if c == delimiter && !quoted => cells.push(std::mem::take(&mut cell).trim().to_string()),
            c => cell.push(c),
        }
    }
    close(&mut cells, &mut cell, start);
    out
}

/// Three-digit groups, such as `12.345`.
fn grouped(s: &str, mark: char) -> bool {
    let mut parts = s.trim_start_matches('-').split(mark);
    parts.next().is_some_and(|p| (1..=3).contains(&p.len())) && s.contains(mark) && parts.all(|p| p.len() == 3)
}

/// A number with either decimal mark. `decimal` settles what `1.234` means.
fn number(cell: &str, decimal: char) -> Option<f64> {
    let s: String = cell.chars().filter(|c| !c.is_whitespace() && *c != '\u{a0}' && *c != '\'').collect();
    if s.is_empty() || !s.bytes().any(|b| b.is_ascii_digit()) || s.chars().any(|c| c.is_ascii_alphabetic() && !"eE".contains(c)) {
        return None;
    }
    let mark = match (s.rfind('.'), s.rfind(',')) {
        (Some(p), Some(c)) => if p > c { '.' } else { ',' },
        (Some(_), None) if decimal == ',' && grouped(&s, '.') => ',',
        (None, Some(_)) if decimal == '.' && grouped(&s, ',') => '.',
        (Some(_), None) => '.',
        (None, Some(_)) => ',',
        (None, None) => decimal,
    };
    let other = if mark == '.' { ',' } else { '.' };
    if s.contains(other) && !grouped(s.split(mark).next().unwrap_or(""), other) {
        return None;
    }
    s.replace(other, "").replace(mark, ".").parse().ok().filter(|v: &f64| v.is_finite())
}

/// Decimal mark that most numbers of a table use.
fn decimal_of(rows: &[Row]) -> char {
    let (mut comma, mut point) = (0, 0);
    for c in rows.iter().take(2000).flat_map(|r| &r.cells) {
        let digits = |s: &str| !s.is_empty() && s.bytes().all(|b| b.is_ascii_digit());
        let is = |mark| c.trim_start_matches('-').rsplit_once(mark).is_some_and(|(a, b)| digits(&a.replace(['.', ','], "")) && digits(b));
        match (c.rfind(','), c.rfind('.')) {
            (Some(a), b) if is(',') && Some(a) > b && (b.is_some() || !grouped(c, ',')) => comma += 1,
            (a, Some(b)) if is('.') && Some(b) > a && (a.is_some() || !grouped(c, '.')) => point += 1,
            _ => {}
        }
    }
    if comma > point { ',' } else { '.' }
}

/// Splits a text into a table. Without a delimiter, finds the one it uses.
pub fn read_table(text: &str, delimiter: Option<char>) -> Table {
    let (hint, text) = match text.strip_prefix("sep=") {
        Some(rest) => (rest.chars().next(), rest.split_once('\n').map_or("", |x| x.1)),
        None => (None, text),
    };
    let delimiter = delimiter.or(hint).unwrap_or_else(|| {
        // The one that splits most rows into the same number of cells.
        let score = |d: char| {
            let sample = records(text, d, 60);
            let width = sample.get(1).or(sample.first()).map_or(0, |r| r.cells.len());
            let same = sample.iter().filter(|r| r.cells.len() == width).count();
            // `4,2` in every row is one column of numbers, not two columns.
            let one = d == ',' && width == 2 && sample.iter().skip(1).all(|r| {
                r.cells.len() == 2 && r.cells.iter().all(|c| !c.is_empty() && c.bytes().all(|b| b.is_ascii_digit()))
            }) && sample.first().is_some_and(|r| r.cells.len() == 1 || r.cells[0].bytes().all(|b| b.is_ascii_digit()));
            if width < 2 || one || same * 10 < sample.len() * 6 { 0 } else { same * width.min(30) }
        };
        DELIMITERS.into_iter().max_by_key(|d| score(*d)).filter(|d| score(*d) > 0).unwrap_or(';')
    });
    let mut rows = records(text, delimiter, MAX_ROWS + 1);
    let decimal = decimal_of(&rows);
    // Names go first and look like nothing else in the table.
    let data = |c: &String| number(c, decimal).is_some() || moment(c, None).is_some() || clock(c).is_some();
    let named = rows.len() > 1 && !rows[0].cells.iter().any(data) && rows[1..].iter().take(5).any(|r| r.cells.iter().any(data));
    let header = if named { rows.remove(0).cells } else { Vec::new() };
    let columns = rows.iter().map(|r| r.cells.len()).max().unwrap_or(0).max(header.len());
    Table { delimiter, decimal, header, rows, columns }
}

// ------------------------------------------------------------------ issues

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum IssueCode {
    /// The cell is empty.
    Missing,
    NotNumber,
    Negative,
    NotDate,
    NotHour,
    NotDay,
}

/// A row left out, and why.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct RowIssue {
    pub line: usize,
    pub column: usize,
    pub text: String,
    pub code: IssueCode,
}

/// Why nothing could be read.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Problem {
    /// No row with valid data.
    Empty,
    /// A table by days and hours needs 7 columns and 24 rows, or the reverse.
    Grid,
    /// Without day nor hour, there must be 24 or 168 rows.
    Length,
    /// More rows than those that can be handled.
    TooLong,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize)]
pub struct Issues {
    /// The first ones.
    pub list: Vec<RowIssue>,
    /// All of them.
    pub total: usize,
}

impl Issues {
    fn add(&mut self, row: &Row, column: usize, code: IssueCode) {
        self.total += 1;
        if self.list.len() < MAX_ISSUES {
            let text = row.cells.get(column).cloned().unwrap_or_default();
            let code = if text.is_empty() { IssueCode::Missing } else { code };
            self.list.push(RowIssue { line: row.line, column, text: text.chars().take(40).collect(), code });
        }
    }
}

fn positive(t: &Table, row: &Row, column: usize, issues: &mut Issues) -> Option<f64> {
    match row.cells.get(column).and_then(|c| number(c, t.decimal)) {
        Some(v) if v >= 0.0 => Some(v),
        Some(_) => {
            issues.add(row, column, IssueCode::Negative);
            None
        }
        None => {
            issues.add(row, column, IssueCode::NotNumber);
            None
        }
    }
}

// ----------------------------------------------------------- dates and hours

/// Position of the day in `03/04/2026`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DateOrder {
    DayFirst,
    MonthFirst,
}

/// Seconds of the day of `8`, `08:30`, `8:30:15`, `8 h`, `08:00-09:00` or
/// `3:20 PM`.
fn clock(cell: &str) -> Option<f64> {
    let s = cell.trim().to_lowercase().replace(['.', '\u{a0}', ' '], "");
    let (s, noon) = match (s.strip_suffix("pm"), s.strip_suffix("am")) {
        (Some(x), _) => (x.to_string(), Some(true)),
        (_, Some(x)) => (x.to_string(), Some(false)),
        _ => (s, None),
    };
    // The start of an interval says the hour.
    let s = s.split(['-', '–']).next().unwrap_or("").trim_end_matches('h').to_string();
    let mut parts = s.split([':', 'h']);
    let mut next = |max: f64| parts.next().map(|p| p.parse::<f64>().ok().filter(|v| (0.0..max).contains(v) && !p.starts_with('+')));
    let h = next(24.01)??;
    let (m, sec) = (next(60.0).unwrap_or(Some(0.0))?, next(60.0).unwrap_or(Some(0.0))?);
    let h = match noon {
        Some(_) if !(1.0..13.0).contains(&h) => return None,
        Some(pm) => h % 12.0 + if pm { 12.0 } else { 0.0 },
        None => h,
    };
    let t = h * HOUR + m * 60.0 + sec;
    (parts.next().is_none() && t <= DAY).then_some(t)
}

/// Numbers of a date with bars, dashes or points: `31/12/2026`.
fn date_parts(s: &str) -> Option<[i64; 3]> {
    let mut it = s.split(['/', '-', '.']).map(|p| p.parse::<i64>().ok().filter(|_| p.bytes().all(|b| b.is_ascii_digit()) && p.len() <= 4));
    let out = [it.next()??, it.next()??, it.next()??];
    it.next().is_none().then_some(out)
}

/// Days since 1970-01-01 and, if it is written, the time of the day.
fn moment(cell: &str, order: Option<DateOrder>) -> Option<(i64, Option<f64>)> {
    let s = cell.trim();
    let cut = s.find(['T', ' ', '\u{a0}']).unwrap_or(s.len());
    let (date, rest) = (&s[..cut], s[cut..].trim_start_matches(['T', ' ', '\u{a0}']).trim_end_matches('Z'));
    let [a, b, c] = date_parts(date)?;
    let (y, m, d) = if date.find(['/', '-', '.']) == Some(4) {
        (a, b, c)
    } else {
        let (d, m) = if order == Some(DateOrder::MonthFirst) { (b, a) } else { (a, b) };
        (if c < 100 { 2000 + c } else { c }, m, d)
    };
    let day = calendar::parse_date(&format!("{y:04}-{m:02}-{d:02}"))?;
    // A decimal part of the seconds is ignored.
    let rest = rest.split_once(['.', '+']).map_or(rest, |x| if x.1.bytes().all(|b| b.is_ascii_digit() || b == b':') { x.0 } else { rest });
    if rest.is_empty() { Some((day, None)) } else { clock(rest).map(|t| (day, Some(t))) }
}

/// Order of the dates of a column, and whether its values leave no doubt.
/// `None` when they are written with the year first.
fn date_order(t: &Table, column: usize) -> (Option<DateOrder>, bool) {
    let mut seen = false;
    for c in t.rows.iter().filter_map(|r| r.cells.get(column)) {
        let date = c.trim().split(['T', ' ']).next().unwrap_or("");
        let Some([a, b, _]) = date_parts(date).filter(|_| date.find(['/', '-', '.']) != Some(4)) else { continue };
        seen = true;
        if a > 12 {
            return (Some(DateOrder::DayFirst), true);
        }
        if b > 12 {
            return (Some(DateOrder::MonthFirst), true);
        }
    }
    (seen.then_some(DateOrder::DayFirst), !seen)
}

/// 0 = Monday, from a name in Spanish or English or a number from 1 to 7.
fn weekday(cell: &str) -> Option<usize> {
    const NAMES: [[&str; 2]; 7] = [["lu", "mon"], ["ma", "tue"], ["mi", "wed"], ["ju", "thu"], ["vi", "fri"], ["sa", "sat"], ["do", "sun"]];
    let s = cell.trim().to_lowercase().replace(['á', 'à'], "a").replace(['é', 'è'], "e");
    if let Ok(n) = s.parse::<usize>() {
        return (1..=7).contains(&n).then(|| n - 1);
    }
    let one = ["l", "m", "x", "j", "v", "s", "d"].iter().position(|d| *d == s);
    one.or_else(|| NAMES.iter().position(|[es, en]| s.chars().all(char::is_alphabetic) && (s.starts_with(es) || s.starts_with(en))))
}

// -------------------------------------------------------------------- times

/// Durations in seconds of a column of measured times.
#[derive(Debug, Clone, Default, PartialEq, Serialize)]
pub struct Samples {
    pub values: Vec<f64>,
    pub issues: Issues,
    pub problem: Option<Problem>,
}

/// Reads a column of durations: numbers in `unit`, `h:mm` or `h:mm:ss`.
pub fn samples(t: &Table, column: usize, unit: TimeUnit) -> Samples {
    let mut out = Samples::default();
    for row in &t.rows {
        let cell = row.cells.get(column).map_or("", String::as_str);
        if cell.contains(':') {
            let mut parts = cell.split(':').map(|p| number(p, t.decimal).filter(|v| *v >= 0.0));
            let read = (|| Some((parts.next()??, parts.next()??, parts.next().unwrap_or(Some(0.0))?, parts.next().is_none())))();
            match read {
                Some((h, m, s, true)) if m < 60.0 && s < 60.0 => out.values.push(h * HOUR + m * 60.0 + s),
                _ => out.issues.add(row, column, IssueCode::NotNumber),
            }
        } else if let Some(v) = positive(t, row, column, &mut out.issues) {
            out.values.push(v * unit.seconds());
        }
    }
    out.problem = if t.rows.len() > MAX_ROWS { Some(Problem::TooLong) } else if out.values.is_empty() { Some(Problem::Empty) } else { None };
    out
}

// ------------------------------------------------------------------- demand

#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(tag = "layout", rename_all = "snake_case")]
pub enum DemandLayout {
    /// One row for each hour.
    Rows {
        /// Weekday or date; the same demand every day when absent.
        day: Option<usize>,
        /// Hour of the day; taken from the date, or from the order of the rows,
        /// when absent.
        hour: Option<usize>,
        value: usize,
        order: Option<DateOrder>,
    },
    /// Days in columns and hours in rows, or the reverse.
    Grid,
}

/// Arrivals per hour along a week.
#[derive(Debug, Clone, Default, PartialEq, Serialize)]
pub struct Demand {
    /// 168 values from Monday 00:00; empty when there is a problem.
    pub week: Vec<f64>,
    /// Hours of the week without data, taken as zero.
    pub missing: usize,
    /// Different dates averaged.
    pub dates: usize,
    pub order: Option<DateOrder>,
    /// The order of day and month was not evident.
    pub ambiguous: bool,
    pub issues: Issues,
    pub problem: Option<Problem>,
}

pub fn demand(t: &Table, layout: &DemandLayout) -> Demand {
    let mut out = Demand::default();
    let (mut sum, mut count) = (vec![0.0; SLOTS], vec![0u32; SLOTS]);
    match layout {
        DemandLayout::Grid => {
            let sides = (t.rows.len(), t.columns);
            // Labels of the days or the hours may come first.
            let by_hour = match sides {
                (24, 7 | 8) => true,
                (7, 24 | 25) => false,
                _ => return Demand { problem: Some(Problem::Grid), ..out },
            };
            let skip = t.columns - if by_hour { 7 } else { 24 };
            for (i, row) in t.rows.iter().enumerate() {
                for j in 0..t.columns - skip {
                    let slot = if by_hour { j * 24 + i } else { i * 24 + j };
                    if let Some(v) = positive(t, row, j + skip, &mut out.issues) {
                        (sum[slot], count[slot]) = (v, 1);
                    }
                }
            }
        }
        DemandLayout::Rows { day, hour, value, order } => {
            if let Some(d) = day {
                let (found, sure) = date_order(t, *d);
                (out.order, out.ambiguous) = (order.or(found), !sure);
            }
            let in_order = day.is_none() && hour.is_none();
            if in_order && t.rows.len() != 24 && t.rows.len() != SLOTS {
                return Demand { problem: Some(Problem::Length), ..out };
            }
            let mut dates = std::collections::BTreeSet::new();
            for (i, row) in t.rows.iter().enumerate() {
                let cell = |c: usize| row.cells.get(c).map_or("", String::as_str);
                let mut time = None;
                let mut weekdays = 0..7;
                if let Some(c) = day {
                    let date = moment(cell(*c), out.order);
                    let Some(k) = date.map(|d| usize::from(calendar::weekday(d.0))).or_else(|| weekday(cell(*c))) else {
                        out.issues.add(row, *c, IssueCode::NotDay);
                        continue;
                    };
                    weekdays = k..k + 1;
                    time = date.and_then(|d| d.1);
                    dates.extend(date.map(|d| d.0));
                }
                if let Some(c) = hour {
                    time = clock(cell(*c)).or_else(|| moment(cell(*c), out.order).and_then(|m| m.1)).filter(|t| *t < DAY);
                    if time.is_none() {
                        out.issues.add(row, *c, IssueCode::NotHour);
                        continue;
                    }
                }
                if in_order {
                    time = Some((i % 24) as f64 * HOUR);
                    if t.rows.len() == SLOTS {
                        weekdays = i / 24..i / 24 + 1;
                    }
                }
                let Some(time) = time else {
                    out.issues.add(row, day.unwrap_or(0), IssueCode::NotHour);
                    continue;
                };
                let Some(v) = positive(t, row, *value, &mut out.issues) else { continue };
                for d in weekdays {
                    let slot = d * 24 + (time / HOUR) as usize;
                    sum[slot] += v;
                    count[slot] += 1;
                }
            }
            out.dates = dates.len();
        }
    }
    out.missing = count.iter().filter(|c| **c == 0).count();
    out.problem = if t.rows.len() > MAX_ROWS { Some(Problem::TooLong) } else if out.missing == SLOTS { Some(Problem::Empty) } else { None };
    if out.problem.is_none() {
        out.week = sum.iter().zip(&count).map(|(s, n)| if *n > 0 { s / f64::from(*n) } else { 0.0 }).collect();
    }
    out
}

// ----------------------------------------------------------------- arrivals

#[derive(Debug, Clone, PartialEq, Deserialize)]
pub struct LogColumns {
    /// Date, with the time or without it.
    pub date: usize,
    /// Time of the day, when it has its own column.
    pub time: Option<usize>,
    pub category: Option<usize>,
    pub order: Option<DateOrder>,
}

/// A log of arrivals with date and time.
#[derive(Debug, Clone, Default, PartialEq, Serialize)]
pub struct ArrivalLog {
    /// First day, `YYYY-MM-DD`.
    pub start_date: String,
    pub last_date: String,
    /// Seconds since 00:00 of the first day, in order; empty when they are too
    /// many to be repeated one by one.
    pub times_sec: Vec<f64>,
    /// Category of each arrival; empty without that column.
    pub categories: Vec<String>,
    pub count: usize,
    pub too_many: bool,
    /// Mean arrivals per hour of the week.
    pub week: Vec<f64>,
    /// Whole weeks, rounded up, that the log covers, in seconds.
    pub repeat_sec: f64,
    pub order: Option<DateOrder>,
    pub ambiguous: bool,
    pub issues: Issues,
    pub problem: Option<Problem>,
}

pub fn arrivals(t: &Table, c: &LogColumns) -> ArrivalLog {
    let (found, sure) = date_order(t, c.date);
    let mut out = ArrivalLog { order: c.order.or(found), ambiguous: !sure, ..Default::default() };
    let mut seen: Vec<(i64, f64, String)> = Vec::new();
    for row in &t.rows {
        let cell = |c: usize| row.cells.get(c).map_or("", String::as_str);
        let Some((day, inside)) = moment(cell(c.date), out.order) else {
            out.issues.add(row, c.date, IssueCode::NotDate);
            continue;
        };
        let (time, column) = match c.time {
            Some(k) => (clock(cell(k)).or_else(|| moment(cell(k), out.order).and_then(|m| m.1)), k),
            None => (inside, c.date),
        };
        let Some(time) = time.filter(|t| *t < DAY) else {
            out.issues.add(row, column, IssueCode::NotHour);
            continue;
        };
        seen.push((day, time, c.category.map_or_else(String::new, |k| cell(k).to_string())));
    }
    seen.sort_by(|a, b| a.0.cmp(&b.0).then(a.1.total_cmp(&b.1)));
    out.count = seen.len();
    out.problem = if t.rows.len() > MAX_ROWS { Some(Problem::TooLong) } else if seen.is_empty() { Some(Problem::Empty) } else { None };
    let (Some(first), Some(last)) = (seen.first().map(|x| x.0), seen.last().map(|x| x.0)) else { return out };
    let text = |d: i64| {
        let (y, m, d) = calendar::civil_from_days(d);
        format!("{y:04}-{m:02}-{d:02}")
    };
    (out.start_date, out.last_date) = (text(first), text(last));
    let days = last - first + 1;
    out.repeat_sec = (days as f64 / 7.0).ceil() * WEEK;
    let mut week = vec![0.0; SLOTS];
    for (day, time, _) in &seen {
        week[usize::from(calendar::weekday(*day)) * 24 + (time / HOUR) as usize] += 1.0;
    }
    for (slot, v) in week.iter_mut().enumerate() {
        // Times that this weekday appears between the first day and the last.
        let ahead = (slot as i64 / 24 - i64::from(calendar::weekday(first))).rem_euclid(7);
        *v /= ((days - ahead + 6).div_euclid(7)).max(1) as f64;
    }
    out.week = week;
    out.too_many = seen.len() > MAX_TRACE;
    if !out.too_many {
        out.times_sec = seen.iter().map(|(d, t, _)| (d - first) as f64 * DAY + t).collect();
        if seen.iter().any(|x| !x.2.is_empty()) {
            out.categories = seen.into_iter().map(|x| x.2).collect();
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn table(s: &str) -> Table {
        read_table(s, None)
    }
    fn rows(day: Option<usize>, hour: Option<usize>, value: usize) -> DemandLayout {
        DemandLayout::Rows { day, hour, value, order: None }
    }

    #[test]
    fn finds_the_delimiter_and_the_decimal_mark() {
        for (text, delimiter, decimal, columns, header) in [
            ("a;b\n1,5;2\n3,25;4\n", ';', ',', 2, true),
            ("a,b\n1.5,2\n3.25,4\n", ',', '.', 2, true),
            ("a\tb\n1.5\t2\n", '\t', '.', 2, true),
            ("tiempo\n4,2\n5,1\n", ';', ',', 1, true),
            ("4,2\n5,1\n", ';', ',', 1, false),
            ("4.2\n5.1\n", ';', '.', 1, false),
            ("sep=|\nx|y\n1|2", '|', '.', 2, true),
            ("\"a, b\",c\r\n\"1,5\",\"x \"\"y\"\"\"\r\n", ',', ',', 2, true),
        ] {
            let t = table(text);
            assert_eq!((t.delimiter, t.decimal, t.columns, !t.header.is_empty()), (delimiter, decimal, columns, header), "{text:?}");
        }
        let t = table("\"a, b\",c\r\n\"1,5\",\"x \"\"y\"\"\"\r\n");
        assert_eq!((t.header[0].as_str(), t.rows[0].cells[1].as_str(), t.rows[0].line), ("a, b", "x \"y\"", 2));
        assert_eq!(read_table("1,2\n3,4", Some(',')).columns, 2);
    }

    #[test]
    fn reads_numbers_with_either_mark() {
        for (cell, decimal, value) in [
            ("4,2", ',', Some(4.2)),
            ("4.2", ',', Some(4.2)),
            ("1.234", ',', Some(1234.0)),
            ("1.234", '.', Some(1.234)),
            ("1.234,5", ',', Some(1234.5)),
            ("1,234.5", '.', Some(1234.5)),
            ("12 345", '.', Some(12345.0)),
            ("-3", '.', Some(-3.0)),
            ("1e3", '.', Some(1000.0)),
            ("12.34,5", ',', None),
            ("cuatro", ',', None),
            ("3 min", ',', None),
            ("", ',', None),
            ("08:30", '.', None),
        ] {
            assert_eq!(number(cell, decimal), value, "{cell}");
        }
    }

    #[test]
    fn samples_report_each_wrong_row() {
        let t = table("cliente;minutos\nA;4,5\nB;\nC;-2\nD;mucho\nE;0:03:30\n");
        let s = samples(&t, 1, TimeUnit::Minutes);
        assert_eq!(s.values, [270.0, 210.0]);
        let codes: Vec<_> = s.issues.list.iter().map(|i| (i.line, i.code)).collect();
        assert_eq!(codes, [(3, IssueCode::Missing), (4, IssueCode::Negative), (5, IssueCode::NotNumber)]);
        assert_eq!(samples(&t, 0, TimeUnit::Minutes).problem, Some(Problem::Empty));
    }

    #[test]
    fn hours_and_dates_in_the_usual_forms() {
        for (cell, sec) in [("8", 8.0), ("08:30", 8.5), ("8h", 8.0), ("08:00-09:00", 8.0), ("8:15 PM", 20.25), ("12:00 am", 0.0), ("23:59:60", -1.0), ("25", -1.0), ("lunes", -1.0), ("", -1.0)] {
            assert_eq!(clock(cell), (sec >= 0.0).then_some(sec * HOUR), "{cell}");
        }
        let day = calendar::parse_date("2026-04-03").unwrap();
        for (cell, order, time) in [
            ("2026-04-03", None, None),
            ("2026-04-03T08:30:15.250Z", None, Some(30615.0)),
            ("03/04/2026 8:30", None, Some(30600.0)),
            ("04/03/26 08:30", Some(DateOrder::MonthFirst), Some(30600.0)),
            ("3.4.2026", None, None),
        ] {
            assert_eq!(moment(cell, order), Some((day, time)), "{cell}");
        }
        for cell in ["31/02/2026", "2026-04-03 25:00", "hoy", "4,2", "12:30"] {
            assert_eq!(moment(cell, None), None, "{cell}");
        }
        assert_eq!(["Lunes", "mié", "Sun", "X", "7", "0", "marzo1"].map(weekday), [Some(0), Some(2), Some(6), Some(2), Some(6), None, None]);
    }

    #[test]
    fn demand_in_every_layout() {
        let all: String = (0..24).map(|h| format!("{h};{}\n", h * 2)).collect();
        let d = demand(&table(&format!("hora;llegadas\n{all}")), &rows(None, Some(0), 1));
        assert_eq!((d.week.len(), d.week[24 * 3 + 5], d.missing), (168, 10.0, 0));
        // Without the hour, the order of the rows.
        let d = demand(&table(&all), &rows(None, None, 1));
        assert_eq!(d.week[24 * 6 + 23], 46.0);
        // Two Mondays are averaged; the hours without rows are counted.
        let d = demand(&table("fecha;hora;n\n05/01/2026;8;10\n12/01/2026;8;20\n13/01/2026;09:00;x\n"), &rows(Some(0), Some(1), 2));
        assert_eq!((d.week[8], d.missing, d.dates, d.issues.total, d.ambiguous), (15.0, 167, 3, 1, false));
        let d = demand(&table("día;hora;n\nLunes;8;10\nDomingo;9;4,5\nFestivo;9;4\n"), &rows(Some(0), Some(1), 2));
        assert_eq!((d.week[8], d.week[6 * 24 + 9], d.issues.list[0].code), (10.0, 4.5, IssueCode::NotDay));
        let grid: String = (0..24).map(|h| format!("{h}:00;{}\n", (0..7).map(|d| (d * 100 + h).to_string()).collect::<Vec<_>>().join(";"))).collect();
        let d = demand(&table(&format!("hora;L;M;X;J;V;S;D\n{grid}")), &DemandLayout::Grid);
        assert_eq!((d.week[0], d.week[24 * 2 + 5], d.missing), (0.0, 205.0, 0));
        let wide: String = (0..7).map(|d| format!("{}\n", (0..24).map(|h| (d * 100 + h).to_string()).collect::<Vec<_>>().join(","))).collect();
        assert_eq!(demand(&table(&wide), &DemandLayout::Grid).week[24 * 2 + 5], 205.0);
        assert_eq!(demand(&table("1;2\n3;4"), &DemandLayout::Grid).problem, Some(Problem::Grid));
        assert_eq!(demand(&table("1\n2\n3"), &rows(None, None, 0)).problem, Some(Problem::Length));
    }

    #[test]
    fn a_log_gives_instants_and_a_weekly_profile() {
        // Wednesday 7 to Wednesday 14 January 2026.
        let t = table("llegada;tipo\n14/01/2026 10:30;B\n07/01/2026 10:15;A\n07/01/2026 10:45;A\nayer;A\n08/01/2026;A\n");
        let columns = LogColumns { date: 0, time: None, category: Some(1), order: None };
        let l = arrivals(&t, &columns);
        assert_eq!((l.start_date.as_str(), l.last_date.as_str(), l.count, l.repeat_sec), ("2026-01-07", "2026-01-14", 3, 2.0 * WEEK));
        assert_eq!(l.times_sec, [36900.0, 38700.0, 7.0 * DAY + 37800.0]);
        assert_eq!(l.categories, ["A", "A", "B"]);
        // Three arrivals in the two Wednesdays that it covers.
        assert_eq!((l.week[2 * 24 + 10], l.week.iter().sum::<f64>()), (1.5, 1.5));
        assert_eq!(l.issues.list.iter().map(|i| i.code).collect::<Vec<_>>(), [IssueCode::NotDate, IssueCode::NotHour]);
        assert!(!l.ambiguous);
        let split = table("date,time\n1/2/2026,9:00 AM\n1/3/2026,1:30 PM\n");
        let l = arrivals(&split, &LogColumns { date: 0, time: Some(1), category: None, order: None });
        assert!(l.ambiguous && l.start_date == "2026-02-01");
        let l = arrivals(&split, &LogColumns { date: 0, time: Some(1), category: None, order: Some(DateOrder::MonthFirst) });
        assert_eq!((l.start_date.as_str(), l.times_sec[1]), ("2026-01-02", DAY + 13.5 * HOUR));
    }

    #[test]
    fn decodes_what_spreadsheets_write() {
        assert_eq!(decode("día".as_bytes()), "día");
        assert_eq!(decode(b"\xef\xbb\xbfd\xc3\xada"), "día");
        assert_eq!(decode(b"d\xeda 5 \x80"), "día 5 €");
        let wide: Vec<u8> = [0xff, 0xfe].into_iter().chain("día".encode_utf16().flat_map(u16::to_le_bytes)).collect();
        assert_eq!(decode(&wide), "día");
    }
}
