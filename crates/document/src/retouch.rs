//! Healing (gradient-domain blending) and content-aware fill (multi-scale PatchMatch). Real image processing on the
//! CPU; no model is involved and nothing is invented beyond patches found in the picture itself.

use crate::{Raster, Rgba, transform};
use rayon::prelude::*;

/// Blend `src` into `dst` where `mask` > 0 so that its texture stays but colour and brightness follow the
/// surroundings: solves Laplace's equation for the difference, with the difference outside the mask as boundary.
pub fn heal(dst: &Raster, src: &Raster, mask: &[f32]) -> Raster {
    let (w, h) = (dst.width as usize, dst.height as usize);
    let inside: Vec<bool> = mask.iter().map(|m| *m > 0.0).collect();
    let diff: Vec<[f32; 3]> = dst
        .data
        .iter()
        .zip(&src.data)
        .map(|(d, s)| std::array::from_fn(|c| d[c] - s[c]))
        .collect();
    let smooth = membrane(&diff, &inside, w, h);
    let mut out = dst.clone();
    for (i, o) in out.data.iter_mut().enumerate().filter(|(i, _)| inside[*i]) {
        let s = src.data[i];
        (0..3).for_each(|c| o[c] += (s[c] + smooth[i][c] - o[c]) * mask[i]);
        o[3] += (s[3].max(o[3]) - o[3]) * mask[i];
    }
    out
}

/// Fill `inside` with the smoothest surface matching the values around it. Coarse to fine, so large holes converge.
fn membrane(v: &[[f32; 3]], inside: &[bool], w: usize, h: usize) -> Vec<[f32; 3]> {
    let mut u = v.to_vec();
    if w.min(h) > 8 && inside.iter().any(|m| *m) {
        let (cw, ch) = (w.div_ceil(2), h.div_ceil(2));
        let (mut cv, mut cm) = (vec![[0.0f32; 3]; cw * ch], vec![true; cw * ch]);
        for y in 0..ch {
            for x in 0..cw {
                let (mut s, mut n) = ([0.0f32; 3], 0.0f32);
                for (dx, dy) in [(0, 0), (1, 0), (0, 1), (1, 1)] {
                    let (a, b) = (2 * x + dx, 2 * y + dy);
                    if a < w && b < h && !inside[b * w + a] {
                        (0..3).for_each(|c| s[c] += v[b * w + a][c]);
                        n += 1.0;
                    }
                }
                if n > 0.0 {
                    cv[y * cw + x] = s.map(|s| s / n);
                    cm[y * cw + x] = false;
                }
            }
        }
        if cm.iter().any(|m| !*m) {
            let c = membrane(&cv, &cm, cw, ch);
            for y in 0..h {
                for x in 0..w {
                    if inside[y * w + x] {
                        u[y * w + x] = c[y / 2 * cw + x / 2];
                    }
                }
            }
        }
    }
    let cells: Vec<usize> = (0..w * h).filter(|i| inside[*i]).collect();
    for _ in 0..40 {
        for odd in 0..2 {
            for &i in &cells {
                let (x, y) = (i % w, i / w);
                if (x + y) % 2 != odd {
                    continue;
                }
                let (mut s, mut n) = ([0.0f32; 3], 0.0);
                let mut add = |j: usize| {
                    (0..3).for_each(|c| s[c] += u[j][c]);
                    n += 1.0;
                };
                if x > 0 {
                    add(i - 1)
                }
                if x + 1 < w {
                    add(i + 1)
                }
                if y > 0 {
                    add(i - w)
                }
                if y + 1 < h {
                    add(i + w)
                }
                let old = u[i];
                u[i] = std::array::from_fn(|c| old[c] + 1.6 * (s[c] / n - old[c]));
            }
        }
    }
    u
}

const R: i32 = 3;

/// Replace the masked pixels by a consistent arrangement of patches from the rest of the picture.
pub fn fill(img: &Raster, mask: &[f32]) -> Raster {
    let hole: Vec<bool> = mask.iter().map(|m| *m > 0.01).collect();
    if !hole.iter().any(|h| *h) || hole.iter().all(|h| *h) {
        return img.clone();
    }
    let mut levels = vec![(img.clone(), hole)];
    while levels[levels.len() - 1].0.width.min(levels[levels.len() - 1].0.height) > 40 && levels.len() < 9 {
        let (r, m) = &levels[levels.len() - 1];
        // Stop once the hole has nearly vanished: its neighbourhood then predicts it well.
        if m.iter().filter(|m| **m).count() < 30 {
            break;
        }
        levels.push(half(r, m));
    }
    let mut rng = 0x2545_F491u32;
    let mut out: Option<Raster> = None;
    let mut field: Vec<(i32, i32)> = Vec::new();
    for (r, m) in levels.iter().rev() {
        let (w, h) = (r.width as i32, r.height as i32);
        let mut cur = r.clone();
        let old = out.take();
        if let Some(o) = &old {
            for y in 0..h {
                for x in 0..w {
                    let i = (y * w + x) as usize;
                    if m[i] {
                        cur.data[i] = o.clamped(x / 2, y / 2);
                    }
                }
            }
        } else {
            let start: Vec<[f32; 3]> = r.data.iter().map(|p| [p[0], p[1], p[2]]).collect();
            for (o, s) in cur.data.iter_mut().zip(membrane(&start, m, w as usize, h as usize)) {
                *o = [s[0], s[1], s[2], if o[3] > 0.0 { o[3] } else { 1.0 }];
            }
        }
        // Patches may be copied from where they do not touch the hole.
        let ok = valid(m, w, h);
        if !ok.iter().any(|v| *v) {
            out = Some(cur);
            field.clear();
            continue;
        }
        let good: Vec<(i32, i32)> = (0..w * h).filter(|i| ok[*i as usize]).map(|i| (i % w, i / w)).collect();
        let mut next = || {
            rng ^= rng << 13;
            rng ^= rng >> 17;
            rng ^= rng << 5;
            rng
        };
        // Target patches: everything whose patch overlaps the hole.
        let targets: Vec<usize> = {
            let near = grow(m, w, h, R);
            (0..(w * h) as usize).filter(|i| near[*i]).collect()
        };
        let mut nn = vec![(0i32, 0i32); (w * h) as usize];
        let up = (field.len() as i32 == ((w + 1) / 2) * ((h + 1) / 2)).then_some((w + 1) / 2);
        for &i in &targets {
            let (x, y) = (i as i32 % w, i as i32 / w);
            let guess = up.map(|cw| {
                let f = field[(y / 2 * cw + x / 2) as usize];
                (f.0 * 2 + x % 2, f.1 * 2 + y % 2)
            });
            nn[i] = match guess {
                Some(g) if g.0 >= 0 && g.1 >= 0 && g.0 < w && g.1 < h && ok[(g.1 * w + g.0) as usize] => g,
                _ => good[next() as usize % good.len()],
            };
        }
        let passes = if w.max(h) > 900 { 2 } else { 4 };
        for pass in 0..passes {
            search(&cur, &targets, &mut nn, &ok, &good, pass, &mut next);
            cur = vote(&cur, r, m, &nn, &targets);
        }
        field = nn;
        out = Some(cur);
    }
    // Blend the seam by the given mask.
    let filled = out.unwrap_or_else(|| img.clone());
    let mut res = img.clone();
    for (i, o) in res.data.iter_mut().enumerate().filter(|(i, _)| mask[*i] > 0.01) {
        let k = mask[i].min(1.0);
        (0..4).for_each(|c| o[c] += (filled.data[i][c] - o[c]) * k);
    }
    res
}

fn half(r: &Raster, m: &[bool]) -> (Raster, Vec<bool>) {
    let (w, h) = (r.width as usize, r.height as usize);
    let (cw, ch) = (w.div_ceil(2), h.div_ceil(2));
    let mut o = Raster::new(cw as u32, ch as u32);
    let mut om = vec![false; cw * ch];
    for y in 0..ch {
        for x in 0..cw {
            let (mut s, mut n): (Rgba, f32) = ([0.0; 4], 0.0);
            for (dx, dy) in [(0, 0), (1, 0), (0, 1), (1, 1)] {
                let (a, b) = ((2 * x + dx).min(w - 1), (2 * y + dy).min(h - 1));
                if m[b * w + a] {
                    om[y * cw + x] = true;
                } else {
                    (0..4).for_each(|c| s[c] += r.data[b * w + a][c]);
                    n += 1.0;
                }
            }
            if n > 0.0 {
                o.data[y * cw + x] = s.map(|s| s / n);
            }
        }
    }
    (o, om)
}

fn grow(m: &[bool], w: i32, h: i32, r: i32) -> Vec<bool> {
    let pass = |m: &[bool], dx: i32, dy: i32| -> Vec<bool> {
        (0..w * h)
            .into_par_iter()
            .map(|i| {
                (-r..=r).any(|k| {
                    let (x, y) = (i % w + k * dx, i / w + k * dy);
                    x >= 0 && y >= 0 && x < w && y < h && m[(y * w + x) as usize]
                })
            })
            .collect()
    };
    pass(&pass(m, 1, 0), 0, 1)
}

fn valid(m: &[bool], w: i32, h: i32) -> Vec<bool> {
    let g = grow(m, w, h, R);
    (0..w * h)
        .map(|i| !g[i as usize] && i % w >= R && i / w >= R && i % w < w - R && i / w < h - R)
        .collect()
}

fn distance(a: &Raster, p: (i32, i32), q: (i32, i32), best: f32) -> f32 {
    let mut d = 0.0;
    let w = a.width as i32;
    for y in -R..=R {
        for x in -R..=R {
            // The source patch is always inside the picture; the target may stick out.
            let s = a.data[((q.1 + y) * w + q.0 + x) as usize];
            let t = a.clamped(p.0 + x, p.1 + y);
            d += (0..3).map(|c| (s[c] - t[c]) * (s[c] - t[c])).sum::<f32>();
        }
        if d >= best {
            return d;
        }
    }
    d
}

fn search(
    a: &Raster,
    targets: &[usize],
    nn: &mut [(i32, i32)],
    ok: &[bool],
    good: &[(i32, i32)],
    pass: usize,
    next: &mut impl FnMut() -> u32,
) {
    let (w, h) = (a.width as i32, a.height as i32);
    let usable = |q: (i32, i32)| q.0 >= 0 && q.1 >= 0 && q.0 < w && q.1 < h && ok[(q.1 * w + q.0) as usize];
    let is_target: std::collections::HashSet<usize> = targets.iter().copied().collect();
    for round in 0..3 {
        let back = (pass + round) % 2 == 1;
        let step = if back { 1 } else { -1 };
        let order: Box<dyn Iterator<Item = &usize>> = if back {
            Box::new(targets.iter().rev())
        } else {
            Box::new(targets.iter())
        };
        for &i in order {
            let p = (i as i32 % w, i as i32 / w);
            let mut best = nn[i];
            let mut d = distance(a, p, best, f32::MAX);
            for (dx, dy) in [(step, 0), (0, step)] {
                let q = (p.0 + dx, p.1 + dy);
                if q.0 < 0 || q.1 < 0 || q.0 >= w || q.1 >= h || !is_target.contains(&((q.1 * w + q.0) as usize)) {
                    continue;
                }
                let n = nn[(q.1 * w + q.0) as usize];
                let c = (n.0 - dx, n.1 - dy);
                if usable(c) {
                    let e = distance(a, p, c, d);
                    if e < d {
                        (best, d) = (c, e);
                    }
                }
            }
            let mut r = w.max(h);
            while r >= 1 {
                let j = |v: u32| (v % (2 * r as u32 + 1)) as i32 - r;
                let c = (best.0 + j(next()), best.1 + j(next()));
                let c = if usable(c) {
                    c
                } else {
                    good[next() as usize % good.len()]
                };
                let e = distance(a, p, c, d);
                if e < d {
                    (best, d) = (c, e);
                }
                r /= 2;
            }
            nn[i] = best;
        }
    }
}

/// Every hole pixel becomes the average of what the overlapping patches propose, weighted by how well they fit.
fn vote(a: &Raster, orig: &Raster, m: &[bool], nn: &[(i32, i32)], targets: &[usize]) -> Raster {
    let (w, h) = (a.width as i32, a.height as i32);
    let weight: std::collections::HashMap<usize, f32> = targets
        .par_iter()
        .map(|&i| {
            (
                i,
                (-distance(a, (i as i32 % w, i as i32 / w), nn[i], f32::MAX) * 4.0)
                    .exp()
                    .max(1e-6),
            )
        })
        .collect();
    let mut out = a.clone();
    out.data
        .par_iter_mut()
        .enumerate()
        .filter(|(i, _)| m[*i])
        .for_each(|(i, o)| {
            let (x, y) = (i as i32 % w, i as i32 / w);
            let (mut s, mut n) = ([0.0f32; 4], 0.0f32);
            for dy in -R..=R {
                for dx in -R..=R {
                    let (tx, ty) = (x + dx, y + dy);
                    if tx < 0 || ty < 0 || tx >= w || ty >= h {
                        continue;
                    }
                    let t = (ty * w + tx) as usize;
                    let Some(&k) = weight.get(&t) else { continue };
                    let q = (nn[t].0 - dx, nn[t].1 - dy);
                    let v = orig.data[(q.1 * w + q.0) as usize];
                    (0..4).for_each(|c| s[c] += v[c] * k);
                    n += k;
                }
            }
            if n > 0.0 {
                *o = s.map(|s| s / n);
            }
        });
    out
}

/// Split into a blurred colour layer and a detail layer that add up to the original under linear light blending.
pub fn frequency_separation(r: &Raster, radius: f32) -> (Raster, Raster) {
    let mut low: Vec<Rgba> = transform::premultiply(r);
    crate::effects::gaussian(&mut low, r.width as usize, r.height as usize, radius);
    let mut a = r.clone();
    let mut b = r.clone();
    for ((a, b), l) in a.data.iter_mut().zip(&mut b.data).zip(low) {
        let l = crate::composite::unpremultiply(l);
        (0..3).for_each(|c| {
            b[c] = (b[c] - l[c]) / 2.0 + 0.5;
            a[c] = l[c];
        });
    }
    (a, b)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn stripes(w: u32, h: u32) -> Raster {
        let mut r = Raster::new(w, h);
        for (i, p) in r.data.iter_mut().enumerate() {
            let (x, y) = (i as u32 % w, i as u32 / w);
            let v = if (x / 6 + y / 40) % 2 == 0 { 0.8 } else { 0.3 };
            *p = [v, v * 0.5, 0.2, 1.0];
        }
        r
    }

    fn hole(w: i32, h: i32) -> Vec<f32> {
        (0..w * h)
            .map(|i| ((i % w - 60).abs() < 14 && (i / w - 20).abs() < 9) as u8 as f32)
            .collect()
    }

    #[test]
    fn fill_continues_the_pattern() {
        let good = stripes(120, 80);
        let m = hole(120, 80);
        let mut bad = good.clone();
        bad.data
            .iter_mut()
            .zip(&m)
            .filter(|(_, m)| **m > 0.0)
            .for_each(|(p, _)| *p = [1.0, 0.0, 1.0, 1.0]);
        let r = fill(&bad, &m);
        let (mut e, mut n) = (0.0, 0.0);
        for i in 0..m.len() {
            if m[i] > 0.0 {
                e += (r.data[i][0] - good.data[i][0]).abs();
                n += 1.0;
            } else {
                assert_eq!(r.data[i], bad.data[i]);
            }
        }
        assert!(e / n < 0.1, "mean error {}", e / n);
    }

    #[test]
    fn heal_matches_the_surroundings() {
        let mut dst = Raster::new(120, 80);
        dst.data.iter_mut().enumerate().for_each(|(i, p)| {
            let v = 0.2 + (i % 120) as f32 / 240.0;
            *p = [v, v, v, 1.0]
        });
        let mut src = dst.clone();
        // Same slope, much darker: healing must remove the offset completely.
        src.data.iter_mut().for_each(|p| (0..3).for_each(|c| p[c] -= 0.15));
        let m = hole(120, 80);
        let r = heal(&dst, &src, &m);
        let worst = r
            .data
            .iter()
            .zip(&dst.data)
            .map(|(a, b)| (a[0] - b[0]).abs())
            .fold(0.0, f32::max);
        assert!(worst < 0.003, "{worst}");
    }

    #[test]
    fn frequencies_add_up() {
        let r = stripes(64, 48);
        let (low, high) = frequency_separation(&r, 4.0);
        for i in 0..r.data.len() {
            let v = crate::blend::blend(
                crate::BlendMode::LinearLight,
                [low.data[i][0]; 3],
                [high.data[i][0]; 3],
                false,
            )[0];
            assert!((v - r.data[i][0]).abs() < 1e-3, "{v} {}", r.data[i][0]);
        }
    }
}
