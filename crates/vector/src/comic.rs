//! Parts of comic pages that stay editable: panels, speech bubbles, speed and focus lines, screentones.

use crate::{Align, Paint, Part, Stroke, TextSpec, outline, part, text};
use kurbo::{Affine, BezPath, Ellipse, Point, RoundedRect, Shape as _, Vec2};
use serde::{Deserialize, Serialize};
use std::f64::consts::{PI, TAU};
use yarumi_document::layer::Source;
use yarumi_document::{Depth, Rect, Rgba, TileMap};

pub const PANELS: &str = "panels";
pub const BUBBLE: &str = "bubble";
pub const LINES: &str = "lines";
pub const TONE: &str = "tone";

const INK: Rgba = [0.0, 0.0, 0.0, 1.0];
const PAPER: Rgba = [1.0; 4];

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Panels {
    /// Convex outlines in page coordinates.
    pub panels: Vec<Vec<[f64; 2]>>,
    pub border: f32,
    pub color: Rgba,
    /// Covers the page around the panels, so drawings end at the borders.
    pub paper: Option<Rgba>,
    pub page: (f64, f64),
}

pub const LAYOUTS: [&str; 6] = [
    "One panel",
    "Two rows",
    "Three rows",
    "Four panels",
    "Six panels",
    "Wide, two, wide",
];

impl Panels {
    /// A ready arrangement with `margin` around the page and `gap` between panels.
    pub fn layout(kind: usize, page: (f64, f64), margin: f64, gap: f64) -> Self {
        let rows: &[usize] = match kind {
            0 => &[1],
            1 => &[1, 1],
            2 => &[1, 1, 1],
            3 => &[2, 2],
            4 => &[2, 2, 2],
            _ => &[1, 2, 1],
        };
        let (w, h) = ((page.0 - 2.0 * margin).max(1.0), (page.1 - 2.0 * margin).max(1.0));
        let rh = (h - gap * (rows.len() - 1) as f64) / rows.len() as f64;
        let mut panels = Vec::new();
        for (r, n) in rows.iter().enumerate() {
            let cw = (w - gap * (*n - 1) as f64) / *n as f64;
            for c in 0..*n {
                let (x, y) = (margin + c as f64 * (cw + gap), margin + r as f64 * (rh + gap));
                panels.push(vec![[x, y], [x + cw, y], [x + cw, y + rh], [x, y + rh]]);
            }
        }
        Self {
            panels,
            border: (page.0 as f32 / 250.0).clamp(1.0, 20.0),
            color: INK,
            paper: Some(PAPER),
            page,
        }
    }
    /// Cut every panel the line from `a` to `b` runs through, leaving a gap. Returns whether one was cut.
    pub fn cut(&mut self, a: [f64; 2], b: [f64; 2], gap: f64) -> bool {
        let d = [b[0] - a[0], b[1] - a[1]];
        let len = d[0].hypot(d[1]);
        if len < 1.0 {
            return false;
        }
        let n = [-d[1] / len, d[0] / len];
        let side = |p: &[f64; 2]| (p[0] - a[0]) * n[0] + (p[1] - a[1]) * n[1];
        let mut out = Vec::new();
        let mut cut = false;
        for p in &self.panels {
            // The middle of the panel's part of the line has to lie between the two ends.
            let hits: Vec<f64> = (0..p.len())
                .filter_map(|i| {
                    let (q, r) = (p[i], p[(i + 1) % p.len()]);
                    let (s, t) = (side(&q), side(&r));
                    ((s < 0.0) != (t < 0.0)).then(|| {
                        let k = s / (s - t);
                        let at = [q[0] + (r[0] - q[0]) * k, q[1] + (r[1] - q[1]) * k];
                        ((at[0] - a[0]) * d[0] + (at[1] - a[1]) * d[1]) / len
                    })
                })
                .collect();
            let through = matches!(hits[..], [x, y] if (0.0..=len).contains(&((x + y) / 2.0)));
            let halves = [1.0, -1.0].map(|s| clip(p, |q| side(q) * s - gap / 2.0));
            if through && halves.iter().all(|h| area(h) > 16.0) {
                cut = true;
                out.extend(halves);
            } else {
                out.push(p.clone());
            }
        }
        self.panels = out;
        cut
    }
    pub fn at(&self, x: f64, y: f64) -> Option<usize> {
        self.panels.iter().position(|p| {
            let turn = |i: usize| {
                let (q, r) = (p[i], p[(i + 1) % p.len()]);
                (r[0] - q[0]) * (y - q[1]) - (r[1] - q[1]) * (x - q[0])
            };
            p.len() > 2 && ((0..p.len()).all(|i| turn(i) >= 0.0) || (0..p.len()).all(|i| turn(i) <= 0.0))
        })
    }
    fn path(&self) -> BezPath {
        self.panels.iter().fold(BezPath::new(), |mut b, p| {
            polygon(&mut b, p);
            b
        })
    }
}
fn polygon(b: &mut BezPath, p: &[[f64; 2]]) {
    for (i, q) in p.iter().enumerate() {
        if i == 0 {
            b.move_to((q[0], q[1]))
        } else {
            b.line_to((q[0], q[1]))
        }
    }
    if !p.is_empty() {
        b.close_path();
    }
}
fn area(p: &[[f64; 2]]) -> f64 {
    let n = p.len();
    ((0..n)
        .map(|i| p[i][0] * p[(i + 1) % n][1] - p[(i + 1) % n][0] * p[i][1])
        .sum::<f64>()
        / 2.0)
        .abs()
}
/// The part of a convex outline where `inside` is not negative.
fn clip(p: &[[f64; 2]], inside: impl Fn(&[f64; 2]) -> f64) -> Vec<[f64; 2]> {
    let mut out = Vec::new();
    for i in 0..p.len() {
        let (a, b) = (p[i], p[(i + 1) % p.len()]);
        let (s, t) = (inside(&a), inside(&b));
        if s >= 0.0 {
            out.push(a);
        }
        if (s < 0.0) != (t < 0.0) {
            let k = s / (s - t);
            out.push([a[0] + (b[0] - a[0]) * k, a[1] + (b[1] - a[1]) * k]);
        }
    }
    out
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum Balloon {
    Speech,
    Box,
    Thought,
    Shout,
    Whisper,
}
impl Balloon {
    pub const ALL: [(Balloon, &'static str); 5] = [
        (Balloon::Speech, "Speech"),
        (Balloon::Box, "Narration box"),
        (Balloon::Thought, "Thought"),
        (Balloon::Shout, "Shout"),
        (Balloon::Whisper, "Whisper"),
    ];
}

/// The middle lies at the layer's origin.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Bubble {
    pub shape: Balloon,
    pub w: f64,
    pub h: f64,
    /// Where the tail points, from the middle.
    pub tail: Option<[f64; 2]>,
    /// Width of the tail where it leaves the bubble.
    pub tail_width: f64,
    pub text: TextSpec,
    pub fill: Rgba,
    pub line: f32,
    pub color: Rgba,
}
impl Bubble {
    pub fn new(shape: Balloon, w: f64, h: f64, size: f32) -> Self {
        Self {
            shape,
            w,
            h,
            tail: (shape != Balloon::Box).then_some([w * 0.15, h * 0.95]),
            tail_width: (w.min(h) * 0.22).max(4.0),
            text: TextSpec {
                text: "Text".into(),
                size,
                align: Align::Center,
                ..Default::default()
            },
            fill: PAPER,
            line: (size / 12.0).clamp(1.0, 20.0),
            color: INK,
        }
    }
    fn body(&self) -> BezPath {
        let (rx, ry) = ((self.w / 2.0).max(1.0), (self.h / 2.0).max(1.0));
        match self.shape {
            Balloon::Box => RoundedRect::new(-rx, -ry, rx, ry, 0.0).to_path(0.05),
            Balloon::Speech | Balloon::Whisper => {
                // Fuller than an ellipse, so more text fits.
                let k = 0.68;
                let mut b = BezPath::new();
                b.move_to((rx, 0.0));
                b.curve_to((rx, ry * k), (rx * k, ry), (0.0, ry));
                b.curve_to((-rx * k, ry), (-rx, ry * k), (-rx, 0.0));
                b.curve_to((-rx, -ry * k), (-rx * k, -ry), (0.0, -ry));
                b.curve_to((rx * k, -ry), (rx, -ry * k), (rx, 0.0));
                b.close_path();
                b
            }
            Balloon::Thought => {
                let n = ((rx + ry) / (rx.min(ry) * 0.38).max(4.0) * 1.6)
                    .round()
                    .clamp(7.0, 40.0) as usize;
                let at = |i: usize, k: f64| {
                    let (s, c) = (i as f64 * TAU / n as f64).sin_cos();
                    Point::new(c * rx * k, s * ry * k)
                };
                let mut b = BezPath::new();
                b.move_to(at(0, 0.88));
                for i in 0..n {
                    let (p, q) = (at(i, 0.88), at(i + 1, 0.88));
                    let out = (p.midpoint(q).to_vec2()).normalize() * p.distance(q) * 0.62;
                    b.curve_to(p + out, q + out, q);
                }
                b.close_path();
                b
            }
            Balloon::Shout => {
                let n = 22;
                let mut b = BezPath::new();
                for i in 0..n * 2 {
                    let (s, c) = (i as f64 * PI / n as f64).sin_cos();
                    let long = 0.98 + 0.16 * (noise(i as u32, 3) - 0.5);
                    let k = if i % 2 == 0 { long } else { 0.76 };
                    let p = Point::new(c * rx * k, s * ry * k);
                    if i == 0 { b.move_to(p) } else { b.line_to(p) }
                }
                b.close_path();
                b
            }
        }
    }
    fn tail(&self) -> Option<BezPath> {
        let t = self.tail?;
        let to = Vec2::new(t[0], t[1]);
        let len = to.hypot();
        if len < 1.0 || self.shape == Balloon::Box && to.x.abs() < self.w / 2.0 && to.y.abs() < self.h / 2.0 {
            return None;
        }
        let dir = to / len;
        if self.shape == Balloon::Thought {
            // Shrinking bubbles towards the thinker.
            let (rx, ry) = (self.w / 2.0, self.h / 2.0);
            let edge = 1.0 / (dir.x / rx).hypot(dir.y / ry);
            let mut b = BezPath::new();
            for (k, r) in [(0.25, 0.5), (0.6, 0.34), (0.95, 0.2)] {
                let c = dir * (edge + (len - edge) * k);
                let r = self.tail_width * r;
                b.extend(Ellipse::new(c.to_point(), (r * 1.15, r), 0.0).to_path(0.05));
            }
            return (len > edge).then_some(b);
        }
        let side = Vec2::new(-dir.y, dir.x) * self.tail_width / 2.0;
        // Starts well inside, so nothing shows of its root, and bends a little.
        let root = dir * (self.w.min(self.h) * 0.2);
        let bend = side * 0.7;
        let tip = to.to_point();
        let mut b = BezPath::new();
        b.move_to((root + side).to_point());
        b.quad_to((root + (to - root) * 0.55 + side * 0.6 + bend).to_point(), tip);
        b.quad_to(
            (root + (to - root) * 0.55 - side * 0.6 + bend).to_point(),
            (root - side).to_point(),
        );
        b.close_path();
        Some(b)
    }
    /// The text as it lies in the bubble.
    fn words(&self) -> BezPath {
        let k = if self.shape == Balloon::Box { 0.9 } else { 0.74 };
        let p = text::outlines(&TextSpec {
            width: Some((self.w * k) as f32),
            ..self.text.clone()
        })
        .path;
        let c = p.bounding_box().center();
        if p.elements().is_empty() {
            p
        } else {
            Affine::translate(-c.to_vec2()) * p
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Lines {
    /// Towards a middle, otherwise side by side.
    pub focus: bool,
    pub size: (f64, f64),
    pub center: [f64; 2],
    /// The free area around the middle.
    pub free: (f64, f64),
    /// Of lines side by side, in degrees.
    pub angle: f64,
    pub count: u32,
    pub width: f64,
    /// 0 even, 1 wild.
    pub wild: f64,
    pub seed: u32,
    pub color: Rgba,
}
impl Lines {
    pub fn new(focus: bool, w: f64, h: f64) -> Self {
        Self {
            focus,
            size: (w, h),
            center: [w / 2.0, h / 2.0],
            free: (w * 0.28, h * 0.28),
            angle: 0.0,
            count: if focus { 160 } else { 70 },
            width: w.max(h) / 220.0,
            wild: 0.6,
            seed: 1,
            color: INK,
        }
    }
    fn path(&self) -> BezPath {
        let mut b = BezPath::new();
        let n = self.count.clamp(1, 2000);
        let far = self.size.0.hypot(self.size.1);
        let c = Vec2::new(self.center[0], self.center[1]);
        let r = |i: u32, k: u32| noise(i.wrapping_mul(7).wrapping_add(k), self.seed);
        for i in 0..n {
            let w = self.width.max(0.1) * (1.0 + self.wild * (r(i, 1) * 2.0 - 1.0)).max(0.1);
            let (tip, end, side);
            if self.focus {
                let a = (i as f64 + self.wild * (r(i, 2) - 0.5) * 2.0) * TAU / n as f64;
                let d = Vec2::new(a.cos(), a.sin());
                let free = 1.0 / (d.x / self.free.0.max(1.0)).hypot(d.y / self.free.1.max(1.0));
                tip = c + d * free * (1.0 + self.wild * r(i, 3) * 0.6);
                end = c + d * far;
                side = Vec2::new(-d.y, d.x) * w * 2.0;
            } else {
                let d = Vec2::from_angle(self.angle.to_radians());
                let s = Vec2::new(-d.y, d.x);
                let across = ((i as f64 + 0.5 + self.wild * (r(i, 2) - 0.5)) / n as f64 - 0.5) * far;
                let middle = Vec2::new(self.size.0, self.size.1) / 2.0 + s * across;
                let len = far * (1.0 - self.wild * r(i, 3) * 0.7);
                tip = middle + d * (len - far / 2.0);
                end = middle - d * far / 2.0;
                side = s * w / 2.0;
            }
            b.move_to(tip.to_point());
            b.line_to((end + side).to_point());
            b.line_to((end - side).to_point());
            b.close_path();
        }
        b
    }
}
fn noise(i: u32, seed: u32) -> f64 {
    let mut h = i.wrapping_mul(0x9E37_79B1) ^ seed.wrapping_mul(0x85EB_CA77);
    h = (h ^ (h >> 15)).wrapping_mul(0x2C1B_3C6D);
    h = (h ^ (h >> 12)).wrapping_mul(0x297A_2D39);
    (h ^ (h >> 15)) as f64 / u32::MAX as f64
}

pub const TONES: [&str; 4] = ["Dots", "Lines", "Crossed lines", "Sand"];

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Tone {
    /// One of [`TONES`].
    pub pattern: u8,
    /// Distance between rows in pixels.
    pub cell: f64,
    pub angle: f64,
    /// Share of the area that is inked, 0 to 1.
    pub density: f64,
    /// Fades to this share from the first point to the second.
    pub fade: Option<(f64, [f64; 2], [f64; 2])>,
    pub color: Rgba,
}
impl Tone {
    pub fn cover(&self, x: f64, y: f64) -> f32 {
        let mut d = self.density;
        if let Some((to, a, b)) = self.fade {
            let v = [b[0] - a[0], b[1] - a[1]];
            let t = ((x - a[0]) * v[0] + (y - a[1]) * v[1]) / (v[0] * v[0] + v[1] * v[1]).max(1e-9);
            d += (to - d) * t.clamp(0.0, 1.0);
        }
        let d = d.clamp(0.0, 1.0);
        if d <= 0.0 || d >= 1.0 {
            return d as f32;
        }
        let cell = self.cell.max(1.0);
        let (s, c) = self.angle.to_radians().sin_cos();
        let (u, v) = ((x * c + y * s) / cell, (y * c - x * s) / cell);
        let soft = |inside: f64| (inside * cell + 0.5).clamp(0.0, 1.0);
        let line = |t: f64, share: f64| soft(share / 2.0 - ((t.rem_euclid(1.0)) - 0.5).abs());
        (match self.pattern {
            0 => {
                // Past the half, white holes shrink instead of dots growing, like in print.
                let hole = d > 0.5;
                let shift = if hole { 0.5 } else { 0.0 };
                let (a, b) = ((u + shift).rem_euclid(1.0) - 0.5, (v + shift).rem_euclid(1.0) - 0.5);
                let share = if hole { 1.0 - d } else { d };
                let k = soft((share / PI).sqrt() - a.hypot(b));
                if hole { 1.0 - k } else { k }
            }
            1 => line(v, d),
            2 => {
                let each = 1.0 - (1.0 - d).sqrt();
                1.0 - (1.0 - line(u, each)) * (1.0 - line(v, each))
            }
            _ => f64::from(
                noise(
                    (x / (cell / 4.0).max(1.0)) as i32 as u32,
                    (y / (cell / 4.0).max(1.0)) as i32 as u32 + 1,
                ) < d,
            ),
        }) as f32
    }
}

fn read<T: serde::de::DeserializeOwned>(s: &Source) -> Result<T, String> {
    serde_json::from_value(s.spec.clone()).map_err(|e| e.to_string())
}

/// `None` for kinds that belong to others.
pub(crate) fn render(source: &Source, area: Rect, depth: Depth) -> Option<Result<TileMap, String>> {
    let m = &source.xform;
    let mut parts: Vec<Part> = Vec::new();
    let r = (|| -> Result<Option<TileMap>, String> {
        match source.kind.as_str() {
            PANELS => {
                let s: Panels = read(source)?;
                let p = s.path();
                if let Some(c) = s.paper {
                    let mut around = kurbo::Rect::new(0.0, 0.0, s.page.0, s.page.1).to_path(0.1);
                    around.extend(p.iter());
                    parts.extend(part(&around, m, Paint::Solid(c), area, false));
                }
                if s.border > 0.0 {
                    let line = Stroke {
                        width: s.border,
                        color: s.color,
                        dash: Vec::new(),
                        round: false,
                    };
                    parts.extend(part(&outline(&p, &line), m, Paint::Solid(s.color), area, true));
                }
            }
            BUBBLE => {
                let s: Bubble = read(source)?;
                let shapes: Vec<BezPath> = [Some(s.body()), s.tail()].into_iter().flatten().collect();
                // Lines first, twice as wide; the fill covers their inner half and the seam to the tail.
                if s.line > 0.0 {
                    let line = Stroke {
                        width: s.line * 2.0,
                        color: s.color,
                        dash: if s.shape == Balloon::Whisper {
                            vec![s.line * 4.0, s.line * 3.0]
                        } else {
                            Vec::new()
                        },
                        round: s.shape == Balloon::Thought,
                    };
                    for p in &shapes {
                        parts.extend(part(&outline(p, &line), m, Paint::Solid(s.color), area, true));
                    }
                }
                for p in &shapes {
                    parts.extend(part(p, m, Paint::Solid(s.fill), area, true));
                }
                let t = s.words();
                if let Some(l) = &s.text.stroke {
                    parts.extend(part(&outline(&t, l), m, Paint::Solid(l.color), area, true));
                }
                parts.extend(part(&t, m, s.text.fill.clone(), area, true));
            }
            LINES => {
                let s: Lines = read(source)?;
                parts.extend(part(&s.path(), m, Paint::Solid(s.color), area, true));
            }
            TONE => {
                let s: Tone = read(source)?;
                let inv = m.inverse().ok_or("This transform cannot be undone")?;
                return Ok(Some(TileMap::generate(depth, area, |x, y| {
                    let p = inv.apply(x as f64 + 0.5, y as f64 + 0.5);
                    let a = s.cover(p.0, p.1) * s.color[3];
                    if a > 0.0 {
                        [s.color[0], s.color[1], s.color[2], a]
                    } else {
                        [0.0; 4]
                    }
                })));
            }
            _ => return Ok(None),
        }
        Ok(Some(crate::draw(&parts, depth)))
    })();
    r.transpose()
}

pub(crate) fn recolor(source: &mut Source, one: &impl Fn(&mut Rgba)) {
    fn change<T: Serialize + serde::de::DeserializeOwned>(source: &mut Source, f: impl FnOnce(&mut T)) {
        if let Ok(mut s) = read::<T>(source) {
            f(&mut s);
            source.spec = serde_json::to_value(s).unwrap_or_default();
        }
    }
    match source.kind.as_str() {
        PANELS => change(source, |s: &mut Panels| {
            one(&mut s.color);
            s.paper.iter_mut().for_each(one);
        }),
        BUBBLE => change(source, |s: &mut Bubble| {
            one(&mut s.color);
            one(&mut s.fill);
            if let Paint::Solid(c) = &mut s.text.fill {
                one(c);
            }
            s.text.stroke.iter_mut().for_each(|s| one(&mut s.color));
        }),
        LINES => change(source, |s: &mut Lines| one(&mut s.color)),
        TONE => change(source, |s: &mut Tone| one(&mut s.color)),
        _ => {}
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use yarumi_document::transform::Mat3;

    fn show(kind: &str, spec: impl Serialize, at: (f64, f64)) -> yarumi_document::Raster {
        let s = Source {
            kind: kind.into(),
            spec: serde_json::to_value(spec).unwrap(),
            xform: Mat3::translate(at.0, at.1),
            stale: false,
            art: None,
            drawn: Default::default(),
        };
        let r = Rect::new(0, 0, 400, 300);
        crate::render(&s, r, Depth::U8).unwrap().to_raster(r)
    }

    #[test]
    fn panels_are_cut_where_the_line_goes() {
        let mut p = Panels::layout(3, (400.0, 300.0), 20.0, 10.0);
        assert_eq!(p.panels.len(), 4);
        assert!(p.cut([100.0, 10.0], [100.0, 140.0], 10.0), "only the first");
        assert_eq!(p.panels.len(), 5);
        assert!(!p.cut([0.0, 1.0], [400.0, 1.0], 10.0), "runs beside all of them");
        assert!(p.cut([10.0, 60.0], [390.0, 90.0], 10.0), "aslant through three");
        assert_eq!(p.panels.len(), 8);
        assert!(p.at(30.0, 30.0).is_some() && p.at(100.0, 40.0).is_none());
        let r = show(PANELS, &p, (0.0, 0.0));
        assert_eq!(r.clamped(5, 5), [1.0; 4], "paper around");
        assert_eq!(r.clamped(50, 40)[3], 0.0, "open inside");
        assert!(r.data.contains(&[0.0, 0.0, 0.0, 1.0]));
    }

    #[test]
    fn bubbles_have_one_outline_with_their_tail() {
        for (shape, name) in Balloon::ALL {
            let mut b = Bubble::new(shape, 200.0, 120.0, 20.0);
            b.text.text = "MMM".into();
            if shape != Balloon::Box {
                b.tail = Some([40.0, 130.0]);
            }
            let r = show(BUBBLE, &b, (200.0, 100.0));
            assert_eq!(r.clamped(200, 70), [1.0; 4], "{name}");
            // Where the tail leaves the body there is no line across.
            if matches!(shape, Balloon::Speech | Balloon::Shout) {
                assert!(r.clamped(218, 157)[0] > 0.9, "{name}: {:?}", r.clamped(218, 157));
            }
            let ink = r.data.iter().filter(|p| p[3] > 0.9 && p[0] < 0.1).count();
            assert!(ink > 300, "{name}: {ink}");
            assert_eq!(r.clamped(5, 5)[3], 0.0);
        }
    }

    #[test]
    fn tones_ink_as_much_as_they_say() {
        for (i, name) in TONES.iter().enumerate() {
            for density in [0.1, 0.3, 0.5, 0.8] {
                let t = Tone {
                    pattern: i as u8,
                    cell: 10.0,
                    angle: 45.0,
                    density,
                    fade: None,
                    color: INK,
                };
                let r = show(TONE, &t, (0.0, 0.0));
                let got = r.data.iter().map(|p| p[3] as f64).sum::<f64>() / r.data.len() as f64;
                assert!((got - density).abs() < 0.035, "{name} {density}: {got}");
            }
        }
        let t = Tone {
            pattern: 0,
            cell: 8.0,
            angle: 45.0,
            density: 0.6,
            fade: Some((0.0, [0.0, 0.0], [400.0, 0.0])),
            color: INK,
        };
        let r = show(TONE, &t, (0.0, 0.0));
        let part = |a: i32| {
            (0..300)
                .flat_map(|y| (a..a + 80).map(move |x| (x, y)))
                .map(|(x, y)| r.clamped(x, y)[3])
                .sum::<f32>()
        };
        assert!(part(0) > part(160) && part(160) > part(310));
    }

    #[test]
    fn focus_lines_leave_the_middle_free() {
        let l = Lines::new(true, 400.0, 300.0);
        let r = show(LINES, &l, (0.0, 0.0));
        assert!((130..270).all(|x| r.clamped(x, 150)[3] == 0.0));
        let rim: f32 = (0..400).map(|x| r.clamped(x, 2)[3]).sum();
        assert!(rim > 60.0, "{rim}");
        let s = show(LINES, Lines::new(false, 400.0, 300.0), (0.0, 0.0));
        let (left, right): (f32, f32) = (
            (0..300).map(|y| s.clamped(20, y)[3]).sum(),
            (0..300).map(|y| s.clamped(380, y)[3]).sum(),
        );
        assert!(left > right * 2.0, "they fade out: {left} {right}");
    }
}
