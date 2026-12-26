//! Making new objects out of the outlines of others.

use crate::combine::{Area, Cell, area, cells, combine};
use crate::geometry::{affine, around, contours, evenodd, path, placed, stroke};
use kurbo::BezPath;
use std::sync::Arc;
use yarumi_document::art::{Art, Combine, Contour, Figure, Kind, Look, Object, ObjectId, Pen, Place, Side};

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

/// Strokes become filled shapes. Returns how many did.
pub fn expand(a: &mut Art, ids: &[ObjectId]) -> Result<usize, String> {
    let all: Vec<ObjectId> = a
        .walk()
        .iter()
        .filter(|(_, o)| {
            o.looks
                .iter()
                .any(|l| l.on && l.pen().is_some() && !matches!(o.kind, Kind::Picture(_)))
        })
        .filter(|(_, o)| {
            let t = a.trail(o.id);
            // What is inside a combined shape is not drawn itself.
            let seen = t.iter().rev().skip(1).all(|g| g.combine.is_none());
            seen && t.iter().any(|o| ids.contains(&o.id))
        })
        .map(|(_, o)| o.id)
        .collect();
    for id in &all {
        let scale = placed(a, *id).determinant().abs().sqrt();
        let Some(o) = a.get(*id) else { continue };
        let p = path(o).unwrap_or_default();
        let mut v = Vec::new();
        for l in o.looks.iter().filter(|l| l.on) {
            let mut one = Object::new(o.kind.clone());
            one.combine = o.combine;
            one.looks = vec![l.clone()];
            if let Some(pen) = l.pen() {
                let q = outline(&p, pen, evenodd(o), scale)?;
                one.kind = Kind::Shape(Figure::Path(contours(&q)));
                one.combine = None;
                one.looks[0].place = Place::Fill { evenodd: false };
            }
            v.push(one);
        }
        let mut o = (**o).clone();
        if v.len() == 1 {
            let one = v.remove(0);
            (o.kind, o.combine, o.looks) = (one.kind, one.combine, one.looks);
        } else {
            v.iter_mut().for_each(|c| a.number(c));
            o.kind = Kind::Group(v.into_iter().map(Arc::new).collect());
            (o.combine, o.looks) = (None, Vec::new());
        }
        if let Some(x) = a.get_mut(*id) {
            *x = o;
        }
    }
    Ok(all.len())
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
    use kurbo::Shape as _;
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
            assert_eq!(expand(&mut a, &[id]).unwrap(), 1);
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
}
