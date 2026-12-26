//! Live effects on outlines: they take a path and give another one, while the object keeps its own.

use crate::combine::combine;
use crate::geometry::{contours, contours_path};
use crate::nodes::{segment, segments};
use kurbo::{Affine, BezPath, CubicBez, ParamCurve, ParamCurveArclen, ParamCurveDeriv, PathEl, Point, Shape, Vec2};
use yarumi_document::art::{Combine, Contour, Object, Pen, What};
use yarumi_document::mesh::Mesh;
use yarumi_document::transform::Mat3;

/// Repeatable chance from -1 to 1.
pub fn chance(seed: u32, i: usize) -> f64 {
    let mut h = seed.wrapping_mul(0x9E37_79B1) ^ (i as u32).wrapping_mul(0x85EB_CA77) ^ 0xC2B2_AE3D;
    h = (h ^ (h >> 15)).wrapping_mul(0x2C1B_3C6D);
    h = (h ^ (h >> 12)).wrapping_mul(0x297A_2D39);
    (h ^ (h >> 15)) as f64 / u32::MAX as f64 * 2.0 - 1.0
}

/// A path pulled through a smooth function. Curves stay curves and are only cut where one is not enough for `tolerance`.
pub fn through(p: &BezPath, f: &dyn Fn(Point) -> Point, tolerance: f64) -> BezPath {
    fn go(c: &CubicBez, line: bool, f: &dyn Fn(Point) -> Point, most: f64, depth: usize, out: &mut BezPath) {
        const H: f64 = 1e-4;
        let at = |t: f64| f(c.eval(t));
        let (a, b) = (at(0.0), at(1.0));
        let mid = [0.25, 0.5, 0.75].map(at);
        // How fast it is gone along does not matter for a straight line, only that no point turns back.
        let way = b - a;
        let far = way.hypot().max(1e-12);
        let straight = |m: &Point| {
            let d = *m - a;
            // A line that ends where it began went round something.
            far > most && d.cross(way).abs() / far < most * 0.1 && (0.0..=far).contains(&(d.dot(way) / far))
        };
        if line && mid.iter().all(straight) {
            return out.line_to(b);
        }
        let new = CubicBez::new(a, a + (at(H) - a) / (3.0 * H), b - (b - at(1.0 - H)) / (3.0 * H), b);
        let good = mid
            .iter()
            .zip([0.25, 0.5, 0.75])
            .all(|(m, t)| (*m - new.eval(t)).hypot() < most);
        if good || depth >= 8 {
            return out.curve_to(new.p1, new.p2, new.p3);
        }
        let (l, r) = c.subdivide();
        go(&l, line, f, most, depth + 1, out);
        go(&r, line, f, most, depth + 1, out);
    }
    let mut out = BezPath::new();
    for c in contours(p) {
        let Some(n) = c.nodes.first() else { continue };
        out.move_to(f(Point::new(n.at[0], n.at[1])));
        for i in 0..segments(&c) {
            let s = segment(&c, i);
            let line = s.p1 == s.p0 && s.p2 == s.p3 || {
                let (d, n) = (s.p3 - s.p0, (s.p3 - s.p0).hypot());
                n > 0.0 && (s.p1 - s.p0).cross(d).abs() < 1e-12 * n && (s.p2 - s.p0).cross(d).abs() < 1e-12 * n
            };
            // Even speed along lines, or their ends would have no direction.
            let s = if line {
                CubicBez::new(s.p0, s.p0.lerp(s.p3, 1.0 / 3.0), s.p0.lerp(s.p3, 2.0 / 3.0), s.p3)
            } else {
                s
            };
            go(&s, line, f, tolerance, 0, &mut out);
        }
        if c.closed {
            out.close_path();
        }
    }
    out
}

/// The directions in which a segment leaves and arrives, also where handles have no length.
pub(crate) fn ends_of(s: &CubicBez) -> (Vec2, Vec2) {
    let unit = |v: Vec2| if v.hypot() > 1e-12 { Some(v / v.hypot()) } else { None };
    let a = unit(s.p1 - s.p0).or(unit(s.p2 - s.p0)).or(unit(s.p3 - s.p0));
    let b = unit(s.p3 - s.p2).or(unit(s.p3 - s.p1)).or(unit(s.p3 - s.p0));
    (a.unwrap_or_default(), b.unwrap_or_default())
}

fn round(c: &Contour, r: f64) -> BezPath {
    let n = segments(c);
    let segs: Vec<CubicBez> = (0..n).map(|i| segment(c, i)).collect();
    let far: Vec<f64> = segs.iter().map(|s| s.arclen(1e-3)).collect();
    // For the corner after each segment: how much of both sides goes, and the length of the new handles.
    let cut: Vec<(f64, f64)> = (0..n)
        .map(|i| {
            if !c.closed && i + 1 == n {
                return (0.0, 0.0);
            }
            let j = (i + 1) % n;
            let turn = ends_of(&segs[i]).1.dot(ends_of(&segs[j]).0).clamp(-1.0, 1.0).acos();
            if turn < 0.02 {
                return (0.0, 0.0);
            }
            let back = (r * (turn / 2.0).tan()).min(far[i] / 2.0).min(far[j] / 2.0);
            let r = back / (turn / 2.0).tan();
            (back, 4.0 / 3.0 * (turn / 4.0).tan() * r)
        })
        .collect();
    let mut p = BezPath::new();
    for i in 0..n {
        let before = if i == 0 && !c.closed {
            (0.0, 0.0)
        } else {
            cut[(i + n - 1) % n]
        };
        let s = segs[i];
        let at = |l: f64| {
            if l <= 0.0 {
                0.0
            } else {
                s.inv_arclen(l.min(far[i]), 1e-4)
            }
        };
        let s = s.subsegment(at(before.0)..if cut[i].0 > 0.0 { at(far[i] - cut[i].0) } else { 1.0 });
        if i == 0 {
            p.move_to(s.p0);
        }
        p.curve_to(s.p1, s.p2, s.p3);
        let (back, reach) = cut[i];
        if back > 0.0 {
            let j = (i + 1) % n;
            let t = segs[j];
            let next = t.subsegment(t.inv_arclen(back, 1e-4)..1.0);
            // Of a side that is used up a point is left, which has no direction of its own.
            let (mut a, mut b) = (ends_of(&s).1, ends_of(&next).0);
            if s.p0.distance(s.p3) < 1e-3 {
                a = ends_of(&segs[i].subsegment(0.0..at(far[i] - back).max(1e-3))).1;
            }
            if next.p0.distance(next.p3) < 1e-3 {
                b = ends_of(&t).1;
            }
            p.curve_to(s.p3 + a * reach, next.p0 - b * reach, next.p0);
        }
    }
    if c.closed {
        p.close_path();
    }
    p
}

/// Points about every `step` along a contour with the directions across it; corners always count.
fn along(c: &Contour, step: f64) -> Vec<(Point, Vec2)> {
    let mut v = Vec::new();
    for i in 0..segments(c) {
        let s = segment(c, i);
        let all = s.arclen(1e-3);
        let n = (all / step.max(1e-6)).round().clamp(1.0, 2000.0) as usize;
        for k in 0..n {
            let t = if k == 0 {
                0.0
            } else {
                s.inv_arclen(all * k as f64 / n as f64, 1e-3)
            };
            let d = if k == 0 {
                ends_of(&s).0
            } else {
                s.deriv().eval(t).to_vec2()
            };
            v.push((s.eval(t), d.turn_90() / d.hypot().max(1e-12)));
        }
        if !c.closed && i + 1 == segments(c) {
            v.push((s.p3, ends_of(&s).1.turn_90()));
        }
    }
    v
}

/// Through points, straight or as a smooth curve.
fn strung(v: &[Point], closed: bool, smooth: bool) -> BezPath {
    let mut p = BezPath::new();
    let n = v.len();
    if n < 2 {
        return p;
    }
    p.move_to(v[0]);
    let get = |i: isize| {
        if closed {
            v[i.rem_euclid(n as isize) as usize]
        } else {
            v[i.clamp(0, n as isize - 1) as usize]
        }
    };
    for i in 0..if closed { n } else { n - 1 } as isize {
        let (a, b) = (get(i), get(i + 1));
        if smooth {
            p.curve_to(a + (b - get(i - 1)) / 6.0, b - (get(i + 2) - a) / 6.0, b);
        } else {
            p.line_to(b);
        }
    }
    if closed {
        p.close_path();
    }
    p
}

/// Where the copies of an object lie, first the lowest. `r` is the box they turn about.
pub fn copies(w: &What, r: kurbo::Rect) -> Vec<Affine> {
    let What::Repeat {
        x,
        y,
        angle,
        scale,
        copies,
    } = w
    else {
        return vec![Affine::IDENTITY];
    };
    let c = r.center().to_vec2();
    let one = Affine::translate(c + Vec2::new(*x, *y))
        * Affine::rotate(angle.to_radians())
        * Affine::scale(*scale)
        * Affine::translate(-c);
    if *copies == 0 {
        return vec![one];
    }
    let mut m = Affine::IDENTITY;
    let mut v = vec![m];
    for _ in 0..*copies {
        m = one * m;
        v.push(m);
    }
    v
}

/// The function an effect moves every point with, for a drawing with the box `r`. Nothing for the others.
pub fn bender(w: &What, r: kurbo::Rect) -> Option<Box<dyn Fn(Point) -> Point + Send + Sync>> {
    let size = r.width().hypot(r.height());
    let (rw, rh) = (r.width().max(size * 1e-9), r.height().max(size * 1e-9));
    let from = move |q: Point| [(q.x - r.x0) / rw, (q.y - r.y0) / rh];
    let to = move |s: [f64; 2]| Point::new(r.x0 + s[0] * rw, r.y0 + s[1] * rh);
    Some(match w {
        What::Twist { angle } => {
            let (c, far, angle) = (r.center(), size / 2.0, angle.to_radians());
            Box::new(move |q| {
                let d = q - c;
                let k = (1.0 - (d.hypot() / far).min(1.0)).powi(2) * angle;
                c + Vec2::new(d.x * k.cos() - d.y * k.sin(), d.x * k.sin() + d.y * k.cos())
            })
        }
        What::Wave { size: high, length } => {
            let (k, high) = (std::f64::consts::TAU / length.abs().max(size * 2e-4), *high);
            Box::new(move |q| Point::new(q.x, q.y + high * ((q.x - r.x0) * k).sin()))
        }
        What::Bulge { by } => {
            let (c, by) = (r.center(), *by);
            let half = Vec2::new(r.width() / 2.0, r.height() / 2.0);
            Box::new(move |q| {
                let d = q - c;
                // By how far it is on the way to the sides, so that these stay in place.
                let k = |v: f64, h: f64| if h > 0.0 { 1.0 - (v / h).powi(2).min(1.0) } else { 1.0 };
                Point::new(
                    c.x + d.x * (1.0 + by * k(d.y, half.y)),
                    c.y + d.y * (1.0 + by * k(d.x, half.x)),
                )
            })
        }
        What::Net { cells, points } => {
            let net = Mesh {
                area: yarumi_document::Rect::new(0, 0, 1, 1),
                cells: (cells[0] as usize, cells[1] as usize),
                points: points.clone(),
            };
            let n = [cells[0] as f64, cells[1] as f64];
            Box::new(move |q| {
                let s = from(q);
                to(net.at((s[0] * n[0]).clamp(0.0, n[0]), (s[1] * n[1]).clamp(0.0, n[1])))
            })
        }
        What::Corners(q) => {
            let m = Mat3::from_quads(
                [(0.0, 0.0), (1.0, 0.0), (1.0, 1.0), (0.0, 1.0)],
                q.map(|p| (p[0], p[1])),
            )?;
            Box::new(move |q| {
                let s = from(q);
                let (x, y) = m.apply(s[0], s[1]);
                to([x, y])
            })
        }
        _ => return None,
    })
}

fn applied(p: &BezPath, w: &What, evenodd: bool) -> BezPath {
    let r = p.bounding_box();
    let size = r.width().hypot(r.height());
    if !(size.is_finite() && size > 0.0) {
        return p.clone();
    }
    let fine = size * 2e-4;
    let each = |f: &dyn Fn(&Contour) -> BezPath| {
        contours(p).iter().fold(BezPath::new(), |mut all, c| {
            all.extend(f(c));
            all
        })
    };
    match w {
        What::Offset { by, join } => {
            let pen = Pen {
                join: *join,
                cap: yarumi_document::art::Cap::Round,
                ..Default::default()
            };
            let band = crate::geometry::stroke(p, &pen, by.abs() * 2.0);
            if by.abs() < 1e-9 {
                return p.clone();
            }
            let how = if *by > 0.0 { Combine::Unite } else { Combine::Subtract };
            combine(&[(p.clone(), evenodd), (band, false)], how).unwrap_or_else(|_| p.clone())
        }
        What::Round { r } => each(&|c| round(c, r.max(0.0))),
        What::Roughen {
            size,
            step,
            smooth,
            seed,
        } => {
            let mut i = 0;
            let mut next = || {
                i += 1;
                chance(*seed, i) * size
            };
            let mut all = BezPath::new();
            for c in contours(p) {
                let v: Vec<Point> = along(&c, *step)
                    .into_iter()
                    .map(|(q, _)| q + Vec2::new(next(), next()))
                    .collect();
                all.extend(strung(&v, c.closed, *smooth));
            }
            all
        }
        What::Zigzag { size, step, smooth } => each(&|c| {
            let mut v = along(c, *step);
            // An odd point would leave two neighbours on the same side.
            if c.closed && v.len() % 2 == 1 {
                v.pop();
            }
            let side = |i: usize| if i.is_multiple_of(2) { *size } else { -*size };
            let v: Vec<Point> = v.iter().enumerate().map(|(i, (q, n))| *q + *n * side(i)).collect();
            strung(&v, c.closed, *smooth)
        }),
        What::Twist { .. } | What::Wave { .. } | What::Bulge { .. } | What::Net { .. } | What::Corners(_) => {
            bender(w, r).map_or_else(|| p.clone(), |f| through(p, &*f, fine))
        }
        What::Repeat { .. } => {
            let mut all = BezPath::new();
            for m in copies(w, r) {
                all.extend((m * p.clone()).elements().iter().copied());
            }
            all
        }
        What::Pixels(_) => p.clone(),
    }
}

/// Whether an effect changes outlines; the others need pixels.
pub fn is_outline(w: &What) -> bool {
    !matches!(w, What::Pixels(_))
}
/// Whether an object's outline is not simply its own.
pub fn changes(o: &Object) -> bool {
    o.effects.iter().any(|e| e.on && is_outline(&e.what))
}

type Known = (BezPath, Vec<What>, bool, BezPath);
/// The last results: outlines are asked for with every drawing and every click.
static KNOWN: std::sync::Mutex<Vec<Known>> = std::sync::Mutex::new(Vec::new());

/// The outline of an object with its effects.
pub fn outline(o: &Object, p: BezPath) -> BezPath {
    let list: Vec<What> = o
        .effects
        .iter()
        .filter(|e| e.on && is_outline(&e.what))
        .map(|e| e.what.clone())
        .collect();
    if list.is_empty() || p.is_empty() {
        return p;
    }
    let evenodd = crate::geometry::evenodd(o);
    let lock = || KNOWN.lock().unwrap_or_else(|e| e.into_inner());
    if let Some(k) = lock().iter().find(|k| k.1 == list && k.2 == evenodd && k.0 == p) {
        return k.3.clone();
    }
    let new = list.iter().fold(p.clone(), |p, w| applied(&p, w, evenodd));
    // Offsets of impossible shapes and the like must not spread broken numbers.
    let new = if new.elements().iter().all(PathEl::is_finite) {
        new
    } else {
        p.clone()
    };
    let mut k = lock();
    k.insert(0, (p, list, evenodd, new.clone()));
    k.truncate(64);
    new
}

/// Fewer, smoother points for an outline that was computed from many.
pub fn curved(p: &BezPath, tolerance: f64) -> BezPath {
    contours_path(&crate::nodes::simplify(&contours(p), tolerance))
}

#[cfg(test)]
mod tests {
    use super::*;
    use kurbo::{Circle, Rect};
    use yarumi_document::art::Join;

    fn square() -> BezPath {
        Rect::new(0.0, 0.0, 100.0, 100.0).to_path(0.1)
    }
    fn run(p: &BezPath, w: What) -> BezPath {
        applied(p, &w, false)
    }

    #[test]
    fn effects_have_the_size_they_say() {
        let p = square();
        let join = Join::Miter;
        let area = |p: &BezPath| p.area().abs();
        assert!((area(&run(&p, What::Offset { by: 10.0, join })) - 14400.0).abs() < 0.1);
        assert!((area(&run(&p, What::Offset { by: -10.0, join })) - 6400.0).abs() < 0.1);
        // A square with corners of 20 lacks four times (1 - pi/4) r².
        let r = run(&p, What::Round { r: 20.0 });
        let want = 10000.0 - (4.0 - std::f64::consts::PI) * 400.0;
        assert!((area(&r) - want).abs() < 1.0, "{} {want}", area(&r));
        assert_eq!(contours(&r)[0].nodes.len(), 8);
        // Never more than there is.
        assert!((area(&run(&p, What::Round { r: 500.0 })) - std::f64::consts::PI * 2500.0).abs() < 5.0);
        let far = run(
            &p,
            What::Repeat {
                x: 150.0,
                y: 0.0,
                angle: 0.0,
                scale: 1.0,
                copies: 2,
            },
        );
        assert_eq!(far.bounding_box(), Rect::new(0.0, 0.0, 400.0, 100.0));
        let z = run(
            &p,
            What::Zigzag {
                size: 5.0,
                step: 10.0,
                smooth: false,
            },
        );
        assert_eq!(contours(&z)[0].nodes.len(), 40);
        assert!(z.bounding_box().x0 >= -5.01 && z.bounding_box().x0 < -4.9);
    }

    /// A bent path stays within the tolerance of the exact image, with few curves.
    #[test]
    fn bending_keeps_curves() {
        let p = Circle::new((50.0, 50.0), 40.0).to_path(1e-4);
        let f = |q: Point| Point::new(q.x, q.y + 20.0 * (q.x * 0.06).sin());
        let b = through(&p, &f, 0.01);
        assert!(b.segments().count() < 40, "{}", b.segments().count());
        use kurbo::ParamCurveNearest;
        for i in 0..200 {
            let a = i as f64 / 200.0 * std::f64::consts::TAU;
            let q = f(Point::new(50.0 + 40.0 * a.cos(), 50.0 + 40.0 * a.sin()));
            let d = b
                .segments()
                .map(|s| s.nearest(q, 1e-6).distance_sq)
                .fold(f64::MAX, f64::min);
            assert!(d.sqrt() < 0.02, "{}", d.sqrt());
        }
        assert_eq!(
            through(&square(), &|q| q + Vec2::new(1.0, 2.0), 0.01)
                .segments()
                .count(),
            4
        );
    }
}
