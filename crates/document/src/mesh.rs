//! Bending a layer with a net of points, and changes of size that keep hard pixels hard.

use crate::composite::unpremultiply;
use crate::transform::{bicubic, premultiply};
use crate::{Command, Depth, Document, LayerId, LayerKind, Plane, Raster, Rect, TileMap, edit};
use rayon::prelude::*;

type P = [f64; 2];

/// A net over `area` whose points were moved.
#[derive(Debug, Clone, PartialEq)]
pub struct Mesh {
    pub area: Rect,
    /// Cells across and down.
    pub cells: (usize, usize),
    /// Row by row, one more than cells each way.
    pub points: Vec<P>,
}

/// Steps one cell is drawn with.
const STEPS: usize = 10;

impl Mesh {
    pub fn new(area: Rect, cols: usize, rows: usize) -> Self {
        let cells = (cols.clamp(1, 16), rows.clamp(1, 16));
        let mut m = Self {
            area,
            cells,
            points: Vec::new(),
        };
        m.points = (0..(cells.0 + 1) * (cells.1 + 1))
            .map(|i| m.home((i % (cells.0 + 1)) as f64, (i / (cells.0 + 1)) as f64))
            .collect();
        m
    }
    /// Where a net position lies in the untouched picture.
    fn home(&self, u: f64, v: f64) -> P {
        let a = self.area;
        [
            a.x0 as f64 + a.width() as f64 * u / self.cells.0 as f64,
            a.y0 as f64 + a.height() as f64 * v / self.cells.1 as f64,
        ]
    }
    pub fn is_still(&self) -> bool {
        self.points == Self::new(self.area, self.cells.0, self.cells.1).points
    }
    fn point(&self, i: isize, j: isize) -> P {
        let (c, r) = (self.cells.0 as isize, self.cells.1 as isize);
        // Past the rim the net goes on straight.
        let go = |a: P, b: P| [2.0 * a[0] - b[0], 2.0 * a[1] - b[1]];
        if i < 0 {
            return go(self.point(0, j), self.point(1, j));
        }
        if i > c {
            return go(self.point(c, j), self.point(c - 1, j));
        }
        if j < 0 {
            return go(self.point(i, 0), self.point(i, 1));
        }
        if j > r {
            return go(self.point(i, r), self.point(i, r - 1));
        }
        self.points[j as usize * (self.cells.0 + 1) + i as usize]
    }
    /// The smooth surface through all points.
    pub fn at(&self, u: f64, v: f64) -> P {
        let (i, j) = (
            (u.floor() as usize).min(self.cells.0 - 1),
            (v.floor() as usize).min(self.cells.1 - 1),
        );
        let w = |t: f64| {
            let (t2, t3) = (t * t, t * t * t);
            [
                (-t3 + 2.0 * t2 - t) / 2.0,
                (3.0 * t3 - 5.0 * t2 + 2.0) / 2.0,
                (-3.0 * t3 + 4.0 * t2 + t) / 2.0,
                (t3 - t2) / 2.0,
            ]
        };
        let (wu, wv) = (w(u - i as f64), w(v - j as f64));
        let mut o = [0.0; 2];
        for (b, kv) in wv.iter().enumerate() {
            for (a, ku) in wu.iter().enumerate() {
                let p = self.point((i + a) as isize - 1, (j + b) as isize - 1);
                (0..2).for_each(|k| o[k] += p[k] * ku * kv);
            }
        }
        o
    }
    /// The net to draw on screen.
    pub fn lines(&self) -> Vec<Vec<P>> {
        let (c, r) = self.cells;
        let n = STEPS as f64;
        let across = (0..=r).map(|j| (0..=c * STEPS).map(|i| self.at(i as f64 / n, j as f64)).collect());
        let down = (0..=c).map(|i| (0..=r * STEPS).map(|j| self.at(i as f64, j as f64 / n)).collect());
        across.chain(down).collect()
    }
    /// Pixels of a layer bent by the net, seen within `clip`.
    // shortcut: strongly shrunken parts are not averaged, add supersampling when fine patterns shimmer there.
    pub fn warp(&self, src: &TileMap, depth: Depth, clip: Rect) -> TileMap {
        let (c, r) = (self.cells.0 * STEPS, self.cells.1 * STEPS);
        let n = STEPS as f64;
        let to: Vec<P> = (0..(c + 1) * (r + 1))
            .map(|k| self.at((k % (c + 1)) as f64 / n, (k / (c + 1)) as f64 / n))
            .collect();
        let mut out = Rect::new(0, 0, 0, 0);
        for p in &to {
            let (x, y) = (p[0].floor() as i32, p[1].floor() as i32);
            out = out.union(&Rect::new(x, y, x + 2, y + 2));
        }
        out = out.intersect(&clip);
        if out.is_empty() {
            return TileMap::default();
        }
        let (w, h) = (out.width() as usize, out.height() as usize);
        // For every pixel of the result, the place it shows.
        let mut from = vec![[f32::NAN; 2]; w * h];
        const BAND: usize = 64;
        from.par_chunks_mut(w * BAND).enumerate().for_each(|(b, rows)| {
            let y0 = out.y0 as f64 + (b * BAND) as f64;
            let y1 = y0 + (rows.len() / w) as f64;
            for k in 0..c * r {
                let (i, j) = (k % c, k / c);
                let at = |di: usize, dj: usize| {
                    (
                        to[(j + dj) * (c + 1) + i + di],
                        self.home((i + di) as f64 / n, (j + dj) as f64 / n),
                    )
                };
                let q = [at(0, 0), at(1, 0), at(1, 1), at(0, 1)];
                if q.iter().all(|p| p.0[1] < y0 - 1.0) || q.iter().all(|p| p.0[1] > y1 + 1.0) {
                    continue;
                }
                for t in [[q[0], q[1], q[2]], [q[0], q[2], q[3]]] {
                    triangle(&t, out.x0 as f64, y0, w, rows);
                }
            }
        });
        let b = src.bounds();
        let px = premultiply(&src.to_raster(b));
        let hdr = depth == Depth::F32;
        TileMap::generate(depth, out, |x, y| {
            let p = from[(y - out.y0) as usize * w + (x - out.x0) as usize];
            if p[0].is_nan() {
                return [0.0; 4];
            }
            let (sx, sy) = (p[0] - b.x0 as f32, p[1] - b.y0 as f32);
            unpremultiply(bicubic(b.width(), b.height(), &px, sx, sy, hdr))
        })
    }
}

fn triangle(t: &[(P, P); 3], x0: f64, y0: f64, w: usize, rows: &mut [[f32; 2]]) {
    let [a, b, c] = t.map(|p| p.0);
    let area = (b[0] - a[0]) * (c[1] - a[1]) - (b[1] - a[1]) * (c[0] - a[0]);
    if area.abs() < 1e-12 {
        return;
    }
    let f = |k: usize, g: fn(f64, f64) -> f64| g(g(a[k], b[k]), c[k]);
    let h = rows.len() / w;
    let clip = |v: f64, n: usize| v.clamp(0.0, n as f64) as usize;
    let (left, right) = (
        clip((f(0, f64::min) - x0 - 0.5).floor(), w),
        clip(f(0, f64::max) - x0 + 1.0, w),
    );
    let (top, bottom) = (
        clip((f(1, f64::min) - y0 - 0.5).floor(), h),
        clip(f(1, f64::max) - y0 + 1.0, h),
    );
    for y in top..bottom {
        for x in left..right {
            let p = [x0 + x as f64 + 0.5, y0 + y as f64 + 0.5];
            let k1 = ((p[0] - a[0]) * (c[1] - a[1]) - (p[1] - a[1]) * (c[0] - a[0])) / area;
            let k2 = ((b[0] - a[0]) * (p[1] - a[1]) - (b[1] - a[1]) * (p[0] - a[0])) / area;
            let k0 = 1.0 - k1 - k2;
            if k0 >= -1e-9 && k1 >= -1e-9 && k2 >= -1e-9 {
                rows[y * w + x] = std::array::from_fn(|i| (t[0].1[i] * k0 + t[1].1[i] * k1 + t[2].1[i] * k2) as f32);
            }
        }
    }
}

/// Change the size of the picture by repeating or leaving out pixels, never mixing them.
pub fn resize_hard(d: &mut Document, w: u32, h: u32) -> Result<(), edit::EditError> {
    let old = d.clone();
    edit::apply(d, Command::ResizeImage(w, h))?;
    let (kx, ky) = (old.width as f64 / w as f64, old.height as f64 / h as f64);
    let ids: Vec<LayerId> = old.walk().iter().map(|(_, l)| l.id).collect();
    let depth = d.depth;
    for id in ids {
        let (Some(was), Some(l)) = (old.layer(id), d.layer_mut(id)) else {
            continue;
        };
        let to = |r: Rect| {
            let x = |v: i32, o: i32| ((v + o) as f64 / kx) as i32;
            let y = |v: i32, o: i32| ((v + o) as f64 / ky) as i32;
            let o = was.offset;
            Rect::new(x(r.x0, o.0) - 1, y(r.y0, o.1) - 1, x(r.x1, o.0) + 1, y(r.y1, o.1) + 1)
                .offset(-l.offset.0, -l.offset.1)
        };
        let (n, o) = (l.offset, was.offset);
        let from = move |x: i32, y: i32| {
            (
                (((x + n.0) as f64 + 0.5) * kx).floor() as i32 - o.0,
                (((y + n.1) as f64 + 0.5) * ky).floor() as i32 - o.1,
            )
        };
        let tiles = match &was.kind {
            LayerKind::Raster(t) => Some(crate::transform::permute(t, to(t.bounds()), depth, from)),
            _ => None,
        };
        if let (Some(a), Some(b)) = (&was.mask, &mut l.mask) {
            // Masks lie on the canvas like their layer.
            let mut p = Plane::generate(to(a.plane.bounds()), |x, y| {
                let q = from(x, y);
                a.plane.get(q.0, q.1)
            });
            p.outside = a.plane.outside;
            b.plane = p;
        }
        if let Some(t) = tiles {
            l.kind = LayerKind::Raster(t);
        }
    }
    Ok(())
}

/// Exchange exact colours for others, in every pixel layer.
pub fn swap_colors(d: &mut Document, pairs: &[([u8; 3], [u8; 3])]) {
    let to: std::collections::HashMap<[u8; 3], [u8; 3]> = pairs.iter().filter(|(a, b)| a != b).copied().collect();
    if to.is_empty() {
        return;
    }
    let depth = d.depth;
    let ids: Vec<LayerId> = d.walk().iter().map(|(_, l)| l.id).collect();
    for id in ids {
        let Some(LayerKind::Raster(t)) = d.layer_mut(id).map(|l| &mut l.kind) else {
            continue;
        };
        let new: Vec<_> = t
            .tiles
            .par_iter()
            .filter_map(|(c, _)| {
                let mut px = t.tile_f32(*c);
                let mut hit = false;
                for p in &mut px {
                    if let Some(n) = to.get(&crate::palette::byte([p[0], p[1], p[2]])).filter(|_| p[3] > 0.0) {
                        p[..3].copy_from_slice(&crate::palette::float(*n));
                        hit = true;
                    }
                }
                hit.then(|| (*c, crate::Tile::new(crate::tile::Pixels::from_f32(depth, &px))))
            })
            .collect();
        t.set(new);
    }
}

/// The parts of a picture on a grid, left to right and down, with their column and row. Empty ones are left out.
pub fn slices(r: &Raster, w: u32, h: u32) -> Vec<((u32, u32), Raster)> {
    let (w, h) = (w.max(1), h.max(1));
    (0..(r.height / h) * (r.width / w))
        .filter_map(|k| {
            let at = (k % (r.width / w), k / (r.width / w));
            let mut s = Raster::new(w, h);
            for (i, p) in s.data.iter_mut().enumerate() {
                *p = r.clamped(
                    (at.0 * w) as i32 + i as i32 % w as i32,
                    (at.1 * h) as i32 + i as i32 / w as i32,
                );
            }
            s.data.iter().any(|p| p[3] > 0.0).then_some((at, s))
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Layer;

    fn stripes(area: Rect) -> TileMap {
        TileMap::generate(Depth::U8, area, |x, y| {
            [(x % 7) as f32 / 7.0, (y % 5) as f32 / 5.0, 0.3, 1.0]
        })
    }

    #[test]
    fn a_net_at_rest_changes_nothing_and_a_moved_one_moves_and_bends() {
        let area = Rect::new(-10, 5, 290, 205);
        let t = stripes(area);
        let m = Mesh::new(area, 3, 2);
        assert!(m.is_still());
        let same = m.warp(&t, Depth::U8, area.grow(20));
        assert_eq!(same.to_raster(area.grow(3)), t.to_raster(area.grow(3)));
        let mut all = m.clone();
        all.points.iter_mut().for_each(|p| p[0] += 40.0);
        let moved = all.warp(&t, Depth::U8, area.grow(100));
        assert_eq!(moved.to_raster(area.offset(40, 0)), t.to_raster(area));
        let mut bent = m.clone();
        // The middle point of the upper row of inner points.
        bent.points[5][1] += 30.0;
        let b = bent.warp(&t, Depth::U8, area.grow(100));
        assert_eq!(b.bounds(), area, "the rim stays");
        // No holes inside.
        let least = b.to_raster(area).data.iter().map(|p| p[3]).fold(1.0, f32::min);
        assert!(least > 0.9, "{least}");
        assert!(b.to_raster(area) != t.to_raster(area));
    }

    #[test]
    fn hard_resizing_makes_no_new_colours() {
        let mut d = Document::new(16, 8, Depth::U8);
        let mut l = Layer::new("a", LayerKind::Raster(stripes(Rect::new(0, 0, 10, 8))));
        l.offset = (3, 0);
        let id = d.push(l);
        let before = crate::composite::flatten(&d);
        resize_hard(&mut d, 48, 24).unwrap();
        let r = crate::composite::flatten(&d);
        assert_eq!((r.width, r.height), (48, 24));
        for (i, p) in r.data.iter().enumerate() {
            assert_eq!(*p, before.clamped((i as i32 % 48) / 3, i as i32 / 48 / 3), "{i}");
        }
        resize_hard(&mut d, 16, 8).unwrap();
        assert_eq!(crate::composite::flatten(&d), before);
        assert!(d.layer(id).is_some());
    }

    #[test]
    fn palettes_are_swapped_and_sheets_are_cut() {
        let mut d = Document::new(32, 16, Depth::U8);
        let t = TileMap::generate(Depth::U8, Rect::new(16, 0, 32, 16), |x, _| {
            if x < 20 {
                [1.0, 0.0, 0.0, 1.0]
            } else {
                [0.0, 0.0, 1.0, 1.0]
            }
        });
        d.push(Layer::new("a", LayerKind::Raster(t)));
        swap_colors(&mut d, &[([255, 0, 0], [0, 0, 255]), ([0, 0, 255], [255, 0, 0])]);
        let r = crate::composite::flatten(&d);
        assert_eq!(r.clamped(17, 3), [0.0, 0.0, 1.0, 1.0]);
        assert_eq!(r.clamped(27, 3), [1.0, 0.0, 0.0, 1.0]);
        let s = slices(&r, 16, 16);
        assert_eq!(s.len(), 1);
        assert_eq!((s[0].0, s[0].1.clamped(1, 1)), ((1, 0), [0.0, 0.0, 1.0, 1.0]));
    }
}
