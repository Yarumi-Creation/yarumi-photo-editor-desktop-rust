//! Lines that are more than a band of one width: width profiles, flat pens, arrowheads and brushes.

use crate::geometry::{affine, contours, contours_path, path};
use crate::live::{chance, ends_of, through};
use crate::nodes::{segment, segments};
use kurbo::{Affine, BezPath, CubicBez, ParamCurve, ParamCurveArclen, ParamCurveDeriv, Point, Rect, Shape, Vec2};
use yarumi_document::art::{Brush, Cap, Contour, Kind, Laid, Look, Object, Paint, Pen, Place, Tip, TipShape};

/// A point of a line with the direction it is reached and left in, and how far along it is.
#[derive(Clone, Copy)]
struct Step {
    at: Point,
    come: Vec2,
    go: Vec2,
    far: f64,
}

/// A line as closely spaced points, for asking what lies at which length.
struct Rail {
    steps: Vec<Step>,
    closed: bool,
}
impl Rail {
    fn new(c: &Contour, tolerance: f64) -> Option<Self> {
        let mut steps: Vec<Step> = Vec::new();
        let mut far = 0.0;
        for i in 0..segments(c) {
            let s = segment(c, i);
            let bend = (s.p0.to_vec2() - s.p1.to_vec2() * 2.0 + s.p2.to_vec2())
                .hypot()
                .max((s.p1.to_vec2() - s.p2.to_vec2() * 2.0 + s.p3.to_vec2()).hypot());
            let straight = s.p1 == s.p0 && s.p2 == s.p3;
            let n = if straight {
                1
            } else {
                ((bend * 0.75 / tolerance).sqrt().ceil()).clamp(4.0, 400.0) as usize
            };
            let (a, b) = ends_of(&s);
            if a == Vec2::ZERO {
                continue;
            }
            match steps.last_mut() {
                Some(l) => l.go = a,
                None => steps.push(Step {
                    at: s.p0,
                    come: a,
                    go: a,
                    far,
                }),
            }
            for k in 1..=n {
                let t = k as f64 / n as f64;
                let at = s.eval(t);
                far += (at - steps[steps.len() - 1].at).hypot();
                let d = s.deriv().eval(t).to_vec2();
                let d = if k == n || d.hypot() < 1e-12 { b } else { d / d.hypot() };
                steps.push(Step {
                    at,
                    come: d,
                    go: d,
                    far,
                });
            }
        }
        if steps.len() < 2 || far <= 0.0 {
            return None;
        }
        if c.closed {
            let n = steps.len() - 1;
            steps[0].come = steps[n].come;
            steps[n].go = steps[0].go;
        }
        Some(Self {
            steps,
            closed: c.closed,
        })
    }
    fn len(&self) -> f64 {
        self.steps[self.steps.len() - 1].far
    }
    /// The place at a length; beyond the ends it goes straight on, and round on a closed line.
    fn at(&self, l: f64) -> Step {
        let l = if self.closed { l.rem_euclid(self.len()) } else { l };
        let i = self.steps.partition_point(|s| s.far < l).clamp(1, self.steps.len() - 1);
        let (a, b) = (self.steps[i - 1], self.steps[i]);
        let k = (l - a.far) / (b.far - a.far).max(1e-12);
        let d = a.go * (1.0 - k.clamp(0.0, 1.0)) + b.come * k.clamp(0.0, 1.0);
        let d = if d.hypot() > 1e-9 { d / d.hypot() } else { a.go };
        let at = if k > 1.0 {
            b.at + b.come * (l - b.far)
        } else if k < 0.0 {
            a.at + a.go * (l - a.far)
        } else {
            a.at.lerp(b.at, k)
        };
        Step {
            at,
            come: d,
            go: d,
            far: l,
        }
    }
    /// The part between two lengths.
    fn part(&self, a: f64, b: f64) -> Vec<Step> {
        let mut v = vec![self.at(a)];
        // The far end of a closed line is not its start here.
        let end = if b >= self.len() {
            self.steps[self.steps.len() - 1]
        } else {
            self.at(b)
        };
        v.extend(self.steps.iter().filter(|s| s.far > a + 1e-9 && s.far < b - 1e-9));
        v.push(end);
        v
    }
}

/// How much of the width a line has at a place from 0 to 1.
pub fn width_at(w: &[[f64; 2]], t: f64) -> f64 {
    let Some(i) = w.iter().position(|p| p[0] >= t) else {
        return w.last().map_or(1.0, |p| p[1]);
    };
    if i == 0 {
        return w[0][1];
    }
    let (a, b) = (w[i - 1], w[i]);
    let k = (t - a[0]) / (b[0] - a[0]).max(1e-12);
    // Smooth, with the slope at each point taken from its neighbours, and never beyond the two values.
    let slope = |p: [f64; 2], q: [f64; 2], r: [f64; 2]| {
        let (l, m) = (
            (q[1] - p[1]) / (q[0] - p[0]).max(1e-9),
            (r[1] - q[1]) / (r[0] - q[0]).max(1e-9),
        );
        if l * m <= 0.0 { 0.0 } else { 2.0 * l * m / (l + m) }
    };
    let d = b[0] - a[0];
    let sa = if i >= 2 {
        slope(w[i - 2], a, b)
    } else {
        (b[1] - a[1]) / d.max(1e-9)
    } * d;
    let sb = w.get(i + 1).map_or((b[1] - a[1]) / d.max(1e-9), |c| slope(a, b, *c)) * d;
    let (k2, k3) = (k * k, k * k * k);
    let v =
        (2.0 * k3 - 3.0 * k2 + 1.0) * a[1] + (k3 - 2.0 * k2 + k) * sa + (3.0 * k2 - 2.0 * k3) * b[1] + (k3 - k2) * sb;
    v.clamp(a[1].min(b[1]), a[1].max(b[1]))
}

/// From the middle of the pen to its rim in direction `n`.
fn rim(n: Vec2, half: f64, nib: Option<[f64; 2]>) -> Vec2 {
    let Some([angle, thin]) = nib else { return n * half };
    let thin = (1.0 - thin).clamp(0.01, 1.0);
    let (s, c) = angle.to_radians().sin_cos();
    let q = Vec2::new(n.x * c + n.y * s, n.y * c - n.x * s);
    // The point of the ellipse whose edge faces that way.
    let q = Vec2::new(q.x, q.y * thin * thin) / (q.x * q.x + q.y * q.y * thin * thin).sqrt().max(1e-12);
    Vec2::new(q.x * c - q.y * s, q.x * s + q.y * c) * half
}

/// The band along a line. Corners are round, as a pen that keeps its angle draws them.
fn band(v: &[Step], closed: bool, half: &dyn Fn(f64) -> f64, pen: &Pen, out: &mut BezPath) {
    let across = |d: Vec2| Vec2::new(d.y, -d.x);
    let edge = |s: &Step, d: Vec2| s.at + rim(across(d), half(s.far), pen.nib);
    // Around the outside of a turn, or through the middle on its inside.
    let turn = |s: &Step, a: Vec2, b: Vec2, side: &mut Vec<Point>| {
        let angle = a.cross(b).atan2(a.dot(b));
        side.push(edge(s, a));
        if angle > 1e-3 {
            let n = (angle / 0.2).ceil() as usize;
            for k in 1..n {
                let (sin, cos) = (angle * k as f64 / n as f64).sin_cos();
                side.push(edge(s, Vec2::new(a.x * cos - a.y * sin, a.x * sin + a.y * cos)));
            }
        } else if angle < -0.1 {
            side.push(s.at);
        }
        if angle.abs() > 1e-9 {
            side.push(edge(s, b));
        }
    };
    let round = |s: &Step, d: Vec2, side: &mut Vec<Point>| {
        // Half a turn in steps, so that the direction is never in doubt.
        for k in 1..16 {
            let (sin, cos) = (std::f64::consts::PI * k as f64 / 16.0).sin_cos();
            side.push(edge(s, Vec2::new(d.x * cos - d.y * sin, d.x * sin + d.y * cos)));
        }
    };
    let n = v.len();
    let (mut there, mut back) = (Vec::new(), Vec::new());
    for (i, s) in v.iter().enumerate() {
        let (first, last) = (i == 0, i + 1 == n);
        if closed && last {
            break;
        }
        let (a, b) = if closed || !(first || last) {
            (s.come, s.go)
        } else if first {
            (s.go, s.go)
        } else {
            (s.come, s.come)
        };
        turn(s, a, b, &mut there);
    }
    if !closed {
        let s = &v[n - 1];
        match pen.cap {
            Cap::Round => round(s, s.come, &mut there),
            Cap::Square => {
                let on = s.come * half(s.far);
                there.extend([edge(s, s.come) + on, edge(s, -s.come) + on]);
            }
            Cap::Butt => {}
        }
    }
    for (i, s) in v.iter().enumerate().rev() {
        let (first, last) = (i == 0, i + 1 == n);
        if closed && last {
            continue;
        }
        let (a, b) = if closed || !(first || last) {
            (s.come, s.go)
        } else if first {
            (s.go, s.go)
        } else {
            (s.come, s.come)
        };
        turn(s, -b, -a, &mut back);
    }
    if !closed {
        let s = &v[0];
        match pen.cap {
            Cap::Round => round(s, -s.go, &mut back),
            Cap::Square => {
                let on = s.go * -half(s.far);
                back.extend([edge(s, -s.go) + on, edge(s, s.go) + on]);
            }
            Cap::Butt => {}
        }
    }
    let mut ring = |v: &[Point]| {
        let Some((a, rest)) = v.split_first() else { return };
        out.move_to(*a);
        rest.iter().for_each(|p| out.line_to(*p));
        out.close_path();
    };
    if closed {
        ring(&there);
        ring(&back);
    } else {
        there.extend(back);
        ring(&there);
    }
}

/// A contour without the first and last bit of its length.
fn shortened(c: &Contour, a: f64, b: f64) -> Option<Contour> {
    let segs: Vec<CubicBez> = (0..segments(c)).map(|i| segment(c, i)).collect();
    let far: Vec<f64> = segs.iter().map(|s| s.arclen(1e-4)).collect();
    let all: f64 = far.iter().sum();
    if a + b >= all * 0.999 {
        return None;
    }
    let mut p = BezPath::new();
    let mut l = 0.0;
    for (s, n) in segs.iter().zip(far) {
        let (from, to) = ((a - l).max(0.0), (all - b - l).min(n));
        l += n;
        if to <= from {
            continue;
        }
        let at = |v: f64| {
            if v <= 0.0 {
                0.0
            } else if v >= n {
                1.0
            } else {
                s.inv_arclen(v, 1e-4)
            }
        };
        let s = s.subsegment(at(from)..at(to));
        if p.is_empty() {
            p.move_to(s.p0);
        }
        p.curve_to(s.p1, s.p2, s.p3);
    }
    contours(&p).into_iter().next()
}

/// The outline of a tip whose point is at the origin and looks to the right, for a line one wide; and how much of
/// the line it covers.
fn tip(t: &TipShape) -> (BezPath, f64) {
    let shape = |v: &[(f64, f64)]| {
        let mut p = BezPath::new();
        v.iter()
            .enumerate()
            .for_each(|(i, q)| if i == 0 { p.move_to(*q) } else { p.line_to(*q) });
        p.close_path();
        p
    };
    match t {
        TipShape::Arrow => (shape(&[(0.0, 0.0), (-3.0, 1.5), (-3.0, -1.5)]), 2.5),
        TipShape::Stealth => (shape(&[(0.0, 0.0), (-3.6, 1.6), (-2.6, 0.0), (-3.6, -1.6)]), 2.4),
        TipShape::Open => {
            let mut p = BezPath::new();
            p.move_to((-3.0, -2.0));
            p.line_to((-0.8, 0.0));
            p.line_to((-3.0, 2.0));
            let s = kurbo::Stroke::new(1.0)
                .with_join(kurbo::Join::Miter)
                .with_caps(kurbo::Cap::Butt);
            (kurbo::stroke(&p, &s, &Default::default(), 1e-3), 0.9)
        }
        TipShape::Circle => (kurbo::Circle::new((-1.25, 0.0), 1.25).to_path(1e-3), 1.25),
        TipShape::Square => (Rect::new(-2.4, -1.2, 0.0, 1.2).to_path(1e-3), 1.2),
        TipShape::Diamond => (shape(&[(0.0, 0.0), (-1.5, 1.5), (-3.0, 0.0), (-1.5, -1.5)]), 1.5),
        TipShape::Bar => (Rect::new(-0.6, -1.8, 0.0, 1.8).to_path(1e-3), 0.3),
        TipShape::Own(c) => {
            let p = contours_path(c);
            let r = p.bounding_box();
            if p.is_empty() || r.height() <= 0.0 && r.width() <= 0.0 {
                return (BezPath::new(), 0.0);
            }
            let k = 3.0 / r.height().max(r.width() / 2.0).max(1e-9);
            let m = Affine::scale(k) * Affine::translate((-r.x1, -r.center().y));
            (m * p, r.width() * k / 2.0)
        }
    }
}

/// The area a pen covers along a path, with everything it has.
pub fn stroke(p: &BezPath, pen: &Pen, width: f64) -> BezPath {
    if let Some(b) = &pen.brush {
        let mut all = BezPath::new();
        for l in laid(p, pen, width, b) {
            all.extend(l.path);
        }
        return all;
    }
    let tolerance = (width * 0.01).clamp(1e-4, 0.05);
    let mut heads = BezPath::new();
    let tipped = pen.start.is_some() || pen.end.is_some();
    let lines: Vec<Contour> = if tipped {
        let mut out = Vec::new();
        for c in contours(p) {
            if c.closed {
                out.push(c);
                continue;
            }
            let Some(rail) = Rail::new(&c, tolerance) else { continue };
            let mut cut = |t: &Option<Tip>, at_end: bool| {
                let Some(t) = t else { return 0.0 };
                let (shape, cover) = tip(&t.shape);
                let k = width * t.size.max(0.0);
                let l = rail.len();
                let (point, from) = if at_end { (l, l - cover * k) } else { (0.0, cover * k) };
                let (a, b) = (rail.at(point), rail.at(from.clamp(0.0, l)));
                // As seen from where the line meets it, so that it fits on bent lines.
                let d = a.at - b.at;
                let d = if d.hypot() > 1e-9 {
                    d
                } else if at_end {
                    a.come
                } else {
                    -a.go
                };
                let m = Affine::translate(a.at.to_vec2()) * Affine::rotate(d.atan2()) * Affine::scale(k);
                heads.extend((m * shape).elements().iter().copied());
                cover * k
            };
            let (a, b) = (cut(&pen.start, false), cut(&pen.end, true));
            out.extend(shortened(&c, a, b));
        }
        out
    } else {
        Vec::new()
    };
    let mut out = if pen.widths.is_empty() && pen.nib.is_none() {
        let plain = |p: &BezPath| kurbo::stroke(p, &crate::geometry::style(pen, width), &Default::default(), tolerance);
        if tipped {
            plain(&contours_path(&lines))
        } else {
            plain(p)
        }
    } else {
        let mut out = BezPath::new();
        for c in if tipped { lines } else { contours(p) } {
            let Some(rail) = Rail::new(&c, tolerance) else { continue };
            let all = rail.len();
            let half = |l: f64| width / 2.0 * width_at(&pen.widths, l / all);
            // The width may change where the line itself needs no points.
            let mut steps = rail.steps.clone();
            if !pen.widths.is_empty() {
                let n = 64.max(pen.widths.len() * 4).min(2000);
                steps.extend((1..n).map(|i| rail.at(all * i as f64 / n as f64)));
                steps.sort_by(|a, b| a.far.total_cmp(&b.far));
            }
            let rail = Rail {
                steps,
                closed: rail.closed,
            };
            let dash = crate::geometry::dashes(pen, width);
            if dash.is_empty() {
                band(&rail.steps, rail.closed, &half, pen, &mut out);
                continue;
            }
            let period: f64 = dash.iter().sum();
            let mut at = -pen.dash_offset.rem_euclid(period);
            let mut i = 0;
            while at < all {
                let to = at + dash[i % dash.len()];
                if i % 2 == 0 && to > 0.0 {
                    band(&rail.part(at.max(0.0), to.min(all)), false, &half, pen, &mut out);
                }
                (at, i) = (to, i + 1);
            }
        }
        out
    };
    // Opposite directions would make holes where a tip lies on the line.
    if out.area() * heads.area() < 0.0 {
        heads = heads.reverse_subpaths();
    }
    out.extend(heads);
    out
}

/// A piece of what a brush draws.
pub struct Bit {
    pub path: BezPath,
    pub evenodd: bool,
    /// `None` for the stroke's own paint.
    pub paint: Option<Paint>,
    pub opacity: f32,
}

struct Flat {
    path: BezPath,
    evenodd: bool,
    paint: Paint,
    opacity: f32,
}
/// All fills and strokes of some objects as filled outlines.
fn flat(o: &Object, m: Affine, opacity: f32, out: &mut Vec<Flat>) {
    if !o.visible {
        return;
    }
    let (m, opacity) = (m * affine(&o.xform), opacity * o.opacity);
    if let Kind::Group(c) = &o.kind
        && o.combine.is_none()
    {
        return c.iter().for_each(|c| flat(c, m, opacity, out));
    }
    let p = path(o).unwrap_or_default();
    for l in o.looks.iter().filter(|l| l.on) {
        let (q, hole) = match &l.place {
            Place::Fill { evenodd } => (p.clone(), *evenodd),
            // A brush within a brush is a plain line.
            Place::Stroke(pen) => (
                stroke(
                    &p,
                    &Pen {
                        brush: None,
                        ..pen.clone()
                    },
                    pen.width,
                ),
                false,
            ),
        };
        let mut paint = l.paint.clone();
        match &mut paint {
            Paint::Ramp(r) => r.xform = (m * affine(&r.xform)).as_coeffs(),
            Paint::Tile(t) => {
                let t = std::sync::Arc::make_mut(t);
                t.xform = (m * affine(&t.xform)).as_coeffs();
            }
            Paint::Flat(_) => {}
        }
        out.push(Flat {
            path: m * q,
            evenodd: hole,
            paint,
            opacity: opacity * l.opacity,
        });
    }
}

const MOST_COPIES: f64 = 3000.0;

/// What a brush draws along a path, bottom first.
pub fn laid(p: &BezPath, pen: &Pen, width: f64, b: &Brush) -> Vec<Bit> {
    let mut parts = Vec::new();
    b.parts.iter().for_each(|o| flat(o, Affine::IDENTITY, 1.0, &mut parts));
    let Some(r) = parts
        .iter()
        .filter(|f| !f.path.is_empty())
        .map(|f| f.path.bounding_box())
        .reduce(|a, b| a.union(b))
        .filter(|r| r.width() > 1e-9 && r.height() > 1e-9)
    else {
        return Vec::new();
    };
    let k = width / r.height();
    let fine = (width * 0.01).clamp(1e-3, 0.1);
    let mut out = Vec::new();
    for c in contours(p) {
        let Some(rail) = Rail::new(&c, fine) else { continue };
        let all = rail.len();
        let wide = |l: f64| width_at(&pen.widths, (l / all).clamp(0.0, 1.0));
        let mut put = |f: &Flat, path: BezPath, m: Option<Affine>| {
            let paint = match (&f.paint, m) {
                _ if b.tint => None,
                (Paint::Ramp(g), Some(m)) => {
                    let mut g = g.clone();
                    g.xform = (m * affine(&g.xform)).as_coeffs();
                    Some(Paint::Ramp(g))
                }
                // A gradient cannot be bent; its middle colour stands for it.
                (Paint::Ramp(g), None) => Some(Paint::Flat(g.color(0.5))),
                (p, _) => Some(p.clone()),
            };
            let own = match (&f.paint, b.tint) {
                (Paint::Flat(c), true) => c[3],
                _ => 1.0,
            };
            out.push(Bit {
                path,
                evenodd: f.evenodd,
                paint,
                opacity: f.opacity * own,
            });
        };
        match b.laid {
            Laid::Stretched | Laid::Repeated => {
                let one = r.width() * k * (1.0 + b.gap.max(0.0));
                let n = if b.laid == Laid::Stretched {
                    1.0
                } else {
                    (all / one).round().clamp(1.0, MOST_COPIES)
                };
                let each = all / n;
                let used = if b.laid == Laid::Stretched {
                    1.0
                } else {
                    1.0 / (1.0 + b.gap.max(0.0))
                };
                for i in 0..n as usize {
                    let f = |q: Point| {
                        let l = (i as f64 + (q.x - r.x0) / r.width() * used) * each;
                        let l = if rail.closed { l } else { l.min(all) };
                        let s = rail.at(l);
                        s.at + s.go.turn_90() * ((q.y - r.center().y) * k * wide(l))
                    };
                    for part in &parts {
                        put(part, through(&part.path, &f, fine), None);
                    }
                }
            }
            Laid::Strewn => {
                let one = (r.width() * k * (1.0 + b.gap)).max(width * 0.05).max(all / MOST_COPIES);
                let n = (all / one).floor() as usize + 1;
                for i in 0..n {
                    let any = |j: usize| chance(b.seed, i * 5 + j);
                    let l = i as f64 * one;
                    let s = rail.at(l);
                    let at = s.at + s.go.turn_90() * (any(0) * b.stray * width * 2.0) + s.go * (any(1) * b.stray * one);
                    let size = k * wide(l) * (1.0 - b.vary.clamp(0.0, 1.0) * (any(2) + 1.0) / 2.0);
                    let turn = s.go.atan2() + any(3) * b.turn * std::f64::consts::PI;
                    let m = Affine::translate(at.to_vec2())
                        * Affine::rotate(turn)
                        * Affine::scale(size.max(1e-9))
                        * Affine::translate(-r.center().to_vec2());
                    for part in &parts {
                        put(part, m * part.path.clone(), Some(m));
                    }
                }
            }
        }
    }
    out
}

/// Whether a line needs more than SVG strokes can say.
pub fn is_special(p: &Pen) -> bool {
    !p.widths.is_empty() || p.nib.is_some() || p.start.is_some() || p.end.is_some() || p.brush.is_some()
}

/// A stroke as filled looks, each with the outline it fills.
pub fn filled(l: &Look, p: &BezPath, pen: &Pen, width: f64) -> Vec<(BezPath, Look)> {
    let look = |evenodd, paint: Option<Paint>, opacity: f32| Look {
        place: Place::Fill { evenodd },
        paint: paint.unwrap_or_else(|| l.paint.clone()),
        opacity: l.opacity * opacity,
        swatch: None,
        on: l.on,
    };
    match &pen.brush {
        Some(b) => laid(p, pen, width, b)
            .into_iter()
            .map(|b| (b.path, look(b.evenodd, b.paint, b.opacity)))
            .collect(),
        None => vec![(stroke(p, pen, width), look(false, None, 1.0))],
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use yarumi_document::art::Figure;

    fn line(v: &[(f64, f64)]) -> BezPath {
        let mut p = BezPath::new();
        v.iter()
            .enumerate()
            .for_each(|(i, q)| if i == 0 { p.move_to(*q) } else { p.line_to(*q) });
        p
    }
    fn covered(p: &BezPath) -> f64 {
        // Overlaps count once.
        crate::combine::combine(&[(p.clone(), false)], yarumi_document::art::Combine::Unite)
            .unwrap()
            .area()
            .abs()
    }

    #[test]
    fn widths_follow_their_points() {
        let w = [[0.0, 0.0], [0.5, 1.0], [1.0, 0.0]];
        assert_eq!(
            (width_at(&w, 0.0), width_at(&w, 0.5), width_at(&w, 1.0)),
            (0.0, 1.0, 0.0)
        );
        assert_eq!((width_at(&[], 0.3), width_at(&[[0.5, 2.0]], 0.9)), (1.0, 2.0));
        // A line that grows evenly from nothing is a triangle.
        let pen = Pen {
            widths: vec![[0.0, 0.0], [1.0, 1.0]],
            ..Default::default()
        };
        let p = stroke(&line(&[(0.0, 0.0), (100.0, 0.0)]), &pen, 10.0);
        assert!((p.area().abs() - 500.0).abs() < 1.0, "{}", p.area());
        // Dashes take the width of the place they are at.
        let pen = Pen {
            dash: vec![50.0, 50.0],
            ..pen
        };
        let p = stroke(&line(&[(0.0, 0.0), (100.0, 0.0)]), &pen, 10.0);
        assert!((p.area().abs() - 125.0).abs() < 1.0, "{}", p.area());
    }

    /// With a full, round pen it covers what an ordinary round stroke covers.
    #[test]
    fn a_band_is_a_stroke() {
        let round = Pen {
            cap: Cap::Round,
            join: yarumi_document::art::Join::Round,
            ..Default::default()
        };
        let own = Pen {
            widths: vec![[0.0, 1.0]],
            ..round.clone()
        };
        let mut bent = line(&[(0.0, 0.0), (80.0, 0.0), (80.0, 60.0), (20.0, 40.0)]);
        bent.curve_to((0.0, 90.0), (100.0, 100.0), (120.0, 30.0));
        let mut ring = line(&[(0.0, 0.0), (100.0, 0.0), (50.0, 80.0)]);
        ring.close_path();
        for p in [bent, ring] {
            let (a, b) = (covered(&stroke(&p, &round, 12.0)), covered(&stroke(&p, &own, 12.0)));
            assert!((a - b).abs() < a * 0.004, "{a} {b}");
        }
        // A flat pen draws a wide line across its angle and a thin one along it.
        let nib = Pen {
            nib: Some([0.0, 0.9]),
            ..Default::default()
        };
        let box_of = |v: &[(f64, f64)]| stroke(&line(v), &nib, 10.0).bounding_box();
        assert!((box_of(&[(0.0, 0.0), (0.0, 50.0)]).width() - 10.0).abs() < 0.01);
        assert!((box_of(&[(0.0, 0.0), (50.0, 0.0)]).height() - 1.0).abs() < 0.01);
    }

    #[test]
    fn tips_end_where_the_line_ended() {
        for shape in [
            TipShape::Arrow,
            TipShape::Open,
            TipShape::Stealth,
            TipShape::Circle,
            TipShape::Square,
            TipShape::Diamond,
            TipShape::Bar,
        ] {
            let pen = Pen {
                end: Some(Tip {
                    shape: shape.clone(),
                    size: 1.0,
                }),
                ..Default::default()
            };
            let p = stroke(&line(&[(0.0, 0.0), (100.0, 0.0)]), &pen, 4.0);
            let r = p.bounding_box();
            assert!(
                (r.x1 - 100.0).abs() < 0.35 && r.x0.abs() < 1e-6 && r.height() > 4.0,
                "{shape:?} {r:?}"
            );
            // No hole where the tip meets the line.
            for x in [50.0, 91.0, 97.5] {
                assert!(p.winding(Point::new(x, 0.01)) != 0, "{shape:?} {x}");
            }
        }
    }

    #[test]
    fn brushes_follow_the_line() {
        let mut o = Object::new(Kind::Shape(Figure::Rect {
            w: 20.0,
            h: 10.0,
            corners: Default::default(),
        }));
        o.looks.push(Look::fill(Paint::Flat([1.0, 0.0, 0.0, 1.0])));
        let of = |laid, gap| Pen {
            brush: Some(std::sync::Arc::new(Brush {
                laid,
                gap,
                parts: vec![std::sync::Arc::new(o.clone())],
                ..Default::default()
            })),
            ..Default::default()
        };
        let p = line(&[(0.0, 0.0), (100.0, 0.0)]);
        let one = stroke(&p, &of(Laid::Stretched, 0.0), 10.0);
        assert!((one.area().abs() - 1000.0).abs() < 1.0);
        let many = stroke(&p, &of(Laid::Repeated, 1.0), 5.0);
        // 10 long with as much space: five of them.
        assert_eq!(contours(&many).len(), 5);
        assert!((many.area().abs() - 250.0).abs() < 1.0, "{}", many.area());
        let strewn = stroke(&p, &of(Laid::Strewn, 0.0), 10.0);
        assert_eq!(contours(&strewn).len(), 6);
        // On a circle a stretched brush stays a ring.
        let ring = kurbo::Circle::new((0.0, 0.0), 50.0).to_path(1e-3);
        let r = stroke(&ring, &of(Laid::Stretched, 0.0), 10.0).bounding_box();
        assert!((r.width() - 110.0).abs() < 0.2, "{r:?}");
    }
}
