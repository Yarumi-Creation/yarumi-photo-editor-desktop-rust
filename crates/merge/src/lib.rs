//! Combining several photographs: exposure brackets, panoramas, focus stacks and noise-reducing averages.
//! Inputs are scene-linear with straight alpha; the originals are never touched.

mod align;

pub use align::register;
use rayon::prelude::*;
use std::sync::atomic::{AtomicBool, Ordering::Relaxed};
use yarumi_document::effects::gaussian;
use yarumi_document::transform::Mat3;
use yarumi_document::{Raster, Rgba, blend::lum};

/// Reports progress in 0..1 and says whether to go on.
pub struct Watch<'a> {
    pub stop: &'a AtomicBool,
    pub step: &'a (dyn Fn(f32) + Sync),
}
impl Watch<'_> {
    fn at(&self, v: f32) -> Result<(), String> {
        (self.step)(v);
        if self.stop.load(Relaxed) {
            Err("Cancelled".into())
        } else {
            Ok(())
        }
    }
}

fn sample(r: &Raster, x: f64, y: f64) -> Rgba {
    let (x, y) = (x - 0.5, y - 0.5);
    if x < -0.5 || y < -0.5 || x > r.width as f64 - 0.5 || y > r.height as f64 - 0.5 {
        return [0.0; 4];
    }
    let (ix, iy) = (x.floor(), y.floor());
    let (fx, fy) = ((x - ix) as f32, (y - iy) as f32);
    let p = |dx: i32, dy: i32| r.clamped(ix as i32 + dx, iy as i32 + dy);
    let (a, b, c, d) = (p(0, 0), p(1, 0), p(0, 1), p(1, 1));
    std::array::from_fn(|i| {
        let t = a[i] + (b[i] - a[i]) * fx;
        t + (c[i] + (d[i] - c[i]) * fx - t) * fy
    })
}

fn moved(r: &Raster, m: &Mat3, w: u32, h: u32) -> Raster {
    let inv = m.inverse().unwrap_or(Mat3::IDENTITY);
    let data = (0..w as usize * h as usize)
        .into_par_iter()
        .map(|i| {
            let p = inv.apply((i % w as usize) as f64 + 0.5, (i / w as usize) as f64 + 0.5);
            sample(r, p.0, p.1)
        })
        .collect();
    Raster {
        width: w,
        height: h,
        data,
    }
}

fn aligned(mut v: Vec<Raster>, reference: usize, align: bool, w: &Watch) -> Result<Vec<Raster>, String> {
    let (a, b) = (v[reference].width, v[reference].height);
    if v.iter().any(|r| (r.width, r.height) != (a, b)) {
        return Err("All pictures must have the same size".into());
    }
    if align {
        for i in 0..v.len() {
            w.at(0.5 * i as f32 / v.len() as f32)?;
            if i != reference {
                let (m, _) =
                    register(&v[reference], &v[i], Some(0.12)).map_err(|e| format!("Picture {}: {e}", i + 1))?;
                v[i] = moved(&v[i], &m, a, b);
            }
        }
    }
    Ok(v)
}

fn blurred(v: &[f32], w: u32, h: u32, sigma: f32) -> Vec<f32> {
    let mut t: Vec<Rgba> = v.iter().map(|v| [*v; 4]).collect();
    gaussian(&mut t, w as usize, h as usize, sigma);
    t.into_iter().map(|p| p[0]).collect()
}

/// Merge an exposure bracket into one scene-linear picture.
/// `exposure` is each picture's relative exposure (time × ISO / aperture²); unknown ones are measured.
pub fn hdr(v: Vec<Raster>, exposure: &[Option<f64>], align: bool, deghost: f32, w: &Watch) -> Result<Raster, String> {
    if v.len() < 2 {
        return Err("Choose at least two exposures".into());
    }
    let level = |r: &Raster| {
        let mut l: Vec<f32> = r
            .data
            .iter()
            .step_by((r.data.len() / 40_000).max(1))
            .map(|p| lum([p[0], p[1], p[2]]))
            .collect();
        l.sort_by(f32::total_cmp);
        l[l.len() / 2]
    };
    let mut order: Vec<usize> = (0..v.len()).collect();
    let bright: Vec<f32> = v.iter().map(level).collect();
    order.sort_by(|a, b| bright[*a].total_cmp(&bright[*b]));
    let reference = order[v.len() / 2];
    let v = aligned(v, reference, align, w)?;
    let gains: Vec<f32> = if exposure.iter().all(|e| e.is_some_and(|e| e > 0.0)) {
        exposure
            .iter()
            .map(|e| (exposure[reference].unwrap_or(1.0) / e.unwrap_or(1.0)) as f32)
            .collect()
    } else {
        // Median ratio over pixels usable in both pictures.
        v.iter()
            .map(|r| {
                let mut q: Vec<f32> = r
                    .data
                    .iter()
                    .zip(&v[reference].data)
                    .step_by((r.data.len() / 100_000).max(1))
                    .map(|(a, b)| (a[1], b[1]))
                    .filter(|(a, b)| (0.02..0.85).contains(a) && (0.02..0.85).contains(b))
                    .map(|(a, b)| b / a)
                    .collect();
                q.sort_by(f32::total_cmp);
                q.get(q.len() / 2).copied().unwrap_or(1.0)
            })
            .collect()
    };
    if gains.iter().all(|g| (g / gains[0] - 1.0).abs() < 0.05) {
        return Err(
            "These pictures have the same exposure; there is nothing to merge. Try the noise average instead".into(),
        );
    }
    w.at(0.6)?;
    let darkest = (0..v.len()).max_by(|a, b| gains[*a].total_cmp(&gains[*b])).unwrap_or(0);
    let base = &v[reference];
    let mut out = Raster::new(base.width, base.height);
    out.data.par_iter_mut().enumerate().for_each(|(i, o)| {
        let r = base.data[i];
        let (mut s, mut n) = ([0.0f32; 3], 0.0f32);
        let trusted = r[0].max(r[1]).max(r[2]) < 0.9 && lum([r[0], r[1], r[2]]) > 0.01;
        for (p, g) in v.iter().map(|r| r.data[i]).zip(&gains) {
            if p[3] <= 0.0 {
                continue;
            }
            let top = p[0].max(p[1]).max(p[2]);
            // Well-exposed pixels count most; brighter exposures have less noise.
            let mut k = ((0.98 - top) / 0.2).clamp(0.0, 1.0) * (top / 0.02).clamp(0.02, 1.0) / g;
            if deghost > 0.0 && trusted {
                let d = (0..3).map(|c| (p[c] * g - r[c]).abs()).sum::<f32>() / (r[0] + r[1] + r[2] + 0.03);
                k *= (-(d * d) * 40.0 * deghost).exp();
            }
            (0..3).for_each(|c| s[c] += p[c] * g * k);
            n += k;
        }
        *o = if n > 1e-6 {
            [s[0] / n, s[1] / n, s[2] / n, 1.0]
        } else {
            // Blown out in every frame: the darkest one knows most.
            let (p, g) = (v[darkest].data[i], gains[darkest]);
            [p[0] * g, p[1] * g, p[2] * g, 1.0]
        };
    });
    w.at(1.0)?;
    Ok(out)
}

/// Keep the sharpest of each place from pictures focused at different distances.
pub fn focus(v: Vec<Raster>, align: bool, radius: f32, w: &Watch) -> Result<Raster, String> {
    if v.len() < 2 {
        return Err("Choose at least two pictures".into());
    }
    let mid = v.len() / 2;
    let v = aligned(v, mid, align, w)?;
    let (width, height) = (v[0].width, v[0].height);
    let mut maps = Vec::new();
    for (n, r) in v.iter().enumerate() {
        w.at(0.5 + 0.4 * n as f32 / v.len() as f32)?;
        let y: Vec<f32> = r
            .data
            .par_iter()
            .map(|p| lum([p[0], p[1], p[2]]).max(0.0).sqrt())
            .collect();
        let at =
            |x: i32, z: i32| y[(z.clamp(0, height as i32 - 1) * width as i32 + x.clamp(0, width as i32 - 1)) as usize];
        let e: Vec<f32> = (0..y.len())
            .into_par_iter()
            .map(|i| {
                let (x, z) = ((i as u32 % width) as i32, (i as u32 / width) as i32);
                let c = at(x, z);
                let l = (2.0 * c - at(x - 1, z) - at(x + 1, z)).abs() + (2.0 * c - at(x, z - 1) - at(x, z + 1)).abs();
                l * r.data[i][3]
            })
            .collect();
        maps.push(blurred(&e, width, height, radius));
    }
    // Decide per pixel, then soften the decision so seams do not show.
    let winner: Vec<usize> = (0..maps[0].len())
        .into_par_iter()
        .map(|i| {
            (0..maps.len())
                .max_by(|a, b| maps[*a][i].total_cmp(&maps[*b][i]))
                .unwrap_or(0)
        })
        .collect();
    let weights: Vec<Vec<f32>> = (0..v.len())
        .map(|k| {
            blurred(
                &winner.iter().map(|w| (*w == k) as u8 as f32).collect::<Vec<_>>(),
                width,
                height,
                (radius * 0.4).max(1.0),
            )
        })
        .collect();
    let mut out = Raster::new(width, height);
    out.data.par_iter_mut().enumerate().for_each(|(i, o)| {
        let (mut s, mut n) = ([0.0; 3], 0.0);
        for (r, k) in v.iter().zip(&weights) {
            let (p, k) = (r.data[i], k[i].max(0.0) * r.data[i][3]);
            (0..3).for_each(|c| s[c] += p[c] * k);
            n += k;
        }
        *o = if n > 1e-6 {
            [s[0] / n, s[1] / n, s[2] / n, 1.0]
        } else {
            v[mid].data[i]
        };
    });
    w.at(1.0)?;
    Ok(out)
}

/// Average several shots of one scene. Values far from the median (people walking by, satellites) are left out.
pub fn average(v: Vec<Raster>, align: bool, w: &Watch) -> Result<Raster, String> {
    if v.len() < 2 {
        return Err("Choose at least two pictures".into());
    }
    let v = aligned(v, 0, align, w)?;
    w.at(0.6)?;
    let mut out = Raster::new(v[0].width, v[0].height);
    out.data.par_iter_mut().enumerate().for_each(|(i, o)| {
        o[3] = 1.0;
        for (c, o) in o.iter_mut().enumerate().take(3) {
            let mut x: Vec<f32> = v
                .iter()
                .map(|r| r.data[i])
                .filter(|p| p[3] > 0.99)
                .map(|p| p[c])
                .collect();
            if x.is_empty() {
                *o = v[0].data[i][c];
                continue;
            }
            x.sort_by(f32::total_cmp);
            let m = x[x.len() / 2];
            let mut d: Vec<f32> = x.iter().map(|v| (v - m).abs()).collect();
            d.sort_by(f32::total_cmp);
            let limit = 3.0 * 1.48 * d[d.len() / 2] + 1e-4;
            let good = x.iter().filter(|v| x.len() < 3 || (*v - m).abs() <= limit);
            let (s, n) = good.fold((0.0, 0.0), |(s, n), v| (s + v, n + 1.0));
            *o = s / n;
        }
    });
    w.at(1.0)?;
    Ok(out)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Projection {
    /// Straight lines stay straight; good up to about 100 degrees.
    Flat,
    Cylinder,
}

/// Stitch overlapping pictures. `focal` is the focal length in pixels, used by the cylinder projection.
pub fn panorama(
    v: Vec<Raster>,
    projection: Projection,
    focal: Option<f64>,
    crop: bool,
    w: &Watch,
) -> Result<Raster, String> {
    if v.len() < 2 {
        return Err("Choose at least two pictures".into());
    }
    let v: Vec<Raster> = match projection {
        Projection::Flat => v,
        Projection::Cylinder => v
            .iter()
            .map(|r| cylinder(r, focal.unwrap_or(r.width.max(r.height) as f64 * 1.1)))
            .collect(),
    };
    // Join each picture to the one it matches best among those already placed, starting in the middle.
    let start = v.len() / 2;
    let mut place: Vec<Option<Mat3>> = vec![None; v.len()];
    place[start] = Some(Mat3::IDENTITY);
    for done in 1..v.len() {
        w.at(0.6 * done as f32 / v.len() as f32)?;
        let mut best: Option<(usize, usize, Mat3)> = None;
        for i in (0..v.len()).filter(|i| place[*i].is_none()) {
            // Neighbours in shooting order are the likely partners.
            let mut placed: Vec<usize> = (0..v.len()).filter(|j| place[*j].is_some()).collect();
            placed.sort_by_key(|j| j.abs_diff(i));
            for j in placed.into_iter().take(2) {
                if let Ok((m, n)) = register(&v[j], &v[i], None)
                    && best.as_ref().is_none_or(|b| n > b.0)
                    && let Some(p) = &place[j]
                {
                    best = Some((n, i, p.then_after(&m)));
                }
            }
        }
        let (_, i, m) = best.ok_or_else(|| {
            let left: Vec<String> = (0..v.len())
                .filter(|i| place[*i].is_none())
                .map(|i| (i + 1).to_string())
                .collect();
            format!("No overlap was found for picture {}", left.join(", "))
        })?;
        place[i] = Some(m);
    }
    let place: Vec<Mat3> = place.into_iter().flatten().collect();
    let (mut x0, mut y0, mut x1, mut y1) = (f64::MAX, f64::MAX, f64::MIN, f64::MIN);
    for (r, m) in v.iter().zip(&place) {
        let (a, b) = (r.width as f64, r.height as f64);
        for p in [(0.0, 0.0), (a, 0.0), (0.0, b), (a, b), (a / 2.0, 0.0), (a / 2.0, b)] {
            // Behind the camera: the view is too wide for this projection.
            if m.0[6] * p.0 + m.0[7] * p.1 + m.0[8] <= 0.05 {
                return Err("The view is too wide for a flat projection; use the cylinder".into());
            }
            let q = m.apply(p.0, p.1);
            (x0, y0, x1, y1) = (x0.min(q.0), y0.min(q.1), x1.max(q.0), y1.max(q.1));
        }
    }
    let (pw, ph) = ((x1 - x0).ceil(), (y1 - y0).ceil());
    let inputs: f64 = v.iter().map(|r| r.data.len() as f64).sum();
    if !(pw * ph).is_finite() || pw * ph > inputs * 6.0 + 1e6 {
        return Err("The pictures stretch too far in this projection; use the cylinder".into());
    }
    let (pw, ph) = (pw as u32, ph as u32);
    let shift = Mat3::translate(-x0, -y0);
    let layers: Vec<Raster> = v
        .iter()
        .zip(&place)
        .map(|(r, m)| moved(&edged(r), &shift.then_after(m), pw, ph))
        .collect();
    w.at(0.8)?;

    // Equal brightness where neighbours overlap, relative to the start picture.
    let mut gain = vec![1.0f32; v.len()];
    let mut known = vec![start];
    while known.len() < v.len() {
        let mut best = (0usize, 0usize, 1.0f32);
        for i in (0..v.len()).filter(|i| !known.contains(i)) {
            for &j in &known {
                let (mut n, mut a, mut b) = (0, 0.0f64, 0.0f64);
                for (p, q) in layers[i].data.iter().zip(&layers[j].data).step_by(7) {
                    if p[3] > 0.05 && q[3] > 0.05 && p[1] < 0.9 && q[1] < 0.9 {
                        n += 1;
                        a += lum([p[0], p[1], p[2]]) as f64;
                        b += lum([q[0], q[1], q[2]]) as f64;
                    }
                }
                if n >= best.0 {
                    best = (n, i, if a > 0.0 { (b / a) as f32 * gain[j] } else { 1.0 });
                }
            }
        }
        gain[best.1] = if best.0 > 100 { best.2.clamp(0.25, 4.0) } else { 1.0 };
        known.push(best.1);
    }

    // Two bands: smooth tones mix over the whole overlap, detail comes from the picture that is most central there.
    let sigma = (pw.min(ph) as f32 / 60.0).clamp(2.0, 40.0);
    let n = pw as usize * ph as usize;
    let (mut low, mut high) = (vec![[0.0f32; 4]; n], vec![[0.0f32; 4]; n]);
    for (r, g) in layers.iter().zip(&gain) {
        // Alpha holds the distance to the border here.
        let mut soft: Vec<Rgba> = r
            .data
            .par_iter()
            .map(|p| {
                let a = (p[3] > 0.0) as u8 as f32;
                [p[0] * g * a, p[1] * g * a, p[2] * g * a, a]
            })
            .collect();
        gaussian(&mut soft, pw as usize, ph as usize, sigma);
        low.par_iter_mut()
            .zip(&mut high)
            .zip(&soft)
            .zip(&r.data)
            .for_each(|(((l, h), s), p)| {
                if p[3] <= 0.0 {
                    return;
                }
                let base: [f32; 3] = std::array::from_fn(|c| s[c] / s[3].max(1e-4));
                (0..3).for_each(|c| l[c] += base[c] * p[3]);
                l[3] += p[3];
                if p[3] > h[3] {
                    *h = [p[0] * g - base[0], p[1] * g - base[1], p[2] * g - base[2], p[3]];
                }
            });
    }
    let data: Vec<Rgba> = low
        .into_par_iter()
        .zip(high)
        .map(|(l, h)| {
            if l[3] > 0.0 {
                [l[0] / l[3] + h[0], l[1] / l[3] + h[1], l[2] / l[3] + h[2], 1.0]
            } else {
                [0.0; 4]
            }
        })
        .collect();
    let out = Raster {
        width: pw,
        height: ph,
        data,
    };
    w.at(0.95)?;
    let out = if crop { cropped(out) } else { out };
    w.at(1.0)?;
    Ok(out)
}

/// Alpha becomes the distance to the nearest border, 0..1.
fn edged(r: &Raster) -> Raster {
    let (w, h) = (r.width as f32, r.height as f32);
    let mut o = r.clone();
    o.data.par_iter_mut().enumerate().for_each(|(i, p)| {
        let (x, y) = ((i as u32 % r.width) as f32 + 0.5, (i as u32 / r.width) as f32 + 0.5);
        p[3] = if p[3] > 0.99 {
            (x.min(w - x) / w * 2.0).min(y.min(h - y) / h * 2.0).max(1e-4)
        } else {
            0.0
        };
    });
    o
}

fn cylinder(r: &Raster, f: f64) -> Raster {
    let (w, h) = (r.width as f64, r.height as f64);
    let half = (w / 2.0 / f).atan();
    let nw = (2.0 * half * f).floor().max(1.0) as u32;
    let data = (0..nw as usize * r.height as usize)
        .into_par_iter()
        .map(|i| {
            let a = ((i % nw as usize) as f64 + 0.5 - nw as f64 / 2.0) / f;
            let y = (i / nw as usize) as f64 + 0.5 - h / 2.0;
            sample(r, w / 2.0 + f * a.tan(), h / 2.0 + y / a.cos())
        })
        .collect();
    Raster {
        width: nw,
        height: r.height,
        data,
    }
}

/// The largest rectangle without empty pixels.
fn cropped(r: Raster) -> Raster {
    let (w, h) = (r.width as usize, r.height as usize);
    let mut run = vec![0usize; w];
    let mut best = (0, 0, 0, w, h);
    for y in 0..h {
        let mut stack: Vec<(usize, usize)> = Vec::new();
        for x in 0..=w {
            let here = if x < w {
                run[x] = if r.data[y * w + x][3] > 0.0 { run[x] + 1 } else { 0 };
                run[x]
            } else {
                0
            };
            let mut from = x;
            while let Some(&(s, k)) = stack.last().filter(|t| t.1 >= here) {
                stack.pop();
                if k * (x - s) > best.0 {
                    best = (k * (x - s), s, y + 1 - k, x - s, k);
                }
                from = s;
            }
            stack.push((from, here));
        }
    }
    let (_, x, y, cw, ch) = best;
    let data = (0..ch)
        .flat_map(|j| r.data[(y + j) * w + x..(y + j) * w + x + cw].iter().copied())
        .collect();
    Raster {
        width: cw as u32,
        height: ch as u32,
        data,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Smooth random blobs: enough corners everywhere, no repetition.
    fn scene(w: u32, h: u32) -> Raster {
        let hash = |x: i32, y: i32| {
            let mut v = (x as u32).wrapping_mul(0x9E37_79B1) ^ (y as u32).wrapping_mul(0x85EB_CA77);
            v = (v ^ (v >> 15)).wrapping_mul(0x2C1B_3C6D);
            ((v ^ (v >> 13)) & 0xFFFF) as f32 / 65535.0
        };
        let mut r = Raster::new(w, h);
        for (i, p) in r.data.iter_mut().enumerate() {
            let (x, y) = ((i as u32 % w) as f32, (i as u32 / w) as f32);
            let mut v = 0.0;
            for (s, a) in [(23.0, 0.5), (9.0, 0.35), (5.0, 0.15)] {
                let (fx, fy) = (x / s, y / s);
                let (ix, iy) = (fx.floor(), fy.floor());
                let (tx, ty) = (fx - ix, fy - iy);
                let l = |a: f32, b: f32, t: f32| a + (b - a) * t * t * (3.0 - 2.0 * t);
                let g = |dx: i32, dy: i32| hash(ix as i32 + dx + s as i32 * 1000, iy as i32 + dy);
                v += a * l(l(g(0, 0), g(1, 0), tx), l(g(0, 1), g(1, 1), tx), ty);
            }
            *p = [v * 0.6 + 0.05, v * 0.5 + 0.05, 0.4 - v * 0.3, 1.0];
        }
        r
    }
    fn cut(r: &Raster, x: u32, y: u32, w: u32, h: u32) -> Raster {
        moved(r, &Mat3::translate(-(x as f64), -(y as f64)), w, h)
    }
    fn watch<R>(f: impl FnOnce(&Watch) -> R) -> R {
        f(&Watch {
            stop: &AtomicBool::new(false),
            step: &|_| {},
        })
    }

    #[test]
    fn registration_finds_the_transform() {
        let s = scene(500, 400);
        let m = Mat3::translate(-60.0, -40.0).then_after(&Mat3::rotate(2.0));
        let b = moved(&s, &m, 380, 300);
        let (back, n) = register(&s, &b, None).unwrap();
        assert!(n > 20);
        for p in [(20.0, 20.0), (300.0, 40.0), (200.0, 250.0)] {
            let q = m.apply(p.0 + 60.0, p.1 + 40.0);
            let r = back.apply(q.0, q.1);
            assert!(
                (r.0 - p.0 - 60.0).abs() < 0.6 && (r.1 - p.1 - 40.0).abs() < 0.6,
                "{r:?}"
            );
        }
        assert!(
            register(
                &s,
                &Raster {
                    data: vec![[0.5, 0.5, 0.5, 1.0]; 120_000],
                    width: 400,
                    height: 300
                },
                None
            )
            .is_err()
        );
    }

    #[test]
    fn hdr_restores_clipped_light() {
        let mut s = scene(320, 240);
        s.data.iter_mut().for_each(|p| (0..3).for_each(|c| p[c] *= 4.0));
        let shot = |e: f32, dx: f64| {
            let mut r = moved(&s, &Mat3::translate(dx, 0.0), 320, 240);
            r.data
                .iter_mut()
                .for_each(|p| (0..3).for_each(|c| p[c] = (p[c] * e).min(1.0)));
            r
        };
        let e = [Some(0.125), Some(0.35), Some(1.0)];
        let out = watch(|w| {
            hdr(
                vec![shot(0.125, 2.0), shot(0.35, 0.0), shot(1.0, -3.0)],
                &e,
                true,
                0.0,
                w,
            )
        })
        .unwrap();
        let (mut worst, mut top) = (0.0f32, 0.0f32);
        for y in 20..220 {
            for x in 20..300 {
                let (a, b) = (out.data[y * 320 + x], s.data[y * 320 + x]);
                worst = worst.max((a[1] - b[1] * 0.35).abs());
                top = top.max(a[0]);
            }
        }
        assert!(worst < 0.06 && top > 0.8, "{worst} {top}");
        let same = watch(|w| hdr(vec![shot(0.5, 0.0), shot(0.5, 0.0)], &[None, None], false, 0.0, w));
        assert!(same.is_err());
    }

    #[test]
    fn panorama_joins_and_matches_brightness() {
        let s = scene(700, 260);
        let mut parts = vec![
            cut(&s, 0, 0, 300, 240),
            cut(&s, 190, 8, 300, 240),
            cut(&s, 380, 3, 300, 240),
        ];
        parts[0].data.iter_mut().for_each(|p| (0..3).for_each(|c| p[c] *= 0.8));
        let r = watch(|w| panorama(parts, Projection::Flat, None, true, w)).unwrap();
        assert!(
            (r.width as i32 - 680).abs() < 6 && r.height > 220,
            "{}x{}",
            r.width,
            r.height
        );
        assert!(r.data.iter().all(|p| p[3] > 0.99));
        // Compare with the real scene; the crop starts at (0, 8).
        let (m, _) = register(&s, &r, None).unwrap();
        let back = moved(&r, &m, 700, 260);
        let (mut e, mut n) = (0.0, 0.0);
        for (a, b) in back.data.iter().zip(&s.data).filter(|(a, _)| a[3] > 0.99) {
            e += (a[1] - b[1]).abs();
            n += 1.0;
        }
        assert!(e / n < 0.02, "{}", e / n);
    }

    #[test]
    fn focus_and_average() {
        let s = scene(300, 200);
        let mut soft: Vec<Rgba> = s.data.clone();
        gaussian(&mut soft, 300, 200, 3.0);
        let half = |left: bool| {
            let mut r = s.clone();
            r.data
                .iter_mut()
                .enumerate()
                .filter(|(i, _)| (i % 300 < 150) != left)
                .for_each(|(i, p)| *p = soft[i]);
            r
        };
        let r = watch(|w| focus(vec![half(true), half(false)], false, 5.0, w)).unwrap();
        let err = |r: &Raster| {
            r.data
                .iter()
                .zip(&s.data)
                .map(|(a, b)| (a[1] - b[1]).abs())
                .sum::<f32>()
        };
        assert!(err(&r) < err(&half(true)) * 0.2);
        let noisy = |seed: u32| {
            let mut r = s.clone();
            for (i, p) in r.data.iter_mut().enumerate() {
                let v = (i as u32 ^ seed.wrapping_mul(0x9E37_79B1)).wrapping_mul(2_654_435_761) >> 16;
                p[1] += v as f32 / 65535.0 * 0.1 - 0.05;
            }
            r
        };
        let mut v: Vec<_> = (1..9).map(noisy).collect();
        v[3].data[100 * 300 + 50][1] = 9.0; // a passing satellite
        let one = err(&v[0]);
        let r = watch(|w| average(v, false, w)).unwrap();
        assert!(err(&r) < one * 0.6, "{} {one}", err(&r));
        assert!((r.data[100 * 300 + 50][1] - s.data[100 * 300 + 50][1]).abs() < 0.06);
    }
}
