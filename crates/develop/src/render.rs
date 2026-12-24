//! From scene-linear pixels to the finished picture. Everything runs in 32-bit float on the CPU, in parallel rows.

use crate::photo::invert;
use crate::settings::*;
use crate::{Output, Photo};
use rayon::prelude::*;
use std::sync::atomic::{AtomicBool, Ordering::Relaxed};
use yarumi_document::adjust::{Cube, curve_eval, hsl_to_rgb, rgb_to_hsl};
use yarumi_document::edit::{linear_to_srgb, srgb_to_linear};
use yarumi_document::{AdjustKind, Adjustment, Raster};

type Rgb = [f32; 3];
const GREY: f32 = 0.18;

fn lum(p: Rgb) -> f32 {
    0.2126 * p[0] + 0.7152 * p[1] + 0.0722 * p[2]
}
fn smooth(a: f32, b: f32, x: f32) -> f32 {
    let t = ((x - a) / (b - a)).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}
/// sRGB encoding continued beyond 0..1.
fn enc(v: f32) -> f32 {
    if v < 0.0 {
        -linear_to_srgb(-v)
    } else {
        linear_to_srgb(v)
    }
}

/// Three box blurs, close to a Gaussian of the given sigma. Cost does not depend on the radius.
pub(crate) fn blur(v: &mut Vec<f32>, w: usize, h: usize, sigma: f32) {
    let r = ((sigma * sigma * 4.0 + 1.0).sqrt() / 2.0).round() as usize;
    if r == 0 || w == 0 {
        return;
    }
    let rows = |src: &[f32], w: usize| -> Vec<f32> {
        let mut out = vec![0.0; src.len()];
        out.par_chunks_mut(w).zip(src.par_chunks(w)).for_each(|(o, s)| {
            let mut line = s.to_vec();
            for _ in 0..3 {
                let at = |i: isize| line[i.clamp(0, w as isize - 1) as usize] as f64;
                let mut sum: f64 = (-(r as isize)..=r as isize).map(at).sum();
                for (x, o) in o.iter_mut().enumerate() {
                    *o = (sum / (2 * r + 1) as f64) as f32;
                    sum += at(x as isize + r as isize + 1) - at(x as isize - r as isize);
                }
                line.copy_from_slice(o);
            }
        });
        out
    };
    let flip = |src: &[f32], w: usize, h: usize| -> Vec<f32> {
        let mut out = vec![0.0; src.len()];
        out.par_chunks_mut(h)
            .enumerate()
            .for_each(|(x, col)| (0..h).for_each(|y| col[y] = src[y * w + x]));
        out
    };
    let a = rows(v, w);
    let b = rows(&flip(&a, w, h), h);
    *v = flip(&b, h, w);
}

/// Edge-preserving smoothing (guided filter with the picture as its own guide).
fn guided(l: &[f32], w: usize, h: usize, sigma: f32, eps: f32) -> Vec<f32> {
    let mut mean = l.to_vec();
    let mut sq: Vec<f32> = l.par_iter().map(|v| v * v).collect();
    blur(&mut mean, w, h, sigma);
    blur(&mut sq, w, h, sigma);
    let (mut a, mut b): (Vec<f32>, Vec<f32>) = mean
        .par_iter()
        .zip(&sq)
        .map(|(m, s)| {
            let var = (s - m * m).max(0.0);
            let a = var / (var + eps);
            (a, m * (1.0 - a))
        })
        .unzip();
    blur(&mut a, w, h, sigma);
    blur(&mut b, w, h, sigma);
    a.par_iter().zip(&b).zip(l).map(|((a, b), l)| a * l + b).collect()
}

/// Bicubic (Catmull-Rom) sample of one channel.
fn cubic(p: &Photo, x: f64, y: f64, c: usize) -> f32 {
    let (x, y) = (x - 0.5, y - 0.5);
    let (ix, iy) = (x.floor(), y.floor());
    let (fx, fy) = ((x - ix) as f32, (y - iy) as f32);
    let k = |t: f32| {
        [
            ((-0.5 * t + 1.0) * t - 0.5) * t,
            (1.5 * t - 2.5) * t * t + 1.0,
            ((-1.5 * t + 2.0) * t + 0.5) * t,
            (0.5 * t - 0.5) * t * t,
        ]
    };
    let (kx, ky) = (k(fx), k(fy));
    let mut s = 0.0;
    for (j, ky) in ky.iter().enumerate() {
        let yy = (iy as i64 + j as i64 - 1).clamp(0, p.height as i64 - 1) as usize;
        for (i, kx) in kx.iter().enumerate() {
            let xx = (ix as i64 + i as i64 - 1).clamp(0, p.width as i64 - 1) as usize;
            s += p.data[yy * p.width as usize + xx][c] * kx * ky;
        }
    }
    s
}

/// Values a local mask can change, in the order of [`LOCAL`].
type Values = [f32; LOCAL.len()];

struct Mask<'a> {
    local: &'a Local,
    add: Values,
}

fn shape_value(s: &Shape, x: f32, y: f32, aspect: [f32; 2], p: Rgb) -> f32 {
    match s {
        Shape::Linear { from, to } => {
            let d = [(to[0] - from[0]) * aspect[0], (to[1] - from[1]) * aspect[1]];
            let q = [(x - from[0]) * aspect[0], (y - from[1]) * aspect[1]];
            let t = (q[0] * d[0] + q[1] * d[1]) / (d[0] * d[0] + d[1] * d[1]).max(1e-9);
            1.0 - smooth(0.0, 1.0, t)
        }
        Shape::Radial {
            center,
            radius,
            angle,
            feather,
        } => {
            let q = [(x - center[0]) * aspect[0], (y - center[1]) * aspect[1]];
            let (s, c) = angle.to_radians().sin_cos();
            let u = (q[0] * c + q[1] * s) / radius[0].max(1e-4);
            let v = (-q[0] * s + q[1] * c) / radius[1].max(1e-4);
            1.0 - smooth(1.0 - feather.clamp(0.0, 1.0), 1.0001, u.hypot(v))
        }
        Shape::Brush { dabs, hardness } => {
            let mut m: f32 = 0.0;
            for d in dabs {
                let r = ((x - d[0]) * aspect[0]).hypot((y - d[1]) * aspect[1]) / d[2].max(1e-5);
                if r < 1.0 {
                    let k = 1.0 - smooth(hardness.clamp(0.0, 0.99), 1.0, r);
                    m = if d[3] >= 0.0 {
                        m.max(k * d[3])
                    } else {
                        m * (1.0 + k * d[3])
                    };
                }
            }
            m
        }
        Shape::Range {
            low,
            high,
            soft,
            hue,
            hue_width,
        } => {
            let e = p.map(|v| enc(v).clamp(0.0, 1.0));
            let l = enc(lum(p)).clamp(0.0, 1.0);
            let soft = soft.max(0.005);
            let k = smooth(low - soft, *low, l) * (1.0 - smooth(*high, high + soft, l));
            if *hue_width >= 180.0 {
                return k;
            }
            let hsl = rgb_to_hsl(e);
            let d = (hsl[0] * 360.0 - hue + 540.0).rem_euclid(360.0) - 180.0;
            k * (1.0 - smooth(*hue_width, hue_width * 1.5 + 5.0, d.abs())) * smooth(0.03, 0.12, hsl[1])
        }
    }
}

/// 0..1 for one position given as fractions of the photo.
pub fn mask_value(l: &Local, x: f32, y: f32, aspect: [f32; 2], p: Rgb) -> f32 {
    let mut m = 0.0f32;
    for (i, (join, s)) in l.parts.iter().enumerate() {
        let v = shape_value(s, x, y, aspect, p);
        m = match join {
            Join::Add => m.max(v),
            Join::Subtract if i == 0 => 1.0 - v,
            Join::Subtract => m * (1.0 - v),
            Join::Intersect if i == 0 => v,
            Join::Intersect => m.min(v),
        };
    }
    if l.invert { 1.0 - m } else { m }
}

fn aspect(w: f64, h: f64) -> [f32; 2] {
    let e = w.max(h);
    [(w / e) as f32, (h / e) as f32]
}

/// Coverage of one mask over the finished picture, for showing it.
pub fn mask_overlay(photo: &Photo, s: &Settings, i: usize) -> Option<(u32, u32, Vec<f32>)> {
    let l = s.locals.get(i)?;
    let g = Geometry::new(s, photo.width, photo.height);
    let a = aspect(g.src.0, g.src.1);
    let v = (0..g.out.0 as usize * g.out.1 as usize)
        .into_par_iter()
        .map(|i| {
            let q = g.to_source((i as u32 % g.out.0) as f64 + 0.5, (i as u32 / g.out.0) as f64 + 0.5);
            let (x, y) = (q.0 / g.src.0, q.1 / g.src.1);
            let at = |v: f64, n: u32| ((v * n as f64) as i64).clamp(0, n as i64 - 1) as usize;
            let p = photo.data[at(y, photo.height) * photo.width as usize + at(x, photo.width)];
            mask_value(l, x as f32, y as f32, a, p)
        })
        .collect();
    Some((g.out.0, g.out.1, v))
}

fn tone(profile: usize, v: f32) -> f32 {
    match profile {
        0 => v,
        // Straight up to a knee, then a shoulder that reaches white four stops above it.
        _ => {
            let knee = if profile == 3 { 0.35 } else { 0.55 };
            if v <= knee {
                v
            } else {
                knee + (1.0 - knee) * (1.0 - (-(v - knee) / (1.0 - knee)).exp())
            }
        }
    }
}

fn s_curve(v: f32, k: f32) -> f32 {
    // Pivot at middle grey so exposure is kept.
    let p = 0.46;
    if v <= 0.0 || v >= 1.0 {
        return v;
    }
    if k >= 0.0 {
        let g = 1.0 + k * 1.2;
        if v < p {
            p * (v / p).powf(g)
        } else {
            1.0 - (1.0 - p) * ((1.0 - v) / (1.0 - p)).powf(g)
        }
    } else {
        p + (v - p) * (1.0 + k * 0.7)
    }
}

/// Middle of each hue band in degrees, see [`BANDS`].
const CENTERS: [f32; 9] = [0.0, 30.0, 60.0, 120.0, 180.0, 240.0, 275.0, 315.0, 360.0];

struct Grade {
    tint: Rgb,
    lum: f32,
}

/// Develop a photo. Returns `None` when `stop` is raised.
pub fn render(photo: &Photo, s: &Settings, out: Output, stop: &AtomicBool) -> Option<Raster> {
    let g = Geometry::new(s, photo.width, photo.height);
    let (w, h) = (g.out.0 as usize, g.out.1 as usize);
    let n = w * h;
    let v = |id: &str| s.get(id);
    let on = |id: &str| s.values.contains_key(id);
    let halt = || stop.load(Relaxed);
    let scale = photo.scale;
    let profile = s.profile.unwrap_or(photo.raw as usize).min(PROFILES.len() - 1);

    // Geometry and fringe correction.
    let fringe = on("ca_red") || on("ca_blue");
    let vig = v("lens_vignette") / 100.0;
    let at = |i: usize| g.to_source((i % w) as f64 + 0.5, (i / w) as f64 + 0.5);
    let (cx, cy) = (g.src.0 / 2.0, g.src.1 / 2.0);
    let corner = cx.hypot(cy);
    let mut alpha: Option<Vec<f32>> = None;
    let mut px: Vec<Rgb> = if g.plain && g.out == (photo.width, photo.height) {
        alpha = photo.alpha.as_ref().map(|a| a.to_vec());
        photo.data.to_vec()
    } else {
        let edge = |p: (f64, f64)| {
            let d = |v: f64, m: f64| (v + 0.5).min(m + 0.5 - v).clamp(0.0, 1.0);
            (d(p.0, g.src.0) * d(p.1, g.src.1)) as f32
        };
        let cover: Vec<f32> = (0..n)
            .into_par_iter()
            .map(|i| {
                let p = at(i);
                let k = edge(p);
                photo.alpha.as_ref().map_or(k, |a| {
                    let q = |v: f64, m: u32| (v as i64).clamp(0, m as i64 - 1) as usize;
                    k * a[q(p.1, photo.height) * photo.width as usize + q(p.0, photo.width)]
                })
            })
            .collect();
        if cover.iter().any(|c| *c < 1.0) {
            alpha = Some(cover);
        }
        (0..n)
            .into_par_iter()
            .map(|i| {
                let p = at(i);
                if g.plain {
                    let (x, y) = (p.0 as usize, p.1 as usize);
                    return photo.data
                        [y.min(photo.height as usize - 1) * photo.width as usize + x.min(photo.width as usize - 1)];
                }
                std::array::from_fn(|c| {
                    let k = if fringe { g.ca[c] } else { 1.0 };
                    cubic(photo, cx + (p.0 - cx) * k, cy + (p.1 - cy) * k, c)
                })
            })
            .collect()
    };
    if halt() {
        return None;
    }

    if on("hot_pixels") {
        let limit = 1.0 + (1.0 - v("hot_pixels") / 100.0) * 4.0;
        let src = px.clone();
        px.par_iter_mut().enumerate().for_each(|(i, o)| {
            let (x, y) = (i % w, i / w);
            if x == 0 || y == 0 || x + 1 == w || y + 1 == h {
                return;
            }
            for c in 0..3 {
                let mut around = [
                    src[i - 1][c],
                    src[i + 1][c],
                    src[i - w][c],
                    src[i + w][c],
                    src[i - w - 1][c],
                    src[i - w + 1][c],
                    src[i + w - 1][c],
                    src[i + w + 1][c],
                ];
                around.sort_by(f32::total_cmp);
                if o[c] > around[7] * limit + 0.004 || o[c] < around[0] / limit - 0.004 {
                    o[c] = (around[3] + around[4]) / 2.0;
                }
            }
        });
    }

    let noise = |id: &str| v(id) / 100.0 * scale.powf(0.5).min(1.0);
    if on("nr_luma") || on("nr_color") || on("defringe") {
        denoise(
            &mut px,
            w,
            h,
            noise("nr_luma"),
            noise("nr_color"),
            v("defringe") / 100.0,
            scale,
        );
    }
    if halt() {
        return None;
    }

    // Per-pixel masks add to the global values.
    let base: Values = std::array::from_fn(|i| if i == LOCAL.len() - 1 { 0.0 } else { v(LOCAL[i]) });
    let masks: Vec<Mask> = s
        .locals
        .iter()
        .filter(|l| l.enabled && l.values.values().any(|v| *v != 0.0))
        .map(|local| Mask {
            local,
            add: std::array::from_fn(|i| local.values.get(LOCAL[i]).copied().unwrap_or(0.0)),
        })
        .collect();
    let asp = aspect(g.src.0, g.src.1);
    let covers: Vec<Vec<f32>> = masks
        .iter()
        .map(|m| {
            px.par_iter()
                .enumerate()
                .map(|(i, p)| {
                    let q = at(i);
                    mask_value(m.local, (q.0 / g.src.0) as f32, (q.1 / g.src.1) as f32, asp, *p)
                })
                .collect()
        })
        .collect();
    let values = |i: usize| -> Values {
        let mut b = base;
        for (m, c) in masks.iter().zip(&covers) {
            let k = c[i];
            if k > 0.0 {
                b.iter_mut().zip(&m.add).for_each(|(b, a)| *b += a * k);
            }
        }
        b
    };
    let used = |i: usize| base[i] != 0.0 || masks.iter().any(|m| m.add[i] != 0.0);
    if halt() {
        return None;
    }

    // White balance, exposure, vignetting, calibration.
    let cal = calibration(s);
    px.par_iter_mut().enumerate().for_each(|(i, p)| {
        let a = values(i);
        let (t, tint) = (a[6] / 100.0, a[7] / 100.0);
        let e = 2f32.powf(a[0]);
        let mut k = [
            2f32.powf(t * 0.6) * e,
            2f32.powf(-tint * 0.4) * e,
            2f32.powf(-t * 0.6) * e,
        ];
        if vig != 0.0 {
            let q = at(i);
            let r = ((q.0 - cx).hypot(q.1 - cy) / corner) as f32;
            let f = 1.0 + vig * r * r * if vig > 0.0 { 1.5 } else { 0.8 };
            k = k.map(|k| k * f);
        }
        *p = std::array::from_fn(|c| p[c] * k[c]);
        if let Some(m) = &cal {
            let q = *p;
            *p = std::array::from_fn(|r| m[r][0] * q[0] + m[r][1] * q[1] + m[r][2] * q[2]);
        }
    });

    // Haze: estimate the veil from the darkest channel of each neighbourhood.
    if used(11) {
        let mut dark: Vec<f32> = px.par_iter().map(|p| p[0].min(p[1]).min(p[2]).max(0.0)).collect();
        dark = guided(&dark, w, h, 0.02 * w.max(h) as f32, 0.002);
        let mut all: Vec<f32> = px.iter().step_by((n / 20000).max(1)).map(|p| lum(*p)).collect();
        all.sort_by(f32::total_cmp);
        let air = all[(all.len() - 1) * 98 / 100].max(0.05);
        px.par_iter_mut().zip(&dark).enumerate().for_each(|(i, (p, d))| {
            let k = values(i)[11] / 100.0;
            if k > 0.0 {
                let t = (1.0 - 0.85 * k * (d / air).clamp(0.0, 1.0)).max(0.15);
                *p = p.map(|v| ((v - air) / t + air).max(0.0));
            } else {
                *p = p.map(|v| v + (air * 0.8 - v) * -k * 0.5);
            }
        });
    }
    if halt() {
        return None;
    }

    // Local tone: work on the brightness of the surroundings so detail keeps its contrast.
    if (2..=5).any(&used) || used(9) || used(10) {
        let l: Vec<f32> = px.par_iter().map(|p| (lum(*p).max(1e-5) / GREY).log2()).collect();
        let e = w.max(h) as f32;
        let wide = guided(&l, w, h, 0.012 * e, 0.4);
        let mid = if used(10) {
            guided(&l, w, h, 0.006 * e, 1.5)
        } else {
            Vec::new()
        };
        let fine = if used(9) {
            guided(&l, w, h, (3.0 * scale).max(0.8), 0.3)
        } else {
            Vec::new()
        };
        px.par_iter_mut().enumerate().for_each(|(i, p)| {
            let a = values(i).map(|v| v / 100.0);
            let b = wide[i];
            let mut ev = a[2] * 1.6 * smooth(-0.5, 2.6, b) + a[3] * 1.9 * smooth(0.3, -4.5, b);
            ev += a[4] * 0.9 * smooth(0.0, 2.6, l[i]) + a[5] * 1.3 * smooth(-1.5, -6.0, l[i]);
            if a[10] != 0.0 {
                ev += a[10] * 0.8 * (l[i] - mid[i]).clamp(-1.5, 1.5) * smooth(-7.0, -4.0, l[i]);
            }
            if a[9] != 0.0 {
                ev += a[9] * 1.1 * (l[i] - fine[i]).clamp(-0.8, 0.8) * smooth(-7.0, -4.0, l[i]);
            }
            let k = 2f32.powf(ev);
            *p = p.map(|v| v * k);
        });
    }
    if halt() {
        return None;
    }

    // Tone curve and colour, on encoded values.
    let curves = curves(s);
    let mix: Vec<Rgb> = (0..8)
        .map(|b| ["hue", "sat", "lum"].map(|k| v(&format!("{k}{b}")) / 100.0))
        .collect();
    let mixing = mix.iter().flatten().any(|v| *v != 0.0);
    let grades = ["sh", "mid", "hi", "all"].map(|r| {
        let sat = v(&format!("grade_{r}_sat")) / 100.0;
        let c = hsl_to_rgb([v(&format!("grade_{r}_hue")) / 360.0, 1.0, 0.5]);
        let y = lum(c);
        Grade {
            tint: c.map(|v| (v - y) * sat * 0.4),
            lum: v(&format!("grade_{r}_lum")) / 100.0,
        }
    });
    let grading = grades.iter().any(|g| g.lum != 0.0 || g.tint != [0.0; 3]);
    let (balance, width) = (v("grade_balance") / 100.0 * 0.3, 0.1 + v("grade_blend") / 100.0 * 0.5);
    let shadow_tint = v("cal_shadow_tint") / 100.0;
    let vibrance = v("vibrance") / 100.0;
    let lut = s.lut.as_ref().map(|c: &std::sync::Arc<Cube>| {
        let mut a = Adjustment::new(AdjustKind::Lut);
        a.cube = Some(c.clone());
        a.params[0] = v("lut_strength");
        a.prepare()
    });
    let strong = [0.0, 0.12, 0.3, -0.12, 0.12][profile];
    px.par_iter_mut().enumerate().for_each(|(i, p)| {
        let a = values(i);
        let mut c = p.map(|v| enc(tone(profile, v)));
        let k = a[1] / 100.0 + strong;
        if k != 0.0 {
            c = c.map(|v| s_curve(v, k));
        }
        if let Some(t) = &curves {
            c = std::array::from_fn(|n| lookup(&t[n], c[n]));
        }
        if shadow_tint != 0.0 {
            c[1] -= shadow_tint * 0.08 * smooth(0.5, 0.0, lum(c));
        }
        let mut sat = 1.0 + (a[8]) / 100.0;
        if profile == 2 {
            sat *= 1.2;
        }
        if mixing || vibrance != 0.0 {
            let q = c.map(|v| v.clamp(0.0, 1.0));
            let mut hsl = rgb_to_hsl(q);
            if vibrance != 0.0 {
                sat *= 1.0 + vibrance * (1.0 - hsl[1]).powi(2).max(if vibrance < 0.0 { 0.4 } else { 0.0 });
            }
            if mixing && hsl[1] > 0.0 {
                let d = hsl[0].rem_euclid(1.0) * 360.0;
                let b = CENTERS.windows(2).position(|r| d >= r[0] && d <= r[1]).unwrap_or(7);
                let t = (d - CENTERS[b]) / (CENTERS[b + 1] - CENTERS[b]);
                let (x, y) = (mix[b], mix[(b + 1) % 8]);
                let m: Rgb = std::array::from_fn(|n| x[n] + (y[n] - x[n]) * t);
                let chroma = smooth(0.0, 0.15, hsl[1]);
                if profile != 4 {
                    hsl[0] = (d + m[0] * 30.0).rem_euclid(360.0) / 360.0;
                    c = hsl_to_rgb(hsl);
                }
                sat *= 1.0 + m[1] * if m[1] > 0.0 { 1.0 } else { chroma.max(0.999) };
                let k = 1.0 + m[2] * 0.6 * chroma;
                c = c.map(|v| v * k);
            }
        }
        if profile == 4 {
            sat = 0.0;
        }
        if sat != 1.0 {
            let y = lum(c);
            c = c.map(|v| y + (v - y) * sat.max(0.0));
        }
        if grading {
            let y = lum(c).clamp(0.0, 1.0);
            let hi = smooth(0.6 - balance - width / 2.0, 0.6 - balance + width, y);
            let sh = smooth(0.4 - balance + width / 2.0, 0.4 - balance - width, y);
            let w = [sh, (1.0 - hi - sh).max(0.0), hi, 1.0];
            for (g, w) in grades.iter().zip(w) {
                let k = 1.0 + g.lum * 0.4 * w;
                c = std::array::from_fn(|n| (c[n] + g.tint[n] * w * (0.25 + y * (1.0 - y) * 3.0)) * k);
            }
        }
        if let Some(l) = &lut {
            c = l.apply(c, false);
        }
        *p = c;
    });
    if halt() {
        return None;
    }

    // Sharpening on brightness only.
    if on("sharpen") || used(12) {
        let y: Vec<f32> = px.par_iter().map(|p| lum(*p)).collect();
        let mut soft = y.clone();
        blur_small(&mut soft, w, h, (v("sharpen_radius") * scale).max(0.4));
        let amount = v("sharpen") / 100.0;
        let halo = 0.03 + v("sharpen_detail") / 100.0 * 0.3;
        let mask = v("sharpen_mask") / 100.0;
        px.par_iter_mut().enumerate().for_each(|(i, p)| {
            let k = amount + values(i)[12] / 100.0;
            if k == 0.0 {
                return;
            }
            let (x, r) = (i % w, i / w);
            let mut d = (y[i] - soft[i]).clamp(-halo, halo) * k * 1.8 * scale.sqrt();
            if mask > 0.0 {
                let gx = y[r * w + (x + 1).min(w - 1)] - y[r * w + x.saturating_sub(1)];
                let gy = y[(r + 1).min(h - 1) * w + x] - y[r.saturating_sub(1) * w + x];
                d *= smooth(mask * 0.02, mask * 0.14 + 0.001, gx.hypot(gy));
            }
            *p = p.map(|v| v + d);
        });
    }

    // Effects, then the output colour space.
    let (vg, vm) = (v("vignette") / 100.0, v("vignette_mid") / 100.0);
    let (grain, size) = (v("grain") / 100.0 * 0.12, (v("grain_size") * scale).max(0.5));
    let m = out.from_srgb();
    let mut r = Raster::new(w as u32, h as u32);
    r.data.par_iter_mut().zip(&px).enumerate().for_each(|(i, (o, p))| {
        let mut c = *p;
        let (x, y) = ((i % w) as f32, (i / w) as f32);
        if vg != 0.0 {
            let d = ((x / w as f32 - 0.5) * 2.0).hypot((y / h as f32 - 0.5) * 2.0) / std::f32::consts::SQRT_2;
            let k = smooth(vm * 0.8, vm * 0.8 + 0.6, d);
            c = if vg < 0.0 {
                c.map(|v| v * (1.0 + vg * k))
            } else {
                c.map(|v| v + (1.0 - v) * vg * k)
            };
        }
        if grain > 0.0 {
            let t = noise_at(x / size, y / size);
            let y = lum(c).clamp(0.0, 1.0);
            c = c.map(|v| v + t * grain * (0.25 + 3.0 * y * (1.0 - y)));
        }
        let c = match &m {
            None => c,
            Some(m) => {
                let l = c.map(|v| {
                    if v < 0.0 {
                        -srgb_to_linear(-v)
                    } else {
                        srgb_to_linear(v)
                    }
                });
                std::array::from_fn(|r| out.encode((0..3).map(|k| m[r][k] * l[k]).sum()))
            }
        };
        *o = [
            c[0].clamp(0.0, 1.0),
            c[1].clamp(0.0, 1.0),
            c[2].clamp(0.0, 1.0),
            alpha.as_ref().map_or(1.0, |a| a[i]),
        ];
    });
    (!halt()).then_some(r)
}

/// Small Gaussian for sharpening, where the box approximation is too coarse.
fn blur_small(v: &mut [f32], w: usize, h: usize, sigma: f32) {
    let r = (sigma * 3.0).ceil() as i32;
    let k: Vec<f32> = (-r..=r)
        .map(|i| (-(i * i) as f32 / (2.0 * sigma * sigma)).exp())
        .collect();
    let s: f32 = k.iter().sum();
    let pass = |src: &[f32], dx: i32, dy: i32| -> Vec<f32> {
        (0..w * h)
            .into_par_iter()
            .map(|i| {
                let (x, y) = ((i % w) as i32, (i / w) as i32);
                k.iter()
                    .enumerate()
                    .map(|(n, k)| {
                        let d = n as i32 - r;
                        let (a, b) = ((x + d * dx).clamp(0, w as i32 - 1), (y + d * dy).clamp(0, h as i32 - 1));
                        src[b as usize * w + a as usize] * k
                    })
                    .sum::<f32>()
                    / s
            })
            .collect()
    };
    let a = pass(v, 1, 0);
    v.copy_from_slice(&pass(&a, 0, 1));
}

fn noise_at(x: f32, y: f32) -> f32 {
    let hash = |x: i32, y: i32| {
        let mut h = (x as u32).wrapping_mul(0x9E37_79B1) ^ (y as u32).wrapping_mul(0x85EB_CA77);
        h = (h ^ (h >> 15)).wrapping_mul(0x2C1B_3C6D);
        h = (h ^ (h >> 12)).wrapping_mul(0x297A_2D39);
        (h ^ (h >> 15)) as f32 / u32::MAX as f32 * 2.0 - 1.0
    };
    let (ix, iy) = (x.floor(), y.floor());
    let (fx, fy) = (x - ix, y - iy);
    let (ix, iy) = (ix as i32, iy as i32);
    let l = |a: f32, b: f32, t: f32| a + (b - a) * t;
    l(
        l(hash(ix, iy), hash(ix + 1, iy), fx),
        l(hash(ix, iy + 1), hash(ix + 1, iy + 1), fx),
        fy,
    )
}

const STEPS: usize = 1024;
/// The combined curves as tables over 0..1; `None` when they change nothing.
fn curves(s: &Settings) -> Option<[Vec<f32>; 3]> {
    let par = ["curve_shadows", "curve_darks", "curve_lights", "curve_highlights"].map(|i| s.get(i) / 100.0);
    let flat = |c: &Vec<[f32; 2]>| c.as_slice() == [[0.0, 0.0], [1.0, 1.0]];
    if par.iter().all(|v| *v == 0.0) && s.curves.iter().all(flat) {
        return None;
    }
    let bump = |x: f32, at: f32| (1.0 - ((x - at) / 0.25).powi(2)).max(0.0).powi(2);
    Some(std::array::from_fn(|c| {
        (0..=STEPS)
            .map(|i| {
                let x = i as f32 / STEPS as f32;
                let y = x + [0.125, 0.375, 0.625, 0.875]
                    .iter()
                    .zip(par)
                    .map(|(at, k)| k * 0.12 * bump(x, *at))
                    .sum::<f32>();
                curve_eval(&s.curves[c + 1], curve_eval(&s.curves[0], y.clamp(0.0, 1.0)))
            })
            .collect()
    }))
}
fn lookup(t: &[f32], v: f32) -> f32 {
    let x = v.clamp(0.0, 1.0) * STEPS as f32;
    let i = (x as usize).min(STEPS - 1);
    let y = t[i] + (t[i + 1] - t[i]) * (x - i as f32);
    // Headroom beyond white moves along with the end of the curve.
    y + (v - v.clamp(0.0, 1.0))
}

/// Turn and scale the primaries around the neutral axis.
fn calibration(s: &Settings) -> Option<[Rgb; 3]> {
    let get = |c: &str, k: &str| s.get(&format!("cal_{c}_{k}")) / 100.0;
    let ids = ["r", "g", "b"];
    if ids.iter().all(|c| get(c, "hue") == 0.0 && get(c, "sat") == 0.0) {
        return None;
    }
    let mut cols = [[0.0f32; 3]; 3];
    for (i, id) in ids.iter().enumerate() {
        let (h, k) = (get(id, "hue") * 0.35, 1.0 + get(id, "sat") * 0.4);
        let mut c = [0.0; 3];
        c[i] = 1.0;
        c[(i + 1) % 3] = h.max(0.0);
        c[(i + 2) % 3] = (-h).max(0.0);
        let y = lum(c);
        cols[i] = c.map(|v| y + (v - y) * k);
    }
    let mut m: [Rgb; 3] = std::array::from_fn(|r| std::array::from_fn(|c| cols[c][r]));
    for r in &mut m {
        let s: f32 = r.iter().sum();
        if s.abs() > 1e-3 {
            r.iter_mut().for_each(|v| *v /= s);
        }
    }
    invert(m).is_some().then_some(m)
}

/// Wavelet shrinkage for brightness and edge-aware smoothing for colour.
fn denoise(px: &mut [Rgb], w: usize, h: usize, luma: f32, color: f32, fringe: f32, scale: f32) {
    // Square root spreads sensor noise about evenly over the tones.
    let root = |v: f32| v.max(0.0).sqrt();
    let y: Vec<f32> = px.par_iter().map(|p| root(lum(*p))).collect();
    let mut out = y.clone();
    if luma > 0.0 {
        let mut cur = y.clone();
        let mut sum = vec![0.0f32; w * h];
        for (level, share) in [1.0f32, 0.55, 0.3, 0.16].into_iter().enumerate() {
            let mut next = cur.clone();
            blur_small(&mut next, w, h, (0.8 * (1 << level) as f32).min(6.0));
            let t = luma * 0.09 * share;
            sum.par_iter_mut().zip(&cur).zip(&next).for_each(|((s, a), b)| {
                let d = a - b;
                *s += d.signum() * (d.abs() - t).max(0.0) + d * 0.08;
            });
            cur = next;
        }
        out.par_iter_mut()
            .zip(&cur)
            .zip(&sum)
            .for_each(|((o, a), b)| *o = (a + b).max(0.0));
    }
    let (mut cb, mut cr): (Vec<f32>, Vec<f32>) = px
        .par_iter()
        .zip(&y)
        .map(|(p, y)| (root(p[2]) - y, root(p[0]) - y))
        .unzip();
    if color > 0.0 {
        let r = (1.0 + color * 9.0) * scale.max(0.2);
        for c in [&mut cb, &mut cr] {
            let soft = guided(c, w, h, r, 0.0004 + color * 0.004);
            c.par_iter_mut()
                .zip(soft)
                .for_each(|(c, s)| *c += (s - *c) * color.min(1.0).sqrt());
        }
    }
    if fringe > 0.0 {
        // Purple and green edges next to strong brightness steps lose their colour.
        let k: Vec<f32> = (0..w * h)
            .into_par_iter()
            .map(|i| {
                let (x, r) = (i % w, i / w);
                let at = |x: usize, r: usize| y[r.min(h - 1) * w + x.min(w - 1)];
                let gx = at(x + 2, r) - at(x.saturating_sub(2), r);
                let gy = at(x, r + 2) - at(x, r.saturating_sub(2));
                let purple = cb[i] > 0.02 && cr[i] > -0.05;
                let green = cb[i] < 0.0 && cr[i] < -0.02;
                if purple || green {
                    1.0 - fringe * smooth(0.1, 0.35, gx.hypot(gy))
                } else {
                    1.0
                }
            })
            .collect();
        cb.par_iter_mut().zip(&k).for_each(|(c, k)| *c *= k);
        cr.par_iter_mut().zip(&k).for_each(|(c, k)| *c *= k);
    }
    px.par_iter_mut().enumerate().for_each(|(i, p)| {
        let old = lum(*p);
        let (r, b) = ((out[i] + cr[i]).max(0.0).powi(2), (out[i] + cb[i]).max(0.0).powi(2));
        let target = out[i] * out[i];
        let g = ((target - 0.2126 * r - 0.0722 * b) / 0.7152).max(0.0);
        // Values outside the gamut cannot take the square root; leave them alone.
        if p.iter().all(|v| *v >= 0.0) || old <= 0.0 {
            *p = [r, g, b];
        }
    });
}
