//! Finding how one photograph lies on another: corners, patch matching, and a robust homography.

use rayon::prelude::*;
use yarumi_document::transform::{Mat3, resize};
use yarumi_document::{Raster, blend::lum};

type P = (f64, f64);

pub(crate) struct Grey {
    pub w: i32,
    pub h: i32,
    pub v: Vec<f32>,
}

impl Grey {
    /// Brightness on a perceptual scale, so exposure differences become offsets that patch matching ignores.
    pub fn new(r: &Raster) -> Self {
        Self {
            w: r.width as i32,
            h: r.height as i32,
            v: r.data
                .par_iter()
                .map(|p| (lum([p[0], p[1], p[2]]).max(0.0) + 1e-3).ln() * p[3])
                .collect(),
        }
    }
    fn at(&self, x: i32, y: i32) -> f32 {
        self.v[(y.clamp(0, self.h - 1) * self.w + x.clamp(0, self.w - 1)) as usize]
    }
}

const R: i32 = 7;

/// Corners spread over the picture: the strongest few of each cell.
fn corners(g: &Grey) -> Vec<(i32, i32)> {
    let score: Vec<f32> = (0..g.w * g.h)
        .into_par_iter()
        .map(|i| {
            let (x, y) = (i % g.w, i / g.w);
            if x < R + 3 || y < R + 3 || x >= g.w - R - 3 || y >= g.h - R - 3 {
                return 0.0;
            }
            let (mut a, mut b, mut c) = (0.0, 0.0, 0.0);
            for dy in -2..=2 {
                for dx in -2..=2 {
                    let ix = g.at(x + dx + 1, y + dy) - g.at(x + dx - 1, y + dy);
                    let iy = g.at(x + dx, y + dy + 1) - g.at(x + dx, y + dy - 1);
                    (a, b, c) = (a + ix * ix, b + iy * iy, c + ix * iy);
                }
            }
            // The smaller eigenvalue: strong in both directions.
            (a + b) / 2.0 - (((a - b) / 2.0).powi(2) + c * c).sqrt()
        })
        .collect();
    let cell = 48;
    let mut out = Vec::new();
    for cy in 0..(g.h + cell - 1) / cell {
        for cx in 0..(g.w + cell - 1) / cell {
            let mut best: Vec<(f32, i32, i32)> = Vec::new();
            for y in cy * cell..((cy + 1) * cell).min(g.h) {
                for x in cx * cell..((cx + 1) * cell).min(g.w) {
                    let s = score[(y * g.w + x) as usize];
                    let peak = s > 0.01
                        && (-1..=1).all(|dy| {
                            (-1..=1).all(|dx| {
                                let (a, b) = (x + dx, y + dy);
                                a < 0 || b < 0 || a >= g.w || b >= g.h || score[(b * g.w + a) as usize] <= s
                            })
                        });
                    if peak {
                        best.push((s, x, y));
                    }
                }
            }
            best.sort_by(|a, b| b.0.total_cmp(&a.0));
            out.extend(best.iter().take(4).map(|b| (b.1, b.2)));
        }
    }
    out
}

/// Patch with mean removed and length one.
fn patch(g: &Grey, (x, y): (i32, i32)) -> Vec<f32> {
    let mut v: Vec<f32> = (-R..=R)
        .flat_map(|dy| (-R..=R).map(move |dx| (dx, dy)))
        .map(|(dx, dy)| g.at(x + dx, y + dy))
        .collect();
    let m = v.iter().sum::<f32>() / v.len() as f32;
    v.iter_mut().for_each(|v| *v -= m);
    let n = v.iter().map(|v| v * v).sum::<f32>().sqrt().max(1e-6);
    v.iter_mut().for_each(|v| *v /= n);
    v
}

/// Least-squares homography from point pairs (at least four).
pub(crate) fn fit(pairs: &[(P, P)]) -> Option<Mat3> {
    // Centre and scale the points, which keeps the equations well conditioned.
    let norm = |get: &dyn Fn(&(P, P)) -> P| {
        let n = pairs.len() as f64;
        let c = pairs
            .iter()
            .map(get)
            .fold((0.0, 0.0), |s, p| (s.0 + p.0 / n, s.1 + p.1 / n));
        let d = pairs.iter().map(get).map(|p| (p.0 - c.0).hypot(p.1 - c.1)).sum::<f64>() / n;
        Mat3::scale(1.4 / d.max(1e-9), 1.4 / d.max(1e-9)).then_after(&Mat3::translate(-c.0, -c.1))
    };
    let (ta, tb) = (norm(&|p| p.0), norm(&|p| p.1));
    let mut m = [[0.0f64; 9]; 8];
    for (a, b) in pairs {
        let ((x, y), (u, v)) = (ta.apply(a.0, a.1), tb.apply(b.0, b.1));
        for row in [
            [x, y, 1.0, 0.0, 0.0, 0.0, -u * x, -u * y, u],
            [0.0, 0.0, 0.0, x, y, 1.0, -v * x, -v * y, v],
        ] {
            for i in 0..8 {
                for j in 0..9 {
                    m[i][j] += row[i] * row[j];
                }
            }
        }
    }
    for i in 0..8 {
        let p = (i..8).max_by(|a, b| m[*a][i].abs().total_cmp(&m[*b][i].abs()))?;
        m.swap(i, p);
        if m[i][i].abs() < 1e-10 {
            return None;
        }
        for r in 0..8 {
            if r != i {
                let k = m[r][i] / m[i][i];
                for c in i..9 {
                    m[r][c] -= k * m[i][c];
                }
            }
        }
    }
    let h: Vec<f64> = (0..8).map(|i| m[i][8] / m[i][i]).collect();
    let h = Mat3([h[0], h[1], h[2], h[3], h[4], h[5], h[6], h[7], 1.0]);
    Some(tb.inverse()?.then_after(&h).then_after(&ta))
}

/// Matrix taking positions in `b` to positions in `a`, and how many points agree with it.
/// `near` limits the search to a fraction of the width (brackets and stacks barely move).
pub fn register(a: &Raster, b: &Raster, near: Option<f64>) -> Result<(Mat3, usize), String> {
    let long = a.width.max(a.height).max(b.width).max(b.height);
    let k = (900.0 / long as f64).min(1.0);
    let small = |r: &Raster| {
        if k == 1.0 {
            return Grey::new(r);
        }
        let s = |v: u32| ((v as f64 * k).round() as u32).max(1);
        Grey::new(&resize(r, s(r.width), s(r.height)))
    };
    let (ga, gb) = (small(a), small(b));
    let (ca, cb) = (corners(&ga), corners(&gb));
    let pa: Vec<_> = ca.par_iter().map(|c| patch(&ga, *c)).collect();
    let pb: Vec<_> = cb.par_iter().map(|c| patch(&gb, *c)).collect();
    let reach = near.map(|n| n * ga.w.max(ga.h) as f64);
    let best = |p: &[f32], at: (i32, i32), list: &[Vec<f32>], pos: &[(i32, i32)]| {
        let (mut one, mut two, mut who) = (-1.0f32, -1.0f32, usize::MAX);
        for (i, q) in list.iter().enumerate() {
            if reach.is_some_and(|r| ((pos[i].0 - at.0) as f64).hypot((pos[i].1 - at.1) as f64) > r) {
                continue;
            }
            let s: f32 = p.iter().zip(q).map(|(a, b)| a * b).sum();
            if s > one {
                (two, one, who) = (one, s, i);
            } else if s > two {
                two = s;
            }
        }
        (one, two, who)
    };
    let pairs: Vec<(P, P)> = pb
        .par_iter()
        .enumerate()
        .filter_map(|(i, p)| {
            let (s, t, j) = best(p, cb[i], &pa, &ca);
            // Clearly better than the runner-up, and the match holds in the other direction too.
            (s > 0.75 && (1.0 - s) < 0.85 * (1.0 - t) && best(&pa[j], ca[j], &pb, &cb).2 == i)
                .then(|| ((cb[i].0 as f64, cb[i].1 as f64), (ca[j].0 as f64, ca[j].1 as f64)))
        })
        .collect();
    let few = || "The pictures do not overlap enough, or have too little detail, to be aligned".to_string();
    if pairs.len() < 8 {
        return Err(few());
    }
    let error = |m: &Mat3, p: &(P, P)| {
        let q = m.apply(p.0.0, p.0.1);
        (q.0 - p.1.0).hypot(q.1 - p.1.1)
    };
    let votes = |m: &Mat3| pairs.iter().filter(|p| error(m, p) < 2.0).count();
    let mut rng = 0x1234_5678u32;
    let mut next = || {
        rng ^= rng << 13;
        rng ^= rng >> 17;
        rng ^= rng << 5;
        rng as usize % pairs.len()
    };
    let mut top = (0, Mat3::IDENTITY);
    for _ in 0..2500 {
        let i = [next(), next(), next(), next()];
        if (0..4).any(|a| (0..a).any(|b| i[a] == i[b])) {
            continue;
        }
        let Some(m) = Mat3::from_quads(i.map(|i| pairs[i].0), i.map(|i| pairs[i].1)) else {
            continue;
        };
        let n = votes(&m);
        if n > top.0 {
            top = (n, m);
        }
    }
    let mut m = top.1;
    for _ in 0..4 {
        let good: Vec<_> = pairs.iter().copied().filter(|p| error(&m, p) < 2.0).collect();
        if good.len() < 8 {
            break;
        }
        m = fit(&good).unwrap_or(m);
    }
    let n = votes(&m);
    if n < 8 || n * 5 < pairs.len() {
        return Err(few());
    }
    // Undo the reduction; pixel centres are at half positions.
    let (sa, sb) = (ga.w as f64 / a.width as f64, gb.w as f64 / b.width as f64);
    let full = Mat3::scale(1.0 / sa, 1.0 / sa)
        .then_after(&Mat3::translate(0.5, 0.5))
        .then_after(&m)
        .then_after(&Mat3::translate(-0.5, -0.5))
        .then_after(&Mat3::scale(sb, sb));
    Ok((full, n))
}
