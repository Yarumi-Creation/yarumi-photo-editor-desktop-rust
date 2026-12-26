//! Charts and diagrams drawn from a table. The numbers in the table are what is drawn: nothing is rounded but the
//! labels of the axis, which are round values themselves.

use crate::TextSpec;
use crate::geometry::contours;
use kurbo::{BezPath, Point, Rect};
use std::collections::HashMap;
use std::sync::Arc;
use yarumi_document::Rgba;
use yarumi_document::art::{
    ArcEnds, Cap, Chart, ChartKind, Corner, CornerKind, Figure, Join, Kind, Look, Object, Paint, Pen, Tip, TipShape,
};

// ---- Tables -------------------------------------------------------------------------------------------------------

#[derive(Debug, Clone, PartialEq, Default)]
pub struct Table {
    /// Names of the columns; empty when the first row holds numbers already.
    pub head: Vec<String>,
    pub rows: Vec<Vec<String>>,
}

/// A number as people write it: with signs of money, percent and thousands. `comma` is a decimal comma.
pub fn number(s: &str, comma: bool) -> Option<f64> {
    let s: String = s
        .chars()
        .filter(|c| !c.is_whitespace() && !"$€£¥%'\u{202f}\u{a0}".contains(*c))
        .collect();
    let s = s.replace('\u{2212}', "-");
    let s = if comma {
        s.replace('.', "").replace(',', ".")
    } else {
        // Commas are only left out where they part thousands.
        let mut groups = s.split('.').next().unwrap_or("").split(',');
        groups.next();
        if groups.clone().all(|g| g.len() == 3) {
            s.replace(',', "")
        } else {
            s
        }
    };
    s.parse::<f64>().ok().filter(|v| v.is_finite() && v.abs() < 1e15)
}

/// What parts the cells, and the rows. Quotes work as in CSV files.
fn cells(t: &str) -> (char, Vec<Vec<String>>) {
    let t = t.trim_start_matches('\u{feff}');
    let first = t.lines().find(|l| !l.trim().is_empty()).unwrap_or("");
    let by = ['\t', ';'].into_iter().find(|c| first.contains(*c)).unwrap_or(',');
    let (mut rows, mut row, mut cell, mut inside) = (Vec::new(), Vec::new(), String::new(), false);
    let mut it = t.chars().peekable();
    while let Some(c) = it.next() {
        match c {
            '"' if inside && it.peek() == Some(&'"') => {
                cell.push('"');
                it.next();
            }
            '"' if inside || cell.trim().is_empty() => {
                inside = !inside;
                if inside {
                    cell.clear();
                }
            }
            '\r' if !inside => {}
            '\n' if !inside => {
                row.push(std::mem::take(&mut cell).trim().to_string());
                rows.push(std::mem::take(&mut row));
            }
            c if c == by && !inside => row.push(std::mem::take(&mut cell).trim().to_string()),
            c => cell.push(c),
        }
    }
    row.push(cell.trim().to_string());
    rows.push(row);
    rows.retain(|r| r.iter().any(|c| !c.is_empty()));
    (by, rows)
}
pub fn table(t: &str) -> (Table, bool) {
    let (by, mut rows) = cells(t);
    let comma = by != ',';
    let comma = comma
        && rows
            .iter()
            .flatten()
            .any(|c| c.contains(',') && !c.contains('.') && number(c, true).is_some() && number(c, false).is_none());
    let word = |c: &String| !c.is_empty() && number(c, comma).is_none();
    let headed = rows.first().is_some_and(|r| r.iter().skip(1).any(word));
    let head = if headed { rows.remove(0) } else { Vec::new() };
    (Table { head, rows }, comma)
}

/// A JSON file as a table with tabs: a list of objects, a list of lists, or an object of numbers or of lists.
pub fn from_json(text: &str) -> Result<String, String> {
    use serde_json::Value;
    let v: Value = serde_json::from_str(text).map_err(|e| e.to_string())?;
    let word = |v: &Value| match v {
        Value::String(s) => s.replace(['\t', '\n', '\r'], " "),
        Value::Null => String::new(),
        v => v.to_string(),
    };
    let mut rows: Vec<Vec<String>> = Vec::new();
    match &v {
        Value::Array(list) if list.iter().all(|r| r.is_object()) && !list.is_empty() => {
            let mut keys: Vec<&String> = Vec::new();
            for k in list.iter().filter_map(|r| r.as_object()).flat_map(|r| r.keys()) {
                if !keys.contains(&k) {
                    keys.push(k);
                }
            }
            // A chart's first column names its rows, and keys may come in any order.
            let named = |k: &String| list.iter().any(|r| r[k.as_str()].is_string());
            keys.sort_by_key(|k| !named(k));
            rows.push(keys.iter().map(|k| k.to_string()).collect());
            rows.extend(list.iter().map(|r| keys.iter().map(|k| word(&r[k.as_str()])).collect()));
        }
        Value::Array(list) if list.iter().all(|r| r.is_array()) && !list.is_empty() => {
            rows.extend(
                list.iter()
                    .filter_map(|r| r.as_array())
                    .map(|r| r.iter().map(word).collect()),
            );
        }
        Value::Array(list) if list.iter().all(|r| r.is_number()) && !list.is_empty() => {
            rows.extend(list.iter().enumerate().map(|(i, v)| vec![(i + 1).to_string(), word(v)]));
        }
        Value::Object(o) if !o.is_empty() && o.values().all(|v| v.is_number()) => {
            rows.extend(o.iter().map(|(k, v)| vec![k.clone(), word(v)]));
        }
        Value::Object(o) if !o.is_empty() && o.values().all(|v| v.is_array()) => {
            let columns: Vec<(&String, &Vec<Value>)> = o.iter().filter_map(|(k, v)| Some((k, v.as_array()?))).collect();
            rows.push(columns.iter().map(|c| c.0.clone()).collect());
            let n = columns.iter().map(|c| c.1.len()).max().unwrap_or(0);
            rows.extend((0..n).map(|i| columns.iter().map(|c| c.1.get(i).map_or(String::new(), word)).collect()));
        }
        _ => return Err("The file holds no table: a list of rows, or an object of numbers or lists, is needed".into()),
    }
    Ok(rows.iter().map(|r| r.join("\t")).collect::<Vec<_>>().join("\n"))
}

/// Numbers by row, then by series; what is no number leaves a gap.
struct Data {
    names: Vec<String>,
    series: Vec<String>,
    v: Vec<Vec<Option<f64>>>,
}
fn data(c: &Chart) -> Data {
    let (t, comma) = table(&c.table);
    let wide = t.rows.iter().map(|r| r.len()).max().unwrap_or(0).max(t.head.len());
    // A single column of numbers has no names.
    let named = wide > 1;
    let from = named as usize;
    let cell = |r: &Vec<String>, i: usize| r.get(i).cloned().unwrap_or_default();
    Data {
        names: t
            .rows
            .iter()
            .enumerate()
            .map(|(i, r)| if named { cell(r, 0) } else { (i + 1).to_string() })
            .collect(),
        series: (from..wide)
            .map(|i| {
                let h = cell(&t.head, i);
                if h.is_empty() {
                    format!("Series {}", i + 1 - from)
                } else {
                    h
                }
            })
            .collect(),
        v: t.rows
            .iter()
            .map(|r| (from..wide).map(|i| r.get(i).and_then(|c| number(c, comma))).collect())
            .collect(),
    }
}

/// What a person should know about a table: cells that should be numbers and are none, and numbers that cannot be shown.
pub fn problems(c: &Chart) -> Vec<String> {
    let mut out = Vec::new();
    let (t, comma) = table(&c.table);
    if t.rows.is_empty() {
        return vec!["The table is empty".into()];
    }
    if matches!(c.kind, ChartKind::Flow | ChartKind::Tree) {
        let n = boxes(c).0.len();
        if n >= MOST_BOXES {
            out.push(format!("Only the first {MOST_BOXES} boxes are drawn"));
        }
        return out;
    }
    let bad: Vec<String> = t
        .rows
        .iter()
        .flat_map(|r| r.iter().skip((r.len() > 1) as usize))
        .filter(|c| !c.is_empty() && number(c, comma).is_none())
        .cloned()
        .collect();
    if let Some(b) = bad.first() {
        out.push(format!(
            "{} cells are no numbers and were left out, such as \"{b}\"",
            bad.len()
        ));
    }
    let d = data(c);
    if t.rows.len() > MOST_ROWS || d.series.len() > MOST_SERIES {
        out.push(format!(
            "Only the first {MOST_ROWS} rows and {MOST_SERIES} series are drawn"
        ));
    }
    let round = matches!(c.kind, ChartKind::Pie | ChartKind::Donut);
    if round
        && d.v
            .iter()
            .any(|r| r.first().copied().flatten().is_some_and(|v| v < 0.0))
    {
        out.push("Numbers below zero cannot be parts of a whole and were left out".into());
    }
    if round && d.series.len() > 1 {
        out.push(format!("Only the first series, {}, is drawn", d.series[0]));
    }
    if !round && d.series.len().max(1) > c.colors.len().max(1) {
        out.push("There are more series than colours, so colours repeat".into());
    }
    if matches!(c.kind, ChartKind::Stacked | ChartKind::Area) && d.v.iter().flatten().flatten().any(|v| *v < 0.0) {
        out.push("Stacks go down for numbers below zero".into());
    }
    if matches!((c.low, c.high), (Some(a), Some(b)) if a >= b) {
        out.push("The lowest value of the axis lies above the highest, so both were ignored".into());
    }
    let (lo, hi) = (c.low.unwrap_or(f64::MIN), c.high.unwrap_or(f64::MAX));
    if lo < hi && d.v.iter().flatten().flatten().any(|v| *v < lo || *v > hi) {
        out.push("Some numbers lie beyond the ends of the axis and are cut off there".into());
    }
    if c.low.is_some_and(|l| l > 0.0) && matches!(c.kind, ChartKind::Bars | ChartKind::Across | ChartKind::Stacked) {
        out.push("The axis does not start at zero, so the lengths of the bars mislead".into());
    }
    out
}
const MOST_ROWS: usize = 2000;
const MOST_SERIES: usize = 60;

// ---- Pieces -------------------------------------------------------------------------------------------------------

/// Round steps for an axis with about `n` of them, from at or below `lo` to at or above `hi`.
fn ticks(lo: f64, hi: f64, n: f64) -> (f64, f64, f64) {
    let raw = (hi - lo).max(1e-300) / n.max(1.0);
    let p = 10f64.powf(raw.log10().floor());
    let step = [1.0, 2.0, 2.5, 5.0, 10.0]
        .into_iter()
        .map(|k| k * p)
        .find(|s| *s >= raw * (1.0 - 1e-9))
        .unwrap_or(raw);
    (
        (lo / step + 1e-9).floor() * step,
        (hi / step - 1e-9).ceil() * step,
        step,
    )
}
/// With commas between thousands and no more digits than the number has.
pub fn text(v: f64) -> String {
    let s = format!("{}", (v.abs() * 1e9).round() / 1e9);
    let (whole, part) = s.split_once('.').map_or((&s[..], ""), |(a, b)| (a, b));
    let mut out = String::new();
    for (i, c) in whole.chars().enumerate() {
        if i > 0 && (whole.len() - i) % 3 == 0 {
            out.push(',');
        }
        out.push(c);
    }
    let sign = if v < 0.0 && s != "0" { "\u{2212}" } else { "" };
    if part.is_empty() {
        format!("{sign}{out}")
    } else {
        format!("{sign}{out}.{part}")
    }
}

struct Draw<'a> {
    c: &'a Chart,
    /// One unit at the letters' size of 12.
    u: f64,
    sizes: HashMap<(String, u64), (f64, f64)>,
}
impl Draw<'_> {
    fn color(&self, i: usize) -> Rgba {
        self.c
            .colors
            .get(i % self.c.colors.len().max(1))
            .copied()
            .unwrap_or(self.c.ink)
    }
    fn faint(&self, k: f32) -> Rgba {
        let c = self.c.ink;
        [c[0], c[1], c[2], c[3] * k]
    }
    fn spec(&self, t: &str, size: f64, weight: u16) -> TextSpec {
        TextSpec {
            text: t.into(),
            font: self.c.font.clone(),
            size: size as f32,
            weight,
            ..Default::default()
        }
    }
    /// Width of a line of letters, and its baseline.
    fn measure(&mut self, t: &str, size: f64) -> (f64, f64) {
        if t.is_empty() {
            return (0.0, size);
        }
        let key = (t.to_string(), size.to_bits());
        if let Some(m) = self.sizes.get(&key) {
            return *m;
        }
        let o = crate::text::outlines(&self.spec(t, size, 400));
        self.sizes.insert(key, (o.advance, o.baseline));
        (o.advance, o.baseline)
    }
    /// One line. `side` is 0 to start at `x`, 1 to end there; its capitals are centred on `y`.
    fn text(&mut self, t: &str, x: f64, y: f64, side: f64, color: Rgba) -> Object {
        self.text_as(t, x, y, side, color, self.c.size, 400)
    }
    #[allow(clippy::too_many_arguments)]
    fn text_as(&mut self, t: &str, x: f64, y: f64, side: f64, color: Rgba, size: f64, weight: u16) -> Object {
        let (w, base) = self.measure(t, size);
        let mut o = Object::new(Kind::Text(
            serde_json::to_value(self.spec(t, size, weight)).unwrap_or_default(),
        ));
        (o.xform[4], o.xform[5]) = (x - w * side, y - base + size * 0.36);
        o.looks.push(Look::fill(Paint::Flat(color)));
        o
    }
    fn line(&self, a: (f64, f64), b: (f64, f64), color: Rgba, width: f64) -> Object {
        let mut o = Object::new(Kind::Shape(Figure::Line {
            x: b.0 - a.0,
            y: b.1 - a.1,
        }));
        (o.xform[4], o.xform[5]) = a;
        o.looks.push(Look::stroke(
            Paint::Flat(color),
            Pen {
                width: width * self.u,
                ..Default::default()
            },
        ));
        o
    }
    fn rect(&self, r: Rect, corners: [f64; 4], color: Rgba) -> Object {
        let most = r.width().min(r.height()) / 2.0;
        let mut o = Object::new(Kind::Shape(Figure::Rect {
            w: r.width(),
            h: r.height(),
            corners: corners.map(|c| Corner {
                size: c.min(most),
                kind: CornerKind::Round,
            }),
        }));
        (o.xform[4], o.xform[5]) = (r.x0, r.y0);
        o.looks.push(Look::fill(Paint::Flat(color)));
        o
    }
    fn dot(&self, p: (f64, f64), r: f64, color: Rgba) -> Object {
        let mut o = Object::new(Kind::Shape(Figure::Ellipse { w: r * 2.0, h: r * 2.0 }));
        (o.xform[4], o.xform[5]) = (p.0 - r, p.1 - r);
        o.looks.push(Look::fill(Paint::Flat(color)));
        o
    }
    fn path(&self, p: &BezPath, l: Look) -> Object {
        let mut o = Object::new(Kind::Shape(Figure::Path(contours(p))));
        o.looks.push(l);
        o
    }
    fn pen(&self, width: f64) -> Pen {
        Pen {
            width: width * self.u,
            cap: Cap::Round,
            join: Join::Round,
            ..Default::default()
        }
    }
}
fn group(name: &str, v: Vec<Object>) -> Arc<Object> {
    let mut g = Object::new(Kind::Group(v.into_iter().map(Arc::new).collect()));
    g.name = name.into();
    Arc::new(g)
}

/// Everything a chart shows, from bottom to top, within its size from the origin.
pub fn objects(c: &Chart) -> Vec<Arc<Object>> {
    if !(c.w > 1e-6 && c.h > 1e-6 && c.size > 1e-6) || c.table.len() > yarumi_document::art::MAX_TABLE {
        return Vec::new();
    }
    let mut d = Draw {
        c,
        u: c.size / 12.0,
        sizes: HashMap::new(),
    };
    let mut out = Vec::new();
    let mut top = 0.0;
    if !c.title.is_empty() {
        let size = c.size * 1.35;
        out.push(Arc::new(d.text_as(&c.title, 0.0, size * 0.6, 0.0, c.ink, size, 700)));
        top = size * 1.9;
    }
    match c.kind {
        ChartKind::Flow => flow(&mut d, top, &mut out),
        ChartKind::Tree => tree(&mut d, top, &mut out),
        ChartKind::Pie | ChartKind::Donut => round(&mut d, top, &mut out),
        _ => plot(&mut d, top, &mut out),
    }
    out
}

/// Names beside their colours, in as many lines as needed; returns how much height they took.
fn legend(d: &mut Draw, names: &[String], y: f64, out: &mut Vec<Arc<Object>>) -> f64 {
    let (s, mut x, mut line) = (d.c.size, 0.0, 0.0);
    let mut v = Vec::new();
    for (i, n) in names.iter().enumerate() {
        let w = s * 1.2 + d.measure(n, s).0;
        if x > 0.0 && x + w > d.c.w {
            (x, line) = (0.0, line + 1.0);
        }
        let mid = y + s * 0.6 + line * s * 1.6;
        let side = s * 0.8;
        v.push(d.rect(
            Rect::new(x, mid - side / 2.0, x + side, mid + side / 2.0),
            [side * 0.25; 4],
            d.color(i),
        ));
        v.push(d.text(n, x + s * 1.2, mid, 0.0, d.faint(0.8)));
        x += w + s * 1.4;
    }
    out.push(group("Legend", v));
    (line + 1.0) * s * 1.6 + s * 0.6
}

// ---- Charts with axes ---------------------------------------------------------------------------------------------

fn plot(d: &mut Draw, mut top: f64, out: &mut Vec<Arc<Object>>) {
    let c = d.c;
    let mut t = data(c);
    t.v.truncate(MOST_ROWS);
    t.names.truncate(MOST_ROWS);
    t.v.iter_mut().for_each(|r| r.truncate(MOST_SERIES));
    let scatter = c.kind == ChartKind::Scatter;
    let xs: Vec<Option<f64>> = if scatter {
        // The first column is a place here and not a name.
        let (_, comma) = table(&c.table);
        t.names.iter().map(|n| number(n, comma)).collect()
    } else {
        Vec::new()
    };
    let series = t.series.len().min(MOST_SERIES);
    let rows = t.v.len();
    if series == 0 || rows == 0 {
        return;
    }
    t.series.truncate(series);
    if c.legend && series > 1 {
        top += legend(d, &t.series, top, out);
    }
    let stacked = matches!(c.kind, ChartKind::Stacked | ChartKind::Area);
    let across = c.kind == ChartKind::Across;
    let bars = matches!(c.kind, ChartKind::Bars | ChartKind::Stacked | ChartKind::Across);
    let (mut lo, mut hi) = (f64::MAX, f64::MIN);
    for r in &t.v {
        if stacked {
            let sum = |up: bool| r.iter().flatten().filter(|v| (**v >= 0.0) == up).sum::<f64>();
            (lo, hi) = (lo.min(sum(false)), hi.max(sum(true)));
        } else {
            r.iter().flatten().for_each(|v| (lo, hi) = (lo.min(*v), hi.max(*v)));
        }
    }
    if lo > hi {
        return;
    }
    if bars || stacked {
        // Lengths only compare from zero.
        (lo, hi) = (lo.min(0.0), hi.max(0.0));
    }
    if hi - lo < hi.abs() * 1e-12 + 1e-300 {
        (lo, hi) = if hi == 0.0 {
            (0.0, 1.0)
        } else {
            (lo.min(0.0), hi.max(0.0))
        };
    }
    let s = c.size;
    let long = if across { c.w } else { c.h - top };
    let (fit_lo, fit_hi, _) = ticks(lo, hi, (long / (s * 4.0)).clamp(2.0, 10.0));
    let own = |a: Option<f64>, b: Option<f64>| a.unwrap_or(fit_lo) < b.unwrap_or(fit_hi);
    let (lo, hi) = if own(c.low, c.high) {
        (c.low.unwrap_or(fit_lo), c.high.unwrap_or(fit_hi))
    } else {
        (fit_lo, fit_hi)
    };
    let (_, _, step) = ticks(lo, hi, (long / (s * 4.0)).clamp(2.0, 10.0));
    let marks: Vec<f64> = (((lo / step) - 1e-9).ceil() as i64..=((hi / step) + 1e-9).floor() as i64)
        .take(200)
        .map(|i| i as f64 * step)
        .collect();
    let labels: Vec<String> = marks.iter().map(|v| text(*v)).collect();
    let widest = |d: &mut Draw, v: &[String]| v.iter().map(|l| d.measure(l, s).0).fold(0.0, f64::max);
    let left = if across {
        widest(d, &t.names).min(c.w * 0.4)
    } else {
        widest(d, &labels)
    } + s * 0.7;
    let right = if c.values && across { s * 3.5 } else { s * 0.8 };
    let (x0, x1) = (left, (c.w - right).max(left + 1e-3));
    let slot = (x1 - x0) / rows as f64;
    // Names below lie flat where they fit, slanted where they do not, and only some are written where even that is
    // too narrow.
    let name_w = if across || scatter { 0.0 } else { widest(d, &t.names) };
    let slant = name_w > slot * 0.95;
    let below = if slant {
        (name_w.min(s * 12.0)) * 0.64 + s * 1.4
    } else {
        s * 1.9
    };
    let (y0, y1) = (top + s * 0.7, (c.h - below).max(top + s * 0.7 + 1e-3));
    let faint = d.faint(0.75);
    let (grid, axis) = (d.faint(0.15), d.faint(0.45));
    let up = |v: f64| {
        let k = (v.clamp(lo, hi) - lo) / (hi - lo);
        if across { x0 + (x1 - x0) * k } else { y1 - (y1 - y0) * k }
    };

    let mut v = Vec::new();
    for (m, l) in marks.iter().zip(&labels) {
        let at = up(*m);
        if across {
            if c.grid {
                v.push(d.line((at, y0), (at, y1), grid, 1.0));
            }
            v.push(d.text(l, at, y1 + s, 0.5, faint));
        } else {
            if c.grid {
                v.push(d.line((x0, at), (x1, at), grid, 1.0));
            }
            v.push(d.text(l, x0 - s * 0.6, at, 1.0, faint));
        }
    }
    let zero = up(0.0f64.clamp(lo, hi));
    v.push(if across {
        d.line((zero, y0), (zero, y1), axis, 1.0)
    } else {
        d.line((x0, zero), (x1, zero), axis, 1.0)
    });
    // Across in a scatter plot lies a second axis of numbers.
    let (mut sx0, mut sx1) = (0.0, 1.0);
    if scatter {
        let known = xs.iter().flatten();
        let (a, b) = known.fold((f64::MAX, f64::MIN), |e, v| (e.0.min(*v), e.1.max(*v)));
        if a <= b {
            let (a, b) = if b - a < b.abs() * 1e-12 + 1e-300 {
                (a - 1.0, b + 1.0)
            } else {
                (a, b)
            };
            let (a, b, step) = ticks(a, b, ((x1 - x0) / (s * 6.0)).clamp(2.0, 10.0));
            (sx0, sx1) = (a, b);
            for i in (a / step).round() as i64..=(b / step).round() as i64 {
                let m = i as f64 * step;
                let x = x0 + (x1 - x0) * (m - a) / (b - a);
                if c.grid {
                    v.push(d.line((x, y0), (x, y1), grid, 1.0));
                }
                v.push(d.text(&text(m), x, y1 + s, 0.5, faint));
            }
        }
    } else {
        let room = if across { (y1 - y0) / rows as f64 } else { slot };
        let each = (s * 1.25 / room).ceil().max(1.0) as usize;
        for (i, n) in t
            .names
            .iter()
            .enumerate()
            .step_by(if slant || across { each } else { 1 })
        {
            if across {
                v.push(d.text(n, x0 - s * 0.6, y0 + room * (i as f64 + 0.5), 1.0, faint));
            } else if slant {
                let mut o = d.text(n, 0.0, 0.0, 1.0, faint);
                let turn = kurbo::Affine::translate((x0 + slot * (i as f64 + 0.5) + s * 0.3, y1 + s * 0.9))
                    * kurbo::Affine::rotate(-40f64.to_radians());
                o.xform = (turn * kurbo::Affine::new(o.xform)).as_coeffs();
                v.push(o);
            } else {
                v.push(d.text(n, x0 + slot * (i as f64 + 0.5), y1 + s, 0.5, faint));
            }
        }
    }
    out.push(group("Axes", v));

    let mut notes = Vec::new();
    let say = |d: &mut Draw, notes: &mut Vec<Object>, v: f64, at: (f64, f64), side: f64| {
        if c.values {
            notes.push(d.text(&text(v), at.0, at.1, side, c.ink));
        }
    };
    if bars {
        let room = if across { (y1 - y0) / rows as f64 } else { slot };
        let full = room * (1.0 - c.gap.clamp(0.0, 0.95));
        let n = if c.kind == ChartKind::Stacked {
            1.0
        } else {
            series as f64
        };
        // A little air between bars that would touch.
        let air = (2.0 * d.u).min(full / n * 0.2);
        let one = full / n;
        for k in 0..series {
            let mut v = Vec::new();
            for (i, r) in t.v.iter().enumerate() {
                let Some(x) = r.get(k).copied().flatten() else { continue };
                let side = if c.kind == ChartKind::Stacked { 0.0 } else { k as f64 };
                let start = if across { y0 } else { x0 } + room * i as f64 + (room - full) / 2.0 + one * side;
                let (a, b) = (start + air / 2.0, start + one - air / 2.0);
                let from = if c.kind == ChartKind::Stacked {
                    r[..k]
                        .iter()
                        .flatten()
                        .filter(|p| (**p >= 0.0) == (x >= 0.0))
                        .sum::<f64>()
                } else {
                    0.0
                };
                let (p, q) = (up(from), up(from + x));
                if (p - q).abs() < 1e-9 {
                    continue;
                }
                // Only the end that says something is round, and only the outermost of a stack.
                let outer = c.kind != ChartKind::Stacked
                    || !r[k + 1..]
                        .iter()
                        .flatten()
                        .any(|n| (*n >= 0.0) == (x >= 0.0) && *n != 0.0);
                let round = if outer { 3.0 * d.u } else { 0.0 };
                let gap = if outer { 0.0 } else { air.min((p - q).abs() * 0.4) };
                let (rect, corners) = match (across, q >= p) {
                    (true, true) => (Rect::new(p, a, q - gap, b), [0.0, round, round, 0.0]),
                    (true, false) => (Rect::new(q + gap, a, p, b), [round, 0.0, 0.0, round]),
                    (false, true) => (Rect::new(a, p, b, q - gap), [0.0, 0.0, round, round]),
                    (false, false) => (Rect::new(a, q + gap, b, p), [round, round, 0.0, 0.0]),
                };
                v.push(d.rect(rect, corners, d.color(k)));
                let mid = (a + b) / 2.0;
                if c.kind == ChartKind::Stacked {
                    let fits = rect.height() > s * 1.3 && d.measure(&text(x), s).0 < rect.width();
                    if c.values && fits {
                        let l = d.text(&text(x), mid, rect.center().y, 0.5, on(d.color(k)));
                        notes.push(l);
                    }
                } else if across {
                    let (at, side) = if q >= p { (q + s * 0.4, 0.0) } else { (q - s * 0.4, 1.0) };
                    say(d, &mut notes, x, (at, mid), side);
                } else {
                    say(
                        d,
                        &mut notes,
                        x,
                        (mid, if q <= p { q - s * 0.7 } else { q + s * 0.7 }),
                        0.5,
                    );
                }
            }
            out.push(group(&t.series[k], v));
        }
    } else if scatter {
        for k in 0..series {
            let mut v = Vec::new();
            for (r, x) in t.v.iter().zip(&xs) {
                let (Some(x), Some(y)) = (x, r.get(k).copied().flatten()) else {
                    continue;
                };
                if y < lo || y > hi {
                    continue;
                }
                let p = (x0 + (x1 - x0) * (x - sx0) / (sx1 - sx0), up(y));
                v.push(d.dot(p, 4.0 * d.u, d.color(k)));
                say(d, &mut notes, y, (p.0, p.1 - s * 0.9), 0.5);
            }
            out.push(group(&t.series[k], v));
        }
    } else {
        let x = |i: usize| x0 + slot * (i as f64 + 0.5);
        let mut base = vec![0.0; rows];
        for k in 0..series {
            let mut v = Vec::new();
            // Runs of numbers without a gap.
            let mut runs: Vec<Vec<(usize, f64, f64)>> = vec![Vec::new()];
            for (i, r) in t.v.iter().enumerate() {
                match r.get(k).copied().flatten() {
                    Some(n) => {
                        let from = if stacked { base[i] } else { 0.0 };
                        runs.last_mut().unwrap_or(&mut Vec::new()).push((i, from, from + n));
                        base[i] = from + n;
                    }
                    None => runs.push(Vec::new()),
                }
            }
            for run in runs.iter().filter(|r| !r.is_empty()) {
                let line = |v: &mut dyn Iterator<Item = (f64, f64)>, p: &mut BezPath| {
                    for q in v {
                        // `is_empty` would also be true with nothing but a start.
                        if p.elements().is_empty() {
                            p.move_to(q)
                        } else {
                            p.line_to(q)
                        }
                    }
                };
                if stacked {
                    let mut p = BezPath::new();
                    line(&mut run.iter().map(|r| (x(r.0), up(r.2))), &mut p);
                    line(&mut run.iter().rev().map(|r| (x(r.0), up(r.1))), &mut p);
                    p.close_path();
                    let mut f = Look::fill(Paint::Flat(d.color(k)));
                    f.opacity = 0.85;
                    v.push(d.path(&p, f));
                } else {
                    let mut p = BezPath::new();
                    line(&mut run.iter().map(|r| (x(r.0), up(r.2))), &mut p);
                    if run.len() > 1 {
                        v.push(d.path(&p, Look::stroke(Paint::Flat(d.color(k)), d.pen(2.0))));
                    }
                    // Dots where they do not run into each other, and always for a number that stands alone.
                    if slot > 10.0 * d.u || run.len() == 1 {
                        v.extend(run.iter().map(|r| d.dot((x(r.0), up(r.2)), 3.5 * d.u, d.color(k))));
                    }
                }
                for r in run {
                    say(
                        d,
                        &mut notes,
                        r.2 - if stacked { r.1 } else { 0.0 },
                        (x(r.0), up(r.2) - s * 0.9),
                        0.5,
                    );
                }
            }
            out.push(group(&t.series[k], v));
        }
    }
    if !notes.is_empty() {
        out.push(group("Values", notes));
    }
}
/// Black or white, whichever can be read on a colour.
fn on(c: Rgba) -> Rgba {
    let l = |v: f32| v.clamp(0.0, 1.0).powf(2.2);
    let bright = 0.2126 * l(c[0]) + 0.7152 * l(c[1]) + 0.0722 * l(c[2]);
    // Equal contrast to both lies here.
    if bright < 0.18 {
        [1.0; 4]
    } else {
        [0.05, 0.05, 0.05, 1.0]
    }
}

// ---- Parts of a whole ---------------------------------------------------------------------------------------------

fn round(d: &mut Draw, mut top: f64, out: &mut Vec<Arc<Object>>) {
    let c = d.c;
    let t = data(c);
    let parts: Vec<(String, f64)> = t
        .names
        .iter()
        .zip(&t.v)
        .filter_map(|(n, r)| Some((n.clone(), r.first().copied().flatten()?)))
        .filter(|p| p.1 > 0.0)
        .take(MOST_ROWS)
        .collect();
    let all: f64 = parts.iter().map(|p| p.1).sum();
    if all <= 0.0 {
        return;
    }
    if c.legend {
        let names: Vec<String> = parts.iter().map(|p| p.0.clone()).collect();
        top += legend(d, &names, top, out);
    }
    let s = c.size;
    let words = |p: &(String, f64)| {
        let share = p.1 / all * 100.0;
        let share = if share >= 10.0 || share == share.round() {
            format!("{}%", share.round())
        } else {
            format!("{share:.1}%")
        };
        let share = if c.values {
            format!("{} ({share})", text(p.1))
        } else {
            share
        };
        if c.legend { share } else { format!("{}  {share}", p.0) }
    };
    let wide = parts.iter().map(|p| d.measure(&words(p), s).0).fold(0.0, f64::max);
    let r = ((c.w - 2.0 * (wide + s * 1.4)) / 2.0)
        .min((c.h - top) / 2.0 - s * 1.6)
        .max(c.w.min(c.h - top).max(1e-3) * 0.15);
    let mid = Point::new(c.w / 2.0, top + (c.h - top) / 2.0);
    let (mut v, mut notes, mut from) = (Vec::new(), Vec::new(), -90.0f64);
    let air = if parts.len() > 1 { (d.u / r).to_degrees() } else { 0.0 };
    // Labels of small neighbours would lie on each other; those are left to the legend.
    let mut last = [f64::MIN; 2];
    for (i, p) in parts.iter().enumerate() {
        let sweep = p.1 / all * 360.0;
        let gap = air.min(sweep * 0.3);
        let (a, n) = (from + gap, sweep - 2.0 * gap);
        let mut o = if c.kind == ChartKind::Pie {
            let mut o = Object::new(Kind::Shape(Figure::Arc {
                w: r * 2.0,
                h: r * 2.0,
                start: a,
                sweep: n,
                ends: ArcEnds::Pie,
            }));
            (o.xform[4], o.xform[5]) = (mid.x - r, mid.y - r);
            o
        } else {
            let arc = |r: f64, from: f64, n: f64| kurbo::Arc::new(mid, (r, r), from.to_radians(), n.to_radians(), 0.0);
            let mut p = BezPath::new();
            let go = |a: kurbo::Arc, p: &mut BezPath, first: bool| {
                for (k, e) in a.append_iter(1e-4 * r).enumerate() {
                    if k == 0 {
                        let s = a.center
                            + kurbo::Vec2::new(a.radii.x * a.start_angle.cos(), a.radii.y * a.start_angle.sin());
                        if first { p.move_to(s) } else { p.line_to(s) }
                    }
                    p.push(e);
                }
            };
            go(arc(r, a, n), &mut p, true);
            if n >= 359.999 {
                p.close_path();
                go(arc(r * 0.6, a + n, -n), &mut p, true);
            } else {
                go(arc(r * 0.6, a + n, -n), &mut p, false);
            }
            p.close_path();
            Object::new(Kind::Shape(Figure::Path(contours(&p))))
        };
        o.name = p.0.clone();
        o.looks.push(Look::fill(Paint::Flat(d.color(i))));
        v.push(o);
        let turn = (from + sweep / 2.0).to_radians();
        let at = mid + kurbo::Vec2::from_angle(turn) * (r + s * 0.9);
        let k = (turn.cos() < 0.0) as usize;
        if (at.y - last[k]).abs() > s * 1.1 {
            notes.push(d.text(&words(p), at.x, at.y, if k == 1 { 1.0 } else { 0.0 }, c.ink));
            last[k] = at.y;
        }
        from += sweep;
    }
    out.push(group("Parts", v));
    out.push(group("Values", notes));
}

// ---- Diagrams -----------------------------------------------------------------------------------------------------

const MOST_BOXES: usize = 400;
/// Boxes in the order they first appear, with a second line of words, and which are joined.
#[allow(clippy::type_complexity)]
fn boxes(c: &Chart) -> (Vec<(String, String)>, Vec<(usize, usize, String)>) {
    let (_, rows) = cells(&c.table);
    let mut names: Vec<(String, String)> = Vec::new();
    let mut joins = Vec::new();
    let find = |n: &str, names: &mut Vec<(String, String)>| {
        if n.is_empty() {
            return None;
        }
        names.iter().position(|x| x.0 == n).or_else(|| {
            (names.len() < MOST_BOXES).then(|| {
                names.push((n.to_string(), String::new()));
                names.len() - 1
            })
        })
    };
    let title = |r: &Vec<String>| {
        let a = r.first().map(|s| s.to_lowercase());
        let b = r.get(1).map(|s| s.to_lowercase());
        let (a, b) = (a.unwrap_or_default(), b.unwrap_or_default());
        (a == "from" && b == "to")
            || (a == "name" && ["above", "parent", "manager", "reports to"].contains(&b.as_str()))
    };
    for r in rows.iter().skip(rows.first().is_some_and(title) as usize) {
        let cell = |i: usize| r.get(i).map_or("", |s| s.as_str());
        let Some(a) = find(cell(0), &mut names) else { continue };
        let b = find(cell(1), &mut names);
        if c.kind == ChartKind::Tree {
            if !cell(2).is_empty() {
                names[a].1 = cell(2).into();
            }
            if let Some(b) = b {
                joins.push((b, a, String::new()));
            }
        } else if let Some(b) = b {
            joins.push((a, b, cell(2).into()));
        }
    }
    (names, joins)
}

/// Sizes of the boxes; questions become diamonds, which need more room.
fn sizes(d: &mut Draw, names: &[(String, String)], ask: bool) -> Vec<(f64, f64)> {
    let s = d.c.size;
    names
        .iter()
        .map(|(n, more)| {
            let w = d.measure(n, s).0.max(d.measure(more, s * 0.85).0);
            let h = if more.is_empty() { s * 2.6 } else { s * 3.9 };
            if ask && n.ends_with('?') {
                (w + s * 4.5, s * 4.4)
            } else {
                ((w + s * 2.0).max(s * 6.0), h)
            }
        })
        .collect()
}
/// `pill`, 0 to 1, rounds the sides.
fn block(d: &mut Draw, n: &(String, String), at: Point, (w, h): (f64, f64), i: usize, ask: bool, pill: f64) -> Object {
    let (s, color) = (d.c.size, d.color(i));
    let r = Rect::from_center_size(at, (w, h));
    let mut shape = if ask {
        let mut p = BezPath::new();
        p.move_to((at.x, r.y0));
        p.line_to((r.x1, at.y));
        p.line_to((at.x, r.y1));
        p.line_to((r.x0, at.y));
        p.close_path();
        d.path(&p, Look::fill(Paint::Flat(color)))
    } else {
        d.rect(r, [(h / 2.0 * pill).max(4.0 * d.u); 4], color)
    };
    // A wash of the colour with its line around, so that the letters keep the chart's own colour.
    shape.looks[0].paint = Paint::Flat([color[0], color[1], color[2], color[3] * 0.16]);
    shape.looks.push(Look::stroke(Paint::Flat(color), d.pen(1.5)));
    let mut v = vec![shape];
    if n.1.is_empty() {
        v.push(d.text(&n.0, at.x, at.y, 0.5, d.c.ink));
    } else {
        let bold = d.text(&n.0, at.x, at.y - s * 0.65, 0.5, d.c.ink);
        v.push(bold);
        let more = d.text_as(&n.1, at.x, at.y + s * 0.7, 0.5, d.faint(0.75), s * 0.85, 400);
        v.push(more);
    }
    let mut g = Object::new(Kind::Group(v.into_iter().map(Arc::new).collect()));
    g.name = n.0.clone();
    g
}
/// Put a drawing with the size `n` into the chart: made smaller where it is too large, and in the middle.
fn fit(d: &Draw, top: f64, n: Rect, v: Vec<Object>, out: &mut Vec<Arc<Object>>) {
    let (w, h) = (d.c.w, (d.c.h - top).max(1e-3));
    let k = (w / n.width().max(1e-9)).min(h / n.height().max(1e-9)).min(1.0);
    let mut g = Object::new(Kind::Group(v.into_iter().map(Arc::new).collect()));
    let to = Point::new(w / 2.0, top + h / 2.0);
    g.xform = (kurbo::Affine::translate(to.to_vec2())
        * kurbo::Affine::scale(k)
        * kurbo::Affine::translate(-n.center().to_vec2()))
    .as_coeffs();
    g.name = "Diagram".into();
    out.push(Arc::new(g));
}

fn tree(d: &mut Draw, top: f64, out: &mut Vec<Arc<Object>>) {
    let (names, joins) = boxes(d.c);
    let n = names.len();
    if n == 0 {
        return;
    }
    let mut above: Vec<Option<usize>> = vec![None; n];
    for (a, b, _) in &joins {
        // Who would end up above themself stays at the top.
        let mut up = Some(*a);
        let mut steps = 0;
        while let Some(u) = up.filter(|u| u != b && steps < n) {
            up = above[u];
            steps += 1;
        }
        if up.is_none() && above[*b].is_none() {
            above[*b] = Some(*a);
        }
    }
    let size = sizes(d, &names, false);
    let s = d.c.size;
    let (gx, gy) = (s * (0.6 + 4.0 * d.c.gap), s * (1.8 + 5.0 * d.c.gap));
    let kids = |i: usize| (0..n).filter(|k| above[*k] == Some(i)).collect::<Vec<_>>();
    let level = |i: usize| std::iter::successors(above[i], |u| above[*u]).count();
    let high = size.iter().map(|z| z.1).fold(0.0, f64::max);
    let mut x = vec![0.0; n];
    // Children first; each level keeps clear of what is there already.
    let mut free: Vec<f64> = vec![0.0; n + 1];
    fn put(
        i: usize,
        l: usize,
        kids: &dyn Fn(usize) -> Vec<usize>,
        size: &[(f64, f64)],
        gx: f64,
        free: &mut [f64],
        x: &mut [f64],
    ) {
        let c = kids(i);
        // The room under a box counts from the box itself.
        for k in &c {
            put(*k, l + 1, kids, size, gx, free, x);
        }
        let half = size[i].0 / 2.0;
        let want = match (c.first(), c.last()) {
            (Some(a), Some(b)) => (x[*a] + x[*b]) / 2.0,
            _ => free[l] + half,
        };
        let at = want.max(free[l] + half);
        // Moved to the right: everything below comes along.
        #[allow(clippy::too_many_arguments)]
        fn along(
            v: &[usize],
            by: f64,
            kids: &dyn Fn(usize) -> Vec<usize>,
            x: &mut [f64],
            free: &mut [f64],
            l: usize,
            size: &[(f64, f64)],
            gx: f64,
        ) {
            for k in v {
                x[*k] += by;
                free[l] = free[l].max(x[*k] + size[*k].0 / 2.0 + gx);
                along(&kids(*k), by, kids, x, free, l + 1, size, gx);
            }
        }
        if at > want {
            along(&c, at - want, kids, x, free, l + 1, size, gx);
        }
        x[i] = at;
        free[l] = at + half + gx;
        // A box without children keeps the room below it free only where others would cross its line.
    }
    for i in (0..n).filter(|i| above[*i].is_none()) {
        put(i, 0, &kids, &size, gx, &mut free, &mut x);
    }
    let at = |i: usize| Point::new(x[i], high / 2.0 + level(i) as f64 * (high + gy));
    let mut v = Vec::new();
    let (line, pen) = (Paint::Flat(d.faint(0.5)), d.pen(1.5));
    for (i, a) in above.iter().enumerate() {
        let Some(a) = a else { continue };
        let (p, q) = (at(*a), at(i));
        let (p, q) = (
            Point::new(p.x, p.y + size[*a].1 / 2.0),
            Point::new(q.x, q.y - size[i].1 / 2.0),
        );
        let mid = at(i).y - high / 2.0 - gy / 2.0;
        let mut l = BezPath::new();
        l.move_to(p);
        if (p.x - q.x).abs() > 1e-6 {
            l.line_to((p.x, mid));
            l.line_to((q.x, mid));
        }
        l.line_to(q);
        v.push(d.path(&l, Look::stroke(line.clone(), pen.clone())));
    }
    let mut all = Rect::from_center_size(at(0), size[0]);
    for (i, name) in names.iter().enumerate() {
        all = all.union(Rect::from_center_size(at(i), size[i]));
        v.push(block(d, name, at(i), size[i], level(i), false, 0.0));
    }
    fit(d, top, all.inflate(d.u, d.u), v, out);
}

fn flow(d: &mut Draw, top: f64, out: &mut Vec<Arc<Object>>) {
    let (names, joins) = boxes(d.c);
    let n = names.len();
    if n == 0 {
        return;
    }
    // Arrows that lead back to something on the way are drawn around; the others go down.
    let next = |i: usize| {
        joins
            .iter()
            .enumerate()
            .filter(move |j| j.1.0 == i)
            .map(|j| (j.0, j.1.1))
    };
    let mut back = vec![false; joins.len()];
    let mut state = vec![0u8; n];
    for root in 0..n {
        let mut stack = vec![(root, 0usize)];
        if state[root] != 0 {
            continue;
        }
        state[root] = 1;
        while let Some((i, k)) = stack.pop() {
            match next(i).nth(k) {
                Some((e, to)) => {
                    stack.push((i, k + 1));
                    match state[to] {
                        1 => back[e] = true,
                        0 => {
                            state[to] = 1;
                            stack.push((to, 0));
                        }
                        _ => {}
                    }
                }
                None => state[i] = 2,
            }
        }
    }
    let mut level = vec![0usize; n];
    for _ in 0..n {
        let mut still = true;
        for (e, (a, b, _)) in joins.iter().enumerate() {
            if !back[e] && level[*b] < level[*a] + 1 {
                level[*b] = level[*a] + 1;
                still = false;
            }
        }
        if still {
            break;
        }
    }
    let mut size = sizes(d, &names, true);
    let s = d.c.size;
    // Long arrows pass the levels between on places of their own.
    let mut ways: Vec<Vec<usize>> = Vec::new();
    let mut at_level = level.clone();
    for (e, (a, b, _)) in joins.iter().enumerate() {
        let mut way = vec![*a];
        if !back[e] {
            for l in level[*a] + 1..level[*b] {
                at_level.push(l);
                size.push((s, 0.0));
                way.push(size.len() - 1);
            }
        }
        way.push(*b);
        ways.push(way);
    }
    let levels = at_level.iter().max().map_or(0, |l| l + 1);
    let mut rows: Vec<Vec<usize>> = (0..levels)
        .map(|l| (0..size.len()).filter(|i| at_level[*i] == l).collect())
        .collect();
    let (gx, gy) = (s * (1.0 + 4.0 * d.c.gap), s * (2.8 + 5.0 * d.c.gap));
    let mut x = vec![0.0; size.len()];
    let line = |row: &[usize], x: &mut [f64], want: &dyn Fn(usize) -> f64| {
        // Side by side at the places they want, pushed apart from both sides, then in between.
        let mut left = Vec::new();
        let mut free = f64::MIN;
        for i in row {
            let at = want(*i).max(free + size[*i].0 / 2.0);
            free = at + size[*i].0 / 2.0 + gx;
            left.push(at);
        }
        let mut free = f64::MAX;
        for (k, i) in row.iter().enumerate().rev() {
            let at = want(*i).min(free - size[*i].0 / 2.0);
            free = at - size[*i].0 / 2.0 - gx;
            x[*i] = (left[k] + at) / 2.0;
        }
    };
    for r in &rows {
        line(r, &mut x, &|_| 0.0);
    }
    let links: Vec<(usize, usize)> = ways
        .iter()
        .enumerate()
        .filter(|w| !back[w.0])
        .flat_map(|(_, w)| w.windows(2).map(|p| (p[0], p[1])).collect::<Vec<_>>())
        .collect();
    for round in 0..12 {
        let down = round % 2 == 0;
        let order: Vec<usize> = if down {
            (0..levels).collect()
        } else {
            (0..levels).rev().collect()
        };
        for l in order {
            let was = x.clone();
            let want = |i: usize| {
                let v: Vec<f64> = links
                    .iter()
                    .filter_map(|(a, b)| match down {
                        true if *b == i => Some(was[*a]),
                        false if *a == i => Some(was[*b]),
                        _ => None,
                    })
                    .collect();
                if v.is_empty() {
                    was[i]
                } else {
                    v.iter().sum::<f64>() / v.len() as f64
                }
            };
            // The last rounds only move, so that lines do not cross again.
            if round < 8 {
                rows[l].sort_by(|a, b| want(*a).total_cmp(&want(*b)));
            }
            line(&rows[l], &mut x, &want);
        }
    }
    let mut y = vec![0.0; levels];
    let mut free = 0.0;
    for (l, row) in rows.iter().enumerate() {
        let h = row.iter().map(|i| size[*i].1).fold(0.0, f64::max);
        y[l] = free + h / 2.0;
        free += h + gy;
    }
    let at = |i: usize| Point::new(x[i], y[at_level[i]]);
    let mut all = (0..size.len())
        .map(|i| Rect::from_center_size(at(i), size[i]))
        .reduce(|a, b| a.union(b))
        .unwrap_or_default();
    let mut v = Vec::new();
    let mut words = Vec::new();
    let mut pen = d.pen(1.5);
    pen.end = Some(Tip {
        shape: TipShape::Arrow,
        size: 1.0,
    });
    let paint = Paint::Flat(d.faint(0.6));
    for (e, w) in ways.iter().enumerate() {
        let (a, b) = (w[0], w[w.len() - 1]);
        let mut p = BezPath::new();
        let label = if back[e] {
            // Out on the right, past everything, and in again on the right.
            let far = all.x1 + s * 1.2;
            let (from, to) = (at(a), at(b));
            let (sx, ex) = (from.x + size[a].0 / 2.0, to.x + size[b].0 / 2.0 + 2.0 * d.u);
            let dy = if a == b { s * 0.7 } else { 0.0 };
            p.move_to((sx, from.y + dy));
            p.line_to((far, from.y + dy));
            p.line_to((far, to.y - dy));
            p.line_to((ex, to.y - dy));
            all.x1 = far;
            (far + s * 0.4, (from.y + to.y) / 2.0, 0.0)
        } else {
            let (from, to) = (at(a), at(b));
            let start = Point::new(from.x, from.y + size[a].1 / 2.0);
            let end = Point::new(to.x, to.y - size[b].1 / 2.0 - 2.0 * d.u);
            p.move_to(start);
            let mut now = start;
            for q in w[1..].iter().map(|i| if *i == b { end } else { at(*i) }) {
                if (q.x - now.x).abs() < 0.5 * d.u {
                    p.line_to((now.x, q.y));
                    now = Point::new(now.x, q.y);
                } else {
                    let mid = (now.y + q.y) / 2.0;
                    p.curve_to((now.x, mid), (q.x, mid), (q.x, q.y));
                    now = q;
                }
            }
            let k = at(w[1]);
            // On the outer side of the bend.
            let left = k.x < start.x - 0.5 * d.u;
            let side = if left { -0.8 } else { 0.8 };
            (start.x + s * side, start.y + s * 0.9, if left { 1.0 } else { 0.0 })
        };
        v.push(d.path(&p, Look::stroke(paint.clone(), pen.clone())));
        let t = &joins[e].2;
        if !t.is_empty() {
            let o = d.text_as(t, label.0, label.1, label.2, d.c.ink, s * 0.85, 400);
            let r = crate::geometry::bounds(&o, kurbo::Affine::IDENTITY).unwrap_or_default();
            all = if all.width() > 0.0 { all.union(r) } else { r };
            words.push(o);
        }
    }
    for (i, name) in names.iter().enumerate() {
        let ends = !joins.iter().any(|j| j.0 == i) || !joins.iter().any(|j| j.1 == i);
        let ask = name.0.ends_with('?');
        v.push(block(
            d,
            name,
            at(i),
            size[i],
            if ask { 1 } else { 0 },
            ask,
            if ends { 1.0 } else { 0.0 },
        ));
    }
    v.extend(words);
    fit(d, top, all.inflate(d.u * 2.0, d.u * 2.0), v, out);
}

/// Something to start from, with the size and colours to be set by whoever asks.
pub fn sample(kind: ChartKind) -> &'static str {
    match kind {
        ChartKind::Pie | ChartKind::Donut => "Part\tShare\nRent\t42\nFood\t23\nTravel\t14\nBooks\t8",
        ChartKind::Scatter => "Height\tWidth\n1.2\t3.4\n2.1\t2.9\n2.8\t4.6\n3.9\t5.2\n4.4\t4.1\n5.6\t6.8",
        ChartKind::Flow => {
            "from\tto\twords\nOrder comes in\tIn stock?\nIn stock?\tPack it\tyes\nIn stock?\tOrder more\tno\nOrder more\tIn stock?\nPack it\tSend it"
        }
        ChartKind::Tree => {
            "name\tabove\twords\nAda\t\tDirector\nBen\tAda\tWorkshop\nCleo\tAda\tShop\nDan\tBen\tWood\nEve\tBen\tMetal"
        }
        _ => "Quarter\tNorth\tSouth\nQ1\t24\t18\nQ2\t31\t22\nQ3\t28\t35\nQ4\t42\t30",
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::geometry::bounds;
    use kurbo::Affine;

    pub fn chart(kind: ChartKind, table: &str) -> Chart {
        Chart {
            kind,
            table: table.into(),
            w: 400.0,
            h: 300.0,
            colors: vec![[0.1, 0.4, 0.9, 1.0], [0.9, 0.4, 0.1, 1.0]],
            ink: [0.0, 0.0, 0.0, 1.0],
            font: String::new(),
            size: 12.0,
            title: String::new(),
            legend: true,
            values: false,
            grid: true,
            gap: 0.3,
            low: None,
            high: None,
        }
    }
    fn named<'a>(v: &'a [Arc<Object>], n: &str) -> &'a [Arc<Object>] {
        v.iter().find(|o| o.name == n).unwrap().children()
    }

    #[test]
    fn numbers_are_read_as_written() {
        let c = |s| number(s, false);
        assert_eq!(
            [c("1,234.5"), c("12%"), c("-3"), c("$1 000")],
            [Some(1234.5), Some(12.0), Some(-3.0), Some(1000.0)]
        );
        assert_eq!([c("1,5"), c("n/a"), c(""), c("inf")], [None; 4]);
        let (t, comma) = table("A;B\n\"x;\"\"y\"\"\";1,5\n");
        assert!(comma && t.head == ["A", "B"] && t.rows == [["x;\"y\"", "1,5"]]);
        assert_eq!(number("1.234,5", true), Some(1234.5));
        assert!(table("a,1\nb,2").0.head.is_empty());
        let j = from_json(r#"[{"n":3,"name":"a"},{"name":"b","n":4.5,"m":1}]"#).unwrap();
        assert_eq!(j, "name\tn\tm\na\t3\t\nb\t4.5\t1");
        assert!(from_json("{\"a\":{}}").is_err() && from_json("[").is_err());
        assert_eq!(
            [text(1234567.25), text(-0.1 - 0.2), text(0.0)],
            ["1,234,567.25", "\u{2212}0.3", "0"]
        );
        assert_eq!(ticks(0.0, 42.0, 5.0), (0.0, 50.0, 10.0));
    }

    /// Bars are as long as their numbers say, down to the last digit.
    #[test]
    fn lengths_are_true() {
        for kind in [ChartKind::Bars, ChartKind::Across, ChartKind::Stacked] {
            let c = chart(kind, "x,one,two\na,10,5\nb,-20,2.5\nc,,7");
            let v = objects(&c);
            let size = |s: &str, i: usize| {
                let r = bounds(&named(&v, s)[i], Affine::IDENTITY).unwrap();
                if kind == ChartKind::Across {
                    r.width()
                } else {
                    r.height()
                }
            };
            assert_eq!((named(&v, "one").len(), named(&v, "two").len()), (2, 3));
            assert!((size("one", 1) / size("two", 1) - 8.0).abs() < 1e-9);
            if kind != ChartKind::Stacked {
                assert!((size("one", 0) / size("two", 0) - 2.0).abs() < 1e-9);
            }
            let all = v
                .iter()
                .filter_map(|o| bounds(o, Affine::IDENTITY))
                .reduce(|a, b| a.union(b))
                .unwrap();
            assert!(
                all.x0 >= -1.0 && all.y0 >= -1.0 && all.x1 <= 401.0 && all.y1 <= 301.0,
                "{all:?}"
            );
        }
        let v = objects(&chart(ChartKind::Donut, "a,1\nb,3\nc,-2"));
        let area = |o: &Object| kurbo::Shape::area(&crate::geometry::path(o).unwrap()).abs();
        let p = named(&v, "Parts");
        // The slits between parts are equally wide, not equally large.
        assert!(p.len() == 2 && (area(&p[1]) / area(&p[0]) - 3.0).abs() < 0.12);
        // Two rows of 1 and 3 are twice as much as two of 1 and 1.
        let v = objects(&chart(ChartKind::Area, "x,one,two\na,1,1\nb,3,1"));
        let size = |s: &str| area(&named(&v, s)[0]);
        assert!(size("two") > 1.0 && (size("one") / size("two") - 2.0).abs() < 1e-9);
        // A gap in the numbers is a gap in the line.
        let v = objects(&chart(ChartKind::Lines, "a,1\nb,3\nc,\nd,4\ne,5"));
        let lines = named(&v, "Series 1").iter().filter(|o| o.looks[0].pen().is_some());
        let lines: Vec<_> = lines.collect();
        assert!(lines.iter().all(|o| bounds(o, Affine::IDENTITY).unwrap().area() > 1.0));
        let lines = lines.iter();
        assert_eq!(lines.count(), 2);
        assert_eq!(problems(&chart(ChartKind::Bars, "a,1\nb,x")).len(), 1);
    }

    #[test]
    fn boxes_never_lie_on_each_other() {
        let tree =
            "Ada,\nBen,Ada\nCleo,Ada\nDan,Ben\nEve,Ben\nFay,Ben\nGus,Cleo\nHal,Gus\nIda,Gus\nLoop,Loop\nX,Y\nY,X";
        let flow = "Start,Is it on?\nIs it on?,Turn it on,no\nTurn it on,Is it on?\nIs it on?,Work,yes\nStart,Work\nWork,End\nOther,End\nSelf,Self";
        for (kind, t, n) in [(ChartKind::Tree, tree, 12), (ChartKind::Flow, flow, 7)] {
            let v = objects(&chart(kind, t));
            let r: Vec<Rect> = v[0]
                .children()
                .iter()
                .filter(|o| !o.children().is_empty())
                .map(|o| bounds(o, Affine::IDENTITY).unwrap())
                .collect();
            assert_eq!(r.len(), n);
            for (i, a) in r.iter().enumerate() {
                for b in &r[i + 1..] {
                    assert!(!a.inflate(-0.01, -0.01).overlaps(*b), "{kind:?} {a:?} {b:?}");
                }
            }
            let all = bounds(&v[0], Affine::IDENTITY).unwrap();
            assert!(all.width() <= 401.0 && all.height() <= 301.0);
        }
        for k in [ChartKind::Tree, ChartKind::Flow, ChartKind::Pie, ChartKind::Lines] {
            assert!(objects(&chart(k, "")).len() <= 1);
        }
    }
}
