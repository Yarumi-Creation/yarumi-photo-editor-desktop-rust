//! Combining outlines: uniting, cutting, dividing. Curves stay curves.
//!
//! The result may differ from the exact one by about a millionth of the drawing's size.

use crate::geometry;
use kurbo::{Affine, BezPath, PathEl, Shape as _};
use linesweeper::topology::{Topology, WindingNumber};
use std::sync::{Arc, Mutex};
use yarumi_document::art::{Combine, Object};

/// An outline and whether its overlaps are holes.
pub type Area = (BezPath, bool);

/// How often each outline goes around a point: in the order of the outlines, without zeros.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
struct Around(Vec<(u32, i32)>);

impl std::ops::AddAssign for Around {
    fn add_assign(&mut self, o: Self) {
        for (k, n) in o.0 {
            match self.0.binary_search_by_key(&k, |e| e.0) {
                Ok(i) => {
                    self.0[i].1 += n;
                    if self.0[i].1 == 0 {
                        self.0.remove(i);
                    }
                }
                Err(i) => self.0.insert(i, (k, n)),
            }
        }
    }
}
impl std::ops::Add for Around {
    type Output = Self;
    fn add(mut self, o: Self) -> Self {
        self += o;
        self
    }
}
impl WindingNumber for Around {
    type Tag = u32;
    fn single(tag: u32, positive: bool) -> Self {
        Self(vec![(tag, if positive { 1 } else { -1 })])
    }
    fn of_tag(&self, tag: u32) -> Self {
        Self(self.0.iter().copied().filter(|e| e.0 == tag).collect())
    }
}

/// Every part ends where it began, as filling sees it.
fn close(p: &BezPath) -> BezPath {
    let mut out = BezPath::new();
    let mut open = false;
    for e in p.elements() {
        if matches!(e, PathEl::MoveTo(_)) && open {
            out.close_path();
        }
        open = !matches!(e, PathEl::ClosePath);
        out.push(*e);
    }
    if open {
        out.close_path();
    }
    out
}

/// The plane cut up by outlines.
struct Map<'a> {
    areas: &'a [Area],
    top: Topology<Around>,
    /// Pieces thinner than this come from curves that nearly coincide.
    thin: f64,
}
impl<'a> Map<'a> {
    fn new(areas: &'a [Area]) -> Result<Self, String> {
        const FAILED: &str = "These outlines could not be combined";
        let paths: Vec<BezPath> = areas.iter().map(|a| close(&a.0)).collect();
        let size = paths
            .iter()
            .filter(|p| !p.elements().is_empty())
            .map(|p| p.bounding_box())
            .map(|b| b.x0.abs().max(b.x1.abs()).max(b.y0.abs()).max(b.y1.abs()))
            .fold(0.0, f64::max);
        if !size.is_finite() {
            return Err(FAILED.into());
        }
        let list = paths.iter().zip(0u32..);
        // The library is young: a bug in it must not take the program down.
        let top = std::panic::catch_unwind(|| Topology::from_paths(list, (size * 1e-9).max(1e-9)));
        match top {
            Ok(Ok(top)) => Ok(Self {
                areas,
                top,
                thin: size * 1e-5,
            }),
            _ => Err(FAILED.into()),
        }
    }
    /// Which outlines hold a region.
    fn holds(&self, w: &Around) -> Vec<usize> {
        let inside = |(k, n): &(u32, i32)| if self.areas[*k as usize].1 { n % 2 != 0 } else { true };
        w.0.iter().filter(|e| inside(e)).map(|e| e.0 as usize).collect()
    }
    /// The outline of all regions `f` says yes to, as connected pieces with their holes.
    fn pieces(&self, f: impl Fn(&[usize]) -> bool) -> Result<Vec<BezPath>, String> {
        let run = || self.top.contours(|w| f(&self.holds(w)));
        let c = std::panic::catch_unwind(std::panic::AssertUnwindSafe(run))
            .map_err(|_| "These outlines could not be combined")?;
        Ok(c.grouped()
            .into_iter()
            .map(|g| {
                let mut p = BezPath::new();
                g.into_iter().for_each(|i| p.extend(tidy(&c[i].path)));
                p
            })
            .filter(|p| {
                let b = p.bounding_box();
                p.area().abs() > (b.width() + b.height()) * self.thin
            })
            .collect())
    }
    fn whole(&self, f: impl Fn(&[usize]) -> bool) -> Result<BezPath, String> {
        let mut all = BezPath::new();
        self.pieces(f)?.into_iter().for_each(|p| all.extend(p));
        Ok(all)
    }
}

/// Curves that are straight become lines, and lines that go on in the same direction become one.
fn tidy(p: &BezPath) -> BezPath {
    let b = p.bounding_box();
    let tiny = (b.width() + b.height()) * 1e-7;
    let mut v: Vec<PathEl> = Vec::new();
    let mut from = kurbo::Point::ZERO;
    for e in p.elements() {
        let flat = |c: &[kurbo::Point], to: kurbo::Point| {
            let line = kurbo::Line::new(from, to);
            let l = line.length();
            l > 0.0
                && c.iter().all(|q| {
                    let (d, r) = (to - from, *q - from);
                    (d.cross(r) / l).abs() < tiny && (-tiny..=l + tiny).contains(&(d.dot(r) / l))
                })
        };
        let e = match *e {
            PathEl::CurveTo(a, b, c) if flat(&[a, b], c) => PathEl::LineTo(c),
            PathEl::QuadTo(a, b) if flat(&[a], b) => PathEl::LineTo(b),
            e => e,
        };
        let Some(to) = e.end_point() else {
            v.push(e);
            continue;
        };
        if let (PathEl::LineTo(_), [.., before, PathEl::LineTo(m)]) = (e, &v[..])
            && let Some(s) = before.end_point()
        {
            let (d, r) = (to - s, *m - s);
            if d.hypot() > 0.0 && (d.cross(r) / d.hypot()).abs() < tiny && r.dot(to - *m) >= 0.0 {
                v.pop();
            }
        }
        v.push(e);
        from = to;
    }
    BezPath::from_vec(v)
}

/// Bottom to top; `Subtract` takes everything above from the lowest.
pub fn combine(areas: &[Area], how: Combine) -> Result<BezPath, String> {
    let n = areas.len();
    Map::new(areas)?.whole(|h| match how {
        Combine::Unite => !h.is_empty(),
        Combine::Intersect => h.len() == n,
        Combine::Subtract => h == [0],
        Combine::Exclude => h.len() % 2 == 1,
    })
}

/// A region of the plane and the outlines that hold it.
#[derive(Debug, Clone)]
pub struct Cell {
    pub within: Vec<usize>,
    pub path: BezPath,
}

/// All regions the outlines cut each other into.
pub fn cells(areas: &[Area]) -> Result<Vec<Cell>, String> {
    let map = Map::new(areas)?;
    let mut kinds: Vec<Vec<usize>> = Vec::new();
    for i in map.top.segment_indices() {
        for w in [
            map.top.winding_clockwise(i.first_half()),
            map.top.winding_counter_clockwise(i.first_half()),
        ] {
            let h = map.holds(w);
            if !h.is_empty() && !kinds.contains(&h) {
                kinds.push(h);
            }
        }
    }
    // Lower outlines first, as they are drawn.
    kinds.sort();
    let mut out = Vec::new();
    for k in kinds {
        out.extend(map.pieces(|h| h == k)?.into_iter().map(|path| Cell {
            within: k.clone(),
            path,
        }));
    }
    Ok(out)
}

/// The area an object covers with its fill, in the coordinates `m` leads to.
pub fn area(o: &Object, m: Affine) -> Vec<Area> {
    let m = m * geometry::affine(&o.xform);
    if o.combine.is_none() && !o.children().is_empty() {
        let c = o.children().iter().filter(|c| c.visible);
        return c.flat_map(|c| area(c, m)).collect();
    }
    let p = geometry::path(o).unwrap_or_default();
    if p.elements().is_empty() {
        return Vec::new();
    }
    vec![(m * p, geometry::evenodd(o))]
}

type Known = (Vec<Arc<Object>>, Combine, BezPath);
/// The last results of live groups. They are asked for with every drawing and every click.
static KNOWN: Mutex<Vec<Known>> = Mutex::new(Vec::new());

/// The outline of a live group, made from what it holds.
pub fn live(parts: &[Arc<Object>], how: Combine) -> BezPath {
    let same =
        |k: &Known| k.1 == how && k.0.len() == parts.len() && k.0.iter().zip(parts).all(|(a, b)| Arc::ptr_eq(a, b));
    let lock = || KNOWN.lock().unwrap_or_else(|e| e.into_inner());
    if let Some(k) = lock().iter().find(|k| same(k)) {
        return k.2.clone();
    }
    let areas: Vec<Area> = parts
        .iter()
        .filter(|o| o.visible)
        .filter_map(|o| match &area(o, Affine::IDENTITY)[..] {
            [] => None,
            [one] => Some(one.clone()),
            // A group counts as one shape.
            many => Some((combine(many, Combine::Unite).unwrap_or_default(), false)),
        })
        .collect();
    let p = combine(&areas, how).unwrap_or_else(|e| {
        tracing::warn!("{e}");
        BezPath::new()
    });
    let mut k = lock();
    k.insert(0, (parts.to_vec(), how, p.clone()));
    k.truncate(64);
    p
}

#[cfg(test)]
mod tests {
    use super::*;
    use kurbo::{Circle, Point, Rect};

    fn sq(x: f64, y: f64, s: f64) -> Area {
        (Rect::new(x, y, x + s, y + s).to_path(0.1), false)
    }
    fn round(x: f64, r: f64) -> Area {
        (Circle::new((x, 0.0), r).to_path(1e-6), false)
    }
    fn size(p: &BezPath) -> f64 {
        p.area().abs()
    }

    #[test]
    fn areas_add_up() {
        let v = [sq(0.0, 0.0, 10.0), sq(5.0, 5.0, 10.0)];
        for (how, want) in [
            (Combine::Unite, 175.0),
            (Combine::Intersect, 25.0),
            (Combine::Subtract, 75.0),
            (Combine::Exclude, 150.0),
        ] {
            let p = combine(&v, how).unwrap();
            assert!((size(&p) - want).abs() < 1e-6, "{how:?} {}", size(&p));
        }
        // Eight corners and nothing in between.
        let p = combine(&v, Combine::Unite).unwrap();
        assert_eq!(geometry::contours(&p)[0].nodes.len(), 8, "{}", p.to_svg());
    }
    #[test]
    fn curves_stay_curves() {
        let v = [round(0.0, 10.0), round(10.0, 10.0)];
        let p = combine(&v, Combine::Unite).unwrap();
        let lens = 2.0 * 100.0 * (0.5f64).acos() - 5.0 * 300.0f64.sqrt();
        let want = 200.0 * std::f64::consts::PI - lens;
        assert!((size(&p) - want).abs() < 0.2, "{} {want}", size(&p));
        let n: usize = geometry::contours(&p).iter().map(|c| c.nodes.len()).sum();
        assert!(n <= 24, "{n} points: {}", p.to_svg());
        assert!(
            combine(&[round(0.0, 5.0), round(20.0, 5.0)], Combine::Intersect)
                .unwrap()
                .elements()
                .is_empty()
        );
    }
    #[test]
    fn holes_and_awkward_places() {
        // A hole, drawn in either direction.
        let hole = combine(&[sq(0.0, 0.0, 10.0), sq(2.0, 2.0, 4.0)], Combine::Subtract).unwrap();
        assert!((size(&hole) - 84.0).abs() < 1e-6);
        assert_eq!(hole.winding(Point::new(4.0, 4.0)), 0);
        // The same shape twice, and shapes that only touch.
        let a = sq(0.0, 0.0, 10.0);
        assert!(size(&combine(&[a.clone(), a.clone()], Combine::Subtract).unwrap()) < 1e-6);
        assert!((size(&combine(&[a.clone(), sq(10.0, 0.0, 10.0)], Combine::Unite).unwrap()) - 200.0).abs() < 1e-6);
        // A star crossing itself: the middle is a hole or not.
        let mut star = BezPath::new();
        for i in 0..5 {
            let t = i as f64 * 144.0f64.to_radians();
            let q = (t.sin() * 10.0, -t.cos() * 10.0);
            if i == 0 { star.move_to(q) } else { star.line_to(q) }
        }
        let [full, hollow] = [false, true].map(|e| size(&combine(&[(star.clone(), e)], Combine::Unite).unwrap()));
        assert!(
            (full - 112.257).abs() < 0.01 && (hollow - 77.55).abs() < 0.1,
            "{full} {hollow}"
        );
        assert!(combine(&[], Combine::Unite).unwrap().elements().is_empty());
        assert!(
            combine(
                &[(Rect::new(0.0, 0.0, f64::NAN, 1.0).to_path(0.1), false)],
                Combine::Unite
            )
            .is_err()
        );
    }
    #[test]
    fn cells_cover_everything_once() {
        let c = cells(&[sq(0.0, 0.0, 10.0), sq(5.0, 0.0, 10.0), sq(20.0, 0.0, 1.0)]).unwrap();
        let all: Vec<(Vec<usize>, f64)> = c.iter().map(|c| (c.within.clone(), size(&c.path).round())).collect();
        assert_eq!(
            all,
            [(vec![0], 50.0), (vec![0, 1], 50.0), (vec![1], 50.0), (vec![2], 1.0)]
        );
    }
}
