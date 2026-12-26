//! Making new objects out of the outlines of others.

use crate::combine::{Area, Cell, area, cells, combine};
use crate::geometry::{affine, around, contours, evenodd, path, placed, stroke};
use kurbo::{Affine, BezPath, Shape as _};
use std::sync::Arc;
use yarumi_document::art::{
    Art, Combine, Contour, Figure, Kind, Look, Net, Object, ObjectId, Paint, Pen, Place, Side, Tile,
};

/// An object, what it covers in the drawing, and the shape whose colours stand for it.
struct Part {
    id: ObjectId,
    area: Area,
    look: ObjectId,
}

fn parts(a: &Art, ids: &[ObjectId]) -> Result<Vec<Part>, String> {
    let mut out = Vec::new();
    for id in a.outermost(ids) {
        let Some(o) = a.get(id) else { continue };
        let area = match &area(o, around(a, id))[..] {
            [] => continue,
            [one] => one.clone(),
            many => (combine(many, Combine::Unite)?, false),
        };
        fn top(o: &Object) -> Option<ObjectId> {
            if o.children().is_empty() || o.combine.is_some() {
                return Some(o.id);
            }
            o.children().iter().rev().filter(|c| c.visible).find_map(|c| top(c))
        }
        out.push(Part {
            id,
            area,
            look: top(o).unwrap_or(id),
        });
    }
    Ok(out)
}
fn several(a: &Art, ids: &[ObjectId]) -> Result<Vec<Part>, String> {
    let p = parts(a, ids)?;
    if p.len() < 2 {
        return Err("Choose at least two shapes".into());
    }
    Ok(p)
}

/// A path that looks like `look` and lies where `home` is. `p` is in the drawing's coordinates.
fn made(a: &Art, home: ObjectId, look: ObjectId, p: &BezPath) -> Option<Object> {
    let l = a.get(look)?;
    let (own, out) = (placed(a, look), around(a, home));
    if own.determinant().abs() < 1e-12 || out.determinant().abs() < 1e-12 || p.elements().is_empty() {
        return None;
    }
    let mut o = Object::new(Kind::Shape(Figure::Path(contours(&(own.inverse() * p)))));
    o.xform = (out.inverse() * own).as_coeffs();
    o.looks = l.looks.clone();
    if o.looks.iter().all(|l| l.pen().is_some()) && matches!(l.kind, Kind::Picture(_)) {
        o.looks = vec![Look::fill(yarumi_document::art::Paint::Flat([0.0, 0.0, 0.0, 1.0]))];
    }
    (o.opacity, o.blend) = (l.opacity, l.blend);
    Some(o)
}

/// Put `new` where `at` was and take all of `gone` away.
fn swap(a: &mut Art, at: ObjectId, gone: &[ObjectId], new: Vec<Object>) -> Vec<ObjectId> {
    let mut ids = Vec::new();
    let new: Vec<Arc<Object>> = new
        .into_iter()
        .map(|mut o| {
            a.number(&mut o);
            ids.push(o.id);
            Arc::new(o)
        })
        .collect();
    if let Some((list, i)) = a.siblings_mut(at) {
        list.splice(i + 1..i + 1, new);
    }
    for g in gone {
        a.remove(*g);
    }
    ids
}

const NOTHING: &str = "Nothing would be left";

/// One shape out of several. It takes the colours of the top one; when subtracting, those of the lowest.
pub fn unite(a: &mut Art, ids: &[ObjectId], how: Combine) -> Result<Vec<ObjectId>, String> {
    let p = several(a, ids)?;
    let areas: Vec<Area> = p.iter().map(|p| p.area.clone()).collect();
    let out = combine(&areas, how)?;
    let lead = if how == Combine::Subtract {
        &p[0]
    } else {
        &p[p.len() - 1]
    };
    let o = made(a, lead.id, lead.look, &out).ok_or(NOTHING)?;
    let gone: Vec<ObjectId> = p.iter().map(|p| p.id).collect();
    Ok(swap(a, lead.id, &gone, vec![o]))
}

/// The same, but what goes in stays and can be changed.
pub fn live(a: &mut Art, ids: &[ObjectId], how: Combine) -> Result<Vec<ObjectId>, String> {
    let p = several(a, ids)?;
    let lead = if how == Combine::Subtract {
        &p[0]
    } else {
        &p[p.len() - 1]
    };
    let (looks, own) = (
        a.get(lead.look).map(|o| o.looks.clone()).unwrap_or_default(),
        placed(a, lead.look),
    );
    let ids: Vec<ObjectId> = p.iter().map(|p| p.id).collect();
    let g = a.group(&ids).ok_or("Objects of different groups cannot be combined")?;
    let inner = placed(a, g).inverse() * own;
    let Some(o) = a.get_mut(g) else {
        return Err(NOTHING.into());
    };
    o.combine = Some(how);
    o.looks = looks;
    let k = inner.determinant().abs().sqrt();
    for l in &mut o.looks {
        if let yarumi_document::art::Paint::Ramp(r) = &mut l.paint {
            r.xform = (inner * affine(&r.xform)).as_coeffs();
        }
        if let Place::Stroke(p) = &mut l.place {
            p.width *= k;
        }
    }
    Ok(vec![g])
}

/// Every region of its own, with the colours that are seen there.
pub fn divide(a: &mut Art, ids: &[ObjectId]) -> Result<Vec<ObjectId>, String> {
    let p = several(a, ids)?;
    let areas: Vec<Area> = p.iter().map(|p| p.area.clone()).collect();
    let top = p[p.len() - 1].id;
    let new: Vec<Object> = cells(&areas)?
        .iter()
        .filter_map(|c| made(a, top, p[*c.within.last()?].look, &c.path))
        .collect();
    if new.is_empty() {
        return Err(NOTHING.into());
    }
    let gone: Vec<ObjectId> = p.iter().map(|p| p.id).collect();
    Ok(swap(a, top, &gone, new))
}

/// Remove what is hidden by objects above. With `merge`, touching areas that look alike become one.
pub fn trim(a: &mut Art, ids: &[ObjectId], merge: bool) -> Result<Vec<ObjectId>, String> {
    let p = several(a, ids)?;
    let mut left: Vec<(usize, BezPath)> = Vec::new();
    for (i, q) in p.iter().enumerate() {
        let mut v = vec![q.area.clone()];
        v.extend(p[i + 1..].iter().map(|q| q.area.clone()));
        left.push((i, combine(&v, Combine::Subtract)?));
    }
    if merge {
        let same = |a: &Art, x: usize, y: usize| {
            let (x, y) = (a.get(p[x].look), a.get(p[y].look));
            x.zip(y)
                .is_some_and(|(x, y)| x.looks == y.looks && x.opacity == y.opacity && x.blend == y.blend)
        };
        let mut i = 0;
        while i < left.len() {
            let (twins, rest): (Vec<_>, Vec<_>) = left
                .drain(i + 1..)
                .collect::<Vec<_>>()
                .into_iter()
                .partition(|l| same(a, left[i].0, l.0));
            if !twins.is_empty() {
                let mut v: Vec<Area> = vec![(left[i].1.clone(), false)];
                v.extend(twins.into_iter().map(|t| (t.1, false)));
                left[i].1 = combine(&v, Combine::Unite)?;
            }
            left.extend(rest);
            i += 1;
        }
    }
    let top = p[p.len() - 1].id;
    let new: Vec<Object> = left.iter().filter_map(|(i, q)| made(a, top, p[*i].look, q)).collect();
    if new.is_empty() {
        return Err(NOTHING.into());
    }
    let gone: Vec<ObjectId> = p.iter().map(|p| p.id).collect();
    Ok(swap(a, top, &gone, new))
}

/// Keep of each object only what lies under the topmost, which goes away.
pub fn crop(a: &mut Art, ids: &[ObjectId]) -> Result<Vec<ObjectId>, String> {
    let p = several(a, ids)?;
    let (top, rest) = p.split_last().ok_or(NOTHING)?;
    let mut new = Vec::new();
    for q in rest {
        let out = combine(&[q.area.clone(), top.area.clone()], Combine::Intersect)?;
        new.extend(made(a, top.id, q.look, &out));
    }
    if new.is_empty() {
        return Err(NOTHING.into());
    }
    let gone: Vec<ObjectId> = p.iter().map(|p| p.id).collect();
    Ok(swap(a, top.id, &gone, new))
}

/// The area a stroke covers, in the object's own coordinates. `scale` is that of the object on the page.
pub fn outline(p: &BezPath, pen: &Pen, hole: bool, scale: f64) -> Result<BezPath, String> {
    let width = if pen.fixed {
        pen.width / scale.max(1e-9)
    } else {
        pen.width
    };
    // Open lines have no inside.
    let closed = matches!(p.elements().last(), Some(kurbo::PathEl::ClosePath));
    let side = if closed { pen.side } else { Side::Center };
    let wide = |w: f64| (stroke(p, pen, w), false);
    match side {
        Side::Center => combine(&[wide(width)], Combine::Unite),
        Side::Inside => combine(&[wide(width * 2.0), (p.clone(), hole)], Combine::Intersect),
        Side::Outside => combine(&[wide(width * 2.0), (p.clone(), hole)], Combine::Subtract),
    }
}

/// How much of an object's appearance becomes shapes.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Depth {
    /// Effects on outlines, copies, brushes, arrowheads and uneven widths.
    Live,
    /// Every stroke too.
    Strokes,
    /// And patterns.
    All,
}
const MOST_TILES: usize = 4000;

/// Shapes across each cell of a gradient net that is expanded.
pub const NET_STEPS: usize = 12;

/// A gradient net as flat shapes cut by the outline it fills.
pub(crate) fn netted(n: &Net, q: &BezPath, look: &Look, steps: usize) -> Object {
    // As many as a program still opens.
    let most = (20_000.0f64 / (n.cells[0] * n.cells[1]) as f64).sqrt().max(1.0) as usize;
    cut_by(crate::net::shapes(n, steps.min(most)), q, look)
}
fn cut_by(parts: Vec<Arc<Object>>, q: &BezPath, look: &Look) -> Object {
    let mut g = Object::new(Kind::Group(parts));
    let mut c = Object::new(Kind::Shape(Figure::Path(contours(q))));
    c.looks.push(Look {
        place: look.place.clone(),
        ..Look::fill(Paint::Flat([0.0, 0.0, 0.0, 1.0]))
    });
    (g.clip, g.opacity) = (Some(Arc::new(c)), look.opacity);
    g
}

/// A pattern as objects cut by the outline it fills.
fn laid_out(t: &Tile, q: &BezPath, look: &Look) -> Result<Object, String> {
    let (m, [w, h]) = (affine(&t.xform), t.step());
    let area = q.bounding_box();
    let r = m.inverse().transform_rect_bbox(area);
    let own = t
        .parts
        .iter()
        .filter_map(|o| crate::geometry::bounds(o, Affine::IDENTITY));
    let own = own.reduce(|a, b| a.union(b)).unwrap_or_default();
    let mut parts = Vec::new();
    let rows = ((r.y0 - own.y1) / h).floor() as i64..=((r.y1 - own.y0) / h).ceil() as i64;
    if (rows.end() - rows.start()) as f64 * (r.width() / w + 1.0) > MOST_TILES as f64 * 4.0 {
        return Err("The pattern has too many copies to become shapes; make it larger first".into());
    }
    for j in rows {
        let off = t.shift * j as f64 * w;
        for i in ((r.x0 - own.x1 - off) / w).floor() as i64..=((r.x1 - own.x0 - off) / w).ceil() as i64 {
            let at = m * Affine::translate((i as f64 * w + off, j as f64 * h));
            for o in &t.parts {
                let edge = o
                    .looks
                    .iter()
                    .filter_map(|l| l.pen())
                    .map(|p| p.width)
                    .fold(-1e-6, f64::max);
                if crate::geometry::bounds(o, at).is_some_and(|b| b.inflate(edge, edge).overlaps(area)) {
                    let mut o = (**o).clone();
                    o.xform = (at * affine(&o.xform)).as_coeffs();
                    parts.push(Arc::new(o));
                }
            }
            if parts.len() > MOST_TILES {
                return Err("The pattern has too many copies to become shapes; make it larger first".into());
            }
        }
    }
    Ok(cut_by(parts, q, look))
}

/// An object without what is live, as far as `depth` says. Effects that need pixels stay. `scale` is that of the
/// object's surroundings on the page.
pub fn plain(o: &Object, depth: Depth, scale: f64) -> Result<Object, String> {
    let scale = scale * affine(&o.xform).determinant().abs().sqrt();
    let mut new = o.clone();
    new.effects.retain(|e| e.on && !crate::live::is_outline(&e.what));
    new.make = None;
    if matches!(o.kind, Kind::Group(_)) && o.combine.is_none() {
        let c = crate::make::held(o);
        let c = c.iter().map(|c| plain(c, depth, scale).map(Arc::new));
        let c = c.collect::<Result<Vec<_>, _>>()?;
        let many = crate::geometry::copies(o);
        new.kind = Kind::Group(if many == [Affine::IDENTITY] {
            c
        } else {
            many.iter()
                .map(|m| {
                    let mut g = Object::new(Kind::Group(c.clone()));
                    g.xform = m.as_coeffs();
                    Arc::new(g)
                })
                .collect()
        });
        return Ok(new);
    }
    if matches!(o.kind, Kind::Picture(_)) {
        return Ok(new);
    }
    let tiled = |l: &Look| depth == Depth::All && matches!(l.paint, Paint::Tile(_) | Paint::Net(_));
    let solid = |l: &Look| {
        l.on && (tiled(l)
            || l.pen()
                .is_some_and(|p| depth >= Depth::Strokes || crate::ink::is_special(p)))
    };
    if o.combine.is_none() && !crate::live::changes(o) && !o.looks.iter().any(solid) {
        return Ok(new);
    }
    let p = path(o).unwrap_or_default();
    let shape = |p: &BezPath| Kind::Shape(Figure::Path(contours(p)));
    // Strokes that stay are drawn along the outline as before, so they need no object of their own.
    if !o.looks.iter().any(solid) {
        (new.kind, new.combine) = (shape(&p), None);
        return Ok(new);
    }
    let mut v: Vec<Object> = Vec::new();
    for l in o.looks.iter().filter(|l| l.on) {
        let add = |v: &mut Vec<Object>, p: &BezPath, l: Look| {
            if let (Paint::Tile(t), true) = (&l.paint, tiled(&l)) {
                v.push(laid_out(t, p, &l)?);
                return Ok::<_, String>(());
            }
            if let (Paint::Net(n), true) = (&l.paint, tiled(&l)) {
                v.push(netted(n, p, &l, NET_STEPS));
                return Ok(());
            }
            let mut one = Object::new(shape(p));
            one.looks = vec![l];
            v.push(one);
            Ok(())
        };
        let Some(pen) = l.pen().filter(|_| solid(l)) else {
            add(&mut v, &p, l.clone())?;
            continue;
        };
        let width = if pen.fixed {
            pen.width / scale.max(1e-9)
        } else {
            pen.width
        };
        if pen.brush.is_some() {
            for (q, l) in crate::ink::filled(l, &p, pen, width) {
                add(&mut v, &q, l)?;
            }
            continue;
        }
        let mut q = outline(&p, pen, evenodd(o), scale)?;
        if crate::ink::is_special(pen) {
            // Its edges are short lines, close enough together to look round.
            q = crate::live::curved(&q, (width * 0.01).clamp(1e-3, 0.1));
        }
        let place = Place::Fill { evenodd: false };
        add(&mut v, &q, Look { place, ..l.clone() })?;
    }
    new.combine = None;
    if v.len() == 1 && v[0].clip.is_none() {
        let one = v.remove(0);
        (new.kind, new.looks) = (one.kind, one.looks);
    } else {
        new.kind = Kind::Group(v.into_iter().map(Arc::new).collect());
        new.looks = Vec::new();
    }
    Ok(new)
}

/// Strokes and everything live become filled shapes. Returns how many objects changed, and what effects are left
/// because only pixels can show them.
pub fn expand(a: &mut Art, ids: &[ObjectId], depth: Depth) -> Result<(usize, Vec<&'static str>), String> {
    let (mut n, mut left) = (0, Vec::new());
    for id in a.outermost(ids) {
        let scale = around(a, id).determinant().abs().sqrt();
        let Some(o) = a.get(id).cloned() else { continue };
        let mut new = plain(&o, depth, scale)?;
        fn pixels(o: &Object, out: &mut Vec<&'static str>) {
            out.extend(o.effects.iter().filter(|e| e.on).map(|e| e.what.label()));
            o.children().iter().for_each(|c| pixels(c, out));
        }
        pixels(&new, &mut left);
        if new == *o {
            continue;
        }
        n += 1;
        if let Kind::Group(c) = &mut new.kind {
            c.iter_mut().for_each(|c| a.number(Arc::make_mut(c)));
        }
        if let Some(x) = a.get_mut(id) {
            *x = new;
        }
    }
    left.sort();
    left.dedup();
    Ok((n, left))
}

/// Take away what a round brush of this path covers. `rub` is in the drawing's coordinates.
pub fn erase(a: &mut Art, ids: &[ObjectId], rub: &BezPath) -> Result<Vec<ObjectId>, String> {
    let mut out = Vec::new();
    let mut n = 0;
    for id in a.outermost(ids) {
        let m = around(a, id);
        let Some(o) = a.get(id).cloned() else { continue };
        if m.determinant().abs() < 1e-12 || matches!(o.kind, Kind::Picture(_)) {
            out.push(id);
            continue;
        }
        let inside: Vec<ObjectId> = if matches!(o.kind, Kind::Group(_)) && o.combine.is_none() {
            o.children()
                .iter()
                .filter(|c| c.visible && !c.locked)
                .map(|c| c.id)
                .collect()
        } else {
            Vec::new()
        };
        if !inside.is_empty() {
            let kept = erase(a, &inside, rub).unwrap_or_default();
            if kept != inside {
                n += 1;
            }
            out.push(id);
            continue;
        }
        let back = (m * affine(&o.xform)).inverse();
        let rub = back * rub.clone();
        let flat = plain(&o, Depth::All, m.determinant().abs().sqrt())?;
        let near = |p: &BezPath| !p.is_empty() && p.bounding_box().overlaps(rub.bounding_box());
        fn cut(o: &mut Object, rub: &BezPath) -> Result<bool, String> {
            let near = |p: &BezPath| !p.is_empty() && p.bounding_box().overlaps(rub.bounding_box());
            if let Kind::Group(c) = &mut o.kind {
                // A pattern as shapes: the outline that cuts it gets the hole.
                return match &mut o.clip {
                    Some(c) => cut(Arc::make_mut(c), rub),
                    None => Ok(!c.is_empty()),
                };
            }
            let p = path(o).unwrap_or_default();
            if !near(&p) {
                return Ok(!p.is_empty());
            }
            let q = combine(&[(p, evenodd(o)), (rub.clone(), false)], Combine::Subtract)?;
            let left = !q.is_empty();
            o.kind = Kind::Shape(Figure::Path(contours(&q)));
            Ok(left)
        }
        if !near(
            &path(&o)
                .map(|p| {
                    let r = p.bounding_box();
                    let w = o
                        .looks
                        .iter()
                        .filter_map(|l| l.pen())
                        .map(|p| p.width)
                        .fold(0.0, f64::max)
                        * 4.0;
                    kurbo::Shape::to_path(&r.inflate(w, w), 0.1)
                })
                .unwrap_or_default(),
        ) {
            out.push(id);
            continue;
        }
        let mut new = flat;
        let left = if let Kind::Group(c) = &mut new.kind {
            let mut keep = Vec::new();
            for mut c in std::mem::take(c) {
                if cut(Arc::make_mut(&mut c), &rub)? {
                    keep.push(c);
                }
            }
            keep.iter_mut().for_each(|c| a.number(Arc::make_mut(c)));
            *c = keep;
            !c.is_empty()
        } else {
            cut(&mut new, &rub)?
        };
        n += 1;
        if left {
            if let Some(x) = a.get_mut(id) {
                *x = new;
            }
            out.push(id);
        } else {
            a.remove(id);
        }
    }
    if n == 0 {
        Err("There is nothing to rub out here".into())
    } else {
        Ok(out)
    }
}

/// One path with all outlines; where they overlap is a hole.
pub fn compound(a: &mut Art, ids: &[ObjectId]) -> Result<Vec<ObjectId>, String> {
    let p = several(a, ids)?;
    let lead = &p[p.len() - 1];
    let mut all = BezPath::new();
    for id in a.outermost(ids) {
        let Some(o) = a.get(id) else { continue };
        area(o, around(a, id)).into_iter().for_each(|x| all.extend(x.0));
    }
    let mut o = made(a, lead.id, lead.look, &all).ok_or(NOTHING)?;
    for l in &mut o.looks {
        if let Place::Fill { evenodd } = &mut l.place {
            *evenodd = true;
        }
    }
    let gone: Vec<ObjectId> = p.iter().map(|p| p.id).collect();
    Ok(swap(a, lead.id, &gone, vec![o]))
}

/// Every part of a path as an object.
pub fn release(a: &mut Art, ids: &[ObjectId]) -> Result<Vec<ObjectId>, String> {
    let mut out = Vec::new();
    let mut n = 0;
    for id in a.outermost(ids) {
        let Some(o) = a.get(id).cloned() else { continue };
        let Kind::Shape(Figure::Path(c)) = &o.kind else {
            out.push(id);
            continue;
        };
        if c.len() < 2 {
            out.push(id);
            continue;
        }
        n += 1;
        let one = |c: &Contour| Object {
            kind: Kind::Shape(Figure::Path(vec![c.clone()])),
            ..(*o).clone()
        };
        let new = c.iter().map(one).collect();
        out.extend(swap(a, id, &[id], new));
    }
    if n == 0 {
        return Err("Only paths of several parts can be taken apart".into());
    }
    Ok(out)
}

/// What the shape builder does: the regions `hit` out of `all` (see [`areas`] and [`cells`]) become one shape, or go away.
pub fn build(a: &mut Art, ids: &[ObjectId], all: &[Cell], hit: &[usize], erase: bool) -> Result<Vec<ObjectId>, String> {
    let p = parts(a, ids)?;
    let top = p.last().ok_or(NOTHING)?.id;
    // Regions share their edges exactly, so joining them is safer than subtracting one shape from another.
    let join = |f: &dyn Fn(usize) -> bool| {
        let v: Vec<Area> = (0..all.len())
            .filter(|i| f(*i))
            .map(|i| (all[i].path.clone(), false))
            .collect();
        combine(&v, Combine::Unite)
    };
    let look = hit.first().and_then(|i| p.get(*all.get(*i)?.within.last()?));
    let piece = match look {
        Some(l) if !erase => made(a, top, l.look, &join(&|i| hit.contains(&i))?),
        _ => None,
    };
    let mut out = Vec::new();
    let mut gone = Vec::new();
    for (k, q) in p.iter().enumerate() {
        if !hit.iter().any(|i| all.get(*i).is_some_and(|c| c.within.contains(&k))) {
            out.push(q.id);
            continue;
        }
        let rest = join(&|i| all[i].within.contains(&k) && !hit.contains(&i))?;
        let new = made(a, q.id, q.look, &rest).into_iter().collect();
        out.extend(swap(a, q.id, &[], new));
        // Removed at the end, as the place of the topmost is still needed.
        gone.push(q.id);
    }
    let new = swap(a, top, &gone, piece.into_iter().collect());
    if out.is_empty() && new.is_empty() {
        return Err(NOTHING.into());
    }
    out.extend(new);
    Ok(out)
}

/// What each object covers in the drawing, for the shape builder.
pub fn areas(a: &Art, ids: &[ObjectId]) -> Result<Vec<Area>, String> {
    Ok(parts(a, ids)?.into_iter().map(|p| p.area).collect())
}

/// Cut objects along a line. Open paths are cut where the line crosses them.
pub fn knife(a: &mut Art, ids: &[ObjectId], line: &[[f64; 2]]) -> Result<Vec<ObjectId>, String> {
    let mut out = Vec::new();
    let mut n = 0;
    for id in a.outermost(ids) {
        let own = placed(a, id);
        let Some(o) = a.get(id).cloned() else { continue };
        if own.determinant().abs() < 1e-12
            || matches!(o.kind, Kind::Picture(_))
            || (o.combine.is_none() && !o.children().is_empty())
        {
            out.push(id);
            continue;
        }
        let line: Vec<[f64; 2]> = line
            .iter()
            .map(|q| {
                let q = own.inverse() * kurbo::Point::new(q[0], q[1]);
                [q.x, q.y]
            })
            .collect();
        let mut plain = (*o).clone();
        crate::geometry::to_path(&mut plain);
        let Kind::Shape(Figure::Path(c)) = &plain.kind else {
            out.push(id);
            continue;
        };
        let (closed, mut open): (Vec<Contour>, Vec<Contour>) = c.iter().cloned().partition(|c| c.closed);
        let cuts = crate::nodes::cut_open(&mut open, &line);
        let p = crate::geometry::contours_path(&closed);
        let pieces = if closed.is_empty() {
            Vec::new()
        } else {
            crate::nodes::knife(&p, evenodd(&o), &line)?
        };
        // One piece in one place was missed by the knife.
        let whole = combine(&[(p, evenodd(&o))], Combine::Unite)?;
        let islands = crate::combine::cells(&[(whole, false)])?.len();
        if cuts == 0 && pieces.len() <= islands {
            out.push(id);
            continue;
        }
        n += 1;
        let one = |c: Vec<Contour>| Object {
            kind: Kind::Shape(Figure::Path(c)),
            ..plain.clone()
        };
        let new = pieces
            .iter()
            .map(|p| one(contours(p)))
            .chain(open.into_iter().map(|c| one(vec![c])))
            .collect();
        out.extend(swap(a, id, &[id], new));
    }
    if n == 0 {
        return Err("The line does not cut any of these objects".into());
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use yarumi_document::art::Paint;

    fn sq(x: f64, s: f64, c: f32) -> Object {
        let mut o = Object::new(Kind::Shape(Figure::Rect {
            w: s,
            h: s,
            corners: Default::default(),
        }));
        o.xform[4] = x;
        o.looks.push(Look::fill(Paint::Flat([c, 0.0, 0.0, 1.0])));
        o
    }
    /// Two overlapping squares in a drawing, the second in a scaled group.
    fn two() -> (Art, Vec<ObjectId>) {
        let mut a = Art::default();
        let one = a.add(sq(0.0, 10.0, 0.1), None);
        let mut g = Object::new(Kind::Group(vec![Arc::new(sq(2.5, 5.0, 0.2))]));
        g.xform = [2.0, 0.0, 0.0, 2.0, 0.0, 0.0];
        let g = a.add(g, None);
        (a, vec![one, g])
    }
    fn size(a: &Art, id: ObjectId) -> f64 {
        let o = a.get(id).unwrap();
        area(o, around(a, id)).iter().map(|p| p.0.area().abs()).sum()
    }
    fn red(a: &Art, id: ObjectId) -> f32 {
        match a.get(id).unwrap().looks[0].paint {
            Paint::Flat(c) => c[0],
            _ => panic!(),
        }
    }

    #[test]
    fn shapes_are_combined_where_they_are() {
        for (how, want, color) in [
            (Combine::Unite, 150.0, 0.2),
            (Combine::Intersect, 50.0, 0.2),
            (Combine::Subtract, 50.0, 0.1),
            (Combine::Exclude, 100.0, 0.2),
        ] {
            let (mut a, ids) = two();
            let v = unite(&mut a, &ids, how).unwrap();
            assert_eq!((v.len(), a.objects.len()), (1, 1));
            assert!((size(&a, v[0]) - want).abs() < 1e-6, "{how:?} {}", size(&a, v[0]));
            assert_eq!(red(&a, v[0]), color);
            // Live ones cover the same and follow their parts.
            let (mut a, ids) = two();
            let v = live(&mut a, &ids, how).unwrap();
            assert!((size(&a, v[0]) - want).abs() < 1e-6, "live {how:?}");
            assert_eq!(red(&a, v[0]), color);
            a.get_mut(ids[0]).unwrap().xform[4] = -100.0;
            let far = [200.0, 0.0, 100.0, 200.0][how as usize];
            assert!((size(&a, v[0]) - far).abs() < 1e-6, "moved {how:?} {}", size(&a, v[0]));
            assert_eq!(crate::geometry::ungroup(&mut a, v[0]).unwrap(), ids);
        }
        let (mut a, ids) = two();
        assert!(unite(&mut a, &ids[..1], Combine::Unite).is_err());
    }
    #[test]
    fn dividing_trimming_and_cropping() {
        let sizes = |a: &Art, v: &[ObjectId]| v.iter().map(|i| size(a, *i).round()).collect::<Vec<_>>();
        let (mut a, ids) = two();
        let v = divide(&mut a, &ids).unwrap();
        assert_eq!(sizes(&a, &v), [50.0, 50.0, 50.0]);
        assert_eq!(v.iter().map(|i| red(&a, *i)).collect::<Vec<_>>(), [0.1, 0.2, 0.2]);
        let (mut a, ids) = two();
        let v = trim(&mut a, &ids, false).unwrap();
        assert_eq!(sizes(&a, &v), [50.0, 100.0]);
        // The same colour in different places merges too.
        let mut a = Art::default();
        let ids: Vec<ObjectId> = [(0.0, 0.3), (5.0, 0.3), (8.0, 0.4)]
            .map(|(x, c)| a.add(sq(x, 10.0, c), None))
            .to_vec();
        let v = trim(&mut a, &ids, true).unwrap();
        assert_eq!(sizes(&a, &v), [80.0, 100.0]);
        let (mut a, ids) = two();
        let v = crop(&mut a, &ids).unwrap();
        assert_eq!((sizes(&a, &v), red(&a, v[0])), (vec![50.0], 0.1));
        let (mut a, ids) = two();
        let v = compound(&mut a, &ids).unwrap();
        let o = a.get(v[0]).unwrap();
        assert!(evenodd(o) && matches!(&o.kind, Kind::Shape(Figure::Path(c)) if c.len() == 2));
        assert_eq!(release(&mut a, &v).unwrap().len(), 2);
    }
    #[test]
    fn strokes_become_shapes() {
        for (side, want) in [(Side::Center, 80.0), (Side::Inside, 64.0), (Side::Outside, 96.0)] {
            let mut a = Art::default();
            let mut o = sq(0.0, 10.0, 0.1);
            let pen = Pen {
                width: 2.0,
                side,
                ..Default::default()
            };
            o.looks.push(Look::stroke(Paint::Flat([0.0, 0.0, 0.0, 1.0]), pen));
            let id = a.add(o, None);
            assert_eq!(expand(&mut a, &[id], Depth::Strokes).unwrap(), (1, vec![]));
            let g = a.get(id).unwrap();
            let s = g.children()[1].id;
            assert!((size(&a, s) - want).abs() < 1e-3, "{side:?} {}", size(&a, s));
            assert_eq!(size(&a, g.children()[0].id), 100.0);
        }
    }
    #[test]
    fn building_leaves_no_slivers() {
        for k in 0..20 {
            let at = |x: f64| {
                let mut o = Object::new(Kind::Shape(Figure::Ellipse { w: 226.113, h: 226.113 }));
                o.xform = [1.0, 0.0, 0.0, 1.0, 373.991 + x, 740.675 + k as f64 * 0.137];
                o.looks.push(Look::fill(Paint::Flat([0.0; 4])));
                o
            };
            let mut a = Art::default();
            let ids = [a.add(at(0.0), None), a.add(at(150.742 + k as f64 * 0.31), None)];
            let v: Vec<Area> = areas(&a, &ids).unwrap();
            // The general way must not leave any either.
            let c = combine(
                &[v[1].clone(), (cells(&v[1..]).unwrap()[0].path.clone(), false)],
                Combine::Subtract,
            );
            assert!(c.unwrap().elements().is_empty());
            let all = cells(&v).unwrap();
            let hit: Vec<usize> = (0..all.len()).filter(|i| all[*i].within.contains(&1)).collect();
            let v = build(&mut a, &ids, &all, &hit, false).unwrap();
            assert_eq!(
                v.len(),
                2,
                "{k}: {:?}",
                v.iter().map(|i| size(&a, *i)).collect::<Vec<_>>()
            );
        }
    }
    #[test]
    fn building_and_cutting() {
        let (mut a, ids) = two();
        let list = areas(&a, &ids).unwrap();
        let all = cells(&list).unwrap();
        let shared = all.iter().position(|c| c.within.len() == 2).unwrap();
        let mut b = a.clone();
        let made = build(&mut a, &ids, &all, &[shared], false).unwrap();
        let sum: f64 = made.iter().map(|i| size(&a, *i)).sum();
        assert!(made.len() == 3 && (sum - 150.0).abs() < 1e-6, "{sum}");
        assert_eq!(red(&a, made[2]), 0.2);
        let left = build(&mut b, &ids, &all, &[shared], true).unwrap();
        assert_eq!(
            left.iter().map(|i| size(&b, *i).round()).collect::<Vec<_>>(),
            [50.0, 50.0]
        );
        let mut a = Art::default();
        let id = a.add(sq(5.0, 10.0, 0.1), None);
        let v = knife(&mut a, &[id], &[[8.0, -5.0], [8.0, 20.0]]).unwrap();
        let mut s: Vec<f64> = v.iter().map(|i| size(&a, *i).round()).collect();
        s.sort_by(f64::total_cmp);
        assert_eq!(s, [30.0, 70.0]);
        assert!(knife(&mut a, &v, &[[80.0, -5.0], [80.0, 20.0]]).is_err());
    }

    #[test]
    fn appearance_becomes_shapes_and_an_eraser_takes_only_its_way() {
        use yarumi_document::art::{Effect, What};
        let area = |a: &Art, id: ObjectId| -> f64 {
            fn go(o: &Object) -> f64 {
                match &o.kind {
                    Kind::Group(c) => c.iter().map(|c| go(c)).sum(),
                    _ => path(o).map_or(0.0, |p| p.area().abs()),
                }
            }
            go(a.get(id).unwrap())
        };
        let mut a = Art::default();
        let mut o = Object::new(Kind::Shape(Figure::Rect {
            w: 100.0,
            h: 100.0,
            corners: Default::default(),
        }));
        o.looks.push(Look::fill(Paint::Tile(Arc::new(crate::stock::pattern(
            2,
            20.0,
            [0.0, 0.0, 0.0, 1.0],
        )))));
        let tiled = a.add(o.clone(), None);
        assert_eq!(expand(&mut a, &[tiled], Depth::Strokes).unwrap().0, 0);
        assert_eq!(expand(&mut a, &[tiled], Depth::All).unwrap(), (1, vec![]));
        // Checks cover half; only whole cells touch the inside.
        assert_eq!(area(&a, tiled), 5000.0);
        assert!(a.walk().len() > 25 && a.walk().iter().all(|(_, o)| o.id > 0));

        o.looks = vec![Look::fill(Paint::Flat([0.0, 0.0, 0.0, 1.0]))];
        o.effects.push(Effect {
            on: true,
            what: What::Offset {
                by: 10.0,
                join: yarumi_document::art::Join::Miter,
            },
        });
        let grown = a.add(o, None);
        let mut rub = BezPath::new();
        rub.move_to((-50.0, 40.0));
        rub.line_to((200.0, 40.0));
        rub.line_to((200.0, 60.0));
        rub.line_to((-50.0, 60.0));
        rub.close_path();
        assert_eq!(erase(&mut a, &[grown], &rub).unwrap(), [grown]);
        assert!((area(&a, grown) - 120.0 * 100.0).abs() < 1.0, "{}", area(&a, grown));
        assert!(a.get(grown).unwrap().effects.is_empty());
        assert!(erase(&mut a, &[grown], &(Affine::translate((0.0, 900.0)) * rub)).is_err());
    }
}
