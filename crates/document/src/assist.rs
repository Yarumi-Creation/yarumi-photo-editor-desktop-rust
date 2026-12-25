//! Drawing assistants: rulers, perspective, ellipses, curves and mirrors that guide a stroke.

use crate::brush::Symmetry;
use serde::{Deserialize, Serialize};
use std::f64::consts::{PI, TAU};

type P = [f64; 2];

macro_rules! kinds {
    ($($v:ident $label:literal $points:literal $help:literal),* $(,)?) => {
        #[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
        pub enum Kind { $($v),* }
        impl Kind {
            pub const ALL: &'static [Kind] = &[$(Kind::$v),*];
            pub fn label(self) -> &'static str { match self { $(Kind::$v => $label),* } }
            pub fn points(self) -> usize { match self { $(Kind::$v => $points),* } }
            pub fn help(self) -> &'static str { match self { $(Kind::$v => $help),* } }
        }
    };
}
kinds!(
    Ruler "Straight ruler" 2 "Strokes that begin near it run along it.",
    Parallel "Parallel lines" 2 "Every stroke runs in this direction.",
    Radial "Lines from a point" 1 "Every stroke runs to or from the point.",
    Perspective1 "One-point perspective" 2 "The first handle is the vanishing point, the second turns the horizon.",
    Perspective2 "Two-point perspective" 2 "Two vanishing points on one horizon.",
    Perspective3 "Three-point perspective" 3 "Two vanishing points on the horizon and one above or below.",
    Isometric "Isometric grid" 2 "Three directions 120 degrees apart; the second handle sets angle and size.",
    Ellipse "Ellipse" 3 "Middle and two ends. Strokes follow it or an ellipse of the same shape around the same middle.",
    Curve "Curve" 4 "Strokes that begin near it follow it.",
    Mirror "Mirror" 2 "Middle and direction of the axis for symmetrical painting.",
);

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Assist {
    pub kind: Kind,
    pub points: Vec<P>,
    pub on: bool,
    /// Pulls strokes, rather than only being shown.
    pub snap: bool,
    /// Lines drawn from each vanishing point.
    pub lines: u8,
    /// For mirrors.
    #[serde(default = "vertical")]
    pub symmetry: Symmetry,
}
fn vertical() -> Symmetry {
    Symmetry::Vertical
}

fn sub(a: P, b: P) -> P {
    [a[0] - b[0], a[1] - b[1]]
}
fn dot(a: P, b: P) -> f64 {
    a[0] * b[0] + a[1] * b[1]
}
fn far(a: P, b: P) -> f64 {
    (a[0] - b[0]).hypot(a[1] - b[1])
}
fn unit(a: P) -> Option<P> {
    let l = a[0].hypot(a[1]);
    (l > 1e-9).then(|| [a[0] / l, a[1] / l])
}
fn turned(a: P, deg: f64) -> P {
    let (s, c) = deg.to_radians().sin_cos();
    [a[0] * c - a[1] * s, a[0] * s + a[1] * c]
}

/// Something a stroke can run along.
#[derive(Debug, Clone, PartialEq)]
enum Path {
    Line {
        p: P,
        d: P,
    },
    /// Middle, two half axes and how much larger.
    Ellipse {
        c: P,
        a: P,
        b: P,
        k: f64,
    },
    Curve(Vec<P>),
}

impl Path {
    fn nearest(&self, q: P) -> P {
        match self {
            Path::Line { p, d } => {
                let t = dot(sub(q, *p), *d);
                [p[0] + d[0] * t, p[1] + d[1] * t]
            }
            Path::Ellipse { c, a, b, k } => {
                let (u, v) = coords(sub(q, *c), *a, *b);
                let l = u.hypot(v).max(1e-9);
                let (u, v) = (u / l * k, v / l * k);
                [c[0] + a[0] * u + b[0] * v, c[1] + a[1] * u + b[1] * v]
            }
            Path::Curve(pts) => pts
                .windows(2)
                .map(|w| {
                    let d = sub(w[1], w[0]);
                    let t = (dot(sub(q, w[0]), d) / dot(d, d).max(1e-12)).clamp(0.0, 1.0);
                    [w[0][0] + d[0] * t, w[0][1] + d[1] * t]
                })
                .min_by(|a, b| far(*a, q).total_cmp(&far(*b, q)))
                .unwrap_or(q),
        }
    }
}
/// `p` in units of the axes `a` and `b`.
fn coords(p: P, a: P, b: P) -> (f64, f64) {
    let det = a[0] * b[1] - a[1] * b[0];
    if det.abs() < 1e-9 {
        return (0.0, 0.0);
    }
    ((p[0] * b[1] - p[1] * b[0]) / det, (a[0] * p[1] - a[1] * p[0]) / det)
}

impl Assist {
    /// A new one in a picture of this size.
    pub fn new(kind: Kind, w: f64, h: f64) -> Self {
        let p = |x: f64, y: f64| [w * x, h * y];
        let points = match kind {
            Kind::Ruler | Kind::Parallel => vec![p(0.2, 0.6), p(0.8, 0.4)],
            Kind::Radial => vec![p(0.5, 0.5)],
            Kind::Perspective1 => vec![p(0.5, 0.45), p(0.8, 0.45)],
            Kind::Perspective2 => vec![p(-0.1, 0.45), p(1.1, 0.45)],
            Kind::Perspective3 => vec![p(-0.1, 0.3), p(1.1, 0.3), p(0.5, 1.6)],
            Kind::Isometric => vec![p(0.5, 0.5), [w * 0.5 + w.min(h) * 0.08, h * 0.5]],
            Kind::Ellipse => vec![p(0.5, 0.5), p(0.75, 0.5), p(0.5, 0.35)],
            Kind::Curve => vec![p(0.2, 0.6), p(0.35, 0.3), p(0.65, 0.3), p(0.8, 0.6)],
            Kind::Mirror => vec![p(0.5, 0.5), p(0.5, 0.25)],
        };
        Self {
            kind,
            points,
            on: true,
            snap: kind != Kind::Mirror,
            lines: 24,
            symmetry: Symmetry::Vertical,
        }
    }
    /// Files may hold anything.
    pub fn is_sound(&self) -> bool {
        self.points.len() == self.kind.points() && self.points.iter().flatten().all(|v| v.is_finite() && v.abs() < 1e7)
    }
    /// The half axes of an ellipse: the second is kept at a right angle to the first.
    fn axes(&self) -> (P, P, P) {
        let (c, a, b) = (
            self.points[0],
            sub(self.points[1], self.points[0]),
            sub(self.points[2], self.points[0]),
        );
        let side = unit([-a[1], a[0]]).unwrap_or([0.0, 1.0]);
        let len = dot(b, side);
        (c, a, [side[0] * len, side[1] * len])
    }
    fn horizon(&self) -> P {
        unit(sub(self.points[1], self.points[0])).unwrap_or([1.0, 0.0])
    }
    fn curve(&self) -> Vec<P> {
        let p = &self.points;
        (0..=120)
            .map(|i| {
                let t = i as f64 / 120.0;
                let u = 1.0 - t;
                let w = [u * u * u, 3.0 * u * u * t, 3.0 * u * t * t, t * t * t];
                std::array::from_fn(|k| (0..4).map(|i| w[i] * p[i][k]).sum())
            })
            .collect()
    }

    /// The ways a stroke starting at `s` may go. `reach` is how near counts as "on" a ruler.
    fn ways(&self, s: P, reach: f64) -> Vec<Path> {
        let line = |d: P| Path::Line { p: s, d };
        let to = |v: P| unit(sub(v, s)).map(line);
        let mut out = Vec::new();
        match self.kind {
            Kind::Ruler => {
                let l = Path::Line {
                    p: self.points[0],
                    d: self.horizon(),
                };
                if far(l.nearest(s), s) < reach {
                    out.push(l);
                }
            }
            Kind::Parallel => out.push(line(self.horizon())),
            Kind::Radial => out.extend(to(self.points[0])),
            Kind::Perspective1 | Kind::Perspective2 | Kind::Perspective3 => {
                let h = self.horizon();
                out.extend(to(self.points[0]));
                if self.kind == Kind::Perspective1 {
                    out.push(line(h));
                } else {
                    out.extend(to(self.points[1]));
                }
                if self.kind == Kind::Perspective3 {
                    out.extend(to(self.points[2]));
                } else {
                    out.push(line([-h[1], h[0]]));
                }
            }
            Kind::Isometric => {
                let h = self.horizon();
                out.extend([30.0, 90.0, 150.0].map(|a| line(turned(h, a))));
            }
            Kind::Ellipse => {
                let (c, a, b) = self.axes();
                let (u, v) = coords(sub(s, c), a, b);
                let k = u.hypot(v);
                if k > 1e-6 {
                    let own = Path::Ellipse { c, a, b, k: 1.0 };
                    // Near the drawn ellipse, that one; elsewhere one through the start.
                    let on = far(own.nearest(s), s) < reach;
                    out.push(if on { own } else { Path::Ellipse { c, a, b, k } });
                }
            }
            Kind::Curve => {
                let l = Path::Curve(self.curve());
                if far(l.nearest(s), s) < reach {
                    out.push(l);
                }
            }
            Kind::Mirror => {}
        }
        out
    }

    /// What to draw, clipped roughly to the rectangle `[x0, y0, x1, y1]`: the assistant itself and its fainter grid.
    pub fn drawing(&self, view: [f64; 4]) -> (Vec<Vec<P>>, Vec<Vec<P>>) {
        let (mut own, mut grid) = (Vec::new(), Vec::new());
        let size = far([view[0], view[1]], [view[2], view[3]]);
        let p = &self.points;
        let long = |c: P, d: P| {
            let mid = [(view[0] + view[2]) / 2.0, (view[1] + view[3]) / 2.0];
            let t = dot(sub(mid, c), d);
            let k = size * 1.5;
            vec![
                [c[0] + d[0] * (t - k), c[1] + d[1] * (t - k)],
                [c[0] + d[0] * (t + k), c[1] + d[1] * (t + k)],
            ]
        };
        let rays = |v: P, base: P, grid: &mut Vec<Vec<P>>| {
            let n = self.lines.clamp(2, 180) as f64;
            // Only the angles under which the view is seen, spread evenly.
            let inside = v[0] > view[0] && v[0] < view[2] && v[1] > view[1] && v[1] < view[3];
            let start = base[1].atan2(base[0]);
            let corners = [
                [view[0], view[1]],
                [view[2], view[1]],
                [view[2], view[3]],
                [view[0], view[3]],
            ];
            let mid = [(view[0] + view[2]) / 2.0, (view[1] + view[3]) / 2.0];
            let to = sub(mid, v);
            let middle = to[1].atan2(to[0]);
            let (mut lo, mut hi) = (-PI, PI);
            if !inside {
                let turns = corners.map(|c| {
                    let d = sub(c, v);
                    (d[1].atan2(d[0]) - middle + PI).rem_euclid(TAU) - PI
                });
                lo = turns.iter().copied().fold(f64::MAX, f64::min);
                hi = turns.iter().copied().fold(f64::MIN, f64::max);
            }
            // Steps start from the horizon, so the horizon is always one of them.
            let step = (hi - lo) / n;
            let first = (((middle + lo - start) / step).ceil()) * step + start;
            let mut a = first;
            while a < middle + hi - 1e-9 {
                let (s, c) = a.sin_cos();
                grid.push(vec![v, [v[0] + c * size * 40.0, v[1] + s * size * 40.0]]);
                a += step;
            }
        };
        match self.kind {
            Kind::Ruler => own.push(long(p[0], self.horizon())),
            Kind::Parallel => {
                let d = self.horizon();
                own.push(vec![p[0], p[1]]);
                let side = [-d[1], d[0]];
                let gap = (size / self.lines.clamp(2, 180) as f64).max(1.0);
                let n = self.lines as i32 / 2 + 1;
                for i in -n..=n {
                    let k = i as f64 * gap;
                    grid.push(long([p[0][0] + side[0] * k, p[0][1] + side[1] * k], d));
                }
            }
            Kind::Radial => rays(p[0], [1.0, 0.0], &mut grid),
            Kind::Perspective1 | Kind::Perspective2 | Kind::Perspective3 => {
                let h = self.horizon();
                own.push(long(p[0], h));
                rays(p[0], h, &mut grid);
                if self.kind != Kind::Perspective1 {
                    rays(p[1], h, &mut grid);
                }
                if self.kind == Kind::Perspective3 {
                    rays(p[2], [-h[1], h[0]], &mut grid);
                }
            }
            Kind::Isometric => {
                let h = self.horizon();
                let gap = far(p[0], p[1]).max(size / 160.0);
                own.push(vec![p[0], p[1]]);
                let mid = [(view[0] + view[2]) / 2.0, (view[1] + view[3]) / 2.0];
                for deg in [30.0, 90.0, 150.0] {
                    let d = turned(h, deg);
                    let side = [-d[1], d[0]];
                    let at = dot(sub(mid, p[0]), side);
                    let n = (size / 2.0 / gap).ceil() as i64;
                    let c = (at / gap).round() as i64;
                    for i in c - n..=c + n {
                        let k = i as f64 * gap;
                        grid.push(long([p[0][0] + side[0] * k, p[0][1] + side[1] * k], d));
                    }
                }
            }
            Kind::Ellipse => {
                let (c, a, b) = self.axes();
                let ring = |k: f64| {
                    (0..=96)
                        .map(|i| (i as f64 * TAU / 96.0).sin_cos())
                        .map(|(s, t)| [c[0] + (a[0] * t + b[0] * s) * k, c[1] + (a[1] * t + b[1] * s) * k])
                        .collect::<Vec<_>>()
                };
                own.push(ring(1.0));
                grid.extend([ring(0.5), ring(1.5)]);
                grid.push(vec![sub(c, a), [c[0] + a[0], c[1] + a[1]]]);
                grid.push(vec![sub(c, b), [c[0] + b[0], c[1] + b[1]]]);
            }
            Kind::Curve => {
                own.push(self.curve());
                grid.push(vec![p[0], p[1]]);
                grid.push(vec![p[3], p[2]]);
            }
            Kind::Mirror => {
                let d = self.horizon();
                let other = [-d[1], d[0]];
                match self.symmetry {
                    Symmetry::None => {}
                    Symmetry::Vertical => own.push(long(p[0], d)),
                    Symmetry::Horizontal => own.push(long(p[0], other)),
                    Symmetry::Both => own.extend([long(p[0], d), long(p[0], other)]),
                    Symmetry::Radial(n) | Symmetry::Kaleidoscope(n) => {
                        for i in 0..n.max(1) {
                            let d = turned(d, i as f64 * 360.0 / n.max(1) as f64);
                            own.push(vec![p[0], [p[0][0] + d[0] * size * 2.0, p[0][1] + d[1] * size * 2.0]]);
                        }
                    }
                }
            }
        }
        (own, grid)
    }
    /// Middle and angle of a mirror, as [`crate::paint::Stroke::set_axis`] wants them: 0 degrees is upright.
    pub fn axis(&self) -> (f64, f64, f64) {
        let d = self.horizon();
        (
            self.points[0][0],
            self.points[0][1],
            d[1].atan2(d[0]).to_degrees() + 90.0,
        )
    }
}

/// Holds one stroke to the assistants.
pub struct Snap {
    start: P,
    ways: Vec<Path>,
    way: Option<Path>,
    wait: f64,
}

impl Snap {
    /// `reach` is a comfortable distance on screen (say 12 pixels), in canvas pixels. `None`: nothing to hold to.
    pub fn new(assists: &[Assist], start: P, reach: f64) -> Option<Self> {
        let ways: Vec<Path> = assists
            .iter()
            .filter(|a| a.on && a.snap && a.is_sound())
            .flat_map(|a| a.ways(start, reach))
            .collect();
        (!ways.is_empty()).then_some(Self {
            start,
            ways,
            way: None,
            wait: reach * 0.6,
        })
    }
    /// Where the stroke goes instead of `p`. `None` while it is not clear yet which way is meant; the first answer
    /// comes with the point where the stroke really starts.
    pub fn at(&mut self, p: P) -> Option<(Option<P>, P)> {
        if let Some(w) = &self.way {
            return Some((None, w.nearest(p)));
        }
        if far(p, self.start) < self.wait {
            return None;
        }
        let best = self
            .ways
            .iter()
            .min_by(|a, b| far(a.nearest(p), p).total_cmp(&far(b.nearest(p), p)))?
            .clone();
        let (from, to) = (best.nearest(self.start), best.nearest(p));
        self.way = Some(best);
        Some((Some(from), to))
    }
    /// The place on the likeliest way for a single tap.
    pub fn tap(&self) -> P {
        self.ways.first().map_or(self.start, |w| w.nearest(self.start))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn run(a: &Assist, pts: &[P]) -> Vec<P> {
        let mut s = Snap::new(std::slice::from_ref(a), pts[0], 12.0).expect("something to hold to");
        let mut out = Vec::new();
        for p in &pts[1..] {
            if let Some((first, q)) = s.at(*p) {
                out.extend(first);
                out.push(q);
            }
        }
        out
    }
    fn make(kind: Kind, points: &[P]) -> Assist {
        Assist {
            points: points.to_vec(),
            ..Assist::new(kind, 100.0, 100.0)
        }
    }
    fn on_line(v: &[P], a: P, b: P) -> bool {
        let d = unit(sub(b, a)).unwrap();
        v.iter()
            .all(|p| (Path::Line { p: a, d }).nearest(*p) == *p || far((Path::Line { p: a, d }).nearest(*p), *p) < 1e-6)
    }

    #[test]
    fn strokes_run_to_the_nearest_vanishing_point() {
        let a = make(Kind::Perspective2, &[[-500.0, 300.0], [1500.0, 300.0]]);
        // Shaky, but roughly towards the right point.
        let right = run(&a, &[[200.0, 600.0], [240.0, 598.0], [300.0, 570.0], [420.0, 560.0]]);
        assert!(
            on_line(&right, [200.0, 600.0], [1500.0, 300.0]) && right.len() == 4,
            "{right:?}"
        );
        let up = run(&a, &[[200.0, 600.0], [203.0, 560.0], [190.0, 400.0]]);
        assert!(
            up.iter().all(|p| (p[0] - 200.0).abs() < 1e-6),
            "upright lines stay upright: {up:?}"
        );
        let three = make(Kind::Perspective3, &[[-500.0, 300.0], [1500.0, 300.0], [500.0, 3000.0]]);
        let down = run(&three, &[[200.0, 600.0], [203.0, 640.0], [205.0, 900.0]]);
        assert!(on_line(&down, [200.0, 600.0], [500.0, 3000.0]));
    }

    #[test]
    fn rulers_and_curves_catch_only_what_is_near() {
        let r = make(Kind::Ruler, &[[0.0, 0.0], [100.0, 0.0]]);
        assert!(Snap::new(std::slice::from_ref(&r), [50.0, 40.0], 12.0).is_none());
        let v = run(&r, &[[50.0, 8.0], [80.0, 9.0], [400.0, -20.0]]);
        assert_eq!(v, [[50.0, 0.0], [80.0, 0.0], [400.0, 0.0]]);
        let c = Assist::new(Kind::Curve, 1000.0, 1000.0);
        let v = run(&c, &[[205.0, 595.0], [300.0, 420.0], [500.0, 370.0], [800.0, 590.0]]);
        let line = c.curve();
        assert!(v.iter().all(|p| line.iter().any(|q| far(*p, *q) < 8.0)), "{v:?}");
        let off = Assist { on: false, ..r };
        assert!(Snap::new(&[off], [50.0, 1.0], 12.0).is_none());
    }

    #[test]
    fn ellipses_keep_their_shape() {
        let e = make(Kind::Ellipse, &[[100.0, 100.0], [180.0, 100.0], [100.0, 60.0]]);
        let ring: Vec<P> = (0..30)
            .map(|i| (i as f64 * 0.2).sin_cos())
            .map(|(s, c)| [100.0 + c * 130.0 + s * 9.0, 100.0 + s * 55.0])
            .collect();
        let v = run(&e, &ring);
        let k = |p: &P| ((p[0] - 100.0) / 80.0).hypot((p[1] - 100.0) / 40.0);
        assert!(
            v.iter().all(|p| (k(p) - k(&v[0])).abs() < 1e-6) && k(&v[0]) > 1.4,
            "{v:?}"
        );
    }

    #[test]
    fn drawings_cover_the_view_and_mirrors_give_their_axis() {
        for k in Kind::ALL {
            let a = Assist::new(*k, 800.0, 600.0);
            assert!(a.is_sound());
            let (own, grid) = a.drawing([0.0, 0.0, 800.0, 600.0]);
            assert!(!own.is_empty() || !grid.is_empty(), "{k:?}");
            assert!(own.len() + grid.len() < 700, "{k:?}: {}", grid.len());
            assert!(own.iter().chain(&grid).flatten().flatten().all(|v| v.is_finite()));
        }
        let m = Assist::new(Kind::Mirror, 800.0, 600.0);
        assert_eq!(m.axis(), (400.0, 300.0, 0.0));
        let bad = Assist {
            points: vec![[f64::NAN, 0.0]],
            ..m
        };
        assert!(!bad.is_sound());
    }
}
