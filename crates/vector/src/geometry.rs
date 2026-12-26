//! Outlines of drawing objects, their boxes, and finding objects by position.

use crate::make::held;
use crate::{Outlined, TextSpec, text};
use kurbo::{Affine, BezPath, ParamCurveNearest, PathEl, Point, Rect, Shape as _};
use std::sync::Arc;
use yarumi_document::art::{
    self, Anchor, ArcEnds, Art, Contour, Corner, CornerKind, Figure, Joint, Kind, Object, ObjectId, Pen,
};

pub fn affine(a: &art::Affine) -> Affine {
    Affine::new(*a)
}

/// How far a quarter circle's handles reach.
const K: f64 = 0.552_284_749_830_793_4;

fn rect(w: f64, h: f64, corners: &[Corner; 4]) -> BezPath {
    let (w, h) = (w.max(0.0), h.max(0.0));
    // Neighbouring corners share their side; all shrink together when one side is too short, as in CSS.
    let s = corners.map(|c| c.size.max(0.0));
    let fit = [(s[0] + s[1], w), (s[1] + s[2], h), (s[2] + s[3], w), (s[3] + s[0], h)]
        .iter()
        .filter(|(need, _)| *need > 0.0)
        .fold(1.0f64, |k, (need, have)| k.min(have / need));
    let mut p = BezPath::new();
    let at = [(0.0, 0.0), (w, 0.0), (w, h), (0.0, h)];
    // Direction of travel before and after each corner.
    let along = [(0.0, -1.0), (1.0, 0.0), (0.0, 1.0), (-1.0, 0.0), (0.0, -1.0)];
    for i in 0..4 {
        let r = s[i] * fit;
        let (c, a, b) = (at[i], along[i], along[i + 1]);
        let from = (c.0 - a.0 * r, c.1 - a.1 * r);
        let to = (c.0 + b.0 * r, c.1 + b.1 * r);
        if i == 0 {
            p.move_to(from)
        } else {
            p.line_to(from)
        }
        if r <= 0.0 {
            continue;
        }
        match corners[i].kind {
            CornerKind::Round => p.curve_to(
                (from.0 + a.0 * r * K, from.1 + a.1 * r * K),
                (to.0 - b.0 * r * K, to.1 - b.1 * r * K),
                to,
            ),
            CornerKind::Chamfer => p.line_to(to),
            CornerKind::Inverted => p.curve_to(
                (from.0 + b.0 * r * K, from.1 + b.1 * r * K),
                (to.0 - a.0 * r * K, to.1 - a.1 * r * K),
                to,
            ),
        }
    }
    p.close_path();
    p
}

/// From `start` for `sweep` degrees around the ellipse filling the box, clockwise from the right.
fn arc(w: f64, h: f64, start: f64, sweep: f64) -> BezPath {
    let sweep = sweep.clamp(-360.0, 360.0);
    let n = (sweep.abs() / 90.0).ceil().max(1.0) as usize;
    let step = (sweep / n as f64).to_radians();
    let reach = 4.0 / 3.0 * (step / 4.0).tan();
    let (rx, ry) = (w / 2.0, h / 2.0);
    let put = |x: f64, y: f64| (rx + rx * x, ry + ry * y);
    let mut p = BezPath::new();
    for i in 0..n {
        let a = start.to_radians() + step * i as f64;
        let ((s, c), (s2, c2)) = (a.sin_cos(), (a + step).sin_cos());
        if i == 0 {
            p.move_to(put(c, s));
        }
        p.curve_to(
            put(c - s * reach, s + c * reach),
            put(c2 + s2 * reach, s2 - c2 * reach),
            put(c2, s2),
        );
    }
    p
}

pub fn figure_path(f: &Figure) -> BezPath {
    match f {
        Figure::Rect { w, h, corners } => rect(*w, *h, corners),
        Figure::Ellipse { w, h } => {
            let mut p = arc(*w, *h, 0.0, 360.0);
            p.close_path();
            p
        }
        Figure::Arc {
            w,
            h,
            start,
            sweep,
            ends,
        } => {
            let mut p = arc(*w, *h, *start, *sweep);
            if sweep.abs() < 360.0 && *ends == ArcEnds::Pie {
                p.line_to((w / 2.0, h / 2.0));
            }
            if *ends != ArcEnds::Open || sweep.abs() >= 360.0 {
                p.close_path();
            }
            p
        }
        Figure::Polygon { r, sides, inner } => {
            let star = *inner < 0.999;
            let n = (*sides).clamp(3, 1000) * if star { 2 } else { 1 };
            let mut p = BezPath::new();
            for i in 0..n {
                let a = i as f64 / n as f64 * std::f64::consts::TAU - std::f64::consts::FRAC_PI_2;
                let k = if star && i % 2 == 1 {
                    r * inner.clamp(0.01, 1.0)
                } else {
                    *r
                };
                let q = (r + k * a.cos(), r + k * a.sin());
                if i == 0 { p.move_to(q) } else { p.line_to(q) }
            }
            p.close_path();
            p
        }
        Figure::Line { x, y } => {
            let mut p = BezPath::new();
            p.move_to((0.0, 0.0));
            p.line_to((*x, *y));
            p
        }
        Figure::Spiral { r, inner, turns } => {
            // Eighth turns as cubics with the exact end directions.
            let all = turns.clamp(-1000.0, 1000.0) * std::f64::consts::TAU;
            let n = (all.abs() / std::f64::consts::FRAC_PI_4).ceil().max(1.0) as usize;
            let (a0, step) = (inner.clamp(0.0, 1.0) * r, all / n as f64);
            let grow = if all == 0.0 { 0.0 } else { (r - a0) / all };
            let at = |t: f64| {
                let (s, c) = t.sin_cos();
                let d = a0 + grow * t;
                ((r + d * c, r + d * s), (grow * c - d * s, grow * s + d * c))
            };
            let mut p = BezPath::new();
            p.move_to(at(0.0).0);
            for i in 0..n {
                let ((a, da), (b, db)) = (at(step * i as f64), at(step * (i + 1) as f64));
                let k = step / 3.0;
                p.curve_to((a.0 + da.0 * k, a.1 + da.1 * k), (b.0 - db.0 * k, b.1 - db.1 * k), b);
            }
            p
        }
        Figure::Grid { w, h, columns, rows } => {
            let mut p = rect(*w, *h, &Default::default());
            let mut line = |a: (f64, f64), b: (f64, f64)| {
                p.move_to(a);
                p.line_to(b);
            };
            for i in 1..(*columns).clamp(1, 1000) {
                let x = w * i as f64 / *columns as f64;
                line((x, 0.0), (x, *h));
            }
            for i in 1..(*rows).clamp(1, 1000) {
                let y = h * i as f64 / *rows as f64;
                line((0.0, y), (*w, y));
            }
            p
        }
        Figure::Path(c) => contours_path(c),
    }
}

pub fn contours_path(c: &[Contour]) -> BezPath {
    let pt = |a: [f64; 2]| Point::new(a[0], a[1]);
    let mut p = BezPath::new();
    for c in c {
        let Some(first) = c.nodes.first() else { continue };
        p.move_to(pt(first.at));
        let mut join = |a: &Anchor, b: &Anchor| {
            if a.after == a.at && b.before == b.at {
                p.line_to(pt(b.at));
            } else {
                p.curve_to(pt(a.after), pt(b.before), pt(b.at));
            }
        };
        c.nodes.windows(2).for_each(|w| join(&w[0], &w[1]));
        if c.closed {
            let last = &c.nodes[c.nodes.len() - 1];
            // The closing line needs no segment of its own.
            if last.after != last.at || first.before != first.at {
                join(last, first);
            }
            p.close_path();
        }
    }
    p
}

/// Points and handles of a path; quadratic curves become the same cubic ones.
pub fn contours(p: &BezPath) -> Vec<Contour> {
    let mut out: Vec<Contour> = Vec::new();
    let arr = |p: Point| [p.x, p.y];
    let mut fresh = true;
    let mut start = [0.0; 2];
    for e in p.elements() {
        if fresh && !matches!(e, PathEl::MoveTo(_)) {
            // Drawing goes on from where the last part was closed.
            out.push(Contour {
                nodes: vec![Anchor::corner(start[0], start[1])],
                closed: false,
            });
        }
        fresh = false;
        let last = out.last().and_then(|c| c.nodes.last()).map_or(start, |n| n.at);
        let mut push = |a: [f64; 2], b: [f64; 2], c: [f64; 2]| {
            if let Some(o) = out.last_mut() {
                if let Some(n) = o.nodes.last_mut() {
                    n.after = a;
                }
                o.nodes.push(Anchor {
                    before: b,
                    ..Anchor::corner(c[0], c[1])
                });
            }
        };
        match *e {
            PathEl::MoveTo(q) => {
                start = arr(q);
                out.push(Contour {
                    nodes: vec![Anchor::corner(q.x, q.y)],
                    closed: false,
                });
            }
            PathEl::LineTo(q) => push(last, arr(q), arr(q)),
            PathEl::QuadTo(a, b) => {
                let third = |p: [f64; 2]| [0, 1].map(|i| p[i] + (arr(a)[i] - p[i]) * 2.0 / 3.0);
                push(third(last), third(arr(b)), arr(b));
            }
            PathEl::CurveTo(a, b, c) => push(arr(a), arr(b), arr(c)),
            PathEl::ClosePath => {
                if let Some(o) = out.last_mut() {
                    o.closed = true;
                    // A last point on top of the first is the first.
                    if o.nodes.len() > 1
                        && let (Some(l), f) = (o.nodes.last().copied(), o.nodes[0])
                        && (l.at[0] - f.at[0]).abs() + (l.at[1] - f.at[1]).abs() < 1e-9
                    {
                        o.nodes.pop();
                        o.nodes[0].before = l.before;
                    }
                }
                fresh = true;
            }
        }
    }
    out.retain(|c| c.nodes.len() > 1);
    for n in out.iter_mut().flat_map(|c| &mut c.nodes) {
        let (a, b) = (
            [0, 1].map(|i| n.at[i] - n.before[i]),
            [0, 1].map(|i| n.after[i] - n.at[i]),
        );
        let (la, lb) = (a[0].hypot(a[1]), b[0].hypot(b[1]));
        if la > 1e-9 && lb > 1e-9 && (a[0] * b[0] + a[1] * b[1]) / (la * lb) > 1.0 - 1e-6 {
            n.joint = Joint::Smooth;
        }
    }
    out
}

pub fn text_of(o: &Object) -> Option<TextSpec> {
    match &o.kind {
        Kind::Text(v) => serde_json::from_value(v.clone()).ok(),
        _ => None,
    }
}

/// The area a text flows in.
fn area_of(o: &Object) -> Option<Rect> {
    let (w, h) = text_of(o)?.area()?;
    Some(Rect::new(0.0, 0.0, w, h))
}
/// Change the area of a text by `t`, given outside its own transform, and leave its letters as they are. False for
/// everything else, and when the area would be turned.
pub fn reshape(o: &mut Object, t: Affine) -> bool {
    let (Some(r), Some(mut s)) = (area_of(o), text_of(o)) else {
        return false;
    };
    let own = affine(&o.xform);
    if own.determinant().abs() < 1e-12 {
        return false;
    }
    let t = own.inverse() * t * own;
    let c = t.as_coeffs();
    if c[1].abs() + c[2].abs() > 1e-6 {
        return false;
    }
    let r = t.transform_rect_bbox(r);
    (s.width, s.height) = (Some(r.width().max(1.0) as f32), Some(r.height().max(1.0) as f32));
    o.xform = (own * Affine::translate((r.x0, r.y0))).as_coeffs();
    o.kind = Kind::Text(serde_json::to_value(s).unwrap_or_default());
    true
}

/// The outline of one object in its own coordinates, with its effects; for pictures their box, for plain groups nothing.
pub fn path(o: &Object) -> Option<BezPath> {
    let p = bare(o)?;
    Some(match &o.kind {
        Kind::Picture(_) => p,
        _ => crate::live::outline(o, p),
    })
}
/// The same without effects.
pub fn bare(o: &Object) -> Option<BezPath> {
    match &o.kind {
        Kind::Group(c) => o.combine.map(|how| crate::combine::live(c, how)),
        Kind::Shape(f) => Some(figure_path(f)),
        Kind::Text(_) => text_of(o).map(|s| text::outlines(&s).path),
        Kind::Picture(p) => Some(rect(p.w, p.h, &Default::default())),
    }
}

pub fn evenodd(o: &Object) -> bool {
    o.looks
        .iter()
        .any(|l| matches!(l.place, art::Place::Fill { evenodd: true }))
}

pub(crate) fn style(p: &Pen, width: f64) -> kurbo::Stroke {
    let s = kurbo::Stroke::new(width)
        .with_caps(match p.cap {
            art::Cap::Butt => kurbo::Cap::Butt,
            art::Cap::Round => kurbo::Cap::Round,
            art::Cap::Square => kurbo::Cap::Square,
        })
        .with_join(match p.join {
            art::Join::Miter => kurbo::Join::Miter,
            art::Join::Round => kurbo::Join::Round,
            art::Join::Bevel => kurbo::Join::Bevel,
        })
        .with_miter_limit(p.miter.max(1.0));
    let d = dashes(p, width);
    if d.is_empty() {
        s
    } else {
        s.with_dashes(p.dash_offset, d)
    }
}
/// Dashes far shorter than can be seen would only take time. Their number is always even.
pub(crate) fn dashes(p: &Pen, width: f64) -> Vec<f64> {
    if p.dash.iter().sum::<f64>() > width * 1e-3 && p.dash.iter().all(|d| *d >= 0.0) {
        let odd = if p.dash.len() % 2 == 1 { &p.dash[..] } else { &[] };
        [&p.dash[..], odd].concat()
    } else {
        Vec::new()
    }
}

/// The transforms under which an object that is a plain group is drawn.
pub fn copies(o: &Object) -> Vec<Affine> {
    let mut v = vec![Affine::IDENTITY];
    if !matches!(o.kind, Kind::Group(_)) {
        return v;
    }
    if o.combine.is_some() || !crate::live::changes(o) || crate::make::bends(o) {
        return v;
    }
    let all = held(o)
        .iter()
        .filter_map(|c| bounds(c, Affine::IDENTITY))
        .reduce(|a, b| a.union(b));
    let Some(mut r) = all else { return v };
    for e in o.effects.iter().filter(|e| e.on) {
        if !matches!(e.what, art::What::Repeat { .. }) {
            continue;
        }
        let w = crate::live::copies(&e.what, r);
        r = w
            .iter()
            .map(|m| m.transform_rect_bbox(r))
            .reduce(|a, b| a.union(b))
            .unwrap_or(r);
        if w.len() * v.len() > art::MAX_COPIES as usize {
            break;
        }
        v = w.iter().flat_map(|m| v.iter().map(move |n| *m * *n)).collect();
    }
    v
}

/// The area a pen covers along a path.
pub fn stroke(p: &BezPath, pen: &Pen, width: f64) -> BezPath {
    crate::ink::stroke(p, pen, width)
}

/// The box around an object's outlines after `m`; strokes are not counted.
pub fn bounds(o: &Object, m: Affine) -> Option<Rect> {
    let m = m * affine(&o.xform);
    let join = |a: Option<Rect>, b: Rect| Some(a.map_or(b, |a| a.union(b)));
    match &o.kind {
        Kind::Group(_) if o.combine.is_none() => {
            let c = held(o);
            copies(o)
                .iter()
                .flat_map(|k| c.iter().filter_map(move |c| bounds(c, m * *k)))
                .fold(None, join)
        }
        Kind::Text(_) if area_of(o).is_some() && !crate::live::changes(o) => Some(m.transform_rect_bbox(area_of(o)?)),
        _ => {
            let p = path(o)?;
            (!p.is_empty())
                .then(|| (m * p).bounding_box())
                .filter(|r| r.is_finite())
        }
    }
}

/// The transform from an object's own coordinates to the drawing's.
pub fn placed(a: &Art, id: ObjectId) -> Affine {
    a.trail(id).iter().fold(Affine::IDENTITY, |m, o| m * affine(&o.xform))
}

/// The transform around an object: from the group it is in to the drawing.
pub fn around(a: &Art, id: ObjectId) -> Affine {
    let t = a.trail(id);
    t.iter()
        .take(t.len().saturating_sub(1))
        .fold(Affine::IDENTITY, |m, o| m * affine(&o.xform))
}

/// Apply `t`, given in the coordinates around the object. Where possible it goes into the figure's own numbers, so
/// that a rectangle twice as wide keeps its corners and the width of its strokes; with `strokes` they grow along.
pub fn transform(o: &mut Object, t: Affine, strokes: bool) {
    let l = affine(&o.xform);
    let whole = (t * l).as_coeffs();
    let [a, b, c, d, ..] = t.as_coeffs();
    let near = |x: f64, y: f64| (x - y).abs() < 1e-9;
    let rigid = near(a * a + b * b, 1.0) && near(c * c + d * d, 1.0) && near(a * c + b * d, 0.0);
    if strokes || rigid || l.determinant().abs() < 1e-12 {
        o.xform = whole;
        return;
    }
    // The same change as seen from inside the object.
    let [sx, b, c, sy, e, f] = (l.inverse() * t * l).as_coeffs();
    let tiny = 1e-9 * (sx.abs() + sy.abs());
    if b.abs() > tiny || c.abs() > tiny || sx <= 0.0 || sy <= 0.0 || !resize(o, sx, sy) {
        o.xform = whole;
        return;
    }
    o.xform = (l * Affine::translate((e, f))).as_coeffs();
    let k = Affine::scale_non_uniform(sx, sy);
    for l in &mut o.looks {
        if let art::Paint::Ramp(r) = &mut l.paint {
            r.xform = (k * affine(&r.xform)).as_coeffs();
        }
    }
    for x in [&mut o.clip, &mut o.mask].into_iter().flatten() {
        transform(Arc::make_mut(x), k, false);
    }
}

/// Scale what an object is about its origin. False when its numbers cannot say that; then nothing changed.
fn resize(o: &mut Object, sx: f64, sy: f64) -> bool {
    let even = (sx - sy).abs() < 1e-9 * sx.max(sy);
    match &mut o.kind {
        Kind::Group(c) => {
            if o.make.as_mut().is_some_and(|m| !crate::make::resize(m, sx, sy)) {
                return false;
            }
            let k = Affine::scale_non_uniform(sx, sy);
            c.iter_mut().for_each(|c| transform(Arc::make_mut(c), k, false));
        }
        Kind::Picture(p) => (p.w, p.h) = (p.w * sx, p.h * sy),
        Kind::Text(v) => {
            let Some(mut s) = serde_json::from_value::<TextSpec>(v.clone()).ok() else {
                return false;
            };
            if !even || s.along.is_some() {
                return false;
            }
            s.size *= sx as f32;
            s.width = s.width.map(|w| w * sx as f32);
            s.height = s.height.map(|h| h * sx as f32);
            *v = serde_json::to_value(s).unwrap_or_default();
        }
        Kind::Shape(f) => match f {
            Figure::Rect { w, h, .. }
            | Figure::Ellipse { w, h }
            | Figure::Arc { w, h, .. }
            | Figure::Grid { w, h, .. }
            | Figure::Line { x: w, y: h } => (*w, *h) = (*w * sx, *h * sy),
            Figure::Polygon { r, .. } | Figure::Spiral { r, .. } => {
                if !even {
                    return false;
                }
                *r *= sx;
            }
            Figure::Path(c) => c
                .iter_mut()
                .flat_map(|c| &mut c.nodes)
                .for_each(|n| *n = n.map(|p| [p[0] * sx, p[1] * sy])),
        },
    }
    true
}

/// Where an object goes next to another one.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Spot {
    Above,
    Below,
    /// On top in this group.
    Inside,
}

/// Move an object in the drawing order without moving it on the page. False when that is not possible.
pub fn reorder(a: &mut Art, id: ObjectId, target: ObjectId, spot: Spot) -> bool {
    let trail: Vec<ObjectId> = a.trail(target).iter().map(|o| o.id).collect();
    let deep = trail.len() + a.get(id).map_or(0, |o| depth(o));
    if trail.is_empty() || trail.contains(&id) || deep >= art::MAX_DEPTH {
        return false;
    }
    let home = match spot {
        Spot::Inside => placed(a, target),
        _ => around(a, target),
    };
    if home.determinant().abs() < 1e-12 {
        return false;
    }
    let m = home.inverse() * placed(a, id);
    let Some(mut o) = a.remove(id) else { return false };
    if m.as_coeffs().iter().zip(&o.xform).any(|(a, b)| (a - b).abs() > 1e-9) {
        Arc::make_mut(&mut o).xform = m.as_coeffs();
    }
    match spot {
        Spot::Inside => match a.get_mut(target).map(|g| &mut g.kind) {
            Some(Kind::Group(c)) => c.push(o),
            _ => a.objects.push(o),
        },
        _ => {
            let Some((list, i)) = a.siblings_mut(target) else {
                return false;
            };
            list.insert(i + (spot == Spot::Above) as usize, o);
        }
    }
    true
}

/// Levels of groups in an object, itself included.
pub fn depth(o: &Object) -> usize {
    1 + o.children().iter().map(|c| depth(c)).max().unwrap_or(0)
}

/// Take a group apart; what it holds stays where it is and looks as before. Returns the freed objects.
///
/// What a group generated goes, but a chart becomes what it shows, as it holds nothing else.
pub fn ungroup(a: &mut Art, id: ObjectId) -> Option<Vec<ObjectId>> {
    let mut g = a.get(id)?.clone();
    if matches!(g.make.as_deref(), Some(art::Make::Chart(_))) {
        let mut o = crate::pathfinder::plain(&g, crate::pathfinder::Depth::Live, 1.0).ok()?;
        a.number(&mut o);
        g = Arc::new(o);
    }
    let Kind::Group(c) = &g.kind else { return None };
    // A group that is seen through as a whole cannot be taken apart without looking different.
    if g.clip.is_some() || g.mask.is_some() || g.blend != yarumi_document::BlendMode::Normal {
        return None;
    }
    if g.opacity < 1.0 && c.len() > 1 {
        return None;
    }
    let m = affine(&g.xform);
    let (list, i) = a.siblings_mut(id)?;
    let freed: Vec<Arc<Object>> = c
        .iter()
        .map(|o| {
            let mut o = (**o).clone();
            o.xform = (m * affine(&o.xform)).as_coeffs();
            o.opacity *= g.opacity;
            o.visible &= g.visible;
            Arc::new(o)
        })
        .collect();
    let ids = freed.iter().map(|o| o.id).collect();
    list.splice(i..=i, freed);
    Some(ids)
}

/// Whether a point (in the coordinates around the object) is on something that can be seen, within `near`.
fn touches(o: &Object, at: Point, near: f64) -> bool {
    let m = affine(&o.xform);
    if m.determinant().abs() < 1e-12 {
        return false;
    }
    let q = m.inverse() * at;
    let near = near / m.determinant().abs().sqrt();
    if o.clip.as_ref().is_some_and(|c| !covers(c, q)) {
        return false;
    }
    match &o.kind {
        Kind::Group(_) if o.combine.is_none() => {
            let c = held(o);
            // A chart is taken by its area, as its lines are thin.
            matches!(o.make.as_deref(), Some(art::Make::Chart(_)))
                && c.iter()
                    .filter_map(|c| bounds(c, Affine::IDENTITY))
                    .reduce(|a, b| a.union(b))
                    .is_some_and(|r| r.inflate(near, near).contains(q))
                || copies(o)
                    .iter()
                    .any(|k| c.iter().any(|c| c.visible && touches(c, k.inverse() * q, near)))
        }
        Kind::Picture(p) => (0.0..=p.w).contains(&q.x) && (0.0..=p.h).contains(&q.y),
        // Letters are thin; their box is what one aims at.
        Kind::Text(_) => path(o).is_some_and(|p| !p.is_empty() && p.bounding_box().inflate(near, near).contains(q)),
        Kind::Shape(_) | Kind::Group(_) => {
            let p = path(o).unwrap_or_default();
            let filled = o.looks.iter().any(|l| l.on && l.pen().is_none());
            let pen = o.looks.iter().filter(|l| l.on).filter_map(|l| l.pen());
            // Arrowheads and uneven lines can be wider.
            let most = |p: &Pen| {
                let tip = p.start.iter().chain(&p.end).map(|t| t.size * 1.8).fold(0.5, f64::max);
                p.width * p.widths.iter().map(|w| w[1] / 2.0).fold(tip, f64::max)
            };
            let reach = pen.map(most).fold(0.0, f64::max) + near;
            if !p.bounding_box().inflate(reach, reach).contains(q) {
                return false;
            }
            filled && inside(&p, q, evenodd(o))
                || p.segments()
                    .any(|s| s.nearest(q, near * 0.1).distance_sq <= reach * reach)
                // The parts of a combined shape can be taken by their outlines, also where nothing is drawn.
                || o.children().iter().any(|c| {
                    let p = affine(&c.xform) * path(c).unwrap_or_default();
                    p.segments().any(|s| s.nearest(q, near * 0.1).distance_sq <= near * near)
                })
        }
    }
}

fn inside(p: &BezPath, q: Point, evenodd: bool) -> bool {
    let w = p.winding(q);
    if evenodd { w % 2 != 0 } else { w != 0 }
}

fn covers(o: &Object, at: Point) -> bool {
    let m = affine(&o.xform);
    if m.determinant().abs() < 1e-12 {
        return false;
    }
    let q = m.inverse() * at;
    match &o.kind {
        Kind::Group(_) if o.combine.is_none() => held(o).iter().any(|c| covers(c, q)),
        _ => path(o).is_some_and(|p| inside(&p, q, evenodd(o))),
    }
}

/// The topmost object at a point of the drawing, with the groups around it, outermost first.
pub fn hit(a: &Art, at: Point, near: f64) -> Vec<ObjectId> {
    fn go(list: &[Arc<Object>], at: Point, near: f64, out: &mut Vec<ObjectId>) -> bool {
        for o in list.iter().rev().filter(|o| o.visible && !o.locked) {
            if !touches(o, at, near) {
                continue;
            }
            out.push(o.id);
            let m = affine(&o.xform);
            if let Kind::Group(c) = &o.kind
                && !go(c, m.inverse() * at, near / m.determinant().abs().sqrt(), out)
            {
                // What is generated belongs to the group as a whole.
                if o.combine.is_some() || crate::make::is_made(o) || crate::live::changes(o) {
                    return true;
                }
                // Only locked objects of the group are here.
                out.pop();
                continue;
            }
            return true;
        }
        false
    }
    let mut out = Vec::new();
    go(&a.objects, at, near, &mut out);
    out
}

/// Turn a figure, text or combined shape into a free path. Its looks stay.
pub fn to_path(o: &mut Object) -> bool {
    let plain = matches!(o.kind, Kind::Group(_)) && o.combine.is_none();
    if plain || matches!(o.kind, Kind::Shape(Figure::Path(_)) | Kind::Picture(_)) {
        return false;
    }
    let Some(p) = bare(o) else { return false };
    o.kind = Kind::Shape(Figure::Path(contours(&p)));
    o.combine = None;
    true
}

/// A shape or text layer as an object with the same look, for moving it into a drawing.
pub fn adopt(source: &yarumi_document::layer::Source) -> Option<Object> {
    let (fill, line, evenodd, kind) = match Outlined::of(source)? {
        Outlined::Shape(s) => {
            let kind = match &s.figure {
                crate::Figure::Rect { w, h, radius } => Figure::Rect {
                    w: *w,
                    h: *h,
                    corners: [Corner {
                        size: radius.min(w.min(*h) / 2.0).max(0.0),
                        kind: CornerKind::Round,
                    }; 4],
                },
                crate::Figure::Ellipse { w, h } => Figure::Ellipse { w: *w, h: *h },
                crate::Figure::Polygon { r, sides, inner } => Figure::Polygon {
                    r: *r,
                    sides: (*sides).clamp(3, 200),
                    inner: *inner,
                },
                crate::Figure::Line { x, y } => Figure::Line { x: *x, y: *y },
                _ => Figure::Path(contours(&s.path())),
            };
            (s.fill, s.stroke, s.evenodd, Kind::Shape(kind))
        }
        Outlined::Text(mut t) => {
            let (fill, line) = (Some(t.fill.clone()), t.stroke.take());
            (fill, line, false, Kind::Text(serde_json::to_value(&t).ok()?))
        }
    };
    let mut o = Object::new(kind);
    let paint = |p: crate::Paint, o: &Object| match p {
        crate::Paint::Solid(c) => art::Paint::Flat(c),
        crate::Paint::Gradient { start, end, angle } => {
            // Those gradients follow the box on the page, not the box of the object.
            let m = source.xform.0;
            let m = Affine::new([m[0], m[3], m[1], m[4], m[2], m[5]]);
            let b = path(o)
                .filter(|p| !p.is_empty())
                .map_or(Rect::ZERO, |p| (m * p).bounding_box());
            let (s, c) = (angle as f64).to_radians().sin_cos();
            let reach = (b.width() / 2.0 * c.abs() + b.height() / 2.0 * s.abs()).max(1.0);
            let mid = b.center();
            let stop = |at, color| art::Stop { at, color };
            let mut r = art::Ramp::between(
                [mid.x - c * reach, mid.y - s * reach],
                [mid.x + c * reach, mid.y + s * reach],
                vec![stop(0.0, start), stop(1.0, end)],
            );
            if m.determinant().abs() > 1e-12 {
                r.xform = (m.inverse() * affine(&r.xform)).as_coeffs();
            }
            art::Paint::Ramp(r)
        }
    };
    if let Some(f) = fill {
        let mut l = art::Look::fill(paint(f, &o));
        l.place = art::Place::Fill { evenodd };
        o.looks.push(l);
    }
    if let Some(s) = line {
        let round = |a, b| if s.round { a } else { b };
        o.looks.push(art::Look::stroke(
            art::Paint::Flat(s.color),
            Pen {
                width: s.width.max(0.01) as f64,
                cap: round(art::Cap::Round, art::Cap::Butt),
                join: if s.round { art::Join::Round } else { art::Join::Miter },
                dash: s.dash.iter().map(|d| *d as f64).collect(),
                ..Default::default()
            },
        ));
    }
    Some(o)
}

#[cfg(test)]
mod tests {
    use super::*;
    use yarumi_document::art::{Look, Paint};

    #[test]
    fn figures_have_the_right_area_and_box() {
        let c = |size, kind| [Corner { size, kind }; 4];
        let pi = std::f64::consts::PI;
        for (f, area, w, h) in [
            (
                Figure::Rect {
                    w: 100.0,
                    h: 50.0,
                    corners: c(10.0, CornerKind::Round),
                },
                5000.0 - (4.0 - pi) * 100.0,
                100.0,
                50.0,
            ),
            (
                Figure::Rect {
                    w: 100.0,
                    h: 50.0,
                    corners: c(10.0, CornerKind::Chamfer),
                },
                5000.0 - 200.0,
                100.0,
                50.0,
            ),
            (
                Figure::Rect {
                    w: 100.0,
                    h: 50.0,
                    corners: c(10.0, CornerKind::Inverted),
                },
                5000.0 - pi * 100.0,
                100.0,
                50.0,
            ),
            // Too large corners meet in the middle of the short side.
            (
                Figure::Rect {
                    w: 100.0,
                    h: 50.0,
                    corners: c(99.0, CornerKind::Chamfer),
                },
                5000.0 - 4.0 * 312.5,
                100.0,
                50.0,
            ),
            (Figure::Ellipse { w: 60.0, h: 40.0 }, pi * 600.0, 60.0, 40.0),
            (
                Figure::Arc {
                    w: 60.0,
                    h: 40.0,
                    start: 0.0,
                    sweep: 90.0,
                    ends: ArcEnds::Pie,
                },
                pi * 150.0,
                30.0,
                20.0,
            ),
        ] {
            let p = figure_path(&f);
            let b = p.bounding_box();
            assert!((p.area().abs() - area).abs() < area * 1e-3, "{f:?}: {}", p.area());
            assert!(
                (b.width() - w).abs() < 0.01 && (b.height() - h).abs() < 0.01,
                "{f:?}: {b:?}"
            );
        }
        let s = figure_path(&Figure::Spiral {
            r: 50.0,
            inner: 0.0,
            turns: 3.0,
        });
        let end = s.segments().last().unwrap();
        use kurbo::ParamCurve;
        assert!((end.end() - Point::new(100.0, 50.0)).hypot() < 1e-6);
    }

    #[test]
    fn paths_survive_becoming_points() {
        let p = BezPath::from_svg("M0 0L10 0Q20 0 20 10C20 20 10 30 0 30ZM50 50L60 50L60 60").unwrap();
        let c = contours(&p);
        assert_eq!(
            c.iter().map(|c| (c.nodes.len(), c.closed)).collect::<Vec<_>>(),
            [(4, true), (3, false)]
        );
        let q = contours_path(&c);
        assert!((p.area() - q.area()).abs() < 1e-9);
        assert_eq!(contours(&q), c);
        // The curve leaves the straight line without a bend.
        assert_eq!(c[0].nodes[1].joint, Joint::Corner);
        assert_eq!(c[0].nodes[2].joint, Joint::Smooth);
    }

    #[test]
    fn clicking_finds_what_is_seen() {
        let flat = |mut o: Object| {
            o.looks.push(Look::fill(Paint::Flat([1.0; 4])));
            o
        };
        let sq = |x: f64, w: f64| {
            let mut o = flat(Object::new(Kind::Shape(Figure::Rect {
                w,
                h: w,
                corners: Default::default(),
            })));
            o.xform[4] = x;
            o
        };
        let mut a = Art::default();
        let low = a.add(sq(0.0, 100.0), None);
        let mut g = Object::new(Kind::Group(vec![Arc::new(sq(0.0, 20.0)), Arc::new(sq(50.0, 20.0))]));
        g.xform = [2.0, 0.0, 0.0, 2.0, 0.0, 0.0];
        let g = a.add(g, None);
        assert_eq!(hit(&a, Point::new(30.0, 30.0), 1.0), [g, g + 1]);
        assert_eq!(hit(&a, Point::new(60.0, 60.0), 1.0), [low]);
        assert_eq!(hit(&a, Point::new(110.0, 10.0), 1.0), [g, g + 2]);
        a.get_mut(g + 1).unwrap().locked = true;
        assert_eq!(hit(&a, Point::new(30.0, 30.0), 1.0), [low]);
        assert!(hit(&a, Point::new(300.0, 30.0), 1.0).is_empty());
        // Without a fill only the line counts.
        a.get_mut(low).unwrap().looks = vec![Look::stroke(
            Paint::Flat([1.0; 4]),
            Pen {
                width: 4.0,
                ..Default::default()
            },
        )];
        assert!(hit(&a, Point::new(60.0, 60.0), 1.0).is_empty());
        assert_eq!(hit(&a, Point::new(60.0, 102.5), 1.0), [low]);
        assert_eq!(
            bounds(a.get(g).unwrap(), Affine::IDENTITY).unwrap(),
            Rect::new(0.0, 0.0, 140.0, 40.0)
        );
    }

    #[test]
    fn scaling_goes_into_the_numbers_of_a_figure() {
        let corners = [Corner {
            size: 5.0,
            kind: CornerKind::Round,
        }; 4];
        let mut o = Object::new(Kind::Shape(Figure::Rect {
            w: 40.0,
            h: 20.0,
            corners,
        }));
        o.xform = (Affine::translate((100.0, 50.0)) * Affine::rotate(std::f64::consts::FRAC_PI_2)).as_coeffs();
        o.looks.push(art::Look::stroke(
            art::Paint::Flat([0.0; 4]),
            Pen {
                width: 3.0,
                ..Default::default()
            },
        ));
        let whole = bounds(&o, Affine::IDENTITY).unwrap();
        // Turned by a quarter, twice as high on the page is twice as wide in the figure.
        let t = Affine::scale_non_uniform(1.0, 2.0);
        let mut free = o.clone();
        transform(&mut o, t, false);
        assert!(matches!(&o.kind, Kind::Shape(Figure::Rect { w, h, corners: c })
            if (w - 80.0).abs() < 1e-9 && (h - 20.0).abs() < 1e-9 && *c == corners));
        let near =
            |a: Rect, b: Rect| (a.origin() - b.origin()).hypot() + (a.size() - b.size()).to_vec2().hypot() < 1e-6;
        assert!(near(bounds(&o, Affine::IDENTITY).unwrap(), bounds(&free, t).unwrap()));
        assert!(whole != bounds(&o, Affine::IDENTITY).unwrap());
        // Slanting is only possible with the transform; strokes that grow along need it too.
        let slant = Affine::new([1.0, 0.0, 0.5, 1.0, 0.0, 0.0]);
        let was = o.kind.clone();
        transform(&mut o, slant, false);
        assert_eq!(o.kind, was);
        transform(&mut free, t, true);
        assert!(matches!(&free.kind, Kind::Shape(Figure::Rect { w, .. }) if *w == 40.0));
        // A group passes it on to what it holds.
        let mut inner = Object::new(Kind::Shape(Figure::Ellipse { w: 10.0, h: 10.0 }));
        inner.xform[4] = 5.0;
        let mut g = Object::new(Kind::Group(vec![Arc::new(inner)]));
        transform(&mut g, Affine::scale(3.0), false);
        assert!(near(
            bounds(&g, Affine::IDENTITY).unwrap(),
            Rect::new(15.0, 0.0, 45.0, 30.0)
        ));
        assert!(matches!(&g.children()[0].kind, Kind::Shape(Figure::Ellipse { w, .. }) if (w - 30.0).abs() < 1e-9));
    }

    #[test]
    fn moving_between_groups_keeps_the_place_on_the_page() {
        let mut a = Art::default();
        let dot = || Object::new(Kind::Shape(Figure::Ellipse { w: 4.0, h: 4.0 }));
        let mut g = Object::new(Kind::Group(vec![Arc::new(dot())]));
        g.xform = [2.0, 0.0, 0.0, 2.0, 10.0, 0.0];
        let g = a.add(g, None);
        let free = a.add(dot(), None);
        let page = |a: &Art, id| (placed(a, id) * Point::ZERO, placed(a, id).determinant());
        let was = page(&a, free);
        assert!(reorder(&mut a, free, g, Spot::Inside));
        assert_eq!((a.objects.len(), page(&a, free)), (1, was));
        assert!(!reorder(&mut a, g, free, Spot::Above), "into itself");
        let back = page(&a, g + 1);
        assert_eq!(ungroup(&mut a, g).unwrap().len(), 2);
        assert_eq!((a.objects.len(), page(&a, g + 1), page(&a, free)), (2, back, was));
        assert!(reorder(&mut a, free, g + 1, Spot::Below));
        assert_eq!(a.objects[0].id, free);
    }
}
