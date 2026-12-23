//! Drawings of a model that do not need the interface.

use crate::describe::{assumptions, kind_name};
use crate::model::{AnnotationKind, NodeKind, RoutingRule, Scenario};
use crate::text::Text;
use serde::{Deserialize, Serialize};
use std::fmt::Write;

/// Miniature of a diagram: enough to recognise a project in a list.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Thumbnail {
    /// Type and position of each block.
    pub nodes: Vec<(String, i32, i32)>,
    /// Connections, as positions in `nodes`.
    pub edges: Vec<(u32, u32)>,
}

/// Blocks beyond this number are not distinguishable in a miniature.
const MAX_NODES: usize = 150;

pub fn thumbnail(sc: &Scenario) -> Thumbnail {
    let nodes: Vec<_> = sc.nodes.iter().take(MAX_NODES).collect();
    let at = |id: &str| nodes.iter().position(|n| n.id == id).map(|i| i as u32);
    Thumbnail {
        edges: sc.edges.iter().filter_map(|e| Some((at(&e.from)?, at(&e.to)?))).collect(),
        nodes: nodes.iter().map(|n| (n.kind.label().to_string(), n.x.round() as i32, n.y.round() as i32)).collect(),
    }
}

/// Size of a block in the canvas.
const W: f64 = 162.0;
const H: f64 = 72.0;
const MARGIN: f64 = 24.0;
pub(crate) const FONT: &str = "Inter, 'Segoe UI', system-ui, sans-serif";

/// Text that is safe inside HTML and SVG.
pub fn escape(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for c in s.chars() {
        match c {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&#39;"),
            // Control characters are not valid in XML.
            c if c.is_control() => out.push(' '),
            c => out.push(c),
        }
    }
    out
}

/// Shortens a text to a width, in units of the size of its letters.
pub(crate) fn clip(s: &str, width: f64, size: f64) -> String {
    let wide = |c: char| size * if c.is_uppercase() || "mwMW%".contains(c) { 0.72 } else if "iljtfrI .,:;|'()".contains(c) { 0.32 } else { 0.56 };
    if s.chars().map(wide).sum::<f64>() <= width {
        return s.into();
    }
    let mut left = width - size * 0.8;
    let mut out: String = s
        .chars()
        .take_while(|c| {
            left -= wide(*c);
            left >= 0.0
        })
        .collect();
    out.truncate(out.trim_end().len());
    out.push('…');
    out
}

/// Neutral and the six colors of frames and notes, for a light background.
const NOTE_COLORS: [&str; 7] = ["#6b7785", "#257de0", "#f47230", "#00b894", "#f2a600", "#ee7fac", "#008a17"];

/// Splits a text in lines of a width; the line breaks are kept.
fn wrap(text: &str, width: f64, size: f64) -> Vec<String> {
    let mut out = Vec::new();
    for paragraph in text.lines() {
        let mut line = String::new();
        for word in paragraph.split(' ') {
            let longer = if line.is_empty() { word.to_string() } else { format!("{line} {word}") };
            if !line.is_empty() && clip(&longer, width, size) != longer {
                out.push(std::mem::replace(&mut line, word.to_string()));
            } else {
                line = longer;
            }
        }
        out.push(clip(&line, width, size));
    }
    out
}

fn color(k: &NodeKind) -> &'static str {
    match k {
        NodeKind::Source(_) | NodeKind::Sink(_) => "#5b6675",
        NodeKind::Server(_) | NodeKind::Delay(_) | NodeKind::Assembly(_) => "#24476b",
        NodeKind::ResourcePool(_) | NodeKind::Seize(_) | NodeKind::Release(_) => "#a86a08",
        _ => "#7d97b5",
    }
}

/// The diagram as a standalone SVG on a light background, to print it or to
/// place it in a document.
pub fn svg(sc: &Scenario, t: &Text) -> String {
    let mut out = String::new();
    let (mut x0, mut y0, mut x1, mut y1) = (f64::MAX, f64::MAX, f64::MIN, f64::MIN);
    for n in &sc.nodes {
        (x0, y0, x1, y1) = (x0.min(n.x), y0.min(n.y), x1.max(n.x + W), y1.max(n.y + H));
    }
    for n in &sc.notes {
        (x0, y0, x1, y1) = (x0.min(n.x), y0.min(n.y), x1.max(n.x + n.w), y1.max(n.y + n.h));
    }
    if x0 > x1 {
        (x0, y0, x1, y1) = (0.0, 0.0, W, H);
    }
    let mut body = String::new();
    // Behind everything else, the frames below the notes.
    for kind in [AnnotationKind::Frame, AnnotationKind::Note] {
        for n in sc.notes.iter().filter(|n| n.kind == kind) {
            let c = NOTE_COLORS[usize::from(n.color).min(NOTE_COLORS.len() - 1)];
            let (fill, size) = if kind == AnnotationKind::Frame { (0.07, 12.0) } else { (0.16, 11.0) };
            let _ = write!(
                body,
                r##"<rect x="{:.1}" y="{:.1}" width="{:.1}" height="{:.1}" rx="8" fill="{c}" fill-opacity="{fill}" stroke="{c}" stroke-opacity="0.55"/>"##,
                n.x, n.y, n.w, n.h
            );
            let weight = if kind == AnnotationKind::Frame { r#" font-weight="600""# } else { "" };
            let rows = ((n.h - 12.0) / (size * 1.4)).max(1.0) as usize;
            for (i, line) in wrap(&n.text, n.w - 20.0, size).iter().take(if kind == AnnotationKind::Frame { 1 } else { rows }).enumerate() {
                let y = n.y + 8.0 + size + i as f64 * size * 1.4;
                let _ = write!(body, r##"<text x="{:.1}" y="{y:.1}" font-size="{size}"{weight} fill="#3d4754">{}</text>"##, n.x + 10.0, escape(line));
            }
        }
    }
    for e in &sc.edges {
        let (Some(a), Some(b)) = (sc.node(&e.from), sc.node(&e.to)) else { continue };
        let (ax, ay, bx, by) = (a.x + W, a.y + H / 2.0, b.x, b.y + H / 2.0);
        let dx = bx - ax;
        // The same curves as in the canvas.
        let reach = if dx > 0.0 { (dx * 0.5).max(36.0) } else { (70.0 - dx * 0.35).min(220.0) };
        let lift = if dx > 0.0 || (by - ay).abs() > 60.0 { 0.0 } else { 110.0 };
        let (cx1, cy1, cx2, cy2) = (ax + reach, ay + lift, bx - reach, by + lift);
        y1 = y1.max(ay.max(by) + lift * 0.8);
        (x0, x1) = if dx > 0.0 { (x0, x1) } else { (x0.min(bx - reach * 0.6), x1.max(ax + reach * 0.6)) };
        let _ = write!(body, r##"<path d="M{ax:.1} {ay:.1}C{cx1:.1} {cy1:.1} {cx2:.1} {cy2:.1} {:.1} {by:.1}" fill="none" stroke="#9aa6b5" stroke-width="1.6"/>"##, bx - 5.0);
        let _ = write!(body, r##"<path d="M{:.1} {:.1}L{bx:.1} {by:.1}L{:.1} {:.1}Z" fill="#9aa6b5"/>"##, bx - 8.0, by - 4.5, bx - 8.0, by + 4.5);
        let label = match &a.kind {
            NodeKind::Router(r) if r.rule == RoutingRule::Probabilistic => {
                let total: f64 = sc.edges.iter().filter(|x| x.from == e.from).map(|x| x.weight).sum();
                if total > 0.0 { t.pct(100.0 * e.weight / total) } else { String::new() }
            }
            _ => String::new(),
        };
        if !label.is_empty() {
            let mid = |a: f64, c: f64, d: f64, b: f64| (a + 3.0 * c + 3.0 * d + b) / 8.0;
            let (mx, my) = (mid(ax, cx1, cx2, bx), mid(ay, cy1, cy2, by));
            let w = label.chars().count() as f64 * 6.2 + 8.0;
            let _ = write!(body, r##"<rect x="{:.1}" y="{:.1}" width="{w:.1}" height="16" rx="4" fill="#ffffff" stroke="#d5dbe3"/><text x="{mx:.1}" y="{:.1}" font-size="10" fill="#3d4754" text-anchor="middle">{}</text>"##, mx - w / 2.0, my - 8.0, my + 3.5, escape(&label));
        }
    }
    for n in &sc.nodes {
        let (x, y, c) = (n.x, n.y, color(&n.kind));
        let about = assumptions(t, sc, n);
        let (first, second) = (about.first().map_or("", String::as_str), about.get(1).map_or("", String::as_str));
        let _ = write!(
            body,
            r##"<g><title>{}</title><rect x="{x:.1}" y="{y:.1}" width="{W}" height="{H}" rx="6" fill="#ffffff" stroke="#c3cbd6"/><path d="M{:.1} {y:.1}h-2a6 6 0 0 0 -6 6v{}a6 6 0 0 0 6 6h2z" fill="{c}"/><text x="{:.1}" y="{:.1}" font-size="9" fill="{c}" font-weight="600">{}</text><text x="{:.1}" y="{:.1}" font-size="12" font-weight="600" fill="#1b222b">{}</text><text x="{:.1}" y="{:.1}" font-size="10" fill="#5b6675">{}</text><text x="{:.1}" y="{:.1}" font-size="10" fill="#5b6675">{}</text></g>"##,
            escape(&format!("{}: {}", n.name, about.join("; "))),
            x + 8.0,
            H - 12.0,
            x + 15.0,
            y + 15.0,
            escape(&kind_name(t, &n.kind).to_uppercase()),
            x + 15.0,
            y + 31.0,
            escape(&clip(&n.name, W - 22.0, 12.0)),
            x + 15.0,
            y + 47.0,
            escape(&clip(first, W - 22.0, 10.0)),
            x + 15.0,
            y + 61.0,
            escape(&clip(second, W - 22.0, 10.0)),
        );
    }
    let (x, y, w, h) = (x0 - MARGIN, y0 - MARGIN, x1 - x0 + 2.0 * MARGIN, y1 - y0 + 2.0 * MARGIN);
    let _ = write!(
        out,
        r##"<svg xmlns="http://www.w3.org/2000/svg" width="{w:.0}" height="{h:.0}" viewBox="{x:.1} {y:.1} {w:.1} {h:.1}" font-family="{FONT}" role="img" aria-label="{}"><rect x="{x:.1}" y="{y:.1}" width="{w:.1}" height="{h:.1}" fill="#f6f8fa"/>{body}</svg>"##,
        escape(&sc.name)
    );
    out
}
