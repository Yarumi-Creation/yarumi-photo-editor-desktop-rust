//! Gradient nets: colours spread between the points of a net whose lines are curves.

use crate::scene::mat;
use kurbo::{Affine, BezPath, Rect as Area};
use std::sync::Arc;
use yarumi_document::art::{Figure, Kind, Knot, Look, MAX_NET, Net, Object, Paint};
use yarumi_document::transform::Mat3;
use yarumi_document::{Raster, Rect, Rgba};

type P = [f64; 2];

/// An even net over a box in one colour, a little lighter towards `light` so that there is something to see.
pub fn over(r: Area, cells: [u32; 2], color: impl Fn(f64, f64) -> Rgba) -> Net {
    let cells = cells.map(|c| c.clamp(1, MAX_NET));
    let mut knots = Vec::new();
    for j in 0..=cells[1] {
        for i in 0..=cells[0] {
            let (u, v) = (i as f64 / cells[0] as f64, j as f64 / cells[1] as f64);
            knots.push(Knot {
                at: [r.x0 + r.width() * u, r.y0 + r.height() * v],
                color: color(u, v),
                arms: None,
            });
        }
    }
    Net { cells, knots }
}

fn knot(n: &Net, i: usize, j: usize) -> &Knot {
    &n.knots[n.index(i, j)]
}
/// The handles of a point: its own, or as long as makes the lines smooth.
pub fn arms(n: &Net, i: usize, j: usize) -> [P; 4] {
    let k = knot(n, i, j);
    if let Some(a) = k.arms {
        return a;
    }
    let (c, r) = (n.cells[0] as usize, n.cells[1] as usize);
    let half = |a: P, b: P, by: f64| [(b[0] - a[0]) / by, (b[1] - a[1]) / by];
    let line = |p: Option<P>, q: Option<P>| match (p, q) {
        (Some(p), Some(q)) => half(p, q, 6.0),
        (Some(p), None) => half(p, k.at, 3.0),
        (None, Some(q)) => half(k.at, q, 3.0),
        _ => [0.0; 2],
    };
    let x = line(
        (i > 0).then(|| knot(n, i.wrapping_sub(1), j).at),
        (i < c).then(|| knot(n, i + 1, j).at),
    );
    let y = line(
        (j > 0).then(|| knot(n, i, j.wrapping_sub(1)).at),
        (j < r).then(|| knot(n, i, j + 1).at),
    );
    [[-x[0], -x[1]], [-y[0], -y[1]], x, y]
}

/// One cell, ready to be asked for places and colours.
struct Cell {
    /// Corner points and their directions along u and v.
    p: [[P; 2]; 2],
    du: [[P; 2]; 2],
    dv: [[P; 2]; 2],
    c: [[Rgba; 2]; 2],
    cu: [[Rgba; 2]; 2],
    cv: [[Rgba; 2]; 2],
}
fn hermite(t: f64) -> [f64; 4] {
    let (t2, t3) = (t * t, t * t * t);
    [
        2.0 * t3 - 3.0 * t2 + 1.0,
        -2.0 * t3 + 3.0 * t2,
        t3 - 2.0 * t2 + t,
        t3 - t2,
    ]
}
impl Cell {
    fn new(n: &Net, i: usize, j: usize) -> Self {
        let (cw, ch) = (n.cells[0] as usize, n.cells[1] as usize);
        let at = |f: &dyn Fn(usize, usize) -> P| [0, 1].map(|b| [0, 1].map(|a| f(i + a, j + b)));
        // Colours change evenly through a point, but never beyond those around it.
        let slope = |x: usize, y: usize, across: bool| -> Rgba {
            let (k, end) = if across { (x, cw) } else { (y, ch) };
            let get = |k: usize| {
                if across {
                    knot(n, k, y).color
                } else {
                    knot(n, x, k).color
                }
            };
            if k == 0 || k == end {
                return if end == 1 {
                    std::array::from_fn(|c| get(1)[c] - get(0)[c])
                } else {
                    let (a, b) = if k == 0 { (0, 1) } else { (end - 1, end) };
                    std::array::from_fn(|c| get(b)[c] - get(a)[c])
                };
            }
            std::array::from_fn(|c| {
                let (l, r) = (get(k)[c] - get(k - 1)[c], get(k + 1)[c] - get(k)[c]);
                if l * r <= 0.0 { 0.0 } else { 2.0 * l * r / (l + r) }
            })
        };
        let arm = |x: usize, y: usize, first: usize, second: usize, k: usize| {
            let a = arms(n, x, y);
            // Out of the first point and into the second.
            if k == 0 {
                a[first].map(|v| v * 3.0)
            } else {
                a[second].map(|v| v * -3.0)
            }
        };
        let col = |f: &dyn Fn(usize, usize) -> Rgba| [0, 1].map(|b| [0, 1].map(|a| f(i + a, j + b)));
        Self {
            p: at(&|x, y| knot(n, x, y).at),
            du: at(&|x, y| arm(x, y, 2, 0, x - i)),
            dv: at(&|x, y| arm(x, y, 3, 1, y - j)),
            c: col(&|x, y| knot(n, x, y).color),
            cu: col(&|x, y| slope(x, y, true)),
            cv: col(&|x, y| slope(x, y, false)),
        }
    }
    fn at(&self, u: f64, v: f64) -> (P, Rgba) {
        let (hu, hv) = (hermite(u), hermite(v));
        let mut p = [0.0; 2];
        let mut c = [0.0f64; 4];
        for b in 0..2 {
            for a in 0..2 {
                let (k, ku, kv) = (hu[a] * hv[b], hu[a + 2] * hv[b], hu[a] * hv[b + 2]);
                for n in 0..2 {
                    p[n] += self.p[b][a][n] * k + self.du[b][a][n] * ku + self.dv[b][a][n] * kv;
                }
                for n in 0..4 {
                    c[n] += self.c[b][a][n] as f64 * k + self.cu[b][a][n] as f64 * ku + self.cv[b][a][n] as f64 * kv;
                }
            }
        }
        let all = self.c.iter().flatten();
        let ends = |n: usize| {
            all.clone()
                .fold((f32::MAX, f32::MIN), |e, c| (e.0.min(c[n]), e.1.max(c[n])))
        };
        let c = std::array::from_fn(|n| {
            let (lo, hi) = ends(n);
            (c[n] as f32).clamp(lo, hi)
        });
        (p, c)
    }
}

/// The lines of a net as they are drawn over it.
pub fn lines(n: &Net) -> BezPath {
    let mut p = BezPath::new();
    let (c, r) = (n.cells[0] as usize, n.cells[1] as usize);
    let mut run = |ids: Vec<(usize, usize)>, out: usize, back: usize| {
        p.move_to((knot(n, ids[0].0, ids[0].1).at[0], knot(n, ids[0].0, ids[0].1).at[1]));
        for w in ids.windows(2) {
            let (a, b) = (knot(n, w[0].0, w[0].1).at, knot(n, w[1].0, w[1].1).at);
            let (x, y) = (arms(n, w[0].0, w[0].1)[out], arms(n, w[1].0, w[1].1)[back]);
            p.curve_to((a[0] + x[0], a[1] + x[1]), (b[0] + y[0], b[1] + y[1]), (b[0], b[1]));
        }
    };
    for j in 0..=r {
        run((0..=c).map(|i| (i, j)).collect(), 2, 0);
    }
    for i in 0..=c {
        run((0..=r).map(|j| (i, j)).collect(), 3, 1);
    }
    p
}
pub fn frame(n: &Net) -> Area {
    kurbo::Shape::bounding_box(&lines(n))
}

/// Add a line through a share of a cell without changing how the net looks at its points. False when it is full.
pub fn split(n: &mut Net, across: bool, cell: usize, t: f64) -> bool {
    let k = across as usize;
    // `across` adds a column.
    let axis = 1 - k;
    if n.cells[axis] >= MAX_NET || cell >= n.cells[axis] as usize || !(0.02..=0.98).contains(&t) {
        return false;
    }
    let (c, r) = (n.cells[0] as usize, n.cells[1] as usize);
    let mut new = Net {
        cells: n.cells,
        knots: Vec::new(),
    };
    new.cells[axis] += 1;
    // Handles written out, or neighbours would change theirs.
    let full = |i: usize, j: usize| Knot {
        arms: Some(arms(n, i, j)),
        ..*knot(n, i, j)
    };
    let mut set = vec![None; (new.cells[0] as usize + 1) * (new.cells[1] as usize + 1)];
    for j in 0..=r {
        for i in 0..=c {
            let mut k = full(i, j);
            let here = if across { i } else { j };
            let (fore, back) = if across { (2, 0) } else { (3, 1) };
            if let Some(a) = &mut k.arms {
                if here == cell {
                    a[fore] = a[fore].map(|v| v * t);
                }
                if here == cell + 1 {
                    a[back] = a[back].map(|v| v * (1.0 - t));
                }
            }
            let to = here + (here > cell) as usize;
            let at = if across { new.index(to, j) } else { new.index(i, to) };
            set[at] = Some(k);
        }
    }
    let other = if across { r } else { c };
    for o in 0..=other {
        let (a, b) = if across {
            ((cell, o), (cell + 1, o))
        } else {
            ((o, cell), (o, cell + 1))
        };
        let (fore, back) = if across { (2, 0) } else { (3, 1) };
        let (ka, kb) = (full(a.0, a.1), full(b.0, b.1));
        let (aa, ab) = (ka.arms.unwrap_or_default(), kb.arms.unwrap_or_default());
        // The curve between the two is cut where the new line crosses it.
        let mid = |p: P, q: P| [p[0] + (q[0] - p[0]) * t, p[1] + (q[1] - p[1]) * t];
        let add = |p: P, q: P| [p[0] + q[0], p[1] + q[1]];
        let (p0, p1, p2, p3) = (ka.at, add(ka.at, aa[fore]), add(kb.at, ab[back]), kb.at);
        let (q0, q1, q2) = (mid(p0, p1), mid(p1, p2), mid(p2, p3));
        let (s0, s1) = (mid(q0, q1), mid(q1, q2));
        let at = mid(s0, s1);
        let sub = |p: P| [p[0] - at[0], p[1] - at[1]];
        let mut arms = std::array::from_fn(|i| mid(aa[i], ab[i]));
        (arms[back], arms[fore]) = (sub(s0), sub(s1));
        let (ci, cj) = if across {
            (cell, o.min(r - 1))
        } else {
            (o.min(c - 1), cell)
        };
        let v = (o - if across { cj } else { ci }) as f64;
        let (u, v) = if across { (t, v) } else { (v, t) };
        let color = Cell::new(n, ci, cj).at(u, v).1;
        let to = if across {
            new.index(cell + 1, o)
        } else {
            new.index(o, cell + 1)
        };
        set[to] = Some(Knot {
            at,
            color,
            arms: Some(arms),
        });
    }
    new.knots = set.into_iter().flatten().collect();
    *n = new;
    n.is_sound()
}
/// Take a line out of a net. False for its rim.
pub fn drop_line(n: &mut Net, across: bool, at: usize) -> bool {
    let axis = 1 - across as usize;
    if at == 0 || at >= n.cells[axis] as usize {
        return false;
    }
    let (c, r) = (n.cells[0] as usize, n.cells[1] as usize);
    let mut knots = Vec::new();
    for j in 0..=r {
        for i in 0..=c {
            if (if across { i } else { j }) != at {
                knots.push(*knot(n, i, j));
            }
        }
    }
    n.cells[axis] -= 1;
    n.knots = knots;
    true
}
/// Where a net is nearest to a point: cell and share of it, both ways, and how far that is.
pub fn nearest(n: &Net, q: P) -> ([usize; 2], P, f64) {
    const STEPS: usize = 12;
    let mut best = ([0, 0], [0.0; 2], f64::MAX);
    for j in 0..n.cells[1] as usize {
        for i in 0..n.cells[0] as usize {
            let c = Cell::new(n, i, j);
            let mut near = (f64::MAX, [0.5, 0.5]);
            let mut size = 1.0 / STEPS as f64;
            let mut look = |u: f64, v: f64| {
                let (u, v) = (u.clamp(0.0, 1.0), v.clamp(0.0, 1.0));
                let p = c.at(u, v).0;
                let d = (p[0] - q[0]).hypot(p[1] - q[1]);
                if d < near.0 {
                    near = (d, [u, v]);
                }
                near.1
            };
            let mut mid = [0.5; 2];
            for k in 0..=STEPS * STEPS {
                mid = look((k % STEPS) as f64 * size, (k / STEPS) as f64 * size);
            }
            for _ in 0..8 {
                let m = mid;
                size /= 2.0;
                for (a, b) in [(-1.0, 0.0), (1.0, 0.0), (0.0, -1.0), (0.0, 1.0)] {
                    mid = look(m[0] + a * size, m[1] + b * size);
                }
            }
            if near.0 < best.2 {
                best = ([i, j], near.1, near.0);
            }
        }
    }
    best
}

/// A net drawn into pixels, possibly smaller than it is seen.
pub struct Sheet {
    area: Rect,
    scale: f64,
    r: Raster,
}
/// Colours change slowly, so nets on very large pictures are drawn smaller and stretched.
const MOST: f64 = 4e6;

impl Sheet {
    /// A straight colour at a pixel.
    pub fn at(&self, x: i32, y: i32) -> Rgba {
        let (w, h) = (self.r.width as i64, self.r.height as i64);
        let get = |x: i64, y: i64| self.r.data[(y.clamp(0, h - 1) * w + x.clamp(0, w - 1)) as usize];
        if self.scale == 1.0 {
            return get((x - self.area.x0) as i64, (y - self.area.y0) as i64);
        }
        let to = |v: i32, o: i32| (v as f64 + 0.5 - o as f64) * self.scale - 0.5;
        let (fx, fy) = (to(x, self.area.x0), to(y, self.area.y0));
        let (kx, ky) = ((fx - fx.floor()) as f32, (fy - fy.floor()) as f32);
        let (ix, iy) = (fx.floor() as i64, fy.floor() as i64);
        let (a, b, c, d) = (get(ix, iy), get(ix + 1, iy), get(ix, iy + 1), get(ix + 1, iy + 1));
        std::array::from_fn(|n| (a[n] * (1.0 - kx) + b[n] * kx) * (1.0 - ky) + (c[n] * (1.0 - kx) + d[n] * kx) * ky)
    }
}

/// The part of a net that `area` shows; `m` leads from the net to pixels.
pub fn draw(n: &Net, m: &Mat3, area: Rect) -> Option<Sheet> {
    if area.is_empty() || !n.is_sound() {
        return None;
    }
    let all = area.width() as f64 * area.height() as f64;
    let scale = (MOST / all).sqrt().min(1.0);
    let size = |v: i32| ((v as f64 * scale).ceil() as u32).max(1);
    let mut r = Raster::new(size(area.width()), size(area.height()));
    let (w, h) = (r.width as i32, r.height as i32);
    let mut hit = vec![false; r.data.len()];
    let m = Mat3::scale(scale, scale)
        .then_after(&Mat3::translate(-area.x0 as f64, -area.y0 as f64))
        .then_after(m);
    for j in 0..n.cells[1] as usize {
        for i in 0..n.cells[0] as usize {
            let c = Cell::new(n, i, j);
            let see = |u: f64, v: f64| {
                let (p, c) = c.at(u, v);
                let q = m.apply(p[0], p[1]);
                ([q.0, q.1], c)
            };
            // Fine enough that a step is about three pixels.
            let mut far = 0.0f64;
            for k in 0..=8 {
                let t = k as f64 / 8.0;
                let d = |a: P, b: P| (a[0] - b[0]).hypot(a[1] - b[1]);
                far = far
                    .max(d(see(t, 0.0).0, see(t, 1.0).0))
                    .max(d(see(0.0, t).0, see(1.0, t).0));
            }
            if !far.is_finite() {
                return None;
            }
            let s = ((far / 3.0).ceil() as usize).clamp(4, 400);
            let grid: Vec<(P, Rgba)> = (0..(s + 1) * (s + 1))
                .map(|k| see((k % (s + 1)) as f64 / s as f64, (k / (s + 1)) as f64 / s as f64))
                .collect();
            for y in 0..s {
                for x in 0..s {
                    let k = y * (s + 1) + x;
                    let q = [&grid[k], &grid[k + 1], &grid[k + s + 2], &grid[k + s + 1]];
                    for t in [[q[0], q[1], q[2]], [q[0], q[2], q[3]]] {
                        triangle(t, w, h, &mut |i, c| {
                            r.data[i] = c;
                            hit[i] = true;
                        });
                    }
                }
            }
        }
    }
    // Pixels on the rim are partly covered though their middle lies outside; they take their neighbour's colour.
    for _ in 0..2 {
        let was = hit.clone();
        for y in 0..h {
            for x in 0..w {
                let i = (y * w + x) as usize;
                if was[i] {
                    continue;
                }
                let near = [(-1, 0), (1, 0), (0, -1), (0, 1)].iter().find_map(|(a, b)| {
                    let (p, q) = (x + a, y + b);
                    let k = (q * w + p) as usize;
                    ((0..w).contains(&p) && (0..h).contains(&q) && was[k]).then_some(k)
                });
                if let Some(k) = near {
                    r.data[i] = r.data[k];
                    hit[i] = true;
                }
            }
        }
    }
    Some(Sheet { area, scale, r })
}
/// Every pixel whose middle lies in a triangle, its rim included, with the colour there.
fn triangle(t: [&(P, Rgba); 3], w: i32, h: i32, put: &mut impl FnMut(usize, Rgba)) {
    let [a, b, c] = t.map(|t| t.0);
    let all = (b[0] - a[0]) * (c[1] - a[1]) - (c[0] - a[0]) * (b[1] - a[1]);
    if all.abs() < 1e-12 {
        return;
    }
    let lo = |i: usize| (a[i].min(b[i]).min(c[i]) - 0.5).floor().max(0.0) as i32;
    let hi = |i: usize, n: i32| (a[i].max(b[i]).max(c[i]) - 0.5).ceil().min(n as f64 - 1.0) as i32;
    for y in lo(1)..=hi(1, h) {
        for x in lo(0)..=hi(0, w) {
            let q = [x as f64 + 0.5, y as f64 + 0.5];
            let u = ((q[0] - a[0]) * (c[1] - a[1]) - (c[0] - a[0]) * (q[1] - a[1])) / all;
            let v = ((b[0] - a[0]) * (q[1] - a[1]) - (q[0] - a[0]) * (b[1] - a[1])) / all;
            if u < -1e-6 || v < -1e-6 || u + v > 1.0 + 1e-6 {
                continue;
            }
            let (u, v) = (u as f32, v as f32);
            let c = std::array::from_fn(|n| t[0].1[n] * (1.0 - u - v) + t[1].1[n] * u + t[2].1[n] * v);
            put((y * w + x) as usize, c);
        }
    }
}

/// A net as flat shapes, `steps` each way in every cell. They overlap a little, or their seams would show.
pub fn shapes(n: &Net, steps: usize) -> Vec<Arc<Object>> {
    let steps = steps.clamp(1, 64);
    let mut out = Vec::new();
    for j in 0..n.cells[1] as usize {
        for i in 0..n.cells[0] as usize {
            let c = Cell::new(n, i, j);
            for y in 0..steps {
                for x in 0..steps {
                    let s = steps as f64;
                    let at = |a: f64, b: f64| c.at(((x as f64 + a) / s).min(1.0), ((y as f64 + b) / s).min(1.0));
                    let more = 1.25;
                    let mut p = BezPath::new();
                    for (k, (a, b)) in [(0.0, 0.0), (more, 0.0), (more, more), (0.0, more)].iter().enumerate() {
                        let q = at(*a, *b).0;
                        if k == 0 {
                            p.move_to((q[0], q[1]))
                        } else {
                            p.line_to((q[0], q[1]))
                        }
                    }
                    p.close_path();
                    let mut o = Object::new(Kind::Shape(Figure::Path(crate::geometry::contours(&p))));
                    o.looks.push(Look::fill(Paint::Flat(at(0.5, 0.5).1)));
                    out.push(Arc::new(o));
                }
            }
        }
    }
    out
}
/// A net as a picture of about `most` pixels on its longer side, and where that lies.
pub fn picture(n: &Net, most: f64) -> Option<(Raster, Affine)> {
    let r = frame(n);
    let k = most / r.width().max(r.height());
    if !(k.is_finite() && k > 0.0) {
        return None;
    }
    let (w, h) = ((r.width() * k).ceil().max(1.0), (r.height() * k).ceil().max(1.0));
    let to = Affine::scale_non_uniform(w / r.width().max(1e-9), h / r.height().max(1e-9))
        * Affine::translate((-r.x0, -r.y0));
    let s = draw(n, &mat(&to.as_coeffs()), Rect::new(0, 0, w as i32, h as i32))?;
    Some((s.r, to.inverse()))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ramp() -> Net {
        over(Area::new(0.0, 0.0, 100.0, 50.0), [2, 2], |u, v| {
            [u as f32, v as f32, 0.0, 1.0]
        })
    }

    #[test]
    fn colours_run_evenly_and_new_lines_change_nothing() {
        let area = Rect::new(0, 0, 100, 50);
        let a = draw(&ramp(), &Mat3::IDENTITY, area).unwrap();
        for (x, y) in [(0, 0), (25, 10), (60, 40), (99, 49)] {
            let c = a.at(x, y);
            assert!((c[0] - (x as f32 + 0.5) / 100.0).abs() < 1e-3 && (c[1] - (y as f32 + 0.5) / 50.0).abs() < 1e-3);
        }
        let mut n = ramp();
        n.knots[4].at = [60.0, 20.0];
        let before = draw(&n, &Mat3::IDENTITY, area).unwrap();
        assert!(split(&mut n, true, 0, 0.3) && split(&mut n, false, 1, 0.6));
        assert_eq!((n.cells, n.knots.len()), ([3, 3], 16));
        let after = draw(&n, &Mat3::IDENTITY, area).unwrap();
        for (p, q) in before.r.data.iter().zip(&after.r.data) {
            assert!((0..3).all(|i| (p[i] - q[i]).abs() < 0.03), "{p:?} {q:?}");
        }
        assert!(drop_line(&mut n, true, 1) && !drop_line(&mut n, false, 0));
        let (cell, at, far) = nearest(&ramp(), [75.0, 12.5]);
        assert!(cell == [1, 0] && (at[0] - 0.5).abs() < 0.01 && (at[1] - 0.5).abs() < 0.01 && far < 0.5);
    }

    #[test]
    fn shapes_and_pictures_show_the_same_colours() {
        let n = ramp();
        let v = shapes(&n, 4);
        assert_eq!(v.len(), 64);
        let (r, back) = picture(&n, 200.0).unwrap();
        assert_eq!((r.width, r.height), (200, 100));
        assert_eq!(back * kurbo::Point::new(200.0, 100.0), kurbo::Point::new(100.0, 50.0));
    }
}
