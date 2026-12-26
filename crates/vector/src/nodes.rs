//! Editing the points of paths: adding, removing, joining, cutting, smoothing, and turning a hand-drawn line into curves.

use crate::geometry::contours_path;
use kurbo::{CubicBez, ParamCurve, ParamCurveArclen, ParamCurveNearest, Point, Shape as _, Vec2};
use yarumi_document::art::{Anchor, Contour, Joint};

type P2 = [f64; 2];
/// A point of a path: which part, and which point of it.
pub type Spot = (usize, usize);

fn pt(p: P2) -> Point {
    Point::new(p[0], p[1])
}
fn arr(p: Point) -> P2 {
    [p.x, p.y]
}

/// How many segments a part has.
pub fn segments(c: &Contour) -> usize {
    c.nodes.len().saturating_sub(!c.closed as usize)
}
pub fn segment(c: &Contour, i: usize) -> CubicBez {
    let (a, b) = (&c.nodes[i], &c.nodes[(i + 1) % c.nodes.len()]);
    CubicBez::new(pt(a.at), pt(a.after), pt(b.before), pt(b.at))
}
fn straight(c: &Contour, i: usize) -> bool {
    let (a, b) = (&c.nodes[i], &c.nodes[(i + 1) % c.nodes.len()]);
    a.after == a.at && b.before == b.at
}

/// The place on a path nearest to a point.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Near {
    pub part: usize,
    pub segment: usize,
    pub t: f64,
    pub distance: f64,
    pub at: P2,
}
pub fn nearest(v: &[Contour], q: P2) -> Option<Near> {
    let mut best: Option<Near> = None;
    for (part, c) in v.iter().enumerate() {
        for i in 0..segments(c) {
            let s = segment(c, i);
            let (t, d) = if straight(c, i) {
                // The parameter of a line and of the same line as a curve differ.
                let l = kurbo::Line::new(s.p0, s.p3);
                let n = l.nearest(pt(q), 1e-6);
                (n.t, n.distance_sq.sqrt())
            } else {
                let n = s.nearest(pt(q), 1e-6);
                (n.t, n.distance_sq.sqrt())
            };
            if best.is_none_or(|b| d < b.distance) {
                let at = if straight(c, i) { s.p0.lerp(s.p3, t) } else { s.eval(t) };
                best = Some(Near {
                    part,
                    segment: i,
                    t,
                    distance: d,
                    at: arr(at),
                });
            }
        }
    }
    best
}

/// Put a point into a segment without changing the shape. Returns where it is.
pub fn insert(c: &mut Contour, i: usize, t: f64) -> usize {
    let (n, line) = (c.nodes.len(), straight(c, i));
    let s = segment(c, i);
    let new = if line {
        let q = s.p0.lerp(s.p3, t);
        Anchor::corner(q.x, q.y)
    } else {
        let (a, b) = (s.subsegment(0.0..t), s.subsegment(t..1.0));
        c.nodes[i].after = arr(a.p1);
        c.nodes[(i + 1) % n].before = arr(b.p2);
        // Halving mirrored handles leaves them on one line but not equally long.
        for k in [i, (i + 1) % n] {
            if c.nodes[k].joint == Joint::Mirrored {
                c.nodes[k].joint = Joint::Smooth;
            }
        }
        Anchor {
            at: arr(a.p3),
            before: arr(a.p2),
            after: arr(b.p1),
            joint: Joint::Smooth,
        }
    };
    c.nodes.insert(i + 1, new);
    i + 1
}

/// Take points out. Curves on both sides are replaced by the one that comes closest.
pub fn remove(v: &mut Vec<Contour>, spots: &[Spot]) {
    for (part, c) in v.iter_mut().enumerate() {
        let mut gone: Vec<usize> = spots.iter().filter(|s| s.0 == part).map(|s| s.1).collect();
        gone.sort_unstable();
        gone.dedup();
        gone.retain(|i| *i < c.nodes.len());
        for i in gone.into_iter().rev() {
            let n = c.nodes.len();
            let inner = n > 2 && (c.closed || (i > 0 && i + 1 < n));
            if inner {
                let (a, b) = ((i + n - 1) % n, (i + 1) % n);
                if a != b && !(straight(c, a) && straight(c, i)) {
                    let (x, y) = (segment(c, a), segment(c, i));
                    if let Some(f) = fit_both(x, y) {
                        c.nodes[a].after = arr(f.p1);
                        c.nodes[b].before = arr(f.p2);
                        for k in [a, b] {
                            if c.nodes[k].joint == Joint::Mirrored {
                                c.nodes[k].joint = Joint::Smooth;
                            }
                        }
                    }
                }
            } else if !c.closed {
                // The new ends have no handle that leads nowhere.
                if i == 0 && n > 1 {
                    c.nodes[1].before = c.nodes[1].at;
                } else if n > 1 {
                    c.nodes[n - 2].after = c.nodes[n - 2].at;
                }
            }
            c.nodes.remove(i);
        }
    }
    v.retain(|c| c.nodes.len() > 1);
}

/// One curve for two, with the same directions at its ends.
fn fit_both(a: CubicBez, b: CubicBez) -> Option<CubicBez> {
    let (la, lb) = (a.arclen(1e-3), b.arclen(1e-3));
    let all = la + lb;
    if all <= 0.0 {
        return None;
    }
    let mut q = Vec::new();
    for (s, from, len) in [(a, 0.0, la), (b, la, lb)] {
        for i in 0..16 {
            let t = i as f64 / 16.0;
            q.push((s.eval(t), (from + len * t) / all));
        }
    }
    q.push((b.p3, 1.0));
    let dir = |v: [Vec2; 3]| v.into_iter().find(|v| v.hypot() > 1e-9).map(|v| v / v.hypot());
    let u = dir([a.p1 - a.p0, a.p2 - a.p0, a.p3 - a.p0])?;
    let w = dir([b.p2 - b.p3, b.p1 - b.p3, b.p0 - b.p3])?;
    Some(fit(&mut q, u, w, 8).0)
}

/// The curve between the first and last point with the given directions that comes closest to all; and how far it
/// stays away, squared, and where. This is Schneider's method from "Graphics Gems".
fn fit(q: &mut [(Point, f64)], u: Vec2, w: Vec2, rounds: usize) -> (CubicBez, f64, usize) {
    let (p0, p3) = (q[0].0, q[q.len() - 1].0);
    let chord = (p3 - p0).hypot();
    let mut best = (CubicBez::new(p0, p0, p3, p3), f64::MAX, q.len() / 2);
    for _ in 0..rounds {
        let (mut c, mut x) = ([[0.0; 2]; 2], [0.0; 2]);
        for (p, t) in q.iter() {
            let s = 1.0 - t;
            let (b0, b1, b2, b3) = (s * s * s, 3.0 * t * s * s, 3.0 * t * t * s, t * t * t);
            let (a0, a1) = (u * b1, w * b2);
            c[0][0] += a0.dot(a0);
            c[0][1] += a0.dot(a1);
            c[1][1] += a1.dot(a1);
            let r = p.to_vec2() - p0.to_vec2() * (b0 + b1) - p3.to_vec2() * (b2 + b3);
            x[0] += a0.dot(r);
            x[1] += a1.dot(r);
        }
        let det = c[0][0] * c[1][1] - c[0][1] * c[0][1];
        let (mut l, mut r) = (chord / 3.0, chord / 3.0);
        if det.abs() > 1e-12 {
            let (a, b) = (
                (x[0] * c[1][1] - x[1] * c[0][1]) / det,
                (c[0][0] * x[1] - c[0][1] * x[0]) / det,
            );
            if a > chord * 1e-3 && b > chord * 1e-3 {
                (l, r) = (a, b);
            }
        }
        let s = CubicBez::new(p0, p0 + u * l, p3 + w * r, p3);
        let (mut far, mut at) = (0.0, q.len() / 2);
        for (i, (p, t)) in q.iter().enumerate() {
            let d = (s.eval(*t) - *p).hypot2();
            if d > far {
                (far, at) = (d, i);
            }
        }
        if far < best.1 {
            best = (s, far, at);
        }
        // Move every sample along the curve to where it is nearest.
        let d1 = kurbo::ParamCurveDeriv::deriv(&s);
        let d2 = kurbo::ParamCurveDeriv::deriv(&d1);
        for (p, t) in q.iter_mut() {
            let (e, a, b) = (s.eval(*t) - *p, d1.eval(*t).to_vec2(), d2.eval(*t).to_vec2());
            let k = a.dot(a) + e.dot(b);
            if k.abs() > 1e-12 {
                *t = (*t - e.dot(a) / k).clamp(0.0, 1.0);
            }
        }
    }
    best
}

/// Curves through a hand-drawn line, nowhere further away than `tolerance`. Sharp turns become corners.
pub fn trace(line: &[P2], tolerance: f64, closed: bool) -> Option<Contour> {
    trace_with(line, tolerance, closed, 50.0)
}
/// The same with corners where it turns by more than `corner` degrees.
pub fn trace_with(line: &[P2], tolerance: f64, closed: bool, corner: f64) -> Option<Contour> {
    let limit = corner.to_radians().cos();
    let mut v: Vec<Point> = Vec::new();
    for p in line {
        if v.last().is_none_or(|l| (pt(*p) - *l).hypot() > 1e-9) {
            v.push(pt(*p));
        }
    }
    if closed && v.len() > 2 && v.first() != v.last() {
        v.push(v[0]);
    }
    if v.len() < 2 {
        return None;
    }
    let tolerance = tolerance.max(1e-6);
    // The direction over a stretch, not between neighbours, so that a trembling hand makes no corners.
    let reach = tolerance * 3.0;
    let n = v.len();
    let ahead = |i: usize, step: isize, wrap: bool| {
        let (mut k, mut last) = (i as isize, v[i]);
        for _ in 0..n {
            k += step;
            if k < 0 || k >= n as isize {
                if !wrap {
                    break;
                }
                k = if k < 0 { n as isize - 2 } else { 1 };
            }
            last = v[k as usize];
            if (last - v[i]).hypot() >= reach {
                break;
            }
        }
        let d = last - v[i];
        if d.hypot() > 0.0 { d / d.hypot() } else { Vec2::ZERO }
    };
    // Of neighbouring corners only the sharpest counts.
    let bend = |i: usize| -(ahead(i, 1, false).dot(ahead(i, -1, false)));
    let sharp: Vec<f64> = (0..n)
        .map(|i| if i == 0 || i == n - 1 { -1.0 } else { bend(i) })
        .collect();
    let mut cuts = vec![0];
    for i in 1..n - 1 {
        let near = |j: &usize| *j != i && (v[*j] - v[i]).hypot() < reach;
        let rival = (0..i).rev().take_while(near).chain((i + 1..n).take_while(near));
        if sharp[i] < limit
            && rival
                .into_iter()
                .all(|j| sharp[j] > sharp[i] || (sharp[j] == sharp[i] && j > i) || j == 0 || j == n - 1)
        {
            cuts.push(i);
        }
    }
    cuts.push(n - 1);
    let seamless = closed && ahead(0, 1, true).dot(ahead(n - 1, -1, true)) < -limit;
    let mut out = vec![Anchor::corner(v[0].x, v[0].y)];
    for c in cuts.windows(2) {
        let (a, b) = (c[0], c[1]);
        let mut u = ahead(a, 1, false);
        let mut w = ahead(b, -1, false);
        if seamless && (a == 0 || b == n - 1) {
            let d = ahead(0, 1, true) - ahead(n - 1, -1, true);
            let d = d / d.hypot();
            if a == 0 {
                u = d;
            }
            if b == n - 1 {
                w = -d;
            }
        }
        curves(&v[a..=b], u, w, tolerance * tolerance, 0, &mut out);
    }
    if closed && out.len() > 2 {
        let l = out.pop()?;
        out[0].before = l.before;
        if seamless {
            out[0].joint = Joint::Smooth;
        }
    }
    Some(Contour { nodes: out, closed })
}

fn curves(v: &[Point], u: Vec2, w: Vec2, most: f64, depth: usize, out: &mut Vec<Anchor>) {
    let (first, last) = (v[0], v[v.len() - 1]);
    let mut add = |a: Point, b: Point| {
        if let Some(l) = out.last_mut() {
            l.after = arr(a);
        }
        out.push(Anchor {
            before: arr(b),
            ..Anchor::corner(last.x, last.y)
        });
    };
    // What a line does well needs no curve.
    let line = kurbo::Line::new(first, last);
    if v.iter().all(|p| line.nearest(*p, 1e-9).distance_sq < most * 0.25) {
        return add(first, last);
    }
    let mut far = vec![0.0; v.len()];
    for i in 1..v.len() {
        far[i] = far[i - 1] + (v[i] - v[i - 1]).hypot();
    }
    let all = far[v.len() - 1];
    let mut q: Vec<(Point, f64)> = v.iter().zip(&far).map(|(p, d)| (*p, d / all)).collect();
    let (s, off, at) = fit(&mut q, u, w, 6);
    if off <= most || v.len() < 4 || depth > 40 {
        return add(s.p1, s.p2);
    }
    let at = at.clamp(1, v.len() - 2);
    // The direction at the cut, over neighbours on both sides.
    let k = 3.min(at).min(v.len() - 1 - at).max(1);
    let d = v[at + k] - v[at - k];
    let d = if d.hypot() > 0.0 { d / d.hypot() } else { u };
    curves(&v[..=at], u, -d, most, depth + 1, out);
    if let Some(l) = out.last_mut() {
        l.joint = Joint::Smooth;
    }
    curves(&v[at..], d, w, most, depth + 1, out);
}

/// Fewer points for the same shape, within `tolerance`.
pub fn simplify(v: &[Contour], tolerance: f64) -> Vec<Contour> {
    let one = |c: &Contour| {
        // Fine enough that the samples themselves add no visible error.
        let mut line: Vec<P2> = Vec::new();
        for i in 0..segments(c) {
            let s = segment(c, i);
            let n = if straight(c, i) {
                1
            } else {
                (s.arclen(tolerance) / tolerance.max(1e-6)).clamp(4.0, 64.0) as usize
            };
            line.extend((0..n).map(|k| arr(s.eval(k as f64 / n as f64))));
        }
        if !c.closed {
            line.extend(c.nodes.last().map(|n| n.at));
        }
        trace(&line, tolerance, c.closed).filter(|t| t.nodes.len() < c.nodes.len())
    };
    v.iter().map(|c| one(c).unwrap_or_else(|| c.clone())).collect()
}

/// What meets in a point. `None` finds handles by itself, along the line between the neighbours.
pub fn set_joint(c: &mut Contour, i: usize, joint: Option<Joint>) {
    let n = c.nodes.len();
    let before = (c.closed || i > 0).then(|| pt(c.nodes[(i + n - 1) % n].at));
    let after = (c.closed || i + 1 < n).then(|| pt(c.nodes[(i + 1) % n].at));
    let Some(a) = c.nodes.get_mut(i) else { return };
    let at = pt(a.at);
    if joint == Some(Joint::Corner) {
        a.joint = Joint::Corner;
        return;
    }
    let (x, y) = (pt(a.before) - at, pt(a.after) - at);
    // Without handles to go by, a third of the way to each neighbour.
    let bare = x.hypot() < 1e-9 || y.hypot() < 1e-9;
    let far = |p: Option<Point>| p.map_or(0.0, |p| (p - at).hypot() / 3.0);
    let (mut lx, mut ly) = (x.hypot(), y.hypot());
    if bare || joint.is_none() {
        (lx, ly) = (far(before), far(after));
    }
    let d = if bare || joint.is_none() {
        match (before, after) {
            (Some(p), Some(q)) => {
                // Weighted, so that a near neighbour turns the curve more than a far one.
                let (u, w) = (at - p, q - at);
                let (lu, lw) = (u.hypot().max(1e-9), w.hypot().max(1e-9));
                u / lu * lw + w / lw * lu
            }
            _ => return,
        }
    } else {
        y / y.hypot() - x / x.hypot()
    };
    if d.hypot() < 1e-9 {
        return;
    }
    let d = d / d.hypot();
    if joint == Some(Joint::Mirrored) {
        let l = (lx + ly) / 2.0;
        (lx, ly) = (l, l);
    }
    a.before = arr(at - d * lx);
    a.after = arr(at + d * ly);
    a.joint = joint.unwrap_or(Joint::Smooth);
}

/// Move a handle; the other one follows as the point's kind asks.
pub fn move_handle(a: &mut Anchor, after: bool, to: P2, free: bool) {
    if free {
        a.joint = Joint::Corner;
    }
    let at = pt(a.at);
    let d = pt(to) - at;
    let (own, other) = if after {
        (&mut a.after, &mut a.before)
    } else {
        (&mut a.before, &mut a.after)
    };
    *own = to;
    let l = match a.joint {
        Joint::Corner => return,
        Joint::Smooth => (pt(*other) - at).hypot(),
        Joint::Mirrored => d.hypot(),
    };
    if d.hypot() > 1e-9 {
        *other = arr(at - d / d.hypot() * l);
    }
}

/// Pull a segment at `t` by `d`, by moving its handles only.
pub fn bend(c: &mut Contour, i: usize, t: f64, d: P2) {
    let n = c.nodes.len();
    let j = (i + 1) % n;
    if straight(c, i) {
        // A line becomes the same line as a curve first.
        let s = segment(c, i);
        c.nodes[i].after = arr(s.p0.lerp(s.p3, 1.0 / 3.0));
        c.nodes[j].before = arr(s.p0.lerp(s.p3, 2.0 / 3.0));
    }
    let t = t.clamp(0.05, 0.95);
    // Near an end mostly the handle of that end moves.
    let w = if t <= 1.0 / 6.0 {
        0.0
    } else if t <= 0.5 {
        ((6.0 * t - 1.0) / 2.0).powi(3) / 2.0
    } else if t <= 5.0 / 6.0 {
        (1.0 - ((6.0 * (1.0 - t) - 1.0) / 2.0).powi(3)) / 2.0 + 0.5
    } else {
        1.0
    };
    let s = 1.0 - t;
    let (x, y) = ((1.0 - w) / (3.0 * t * s * s), w / (3.0 * t * t * s));
    let by = |p: P2, k: f64| [p[0] + d[0] * k, p[1] + d[1] * k];
    let (a, b) = (by(c.nodes[i].after, x), by(c.nodes[j].before, y));
    move_handle(&mut c.nodes[i], true, a, false);
    move_handle(&mut c.nodes[j], false, b, false);
}

pub fn reverse(c: &mut Contour) {
    c.nodes.reverse();
    for n in &mut c.nodes {
        std::mem::swap(&mut n.before, &mut n.after);
    }
}

/// Cut paths at points: closed parts open there, open ones fall into two.
pub fn cut(v: &mut Vec<Contour>, spots: &[Spot]) -> usize {
    let mut out = Vec::new();
    let mut n = 0;
    for (part, mut c) in std::mem::take(v).into_iter().enumerate() {
        let mut at: Vec<usize> = spots
            .iter()
            .filter(|s| s.0 == part && s.1 < c.nodes.len())
            .map(|s| s.1)
            .collect();
        at.sort_unstable();
        at.dedup();
        if c.closed && !at.is_empty() {
            c.nodes.rotate_left(at[0]);
            c.nodes.push(c.nodes[0]);
            c.closed = false;
            n += 1;
            let first = at[0];
            at = at[1..].iter().map(|i| i - first).collect();
        }
        for i in at.into_iter().rev().filter(|i| *i > 0) {
            if i + 1 < c.nodes.len() {
                let mut tail = c.nodes.split_off(i);
                c.nodes.push(tail[0]);
                loosen(&mut tail);
                out.push(Contour {
                    nodes: tail,
                    closed: false,
                });
                n += 1;
            }
        }
        if !c.closed {
            loosen(&mut c.nodes);
        }
        out.push(c);
    }
    *v = out;
    n
}
/// The ends of an open part have no handles outwards.
fn loosen(nodes: &mut [Anchor]) {
    if let Some(f) = nodes.first_mut() {
        (f.before, f.joint) = (f.at, Joint::Corner);
    }
    if let Some(l) = nodes.last_mut() {
        (l.after, l.joint) = (l.at, Joint::Corner);
    }
}

fn is_end(c: &Contour, i: usize) -> bool {
    !c.closed && (i == 0 || i + 1 == c.nodes.len())
}

/// Connect two ends: into one point if they lie within `near`, else with a line. False if they are not ends.
pub fn join(v: &mut Vec<Contour>, a: Spot, b: Spot, near: f64) -> bool {
    let fits = |s: Spot| v.get(s.0).is_some_and(|c| s.1 < c.nodes.len() && is_end(c, s.1));
    if a == b || !fits(a) || !fits(b) {
        return false;
    }
    let weld = |x: &Anchor, y: &Anchor| {
        let at = [(x.at[0] + y.at[0]) / 2.0, (x.at[1] + y.at[1]) / 2.0];
        let by = |h: P2, o: P2| [h[0] + at[0] - o[0], h[1] + at[1] - o[1]];
        Anchor {
            at,
            before: by(x.before, x.at),
            after: by(y.after, y.at),
            joint: Joint::Corner,
        }
    };
    let close = |x: &Anchor, y: &Anchor| (pt(x.at) - pt(y.at)).hypot() <= near;
    if a.0 == b.0 {
        let c = &mut v[a.0];
        if c.nodes.len() < 3 {
            return false;
        }
        c.closed = true;
        let l = c.nodes[c.nodes.len() - 1];
        if close(&l, &c.nodes[0]) {
            c.nodes[0] = weld(&l, &c.nodes[0]);
            c.nodes.pop();
        }
        return true;
    }
    // The first part has to end where the second begins.
    if a.1 == 0 {
        reverse(&mut v[a.0]);
    }
    let mut tail = v[b.0].clone();
    if b.1 != 0 {
        reverse(&mut tail);
    }
    let c = &mut v[a.0];
    let l = c.nodes[c.nodes.len() - 1];
    if close(&l, &tail.nodes[0]) {
        c.nodes.pop();
        tail.nodes[0] = weld(&l, &tail.nodes[0]);
    }
    c.nodes.append(&mut tail.nodes);
    v.remove(b.0);
    true
}

pub fn length(v: &[Contour]) -> f64 {
    contours_path(v).perimeter(1e-3)
}

/// A line cuts closed areas in two; open paths are cut where it crosses them.
pub fn knife(p: &kurbo::BezPath, evenodd: bool, line: &[P2]) -> Result<Vec<kurbo::BezPath>, String> {
    let (Some(a), Some(b)) = (line.first(), line.last()) else {
        return Ok(vec![p.clone()]);
    };
    let (a, b) = (pt(*a), pt(*b));
    let bounds = p.bounding_box();
    let far = 4.0 * (bounds.width() + bounds.height() + (a - bounds.center()).hypot() + (b - bounds.center()).hypot());
    let d = |from: Point, to: Point| {
        let v = to - from;
        if v.hypot() > 0.0 {
            v / v.hypot()
        } else {
            Vec2::new(1.0, 0.0)
        }
    };
    // The cut goes on straight beyond both ends, and around far outside: that is one side of it.
    let near = |i: usize| pt(line[i.min(line.len() - 1)]);
    let (u, w) = (d(near(1), a), d(near(line.len().saturating_sub(2)), b));
    let all = d(a, b);
    let side = Vec2::new(-all.y, all.x);
    let mut one = kurbo::BezPath::new();
    one.move_to(a + u * far);
    line.iter().for_each(|q| one.line_to(pt(*q)));
    one.line_to(b + w * far);
    one.line_to(b + w * far + side * far * 4.0);
    one.line_to(a + u * far + side * far * 4.0);
    one.close_path();
    let cells = crate::combine::cells(&[(p.clone(), evenodd), (one, false)])?;
    Ok(cells.into_iter().filter(|c| c.within[0] == 0).map(|c| c.path).collect())
}

/// Where a line crosses the open parts of a path, they are cut.
pub fn cut_open(v: &mut Vec<Contour>, line: &[P2]) -> usize {
    let mut n = 0;
    let mut out = Vec::new();
    for mut c in std::mem::take(v) {
        if c.closed {
            out.push(c);
            continue;
        }
        let mut at = Vec::new();
        let mut i = 0;
        while i < segments(&c) {
            let s = kurbo::PathSeg::Cubic(segment(&c, i));
            let mut ts: Vec<f64> = line
                .windows(2)
                .flat_map(|l| s.intersect_line(kurbo::Line::new(pt(l[0]), pt(l[1]))))
                .map(|x| x.segment_t)
                .filter(|t| (1e-6..=1.0 - 1e-6).contains(t))
                .collect();
            ts.sort_by(f64::total_cmp);
            let line = straight(&c, i);
            let mut from = 0.0;
            for t in ts {
                // A line as a curve runs through its parameter unevenly.
                let t = if line { 3.0 * t * t * (1.0 - t) + t * t * t } else { t };
                if t - from > 1e-6 {
                    i = insert(&mut c, i, (t - from) / (1.0 - from));
                    at.push(i);
                    from = t;
                }
            }
            i += 1;
        }
        let mut v = vec![c];
        n += cut(&mut v, &at.iter().map(|i| (0, *i)).collect::<Vec<_>>());
        out.append(&mut v);
    }
    *v = out;
    n
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::geometry::contours;

    fn circle() -> Contour {
        contours(&kurbo::Circle::new((0.0, 0.0), 10.0).to_path(0.01)).remove(0)
    }
    fn open(v: &[P2]) -> Contour {
        Contour {
            nodes: v.iter().map(|p| Anchor::corner(p[0], p[1])).collect(),
            closed: false,
        }
    }
    fn area(v: &[Contour]) -> f64 {
        contours_path(v).area().abs()
    }

    #[test]
    fn points_come_and_go_without_changing_the_shape() {
        let mut v = vec![circle()];
        let (n, before) = (v[0].nodes.len(), area(&v));
        let near = nearest(&v, [20.0, 21.0]).unwrap();
        assert!(
            (near.at[0] - 6.9).abs() < 0.2 && (near.distance - 19.0).abs() < 0.1,
            "{near:?}"
        );
        let at = insert(&mut v[0], near.segment, near.t);
        assert!((area(&v) - before).abs() < 1e-9);
        assert_eq!(v[0].nodes[at].joint, Joint::Smooth);
        remove(&mut v, &[(0, at)]);
        assert_eq!(v[0].nodes.len(), n);
        assert!((area(&v) - before).abs() < 0.05, "{} {before}", area(&v));
        let mut l = vec![open(&[[0.0, 0.0], [10.0, 0.0], [20.0, 5.0]])];
        let near = nearest(&l, [2.5, 3.0]).unwrap();
        assert_eq!((near.segment, near.t, near.distance), (0, 0.25, 3.0));
        insert(&mut l[0], 0, 0.25);
        assert_eq!(l[0].nodes[1].at, [2.5, 0.0]);
        remove(&mut l, &[(0, 0), (0, 1), (0, 2)]);
        assert!(l.is_empty(), "one point is no path");
    }
    #[test]
    fn a_hand_drawn_line_becomes_few_curves() {
        let round: Vec<P2> = (0..200)
            .map(|i| {
                let a = i as f64 / 200.0 * std::f64::consts::TAU;
                [100.0 * a.cos() + (i as f64 * 1.7).sin() * 0.3, 100.0 * a.sin()]
            })
            .collect();
        let c = trace(&round, 1.0, true).unwrap();
        assert!(c.closed && c.nodes.len() <= 8, "{}", c.nodes.len());
        assert!((area(&[c]) - 31415.9).abs() < 200.0);
        let mut corner: Vec<P2> = (0..=50).map(|i| [i as f64, 0.0]).collect();
        corner.extend((1..=50).map(|i| [50.0, i as f64]));
        let c = trace(&corner, 0.5, false).unwrap();
        assert_eq!(
            c.nodes.iter().map(|n| n.at).collect::<Vec<_>>(),
            [[0.0, 0.0], [50.0, 0.0], [50.0, 50.0]]
        );
        assert!(trace(&[[1.0, 1.0], [1.0, 1.0]], 1.0, false).is_none());
    }
    #[test]
    fn simplifying_keeps_the_shape() {
        let mut c = circle();
        for i in (0..c.nodes.len()).rev() {
            insert(&mut c, i, 0.3);
            insert(&mut c, i, 0.6);
        }
        let v = [c];
        let s = simplify(&v, 0.1);
        assert!(s[0].nodes.len() < v[0].nodes.len() / 2, "{}", s[0].nodes.len());
        assert!((area(&s) - area(&v)).abs() < 4.0);
    }
    #[test]
    fn cutting_and_joining() {
        let mut v = vec![circle()];
        let all = length(&v);
        assert_eq!(cut(&mut v, &[(0, 0), (0, 2)]), 2);
        assert_eq!(v.len(), 2);
        assert!((length(&v) - all).abs() < 1e-6);
        let last = v[1].nodes.len() - 1;
        assert!(!join(&mut v, (0, 1), (1, 0), 0.1), "the middle is no end");
        assert!(join(&mut v, (0, 0), (1, last), 0.1) || join(&mut v, (0, 0), (1, 0), 0.1));
        assert_eq!(v.len(), 1);
        let last = v[0].nodes.len() - 1;
        assert!(join(&mut v, (0, last), (0, 0), 0.1));
        assert!(v[0].closed && (length(&v) - all).abs() < 1e-3, "{} {all}", length(&v));
        let mut far = vec![open(&[[0.0, 0.0], [1.0, 0.0]]), open(&[[5.0, 5.0], [3.0, 0.0]])];
        assert!(join(&mut far, (0, 1), (1, 1), 0.1));
        assert_eq!(
            far[0].nodes.iter().map(|n| n.at[0]).collect::<Vec<_>>(),
            [0.0, 1.0, 3.0, 5.0]
        );
    }
    #[test]
    fn a_knife_goes_through() {
        let sq = kurbo::Rect::new(0.0, 0.0, 10.0, 10.0).to_path(0.1);
        let v = knife(&sq, false, &[[3.0, -1.0], [3.0, 4.0]]).unwrap();
        let mut a: Vec<f64> = v.iter().map(|p| p.area().abs().round()).collect();
        a.sort_by(f64::total_cmp);
        assert_eq!(a, [30.0, 70.0]);
        assert_eq!(knife(&sq, false, &[[20.0, -1.0], [20.0, 4.0]]).unwrap().len(), 1);
        let mut l = vec![open(&[[0.0, 0.0], [10.0, 0.0]])];
        assert_eq!(cut_open(&mut l, &[[2.0, -1.0], [2.0, 1.0], [6.0, 1.0], [6.0, -1.0]]), 2);
        let mut x: Vec<f64> = l
            .iter()
            .map(|c| (length(std::slice::from_ref(c)) * 1e6).round() / 1e6)
            .collect();
        x.sort_by(f64::total_cmp);
        assert_eq!(x, [2.0, 4.0, 4.0]);
    }
    #[test]
    fn handles_follow_the_kind_of_point() {
        let mut c = open(&[[0.0, 0.0], [10.0, 10.0], [20.0, 0.0]]);
        set_joint(&mut c, 1, None);
        let n = c.nodes[1];
        assert!((n.before[1] - 10.0).abs() < 1e-9 && n.after[0] > 14.0 && n.joint == Joint::Smooth);
        move_handle(&mut c.nodes[1], true, [10.0, 20.0], false);
        assert!((c.nodes[1].before[0] - 10.0).abs() < 1e-9 && c.nodes[1].before[1] < 10.0);
        move_handle(&mut c.nodes[1], true, [30.0, 10.0], true);
        assert!(c.nodes[1].before[1] < 10.0 && c.nodes[1].joint == Joint::Corner);
        let mut l = open(&[[0.0, 0.0], [9.0, 0.0]]);
        bend(&mut l, 0, 0.5, [0.0, 3.0]);
        assert!((segment(&l, 0).eval(0.5).y - 3.0).abs() < 1e-9);
    }
}
