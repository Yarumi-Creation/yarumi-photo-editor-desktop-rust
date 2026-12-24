//! Geometry: resampling, flips, quarter turns, affine and perspective transforms.

use crate::composite::unpremultiply;
use crate::{Depth, Plane, Raster, Rect, Rgba, TileMap};
use rayon::prelude::*;
use serde::{Deserialize, Serialize};

/// Row-major 3×3 matrix acting on column vectors `(x, y, 1)`.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct Mat3(pub [f64; 9]);

impl Mat3 {
    pub const IDENTITY: Mat3 = Mat3([1.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0]);
    pub fn translate(x: f64, y: f64) -> Self {
        Mat3([1.0, 0.0, x, 0.0, 1.0, y, 0.0, 0.0, 1.0])
    }
    pub fn scale(x: f64, y: f64) -> Self {
        Mat3([x, 0.0, 0.0, 0.0, y, 0.0, 0.0, 0.0, 1.0])
    }
    /// Clockwise on screen (y points down).
    pub fn rotate(deg: f64) -> Self {
        let (s, c) = deg.to_radians().sin_cos();
        Mat3([c, -s, 0.0, s, c, 0.0, 0.0, 0.0, 1.0])
    }
    pub fn skew(x_deg: f64, y_deg: f64) -> Self {
        Mat3([
            1.0,
            x_deg.to_radians().tan(),
            0.0,
            y_deg.to_radians().tan(),
            1.0,
            0.0,
            0.0,
            0.0,
            1.0,
        ])
    }
    /// `self` after `first`.
    pub fn then_after(&self, first: &Mat3) -> Mat3 {
        let (a, b) = (&self.0, &first.0);
        Mat3(std::array::from_fn(|i| {
            (0..3).map(|k| a[i / 3 * 3 + k] * b[k * 3 + i % 3]).sum()
        }))
    }
    /// This matrix applied about a fixed point.
    pub fn about(&self, x: f64, y: f64) -> Mat3 {
        Mat3::translate(x, y)
            .then_after(self)
            .then_after(&Mat3::translate(-x, -y))
    }
    pub fn apply(&self, x: f64, y: f64) -> (f64, f64) {
        let m = &self.0;
        let w = m[6] * x + m[7] * y + m[8];
        ((m[0] * x + m[1] * y + m[2]) / w, (m[3] * x + m[4] * y + m[5]) / w)
    }
    pub fn inverse(&self) -> Option<Mat3> {
        let m = &self.0;
        let c = [
            m[4] * m[8] - m[5] * m[7],
            m[2] * m[7] - m[1] * m[8],
            m[1] * m[5] - m[2] * m[4],
            m[5] * m[6] - m[3] * m[8],
            m[0] * m[8] - m[2] * m[6],
            m[2] * m[3] - m[0] * m[5],
            m[3] * m[7] - m[4] * m[6],
            m[1] * m[6] - m[0] * m[7],
            m[0] * m[4] - m[1] * m[3],
        ];
        let det = m[0] * c[0] + m[1] * c[3] + m[2] * c[6];
        (det.abs() > 1e-12 && det.is_finite()).then(|| Mat3(c.map(|v| v / det)))
    }
    /// The projective map taking four points to four others.
    pub fn from_quads(from: [(f64, f64); 4], to: [(f64, f64); 4]) -> Option<Mat3> {
        let mut a = [[0.0f64; 9]; 8];
        for i in 0..4 {
            let ((x, y), (u, v)) = (from[i], to[i]);
            a[2 * i] = [x, y, 1.0, 0.0, 0.0, 0.0, -u * x, -u * y, u];
            a[2 * i + 1] = [0.0, 0.0, 0.0, x, y, 1.0, -v * x, -v * y, v];
        }
        for c in 0..8 {
            let p = (c..8).max_by(|&i, &j| a[i][c].abs().total_cmp(&a[j][c].abs()))?;
            if a[p][c].abs() < 1e-10 {
                return None;
            }
            a.swap(c, p);
            let row = a[c];
            for (r, line) in a.iter_mut().enumerate() {
                if r != c {
                    let k = line[c] / row[c];
                    (c..9).for_each(|j| line[j] -= k * row[j]);
                }
            }
        }
        let mut m = [1.0; 9];
        (0..8).for_each(|i| m[i] = a[i][8] / a[i][i]);
        Some(Mat3(m))
    }
    /// Smallest whole-pixel box holding the transformed rectangle.
    pub fn bounds(&self, r: Rect) -> Rect {
        let pts = [(r.x0, r.y0), (r.x1, r.y0), (r.x1, r.y1), (r.x0, r.y1)].map(|(x, y)| self.apply(x as f64, y as f64));
        let f = |g: fn(f64, f64) -> f64, k: fn(&(f64, f64)) -> f64| pts.iter().map(k).reduce(g).unwrap_or(0.0);
        Rect::new(
            (f(f64::min, |p| p.0) + 1e-6).floor() as i32,
            (f(f64::min, |p| p.1) + 1e-6).floor() as i32,
            (f(f64::max, |p| p.0) - 1e-6).ceil() as i32,
            (f(f64::max, |p| p.1) - 1e-6).ceil() as i32,
        )
    }
}

/// Catmull-Rom weights.
fn cubic(t: f32) -> [f32; 4] {
    let (t2, t3) = (t * t, t * t * t);
    [
        0.5 * (-t3 + 2.0 * t2 - t),
        0.5 * (3.0 * t3 - 5.0 * t2 + 2.0),
        0.5 * (-3.0 * t3 + 4.0 * t2 + t),
        0.5 * (t3 - t2),
    ]
}

/// Bicubic sample of premultiplied values at a continuous position (pixel centres at .5); transparent outside.
pub(crate) fn bicubic(w: i32, h: i32, px: &[Rgba], x: f32, y: f32, hdr: bool) -> Rgba {
    let (x, y) = (x - 0.5, y - 0.5);
    let (ix, iy) = (x.floor(), y.floor());
    let (kx, ky) = (cubic(x - ix), cubic(y - iy));
    let (ix, iy) = (ix as i32, iy as i32);
    let mut o = [0.0f32; 4];
    for (j, wy) in ky.iter().enumerate() {
        let yy = iy + j as i32 - 1;
        if yy < 0 || yy >= h {
            continue;
        }
        for (i, wx) in kx.iter().enumerate() {
            let xx = ix + i as i32 - 1;
            if xx >= 0 && xx < w {
                let q = px[(yy * w + xx) as usize];
                (0..4).for_each(|c| o[c] += q[c] * wx * wy);
            }
        }
    }
    let a = o[3].clamp(0.0, 1.0);
    let top = if hdr { f32::INFINITY } else { a };
    [o[0].clamp(0.0, top), o[1].clamp(0.0, top), o[2].clamp(0.0, top), a]
}

pub fn premultiply(r: &Raster) -> Vec<Rgba> {
    r.data
        .par_iter()
        .map(|p| [p[0] * p[3], p[1] * p[3], p[2] * p[3], p[3]])
        .collect()
}

/// Resample a layer through `m` (source to destination coordinates). Shrinking supersamples to avoid aliasing.
pub fn warp(src: &TileMap, m: &Mat3, depth: Depth, clip: Option<Rect>) -> Option<TileMap> {
    let inv = m.inverse()?;
    let b = src.bounds();
    let r = src.to_raster(b);
    let px = premultiply(&r);
    let mut area = m.bounds(b);
    if let Some(c) = clip {
        area = area.intersect(&c);
    }
    // How many source pixels one destination pixel spans, at the centre of the result.
    let (cx, cy) = ((area.x0 + area.x1) as f64 / 2.0, (area.y0 + area.y1) as f64 / 2.0);
    let (p0, px1, py1) = (inv.apply(cx, cy), inv.apply(cx + 1.0, cy), inv.apply(cx, cy + 1.0));
    let span = (px1.0 - p0.0)
        .hypot(px1.1 - p0.1)
        .max((py1.0 - p0.0).hypot(py1.1 - p0.1));
    let n = (span.ceil() as i32).clamp(1, 16);
    let hdr = depth == Depth::F32;
    Some(TileMap::generate(depth, area, |x, y| {
        let mut o = [0.0f32; 4];
        for j in 0..n {
            for i in 0..n {
                let (sx, sy) = inv.apply(
                    x as f64 + (i as f64 + 0.5) / n as f64,
                    y as f64 + (j as f64 + 0.5) / n as f64,
                );
                let q = bicubic(
                    b.width(),
                    b.height(),
                    &px,
                    (sx - b.x0 as f64) as f32,
                    (sy - b.y0 as f64) as f32,
                    hdr,
                );
                (0..4).for_each(|c| o[c] += q[c]);
            }
        }
        unpremultiply(o.map(|v| v / (n * n) as f32))
    }))
}

pub fn warp_plane(src: &Plane, m: &Mat3, area: Rect) -> Option<Plane> {
    let inv = m.inverse()?;
    let outside = src.outside;
    let mut out = Plane::generate(area, |x, y| {
        let (sx, sy) = inv.apply(x as f64 + 0.5, y as f64 + 0.5);
        let (sx, sy) = (sx - 0.5, sy - 0.5);
        let (ix, iy) = (sx.floor(), sy.floor());
        let (tx, ty) = ((sx - ix) as f32, (sy - iy) as f32);
        let (ix, iy) = (ix as i32, iy as i32);
        let g = |a, b| src.get(ix + a, iy + b);
        (g(0, 0) * (1.0 - tx) + g(1, 0) * tx) * (1.0 - ty) + (g(0, 1) * (1.0 - tx) + g(1, 1) * tx) * ty
    });
    out.outside = outside;
    Some(out)
}

/// High-quality resize: Catmull-Rom when enlarging, area-weighted when shrinking (Lanczos-like sharpness is not
/// attempted). Works per axis on premultiplied values.
pub fn resize(r: &Raster, w: u32, h: u32) -> Raster {
    let (w, h) = (w.max(1), h.max(1));
    if (w, h) == (r.width, r.height) {
        return r.clone();
    }
    // Weights for each destination pixel: first source index and coefficients.
    let weights = |src: u32, dst: u32| -> Vec<(i32, Vec<f32>)> {
        let scale = src as f32 / dst as f32;
        let f = scale.max(1.0);
        (0..dst)
            .map(|i| {
                let c = (i as f32 + 0.5) * scale;
                let (lo, hi) = ((c - 2.0 * f).floor() as i32, (c + 2.0 * f).ceil() as i32);
                let k = |x: f32| {
                    let x = x.abs();
                    if x < 1.0 {
                        1.5 * x * x * x - 2.5 * x * x + 1.0
                    } else if x < 2.0 {
                        -0.5 * x * x * x + 2.5 * x * x - 4.0 * x + 2.0
                    } else {
                        0.0
                    }
                };
                let mut v: Vec<f32> = (lo..hi).map(|j| k((j as f32 + 0.5 - c) / f)).collect();
                let s: f32 = v.iter().sum();
                v.iter_mut().for_each(|x| *x /= s);
                (lo, v)
            })
            .collect()
    };
    let px = premultiply(r);
    let (sw, sh) = (r.width as usize, r.height as usize);
    let wx = weights(r.width, w);
    let mut mid = vec![[0.0f32; 4]; w as usize * sh];
    mid.par_chunks_mut(w as usize).enumerate().for_each(|(y, row)| {
        for (o, (lo, k)) in row.iter_mut().zip(&wx) {
            for (j, kv) in k.iter().enumerate() {
                let q = px[y * sw + (lo + j as i32).clamp(0, sw as i32 - 1) as usize];
                (0..4).for_each(|c| o[c] += q[c] * kv);
            }
        }
    });
    let wy = weights(r.height, h);
    let mut out = Raster::new(w, h);
    out.data.par_chunks_mut(w as usize).zip(&wy).for_each(|(row, (lo, k))| {
        for (x, o) in row.iter_mut().enumerate() {
            let mut a = [0.0f32; 4];
            for (j, kv) in k.iter().enumerate() {
                let q = mid[(lo + j as i32).clamp(0, sh as i32 - 1) as usize * w as usize + x];
                (0..4).for_each(|c| a[c] += q[c] * kv);
            }
            // Negative lobes must not produce negative light or alpha above one.
            a[3] = a[3].clamp(0.0, 1.0);
            (0..3).for_each(|c| a[c] = a[c].max(0.0));
            *o = unpremultiply(a);
        }
    });
    out
}

/// Exact pixel rearrangement: the destination pixel `(x, y)` takes source `f(x, y)`.
pub fn permute(src: &TileMap, area: Rect, depth: Depth, f: impl Fn(i32, i32) -> (i32, i32) + Sync) -> TileMap {
    TileMap::generate(depth, area, |x, y| {
        let (a, b) = f(x, y);
        src.get(a, b)
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn matrices() {
        let m = Mat3::rotate(90.0).about(10.0, 10.0);
        let (x, y) = m.apply(20.0, 10.0);
        assert!((x - 10.0).abs() < 1e-9 && (y - 20.0).abs() < 1e-9);
        let (x, y) = m.inverse().unwrap().apply(x, y);
        assert!((x - 20.0).abs() < 1e-9 && (y - 10.0).abs() < 1e-9);
        let q = [(3.0, 4.0), (110.0, -5.0), (90.0, 80.0), (0.0, 100.0)];
        let u = [(0.0, 0.0), (100.0, 0.0), (100.0, 100.0), (0.0, 100.0)];
        let h = Mat3::from_quads(u, q).unwrap();
        for (a, b) in u.iter().zip(q) {
            let r = h.apply(a.0, a.1);
            assert!((r.0 - b.0).abs() < 1e-6 && (r.1 - b.1).abs() < 1e-6);
        }
        assert!(Mat3::from_quads([(0.0, 0.0); 4], u).is_none());
    }

    #[test]
    fn warping() {
        let src = TileMap::generate(Depth::U8, Rect::new(0, 0, 40, 20), |x, _| {
            [if x < 20 { 1.0 } else { 0.0 }, 0.5, 0.0, 1.0]
        });
        let same = warp(&src, &Mat3::translate(7.0, -3.0), Depth::U8, None).unwrap();
        assert_eq!(same.bounds(), Rect::new(7, -3, 47, 17));
        assert_eq!(same.get(7, -3), src.get(0, 0));
        let turned = warp(&src, &Mat3::rotate(90.0), Depth::U8, None).unwrap();
        assert_eq!(turned.bounds(), Rect::new(-20, 0, 0, 40));
        assert_eq!(turned.get(-5, 5), src.get(5, 5));
        assert!(warp(&src, &Mat3::scale(0.0, 1.0), Depth::U8, None).is_none());
    }

    #[test]
    fn resizing_keeps_flat_colour_and_mean() {
        let mut r = Raster::new(64, 48);
        r.data
            .iter_mut()
            .enumerate()
            .for_each(|(i, p)| *p = [(i % 64) as f32 / 63.0, 0.25, 1.0, 1.0]);
        for (w, h) in [(17, 11), (130, 99), (1, 1)] {
            let o = resize(&r, w, h);
            let mean: f32 = o.data.iter().map(|p| p[0]).sum::<f32>() / o.data.len() as f32;
            assert!((mean - 0.5).abs() < 0.01, "{w}x{h}: {mean}");
            assert!(
                o.data
                    .iter()
                    .all(|p| (p[1] - 0.25).abs() < 1e-3 && (p[3] - 1.0).abs() < 1e-4)
            );
        }
    }
}
