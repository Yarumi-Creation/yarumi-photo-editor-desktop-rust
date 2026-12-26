//! What a group draws when it is more than the objects in it: blends, copies and charts, and nets that bend a whole
//! group. The objects in the group stay as they are.

use crate::geometry::{affine, bounds, contours, contours_path, copies, path};
use crate::live::{bender, through};
use crate::nodes::{length, reverse, segment, segments};
use kurbo::{Affine, BezPath, ParamCurve, ParamCurveArclen, ParamCurveDeriv, Point, Rect, Shape, Vec2};
use std::ops::Deref;
use std::sync::{Arc, Mutex};
use yarumi_document::art::{
    self, Contour, Copies, Effect, Figure, Kind, Look, MAX_COPIES, Make, Object, Paint, Place, What,
};

/// The objects a group draws.
pub enum Held<'a> {
    Own(&'a [Arc<Object>]),
    Made(Arc<Vec<Arc<Object>>>),
}
impl Deref for Held<'_> {
    type Target = [Arc<Object>];
    fn deref(&self) -> &Self::Target {
        match self {
            Held::Own(v) => v,
            Held::Made(v) => v,
        }
    }
}

fn is_plain(o: &Object) -> bool {
    matches!(o.kind, Kind::Group(_)) && o.combine.is_none()
}
/// Whether effects bend a group as a whole. Moved copies count then too, as the order of both matters.
pub fn bends(o: &Object) -> bool {
    is_plain(o) && o.effects.iter().any(|e| e.on && is_bend(&e.what))
}
pub fn is_bend(w: &What) -> bool {
    matches!(
        w,
        What::Net { .. } | What::Corners(_) | What::Twist { .. } | What::Wave { .. } | What::Bulge { .. }
    )
}
/// Whether a group draws anything but what it holds.
pub fn is_made(o: &Object) -> bool {
    is_plain(o) && (o.make.is_some() || bends(o))
}

type Known = (Vec<Arc<Object>>, Option<Arc<Make>>, Vec<Effect>, Arc<Vec<Arc<Object>>>);
/// The last results: they are asked for with every drawing and every click.
static KNOWN: Mutex<Vec<Known>> = Mutex::new(Vec::new());

pub fn held(o: &Object) -> Held<'_> {
    let own = o.children();
    if !is_made(o) {
        return Held::Own(own);
    }
    let effects: Vec<Effect> = if bends(o) {
        let live = |e: &&Effect| e.on && (is_bend(&e.what) || matches!(e.what, What::Repeat { .. }));
        o.effects.iter().filter(live).cloned().collect()
    } else {
        Vec::new()
    };
    let same = |k: &Known| {
        k.1 == o.make && k.2 == effects && k.0.len() == own.len() && k.0.iter().zip(own).all(|(a, b)| Arc::ptr_eq(a, b))
    };
    let lock = || KNOWN.lock().unwrap_or_else(|e| e.into_inner());
    if let Some(k) = lock().iter().find(|k| same(k)) {
        return Held::Made(k.3.clone());
    }
    let mut v = match o.make.as_deref() {
        None => own.to_vec(),
        Some(Make::Blend { steps, along }) => blend(own, *steps, *along),
        Some(Make::Copies(c)) => many(own, c),
        Some(Make::Chart(c)) => crate::chart::objects(c),
    };
    for e in &effects {
        let Some(r) = box_of(&v) else { break };
        if let Some(f) = bender(&e.what, r) {
            let fine = r.width().hypot(r.height()) * 2e-4;
            v = v
                .iter()
                .map(|o| Arc::new(bent(o, Affine::IDENTITY, &*f, fine)))
                .collect();
        } else {
            v = crate::live::copies(&e.what, r).iter().map(|m| moved(&v, *m)).collect();
        }
    }
    let v = Arc::new(v);
    let mut k = lock();
    k.insert(0, (own.to_vec(), o.make.clone(), effects, v.clone()));
    k.truncate(32);
    Held::Made(v)
}

/// The box that an object's effect number `i` works on, in the object's own coordinates.
pub fn before(o: &Object, i: usize) -> Option<Rect> {
    let mut o = o.clone();
    o.effects.truncate(i);
    if !is_plain(&o) {
        return path(&o).map(|p| p.bounding_box());
    }
    // Copies made by an effect only count as contents where something bends.
    let what = What::Bulge { by: 0.0 };
    o.effects.push(Effect { on: true, what });
    box_of(&held(&o))
}

fn box_of(v: &[Arc<Object>]) -> Option<Rect> {
    v.iter()
        .filter_map(|o| bounds(o, Affine::IDENTITY))
        .reduce(|a, b| a.union(b))
}
fn moved(v: &[Arc<Object>], m: Affine) -> Arc<Object> {
    let mut g = Object::new(Kind::Group(v.to_vec()));
    g.xform = m.as_coeffs();
    Arc::new(g)
}

/// Fills and strokes for an outline that went through `m`.
fn looks(l: &[Look], m: Affine) -> Vec<Look> {
    let k = m.determinant().abs().sqrt();
    let mut l = l.to_vec();
    for l in &mut l {
        place(&mut l.paint, m);
        if let Place::Stroke(p) = &mut l.place
            && !p.fixed
        {
            p.width *= k;
            p.dash_offset *= k;
            p.dash.iter_mut().for_each(|d| *d *= k);
        }
    }
    l
}
/// Take a paint along with what it is on.
pub fn place(p: &mut Paint, m: Affine) {
    match p {
        Paint::Flat(_) => {}
        Paint::Ramp(r) => r.xform = (m * affine(&r.xform)).as_coeffs(),
        Paint::Tile(t) => {
            let t = Arc::make_mut(t);
            t.xform = (m * affine(&t.xform)).as_coeffs();
        }
        Paint::Net(n) => {
            let turn = Affine::new({
                let c = m.as_coeffs();
                [c[0], c[1], c[2], c[3], 0.0, 0.0]
            });
            let go = |m: Affine, p: [f64; 2]| {
                let q = m * Point::new(p[0], p[1]);
                [q.x, q.y]
            };
            for k in &mut Arc::make_mut(n).knots {
                k.at = go(m, k.at);
                k.arms = k.arms.map(|a| a.map(|a| go(turn, a)));
            }
        }
    }
}
fn pixels(o: &Object) -> Vec<Effect> {
    let keep = |e: &&Effect| e.on && !crate::live::is_outline(&e.what);
    o.effects.iter().filter(keep).cloned().collect()
}

/// An object pulled through `f` after `m`. Pictures are moved and not bent.
fn bent(o: &Object, m: Affine, f: &dyn Fn(Point) -> Point, fine: f64) -> Object {
    let m = m * affine(&o.xform);
    let mut new = o.clone();
    new.xform = art::STILL;
    new.effects = pixels(o);
    (new.make, new.combine) = (None, None);
    for c in [&mut new.clip, &mut new.mask].into_iter().flatten() {
        *c = Arc::new(bent(c, m, f, fine));
    }
    if is_plain(o) {
        let inside = held(o);
        let all = copies(o);
        let all = all.iter().flat_map(|k| inside.iter().map(move |c| (c, m * *k)));
        new.kind = Kind::Group(all.map(|(c, m)| Arc::new(bent(c, m, f, fine))).collect());
    } else if let Kind::Picture(p) = &o.kind {
        let c = m * Point::new(p.w / 2.0, p.h / 2.0);
        new.xform = (Affine::translate(f(c) - c) * m).as_coeffs();
    } else {
        let p = m * path(o).unwrap_or_default();
        new.kind = Kind::Shape(Figure::Path(contours(&through(&p, f, fine))));
        new.looks = looks(&o.looks, m);
    }
    new
}

// ---- Copies -------------------------------------------------------------------------------------------------------

/// Points along a line at shares of its length, with the direction there.
fn spots(line: &Object, at: impl Iterator<Item = f64>) -> Vec<(Point, Vec2)> {
    let p = affine(&line.xform) * path(line).unwrap_or_default();
    let v = contours(&p);
    let Some(c) = v.first() else { return Vec::new() };
    let segs: Vec<_> = (0..segments(c)).map(|i| segment(c, i)).collect();
    let lens: Vec<f64> = segs.iter().map(|s| s.arclen(1e-3)).collect();
    let all: f64 = lens.iter().sum();
    at.filter_map(|t| {
        let mut left = t.clamp(0.0, 1.0) * all;
        let mut i = 0;
        while i + 1 < segs.len() && left > lens[i] {
            left -= lens[i];
            i += 1;
        }
        let s = segs.get(i)?;
        let k = s.inv_arclen(left.min(lens[i]), 1e-3);
        let d = s.deriv().eval(k.clamp(1e-3, 1.0 - 1e-3)).to_vec2();
        Some((s.eval(k), d))
    })
    .collect()
}
fn is_loop(line: &Object) -> bool {
    contours(&path(line).unwrap_or_default())
        .first()
        .is_some_and(|c| c.closed)
}
/// Shares of a line for `n` things on it; a loop has no end of its own.
fn shares(n: u32, closed: bool) -> impl Iterator<Item = f64> {
    let all = if closed { n } else { n.saturating_sub(1) }.max(1) as f64;
    (0..n).map(move |i| i as f64 / all)
}

fn many(own: &[Arc<Object>], c: &Copies) -> Vec<Arc<Object>> {
    let (own, line) = match (c, own.split_last()) {
        (Copies::Line { .. }, Some((l, rest))) if !rest.is_empty() => (rest, Some(l)),
        _ => (own, None),
    };
    let Some(r) = box_of(own) else { return own.to_vec() };
    let mid = r.center();
    let put: Vec<Affine> = match c {
        Copies::Grid {
            columns,
            rows,
            x,
            y,
            shift,
        } => (0..*rows)
            .flat_map(|j| {
                let off = if j % 2 == 1 { shift * x } else { 0.0 };
                (0..*columns).map(move |i| Affine::translate((i as f64 * x + off, j as f64 * y)))
            })
            .take(MAX_COPIES as usize)
            .collect(),
        Copies::Ring { n, r, sweep, turn } => {
            let c = mid + Vec2::new(0.0, *r);
            shares((*n).min(MAX_COPIES), sweep.abs() >= 360.0)
                .map(|t| {
                    let m = Affine::rotate_about((t * sweep).to_radians(), c);
                    if *turn { m } else { Affine::translate(m * mid - mid) }
                })
                .collect()
        }
        Copies::Mirror { across, down, gap } => {
            let flip = |on: bool, x: bool| {
                let (a, k) = if x {
                    ((2.0 * r.x1 + gap, 0.0), (-1.0, 1.0))
                } else {
                    ((0.0, 2.0 * r.y1 + gap), (1.0, -1.0))
                };
                on.then(|| Affine::translate(a) * Affine::scale_non_uniform(k.0, k.1))
            };
            let mut v = vec![Affine::IDENTITY];
            for m in [flip(*across, true), flip(*down, false)].into_iter().flatten() {
                v.extend(v.clone().into_iter().map(|n| m * n));
            }
            v
        }
        Copies::Line { n, turn } => line.map_or(vec![Affine::IDENTITY], |l| {
            spots(l, shares((*n).min(MAX_COPIES), is_loop(l)))
                .into_iter()
                .map(|(p, d)| {
                    let a = if *turn { d.atan2() } else { 0.0 };
                    Affine::translate(p.to_vec2()) * Affine::rotate(a) * Affine::translate(-mid.to_vec2())
                })
                .collect()
        }),
    };
    put.iter().map(|m| moved(own, *m)).collect()
}

// ---- Blends -------------------------------------------------------------------------------------------------------

fn mix(a: f64, b: f64, t: f64) -> f64 {
    a + (b - a) * t
}
fn mix2(a: [f64; 2], b: [f64; 2], t: f64) -> [f64; 2] {
    [mix(a[0], b[0], t), mix(a[1], b[1], t)]
}
fn mix_color(a: [f32; 4], b: [f32; 4], t: f64) -> [f32; 4] {
    std::array::from_fn(|i| a[i] + (b[i] - a[i]) * t as f32)
}

fn blend(own: &[Arc<Object>], steps: u32, along: bool) -> Vec<Arc<Object>> {
    let (keys, line) = match own.split_last() {
        Some((l, rest)) if along && rest.len() > 1 => (rest, Some(l)),
        _ => (own, None),
    };
    let steps = steps.min(art::MAX_STEPS);
    let mut v = Vec::new();
    for (i, a) in keys.iter().enumerate() {
        v.push(a.clone());
        if let Some(b) = keys.get(i + 1) {
            v.extend((1..=steps).filter_map(|k| between(a, b, k as f64 / (steps + 1) as f64).map(Arc::new)));
        }
    }
    if let Some(l) = line {
        let to = spots(l, shares(v.len() as u32, is_loop(l)));
        for (o, (p, _)) in v.iter_mut().zip(to) {
            if let Some(r) = bounds(o, Affine::IDENTITY) {
                let o = Arc::make_mut(o);
                o.xform = (Affine::translate(p - r.center()) * affine(&o.xform)).as_coeffs();
            }
        }
    }
    v
}

/// An object's middle and angle on the page, and the way from its own coordinates to upright ones around the middle.
fn stand(o: &Object) -> Option<(Point, f64, Affine)> {
    let m = affine(&o.xform);
    let mut still = o.clone();
    still.xform = art::STILL;
    let c = m * bounds(&still, Affine::IDENTITY)?.center();
    let k = m.as_coeffs();
    let angle = k[1].atan2(k[0]);
    Some((c, angle, Affine::rotate(-angle) * Affine::translate(-c.to_vec2()) * m))
}

/// The object at `t` on the way from one to another; nothing for pictures that differ.
pub fn between(a: &Object, b: &Object, t: f64) -> Option<Object> {
    let ((ca, ta, ma), (cb, tb, mb)) = (stand(a)?, stand(b)?);
    // The shorter way round.
    let turn = (tb - ta + std::f64::consts::PI).rem_euclid(std::f64::consts::TAU) - std::f64::consts::PI;
    let near = if t < 0.5 { a } else { b };
    let near_m = if t < 0.5 { ma } else { mb };
    let mut o = near.clone();
    o.id = 0;
    (o.make, o.combine, o.symbol) = (None, None, None);
    o.opacity = mix(a.opacity as f64, b.opacity as f64, t) as f32;
    o.xform = (Affine::translate(ca.lerp(cb, t).to_vec2()) * Affine::rotate(ta + turn * t)).as_coeffs();
    for c in [&mut o.clip, &mut o.mask].into_iter().flatten() {
        let c = Arc::make_mut(c);
        c.xform = (near_m * affine(&c.xform)).as_coeffs();
    }
    o.effects = pixels(near);
    if let (fa, fb) = (pixels(a), pixels(b))
        && fa.len() == fb.len()
    {
        for (o, (x, y)) in o.effects.iter_mut().zip(fa.iter().zip(&fb)) {
            if let (What::Pixels(o), What::Pixels(x), What::Pixels(y)) = (&mut o.what, &x.what, &y.what)
                && x.kind == y.kind
            {
                for (o, (x, y)) in o.params.iter_mut().zip(x.params.iter().zip(&y.params)) {
                    *o = mix(*x as f64, *y as f64, t) as f32;
                }
                for (o, (x, y)) in o.colors.iter_mut().zip(x.colors.iter().zip(&y.colors)) {
                    *o = std::array::from_fn(|i| x[i] + (y[i] - x[i]) * t as f32);
                }
            }
        }
    }
    if is_plain(a) || is_plain(b) {
        // One object against a group counts as a group of one.
        let inside = |o: &Object, m: Affine| -> Vec<Object> {
            if is_plain(o) {
                let many = copies(o);
                let all = held(o);
                let all = many.iter().flat_map(|k| all.iter().map(move |c| (c, *k)));
                return all
                    .map(|(c, k)| Object {
                        xform: (m * k * affine(&c.xform)).as_coeffs(),
                        ..(**c).clone()
                    })
                    .collect();
            }
            let mut one = o.clone();
            (one.xform, one.opacity, one.clip, one.mask) = (m.as_coeffs(), 1.0, None, None);
            vec![one]
        };
        let (x, y) = (inside(a, ma), inside(b, mb));
        let mut v: Vec<Arc<Object>> = Vec::new();
        for i in 0..x.len().max(y.len()) {
            let fade = |o: &Object, k: f64| {
                let mut o = o.clone();
                o.opacity *= k as f32;
                Some(o)
            };
            v.extend(match (x.get(i), y.get(i)) {
                (Some(x), Some(y)) => between(x, y, t).map(Arc::new),
                (Some(x), None) => fade(x, 1.0 - t).map(Arc::new),
                (None, Some(y)) => fade(y, t).map(Arc::new),
                _ => None,
            });
        }
        o.kind = Kind::Group(v);
        o.looks.clear();
        return Some(o);
    }
    if let (Kind::Picture(p), Kind::Picture(q)) = (&a.kind, &b.kind) {
        if !Arc::ptr_eq(&p.data, &q.data) && p.data != q.data {
            return None;
        }
        let (x, y) = (ma.as_coeffs(), mb.as_coeffs());
        let (pw, ph) = (p.w / q.w.max(1e-9), p.h / q.h.max(1e-9));
        // Both measured in the first one's own size.
        let y = [y[0] / pw, y[1] / pw, y[2] / ph, y[3] / ph, y[4], y[5]];
        let m = Affine::new(std::array::from_fn(|i| mix(x[i], y[i], t)));
        o.kind = a.kind.clone();
        o.xform = (affine(&o.xform) * m).as_coeffs();
        return Some(o);
    }
    if matches!(a.kind, Kind::Picture(_)) || matches!(b.kind, Kind::Picture(_)) {
        return None;
    }
    let (p, q) = (ma * path(a)?, mb * path(b)?);
    o.kind = Kind::Shape(Figure::Path(contours(&morph(&p, &q, t))));
    o.looks = mix_looks(&looks(&a.looks, ma), &looks(&b.looks, mb), t);
    Some(o)
}

fn mix_looks(a: &[Look], b: &[Look], t: f64) -> Vec<Look> {
    let of = |v: &[Look], pen: bool| -> Vec<Look> {
        v.iter().filter(|l| l.on && l.pen().is_some() == pen).cloned().collect()
    };
    let mut out = Vec::new();
    for pen in [false, true] {
        let (x, y) = (of(a, pen), of(b, pen));
        for i in 0..x.len().max(y.len()) {
            out.push(match (x.get(i), y.get(i)) {
                (Some(x), Some(y)) => mix_look(x, y, t),
                (Some(x), None) => Look {
                    opacity: x.opacity * (1.0 - t) as f32,
                    ..x.clone()
                },
                (None, Some(y)) => Look {
                    opacity: y.opacity * t as f32,
                    ..y.clone()
                },
                _ => continue,
            });
        }
    }
    out
}
fn mix_look(a: &Look, b: &Look, t: f64) -> Look {
    let mut l = if t < 0.5 { a.clone() } else { b.clone() };
    l.swatch = None;
    l.opacity = mix(a.opacity as f64, b.opacity as f64, t) as f32;
    l.paint = mix_paint(&a.paint, &b.paint, t);
    if let (Place::Stroke(o), Place::Stroke(p), Place::Stroke(q)) = (&mut l.place, &a.place, &b.place) {
        o.width = mix(p.width, q.width, t);
        o.dash_offset = mix(p.dash_offset, q.dash_offset, t);
        if p.dash.len() == q.dash.len() {
            o.dash = p.dash.iter().zip(&q.dash).map(|(x, y)| mix(*x, *y, t)).collect();
        }
        if p.widths.len() == q.widths.len() {
            o.widths = p.widths.iter().zip(&q.widths).map(|(x, y)| mix2(*x, *y, t)).collect();
        }
    }
    l
}
fn mix_paint(a: &Paint, b: &Paint, t: f64) -> Paint {
    match (a, b) {
        (Paint::Flat(x), Paint::Flat(y)) => Paint::Flat(mix_color(*x, *y, t)),
        // One colour is a gradient whose stops are all alike.
        (Paint::Flat(x), Paint::Ramp(r)) | (Paint::Ramp(r), Paint::Flat(x)) => {
            let k = if matches!(a, Paint::Flat(_)) { 1.0 - t } else { t };
            let mut r = r.clone();
            r.stops.iter_mut().for_each(|s| s.color = mix_color(s.color, *x, k));
            Paint::Ramp(r)
        }
        (Paint::Ramp(x), Paint::Ramp(y)) if x.kind == y.kind && x.stops.len() == y.stops.len() => {
            let mut r = if t < 0.5 { x.clone() } else { y.clone() };
            for (o, (x, y)) in r.stops.iter_mut().zip(x.stops.iter().zip(&y.stops)) {
                o.at = mix(x.at as f64, y.at as f64, t) as f32;
                o.color = mix_color(x.color, y.color, t);
            }
            r.xform = std::array::from_fn(|i| mix(x.xform[i], y.xform[i], t));
            Paint::Ramp(r)
        }
        (Paint::Net(x), Paint::Net(y)) if x.cells == y.cells => {
            let mut n = (**x).clone();
            for (o, y) in n.knots.iter_mut().zip(&y.knots) {
                o.at = mix2(o.at, y.at, t);
                o.color = mix_color(o.color, y.color, t);
                o.arms = match (o.arms, y.arms) {
                    (Some(p), Some(q)) => Some(std::array::from_fn(|i| mix2(p[i], q[i], t))),
                    _ => None,
                };
            }
            Paint::Net(Arc::new(n))
        }
        _ => (if t < 0.5 { a } else { b }).clone(),
    }
}

/// An outline between two others. Contours are matched by size; those without a partner shrink away.
pub fn morph(a: &BezPath, b: &BezPath, t: f64) -> BezPath {
    let sorted = |p: &BezPath| {
        let mut v = contours(p);
        let size = |c: &Contour| {
            let r = contours_path(std::slice::from_ref(c)).bounding_box();
            r.width() * r.height() + length(std::slice::from_ref(c)) * 1e-6
        };
        v.sort_by(|x, y| size(y).total_cmp(&size(x)));
        v
    };
    let (x, mut y) = (sorted(a), sorted(b));
    let area = |c: &Contour| contours_path(std::slice::from_ref(c)).area();
    if let (Some(p), Some(q)) = (x.first(), y.first())
        && p.closed
        && q.closed
        && area(p) * area(q) < 0.0
    {
        y.iter_mut().for_each(reverse);
    }
    let shrunk = |c: &Contour, k: f64| {
        let m = contours_path(std::slice::from_ref(c)).bounding_box().center();
        let at = |p: [f64; 2]| [mix(m.x, p[0], k), mix(m.y, p[1], k)];
        Contour {
            nodes: c.nodes.iter().map(|n| n.map(at)).collect(),
            closed: c.closed,
        }
    };
    let v: Vec<Contour> = (0..x.len().max(y.len()))
        .filter_map(|i| match (x.get(i), y.get(i)) {
            (Some(p), Some(q)) => one(p, q, t),
            (Some(p), None) => Some(shrunk(p, 1.0 - t)),
            (None, Some(q)) => Some(shrunk(q, t)),
            _ => None,
        })
        .collect();
    contours_path(&v)
}

fn one(a: &Contour, b: &Contour, t: f64) -> Option<Contour> {
    let mut b = b.clone();
    let closed = a.closed && b.closed;
    let at = |c: &Contour, n: usize| -> Vec<Point> {
        let mut o = Object::new(Kind::Shape(Figure::Path(vec![c.clone()])));
        o.id = 0;
        spots(&o, (0..n).map(|i| i as f64 / n as f64))
            .iter()
            .map(|s| s.0)
            .collect()
    };
    const N: usize = 24;
    let p = at(a, N);
    let far = |q: &[Point]| p.iter().zip(q).map(|(a, b)| (*a - *b).hypot2()).sum::<f64>();
    if closed {
        // Starting at the corner that has the shortest ways.
        let n = b.nodes.len();
        // shortcut: only the first 200 corners are tried, sample instead when outlines have more.
        let best = (0..n.min(200)).min_by(|i, j| {
            let d = |i: usize| {
                let mut c = b.clone();
                c.nodes.rotate_left(i);
                far(&at(&c, N))
            };
            d(*i).total_cmp(&d(*j))
        })?;
        b.nodes.rotate_left(best);
    } else if !b.closed {
        let mut back = b.clone();
        reverse(&mut back);
        if far(&at(&back, N)) < far(&at(&b, N)) {
            b = back;
        }
    }
    let cut = |c: &Contour| {
        let segs: Vec<_> = (0..segments(c)).map(|i| segment(c, i)).collect();
        let lens: Vec<f64> = segs.iter().map(|s| s.arclen(1e-3)).collect();
        let all = lens.iter().sum::<f64>().max(1e-12);
        let mut sum = 0.0;
        let ends: Vec<f64> = lens
            .iter()
            .map(|l| {
                sum += l;
                sum / all
            })
            .collect();
        (segs, lens, ends)
    };
    let ((sa, la, ea), (sb, lb, eb)) = (cut(a), cut(&b));
    if sa.is_empty() || sb.is_empty() {
        return None;
    }
    // Places on both that become one point: corner to corner where there are as many, else also between corners.
    let pairs: Vec<(f64, f64)> = if sa.len() == sb.len() {
        ea.iter().copied().zip(eb.iter().copied()).collect()
    } else {
        let near = 0.4 / sa.len().max(sb.len()) as f64;
        let (mut i, mut j, mut v) = (0, 0, Vec::new());
        while i < ea.len() || j < eb.len() {
            let (x, y) = (ea.get(i).copied().unwrap_or(1.0), eb.get(j).copied().unwrap_or(1.0));
            let last = v.last().copied().unwrap_or((0.0, 0.0));
            if (x - y).abs() <= near && i < ea.len() && j < eb.len() && (i + 1 == ea.len()) == (j + 1 == eb.len()) {
                v.push((x, y));
                (i, j) = (i + 1, j + 1);
            } else if i + 1 < ea.len() && (x <= y || j + 1 >= eb.len()) {
                v.push((x, f64::max(x, last.1).min(eb.get(j).copied().unwrap_or(1.0))));
                i += 1;
            } else if j + 1 < eb.len() {
                v.push((f64::max(y, last.0).min(ea.get(i).copied().unwrap_or(1.0)), y));
                j += 1;
            } else {
                v.push((1.0, 1.0));
                break;
            }
        }
        v
    };
    let piece = |segs: &[kurbo::CubicBez], lens: &[f64], ends: &[f64], from: f64, to: f64| {
        let mid = (from + to) / 2.0;
        let i = ends.iter().position(|e| mid <= *e).unwrap_or(ends.len() - 1);
        let start = if i == 0 { 0.0 } else { ends[i - 1] };
        let all = lens.iter().sum::<f64>();
        let k = |t: f64| {
            let l = ((t - start) * all).clamp(0.0, lens[i]);
            if l <= lens[i] * 1e-9 {
                0.0
            } else if l >= lens[i] * (1.0 - 1e-9) {
                1.0
            } else {
                segs[i].inv_arclen(l, 1e-4)
            }
        };
        segs[i].subsegment(k(from)..k(to))
    };
    let mut p = BezPath::new();
    let (mut x, mut y) = (0.0, 0.0);
    for (i, (nx, ny)) in pairs.iter().enumerate() {
        let (c, d) = (piece(&sa, &la, &ea, x, *nx), piece(&sb, &lb, &eb, y, *ny));
        let l = |a: Point, b: Point| a.lerp(b, t);
        if i == 0 {
            p.move_to(l(c.p0, d.p0));
        }
        p.curve_to(l(c.p1, d.p1), l(c.p2, d.p2), l(c.p3, d.p3));
        (x, y) = (*nx, *ny);
    }
    if closed {
        p.close_path();
    }
    contours(&p).into_iter().next()
}

/// Lengths of what a group generates, scaled along with it. False when that cannot be said.
pub(crate) fn resize(m: &mut Arc<Make>, sx: f64, sy: f64) -> bool {
    let even = (sx - sy).abs() < 1e-9 * sx.max(sy);
    if !even && matches!(**m, Make::Copies(Copies::Ring { .. } | Copies::Line { .. })) {
        return false;
    }
    match Arc::make_mut(m) {
        Make::Copies(Copies::Grid { x, y, .. }) => (*x, *y) = (*x * sx, *y * sy),
        Make::Copies(Copies::Ring { r, .. }) => *r *= sx,
        Make::Copies(Copies::Mirror { gap, .. }) => *gap *= sx.min(sy),
        Make::Chart(c) => (c.w, c.h) = (c.w * sx, c.h * sy),
        Make::Copies(Copies::Line { .. }) | Make::Blend { .. } => {}
    }
    true
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rect(x: f64, y: f64, w: f64, h: f64, c: [f32; 4]) -> Object {
        let mut o = Object::new(Kind::Shape(Figure::Rect {
            w,
            h,
            corners: Default::default(),
        }));
        (o.xform[4], o.xform[5]) = (x, y);
        o.looks.push(Look::fill(Paint::Flat(c)));
        o
    }
    fn group(v: Vec<Object>, m: Make) -> Object {
        let mut g = Object::new(Kind::Group(v.into_iter().map(Arc::new).collect()));
        g.make = Some(Arc::new(m));
        g
    }

    #[test]
    fn blends_go_evenly_from_one_to_the_other() {
        let (a, b) = (
            rect(0.0, 0.0, 10.0, 10.0, [0.0, 0.0, 0.0, 1.0]),
            rect(100.0, 0.0, 30.0, 10.0, [1.0, 0.5, 0.0, 1.0]),
        );
        let g = group(vec![a, b], Make::Blend { steps: 3, along: false });
        let v = held(&g);
        assert_eq!(v.len(), 5);
        let r = bounds(&v[2], Affine::IDENTITY).unwrap();
        // Middles at 5 and 115, widths 10 and 30.
        assert!(
            (r.center().x - 60.0).abs() < 1e-6 && (r.width() - 20.0).abs() < 1e-6,
            "{r:?}"
        );
        assert_eq!(v[2].looks[0].paint, Paint::Flat([0.5, 0.25, 0.0, 1.0]));
        // Still a rectangle: four corners.
        let Kind::Shape(Figure::Path(c)) = &v[2].kind else {
            panic!()
        };
        assert_eq!(c[0].nodes.len(), 4);
        // Turned objects turn on the way instead of collapsing.
        let mut t = rect(0.0, 0.0, 10.0, 10.0, [0.0; 4]);
        t.xform = (Affine::translate((200.0, 0.0)) * Affine::rotate(std::f64::consts::PI * 0.9)).as_coeffs();
        let m = between(&rect(0.0, 0.0, 10.0, 10.0, [0.0; 4]), &t, 0.5).unwrap();
        assert!((path(&m).unwrap().area().abs() - 100.0).abs() < 1e-6);
    }

    #[test]
    fn outlines_with_different_corners_meet_both_ends() {
        use kurbo::{Circle, Shape as _};
        let sq = Rect::new(-50.0, -50.0, 50.0, 50.0).to_path(0.1);
        let ring = Circle::new((0.0, 0.0), 50.0).to_path(0.01);
        let star = crate::geometry::figure_path(&Figure::Polygon {
            r: 50.0,
            sides: 7,
            inner: 0.4,
        });
        for (a, b) in [(&sq, &ring), (&ring, &star), (&star, &sq)] {
            let area = |p: &BezPath| p.area().abs();
            assert!((area(&morph(a, b, 0.0)) - area(a)).abs() < area(a) * 1e-3);
            assert!((area(&morph(a, b, 1.0)) - area(b)).abs() < area(b) * 1e-3);
            let (lo, hi) = (area(a).min(area(b)), area(a).max(area(b)));
            let mid = area(&morph(a, b, 0.5));
            assert!(mid > lo * 0.6 && mid < hi * 1.1, "{lo} {mid} {hi}");
        }
    }

    #[test]
    fn copies_lie_where_they_should() {
        let dot = || rect(0.0, 0.0, 10.0, 10.0, [0.0; 4]);
        let size = |m: Make, v: Vec<Object>| {
            let g = group(v, m);
            (held(&g).len(), bounds(&g, Affine::IDENTITY).unwrap())
        };
        let grid = Copies::Grid {
            columns: 3,
            rows: 2,
            x: 20.0,
            y: 30.0,
            shift: 0.5,
        };
        assert_eq!(
            size(Make::Copies(grid), vec![dot()]),
            (6, Rect::new(0.0, 0.0, 60.0, 40.0))
        );
        let ring = Copies::Ring {
            n: 4,
            r: 50.0,
            sweep: 360.0,
            turn: true,
        };
        let (n, r) = size(Make::Copies(ring), vec![dot()]);
        assert!(n == 4 && (r.width() - 110.0).abs() < 1e-6 && (r.y0).abs() < 1e-6 && (r.y1 - 110.0).abs() < 1e-6);
        let mirror = Copies::Mirror {
            across: true,
            down: true,
            gap: 5.0,
        };
        assert_eq!(
            size(Make::Copies(mirror), vec![dot()]),
            (4, Rect::new(0.0, 0.0, 25.0, 25.0))
        );
        let line = Object::new(Kind::Shape(Figure::Line { x: 100.0, y: 0.0 }));
        let (n, r) = size(Make::Copies(Copies::Line { n: 5, turn: true }), vec![dot(), line]);
        assert!(n == 5 && r.x0 == -5.0 && (r.x1 - 105.0).abs() < 1e-3, "{r:?}");
    }

    #[test]
    fn a_group_bends_as_one() {
        let net = |f: &dyn Fn([f64; 2]) -> [f64; 2]| What::Net {
            cells: [2, 2],
            points: (0..9)
                .map(|i| f([(i % 3) as f64 / 2.0, (i / 3) as f64 / 2.0]))
                .collect(),
        };
        let mut g = Object::new(Kind::Group(vec![
            Arc::new(rect(0.0, 0.0, 10.0, 10.0, [0.0; 4])),
            Arc::new(rect(90.0, 90.0, 10.0, 10.0, [0.0; 4])),
        ]));
        let put = |g: &mut Object, what: What| g.effects = vec![Effect { on: true, what }];
        put(&mut g, net(&|p| p));
        assert!(is_made(&g));
        let r = bounds(&g, Affine::IDENTITY).unwrap();
        assert!((r.x1 - 100.0).abs() < 1e-6 && r.x0.abs() < 1e-6);
        put(&mut g, net(&|p| [p[0] * 2.0, p[1]]));
        let v = held(&g);
        let r = bounds(&v[1], Affine::IDENTITY).unwrap();
        assert!((r.x0 - 180.0).abs() < 1e-6 && (r.x1 - 200.0).abs() < 1e-6, "{r:?}");
        // Perspective: the near side stays, the far side is half as long and straight lines stay straight.
        put(
            &mut g,
            What::Corners([[0.25, 0.0], [0.75, 0.0], [1.0, 1.0], [0.0, 1.0]]),
        );
        let v = held(&g);
        let r = bounds(&v[0], Affine::IDENTITY).unwrap();
        assert!((r.y0).abs() < 1e-6 && r.x0 > 20.0 && r.x0 < 25.1, "{r:?}");
        let Kind::Shape(Figure::Path(c)) = &v[0].kind else {
            panic!()
        };
        assert!(c[0].nodes.len() == 4 && c[0].nodes.iter().all(|n| n.before == n.at));
    }
}
