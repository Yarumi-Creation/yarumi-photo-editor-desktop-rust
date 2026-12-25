//! Colours for painters: a perceptual space, harmonies, palettes and their files, and reducing pictures to them.
//! Everything here works on sRGB values from 0 to 1.

use crate::brush::hash;
use crate::edit::{linear_to_srgb, srgb_to_linear};
use crate::{Raster, Rgba};
use rayon::prelude::*;
use serde::{Deserialize, Serialize};
use std::f32::consts::TAU;

type C = [f32; 3];

/// Lightness, green–red and blue–yellow (Ottosson's Oklab): equal steps look equally large.
pub fn to_oklab(c: C) -> C {
    let [r, g, b] = c.map(srgb_to_linear);
    let l = (0.412_221_47 * r + 0.536_332_54 * g + 0.051_445_995 * b).cbrt();
    let m = (0.211_903_5 * r + 0.680_699_5 * g + 0.107_396_96 * b).cbrt();
    let s = (0.088_302_46 * r + 0.281_718_85 * g + 0.629_978_7 * b).cbrt();
    [
        0.210_454_26 * l + 0.793_617_8 * m - 0.004_072_047 * s,
        1.977_998_5 * l - 2.428_592_2 * m + 0.450_593_7 * s,
        0.025_904_037 * l + 0.782_771_77 * m - 0.808_675_77 * s,
    ]
}
/// May lie outside 0 to 1 for colours a screen cannot show.
pub fn from_oklab(c: C) -> C {
    let l = (c[0] + 0.396_337_78 * c[1] + 0.215_803_76 * c[2]).powi(3);
    let m = (c[0] - 0.105_561_346 * c[1] - 0.063_854_17 * c[2]).powi(3);
    let s = (c[0] - 0.089_484_18 * c[1] - 1.291_485_5 * c[2]).powi(3);
    [
        4.076_741_7 * l - 3.307_711_6 * m + 0.230_969_94 * s,
        -1.268_438 * l + 2.609_757_4 * m - 0.341_319_38 * s,
        -0.004_196_086_3 * l - 0.703_418_6 * m + 1.707_614_7 * s,
    ]
    .map(|v| if v < 0.0 { v * 12.92 } else { linear_to_srgb(v) })
}
/// Lightness, chroma and hue in degrees.
pub fn to_lch(c: C) -> C {
    let [l, a, b] = to_oklab(c);
    let ch = a.hypot(b);
    [
        l,
        ch,
        if ch < 1e-4 {
            0.0
        } else {
            b.atan2(a).to_degrees().rem_euclid(360.0)
        },
    ]
}
/// The colour, less vivid where the screen cannot show it.
pub fn from_lch(c: C) -> C {
    let (s, k) = c[2].to_radians().sin_cos();
    let at = |ch: f32| from_oklab([c[0].clamp(0.0, 1.0), ch * k, ch * s]);
    let fits = |v: C| v.iter().all(|v| (-0.0005..=1.0005).contains(v));
    let (mut lo, mut hi) = (0.0, c[1].max(0.0));
    if !fits(at(hi)) {
        for _ in 0..14 {
            let mid = (lo + hi) / 2.0;
            if fits(at(mid)) { lo = mid } else { hi = mid }
        }
        hi = lo;
    }
    at(hi).map(|v| v.clamp(0.0, 1.0))
}

/// Cyan, magenta, yellow, black by the plain formula, without a printer's profile.
pub fn to_cmyk(c: C) -> [f32; 4] {
    let k = 1.0 - c[0].max(c[1]).max(c[2]);
    if k >= 1.0 {
        return [0.0, 0.0, 0.0, 1.0];
    }
    let f = |v: f32| (1.0 - v - k) / (1.0 - k);
    [f(c[0]), f(c[1]), f(c[2]), k]
}
pub fn from_cmyk(c: [f32; 4]) -> C {
    std::array::from_fn(|i| (1.0 - c[i]) * (1.0 - c[3]))
}

pub const HARMONIES: [&str; 7] = [
    "Complementary",
    "Split complementary",
    "Analogous",
    "Triad",
    "Square",
    "Shades",
    "Muted",
];
/// Colours that go with `c`, itself first. Lightness is kept, so the results weigh the same.
pub fn harmony(c: C, kind: usize) -> Vec<C> {
    let [l, ch, h] = to_lch(c);
    let turn = |deg: &[f32]| deg.iter().map(|d| from_lch([l, ch, h + d])).collect::<Vec<_>>();
    let mut v = match kind {
        0 => turn(&[180.0]),
        1 => turn(&[150.0, 210.0]),
        2 => turn(&[-60.0, -30.0, 30.0, 60.0]),
        3 => turn(&[120.0, 240.0]),
        4 => turn(&[90.0, 180.0, 270.0]),
        5 => [0.25, 0.4, 0.55, 0.7, 0.85, 0.95]
            .map(|l| from_lch([l, ch, h]))
            .to_vec(),
        _ => [0.75, 0.5, 0.25, 0.0].map(|k| from_lch([l, ch * k, h])).to_vec(),
    };
    v.insert(0, c);
    v
}

/// The `n` colours that describe a picture best, dark to light (k-means in Oklab).
pub fn extract(r: &Raster, n: usize) -> Vec<C> {
    let step = (r.data.len() / 40_000).max(1);
    let px: Vec<C> = r
        .data
        .iter()
        .step_by(step)
        .filter(|p| p[3] > 0.5)
        .map(|p| to_oklab([p[0], p[1], p[2]].map(|v| v.clamp(0.0, 1.0))))
        .collect();
    let far = |a: &C, b: &C| (0..3).map(|i| (a[i] - b[i]).powi(2)).sum::<f32>();
    let Some(first) = px.first() else { return Vec::new() };
    // Start from colours far apart, weighted by how common they are, always the same way.
    let mut mid = vec![*first];
    let mut near: Vec<f32> = px.iter().map(|p| far(p, first)).collect();
    while mid.len() < n {
        let sum: f32 = near.iter().sum();
        if sum < 1e-6 {
            break;
        }
        let mut goal = hash(mid.len() as i32, 7, 21) * sum;
        let i = near
            .iter()
            .position(|d| {
                goal -= d;
                goal <= 0.0
            })
            .unwrap_or(px.len() - 1);
        mid.push(px[i]);
        near.iter_mut().zip(&px).for_each(|(d, p)| *d = d.min(far(p, &px[i])));
    }
    for _ in 0..16 {
        let sums = px
            .par_chunks(2048)
            .map(|part| {
                let mut s = vec![[0.0f32; 4]; mid.len()];
                for p in part {
                    let k = (0..mid.len())
                        .min_by(|a, b| far(p, &mid[*a]).total_cmp(&far(p, &mid[*b])))
                        .unwrap_or(0);
                    (0..3).for_each(|i| s[k][i] += p[i]);
                    s[k][3] += 1.0;
                }
                s
            })
            .reduce(
                || vec![[0.0; 4]; mid.len()],
                |mut a, b| {
                    a.iter_mut().zip(b).for_each(|(a, b)| (0..4).for_each(|i| a[i] += b[i]));
                    a
                },
            );
        for (m, s) in mid.iter_mut().zip(sums).filter(|(_, s)| s[3] > 0.0) {
            *m = std::array::from_fn(|i| s[i] / s[3]);
        }
    }
    mid.sort_by(|a, b| a[0].total_cmp(&b[0]));
    mid.into_iter()
        .map(|c| from_oklab(c).map(|v| v.clamp(0.0, 1.0)))
        .collect()
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Palette {
    pub name: String,
    pub colors: Vec<[u8; 3]>,
    /// Painting only ever uses these colours.
    pub only: bool,
}

pub fn byte(c: C) -> [u8; 3] {
    c.map(|v| (v.clamp(0.0, 1.0) * 255.0 + 0.5) as u8)
}
pub fn float(c: [u8; 3]) -> C {
    c.map(|v| v as f32 / 255.0)
}

impl Palette {
    pub fn nearest(&self, c: C) -> Option<usize> {
        let t = to_oklab(c.map(|v| v.clamp(0.0, 1.0)));
        let far = |p: &[u8; 3]| {
            let q = to_oklab(float(*p));
            (0..3).map(|i| (q[i] - t[i]).powi(2)).sum::<f32>()
        };
        (0..self.colors.len()).min_by(|a, b| far(&self.colors[*a]).total_cmp(&far(&self.colors[*b])))
    }

    /// Recognised by content: GIMP, JASC, Adobe Swatch Exchange, Adobe Color, or one hexadecimal colour a line.
    pub fn read(name: &str, data: &[u8]) -> Result<Self, String> {
        let mut p = Palette {
            name: name.into(),
            ..Default::default()
        };
        if data.starts_with(b"ASEF") {
            read_ase(data, &mut p.colors).ok_or("This swatch file is damaged")?;
        } else if data.starts_with(&[0, 1]) || data.starts_with(&[0, 2]) {
            read_aco(data, &mut p.colors).ok_or("This colour file is damaged")?;
        } else {
            let text = std::str::from_utf8(data).map_err(|_| "This is not a palette")?;
            let triple = |l: &str| {
                let v: Vec<u8> = l.split_whitespace().map_while(|n| n.parse().ok()).take(3).collect();
                <[u8; 3]>::try_from(v).ok()
            };
            if text.starts_with("GIMP Palette") {
                for l in text.lines().skip(1) {
                    if let Some(n) = l.strip_prefix("Name:") {
                        p.name = n.trim().into();
                    }
                    p.colors.extend(triple(l));
                }
            } else if text.starts_with("JASC-PAL") {
                p.colors.extend(text.lines().skip(3).filter_map(triple));
            } else {
                for l in text.lines() {
                    let l = l.trim().trim_start_matches('#');
                    // Paint.NET puts the opacity in front.
                    let l = if l.len() == 8 { &l[2.min(l.len())..] } else { l };
                    if l.len() == 6 && l.is_ascii() {
                        let v = |i: usize| u8::from_str_radix(&l[i..i + 2], 16).ok();
                        if let (Some(r), Some(g), Some(b)) = (v(0), v(2), v(4)) {
                            p.colors.push([r, g, b]);
                        }
                    }
                }
            }
        }
        p.colors.truncate(4096);
        if p.colors.is_empty() {
            return Err("There are no colours in this file".into());
        }
        Ok(p)
    }
    /// `gpl`, `pal` or anything else for one hexadecimal colour a line.
    pub fn write(&self, ext: &str) -> String {
        use std::fmt::Write;
        let mut t = String::new();
        match ext {
            "gpl" => {
                let _ = writeln!(t, "GIMP Palette\nName: {}\nColumns: 8\n#", self.name.replace('\n', " "));
                for (i, c) in self.colors.iter().enumerate() {
                    let _ = writeln!(t, "{:3} {:3} {:3}\tColour {}", c[0], c[1], c[2], i + 1);
                }
            }
            "pal" => {
                let _ = writeln!(t, "JASC-PAL\n0100\n{}", self.colors.len());
                for c in &self.colors {
                    let _ = writeln!(t, "{} {} {}", c[0], c[1], c[2]);
                }
            }
            _ => self.colors.iter().for_each(|c| {
                let _ = writeln!(t, "{:02x}{:02x}{:02x}", c[0], c[1], c[2]);
            }),
        }
        t
    }
}

fn u16_at(d: &[u8], i: usize) -> Option<u16> {
    Some(u16::from_be_bytes([*d.get(i)?, *d.get(i + 1)?]))
}
fn u32_at(d: &[u8], i: usize) -> Option<usize> {
    Some((u16_at(d, i)? as usize) << 16 | u16_at(d, i + 2)? as usize)
}
fn read_ase(d: &[u8], out: &mut Vec<[u8; 3]>) -> Option<()> {
    let n = u32_at(d, 8)?;
    let mut at = 12;
    for _ in 0..n {
        let (kind, len) = (u16_at(d, at)?, u32_at(d, at + 2)?);
        let body = d.get(at + 6..(at + 6).checked_add(len)?)?;
        at += 6 + len;
        if kind != 1 {
            continue;
        }
        let model = 2 + u16_at(body, 0)? as usize * 2;
        let f = |i: usize| {
            let b = body.get(model + 4 + i * 4..model + 8 + i * 4)?;
            Some(f32::from_be_bytes([b[0], b[1], b[2], b[3]]))
        };
        out.push(byte(match body.get(model..model + 4)? {
            b"RGB " => [f(0)?, f(1)?, f(2)?],
            b"CMYK" => from_cmyk([f(0)?, f(1)?, f(2)?, f(3)?]),
            b"Gray" => [f(0)?; 3],
            // Lab needs a profile to be right; better left out than wrong.
            _ => continue,
        }));
    }
    Some(())
}
fn read_aco(d: &[u8], out: &mut Vec<[u8; 3]>) -> Option<()> {
    let n = u16_at(d, 2)? as usize;
    for i in 0..n {
        let v = |k: usize| u16_at(d, 4 + i * 10 + k * 2);
        let f = |k: usize| v(k).map(|v| v as f32 / 65535.0);
        out.push(byte(match v(0)? {
            0 => [f(1)?, f(2)?, f(3)?],
            2 => from_cmyk([1.0 - f(1)?, 1.0 - f(2)?, 1.0 - f(3)?, 1.0 - f(4)?]),
            8 => [1.0 - v(1)? as f32 / 10000.0; 3],
            _ => continue,
        }));
    }
    Some(())
}

pub const DITHERS: [&str; 5] = ["None", "Bayer 4 × 4", "Bayer 8 × 8", "Floyd–Steinberg", "Atkinson"];

/// Redraw a picture with only the colours of a palette. Opacity becomes all or nothing.
pub fn reduce(r: &Raster, p: &Palette, dither: usize, strength: f32) -> Raster {
    if p.colors.is_empty() {
        return r.clone();
    }
    // Looking a colour up in a coarse table first keeps large pictures quick; ties differ by less than one can see.
    const N: usize = 32;
    let table: Vec<u16> = (0..N * N * N)
        .into_par_iter()
        .map(|i| {
            let v = |k: usize| (k as f32 + 0.5) / N as f32;
            p.nearest([v(i / (N * N)), v(i / N % N), v(i % N)]).unwrap_or(0) as u16
        })
        .collect();
    let exact = p.colors.len() <= 64;
    let pick = |c: C| -> C {
        let i = if exact {
            p.nearest(c).unwrap_or(0)
        } else {
            let k = c.map(|v| ((v.clamp(0.0, 1.0) * N as f32) as usize).min(N - 1));
            table[(k[0] * N + k[1]) * N + k[2]] as usize
        };
        float(p.colors[i])
    };
    let w = r.width as usize;
    let solid = |p: &Rgba| if p[3] >= 0.5 { 1.0 } else { 0.0 };
    let mut out = r.clone();
    if dither < 3 {
        let n = [1, 4, 8][dither];
        // The usual gap between neighbouring colours decides how far the pattern pushes.
        let push = strength * 1.2 / (p.colors.len() as f32).cbrt().max(1.0);
        out.data.par_iter_mut().enumerate().for_each(|(i, q)| {
            let (x, y) = (i % w % n, i / w % n);
            let bits = n.trailing_zeros();
            let mut v = 0;
            for b in 0..bits {
                let (bx, by) = (x >> b & 1, y >> b & 1);
                v = v << 2 | (bx ^ by) << 1 | by;
            }
            let t = if n == 1 {
                0.0
            } else {
                (v as f32 + 0.5) / (n * n) as f32 - 0.5
            };
            let a = solid(q);
            let c = if a > 0.0 {
                pick([q[0] + t * push, q[1] + t * push, q[2] + t * push])
            } else {
                [0.0; 3]
            };
            *q = [c[0], c[1], c[2], a];
        });
        return out;
    }
    let spread: &[(i32, usize, f32)] = if dither == 3 {
        &[
            (1, 0, 7.0 / 16.0),
            (-1, 1, 3.0 / 16.0),
            (0, 1, 5.0 / 16.0),
            (1, 1, 1.0 / 16.0),
        ]
    } else {
        &[
            (1, 0, 0.125),
            (2, 0, 0.125),
            (-1, 1, 0.125),
            (0, 1, 0.125),
            (1, 1, 0.125),
            (0, 2, 0.125),
        ]
    };
    for i in 0..out.data.len() {
        let q = out.data[i];
        let a = solid(&q);
        if a == 0.0 {
            out.data[i] = [0.0; 4];
            continue;
        }
        let c = pick([q[0], q[1], q[2]]);
        let (x, y) = ((i % w) as i32, i / w);
        for (dx, dy, k) in spread {
            let (nx, ny) = (x + dx, y + dy);
            if nx >= 0 && nx < w as i32 && ny < r.height as usize {
                let t = &mut out.data[ny * w + nx as usize];
                (0..3).for_each(|j| t[j] = (t[j] + (q[j] - c[j]) * k * strength).clamp(-0.5, 1.5));
            }
        }
        out.data[i] = [c[0], c[1], c[2], 1.0];
    }
    out
}

/// A wheel of hues with a square of saturation and brightness inside, or a filled wheel, as RGBA bytes; `mark` shows
/// where the colour lies. The places are found again by [`wheel_pick`].
pub fn wheel(size: usize, hsv: C, filled: bool) -> Vec<u8> {
    let mut out = vec![0u8; size * size * 4];
    let half = size as f32 / 2.0;
    let marks: Vec<(f32, f32)> = wheel_marks(hsv, filled)
        .iter()
        .map(|m| (m.0 * size as f32, m.1 * size as f32))
        .collect();
    out.par_chunks_mut(size * 4).enumerate().for_each(|(y, row)| {
        for x in 0..size {
            let (fx, fy) = (x as f32 + 0.5, y as f32 + 0.5);
            let (dx, dy) = ((fx - half) / half, (half - fy) / half);
            let far = dx.hypot(dy);
            let hue = dy.atan2(dx).to_degrees().rem_euclid(360.0);
            let edge = |d: f32| (d * half + 0.5).clamp(0.0, 1.0);
            let (mut c, mut a) = ([0.0; 3], 0.0);
            if filled {
                (c, a) = (hsv_to_rgb([hue, far.min(1.0), hsv[2]]), edge(1.0 - far));
            } else {
                let ring = edge(1.0 - far).min(edge(far - RING));
                if ring > 0.0 {
                    (c, a) = (hsv_to_rgb([hue, 1.0, 1.0]), ring);
                } else {
                    let (s, v) = (dx / SQUARE * 0.5 + 0.5, dy / SQUARE * 0.5 + 0.5);
                    if (0.0..=1.0).contains(&s) && (0.0..=1.0).contains(&v) {
                        (c, a) = (hsv_to_rgb([hsv[0], s, v]), 1.0);
                    }
                }
            }
            for m in &marks {
                let d = (fx - m.0).hypot(fy - m.1);
                let on = (1.6 - (d - 5.0).abs()).clamp(0.0, 1.0);
                let dark = (1.4 - (d - 6.6).abs()).clamp(0.0, 1.0) * 0.6;
                c = c.map(|v| (v * (1.0 - dark)) * (1.0 - on) + on);
                a = f32::max(a, on.max(dark));
            }
            for (o, v) in row[x * 4..x * 4 + 4].iter_mut().zip([c[0], c[1], c[2], a]) {
                *o = (v * 255.0 + 0.5) as u8;
            }
        }
    });
    out
}
const RING: f32 = 0.82;
const SQUARE: f32 = 0.55;

fn wheel_marks(hsv: C, filled: bool) -> Vec<(f32, f32)> {
    let at = |r: f32| {
        let (s, c) = (hsv[0] / 360.0 * TAU).sin_cos();
        (0.5 + c * r / 2.0, 0.5 - s * r / 2.0)
    };
    if filled {
        return vec![at(hsv[1])];
    }
    let sq = (0.5 + (hsv[1] - 0.5) * SQUARE, 0.5 - (hsv[2] - 0.5) * SQUARE);
    vec![at((1.0 + RING) / 2.0), sq]
}
/// The colour under a place of the wheel, both from 0 to 1. `on_ring` keeps a drag on the part it began on.
pub fn wheel_pick(x: f32, y: f32, hsv: C, filled: bool, on_ring: &mut Option<bool>) -> C {
    let (dx, dy) = (x * 2.0 - 1.0, 1.0 - y * 2.0);
    let far = dx.hypot(dy);
    let hue = dy.atan2(dx).to_degrees().rem_euclid(360.0);
    if filled {
        return [hue, far.min(1.0), hsv[2]];
    }
    if *on_ring.get_or_insert(far > RING - 0.04) {
        [hue, hsv[1], hsv[2]]
    } else {
        [
            hsv[0],
            (dx / SQUARE * 0.5 + 0.5).clamp(0.0, 1.0),
            (dy / SQUARE * 0.5 + 0.5).clamp(0.0, 1.0),
        ]
    }
}
pub fn hsv_to_rgb(c: C) -> C {
    let f = |n: f32| {
        let k = (n + c[0] / 60.0).rem_euclid(6.0);
        c[2] - c[2] * c[1] * k.min(4.0 - k).clamp(0.0, 1.0)
    };
    [f(5.0), f(3.0), f(1.0)]
}

#[cfg(test)]
mod tests {
    use super::*;

    fn near(a: C, b: C, e: f32) -> bool {
        (0..3).all(|i| (a[i] - b[i]).abs() < e)
    }

    #[test]
    fn spaces_come_back_and_known_values_hold() {
        for c in [[1.0, 0.0, 0.0], [0.2, 0.7, 0.4], [0.0; 3], [1.0; 3], [0.01, 0.02, 0.9]] {
            assert!(near(from_oklab(to_oklab(c)), c, 0.002), "{c:?}");
            assert!(near(from_lch(to_lch(c)), c, 0.004), "{c:?} {:?}", from_lch(to_lch(c)));
            assert!(near(from_cmyk(to_cmyk(c)), c, 1e-5));
        }
        // Published: red has lightness 0.628 and chroma 0.2577 at 29.23 degrees.
        let r = to_lch([1.0, 0.0, 0.0]);
        assert!(
            (r[0] - 0.628).abs() < 0.001 && (r[1] - 0.2577).abs() < 0.001 && (r[2] - 29.23).abs() < 0.1,
            "{r:?}"
        );
        let t = harmony([0.8, 0.3, 0.2], 3);
        assert_eq!(t.len(), 3);
        assert!(t.iter().all(|c| (to_lch(*c)[0] - to_lch(t[0])[0]).abs() < 0.02));
    }

    #[test]
    fn palettes_survive_files_and_damage_is_an_error() {
        let p = Palette {
            name: "Dusk".into(),
            colors: vec![[1, 2, 3], [250, 128, 0]],
            only: false,
        };
        for ext in ["gpl", "pal", "hex"] {
            let q = Palette::read("Dusk", p.write(ext).as_bytes()).unwrap();
            assert_eq!(q, p, "{ext}");
        }
        let mut aco = vec![0, 1, 0, 2, 0, 0];
        aco.extend([255, 255, 0, 0, 128, 0, 0, 0, 0, 8, 39, 16, 0, 0, 0, 0, 0, 0]);
        assert_eq!(Palette::read("", &aco).unwrap().colors, [[255, 0, 128], [0, 0, 0]]);
        let mut ase = b"ASEF\0\x01\0\0\0\0\0\x01\0\x01\0\0\0\x16\0\x01\0\0RGB ".to_vec();
        for v in [1.0f32, 0.0, 0.5] {
            ase.extend(v.to_be_bytes());
        }
        ase.extend([0, 0]);
        assert_eq!(Palette::read("", &ase).unwrap().colors, [[255, 0, 128]]);
        for bad in [&aco[..9], &ase[..30], b"hello", b"", &[255, 0]] {
            assert!(Palette::read("", bad).is_err(), "{bad:?}");
        }
    }

    #[test]
    fn extracting_and_reducing() {
        let set = [[0.9, 0.1, 0.1], [0.1, 0.2, 0.8], [0.95, 0.9, 0.7]];
        let mut r = Raster::new(120, 30);
        for (i, p) in r.data.iter_mut().enumerate() {
            let c = set[i % 120 / 40];
            *p = [c[0], c[1], c[2], 1.0];
        }
        let got = extract(&r, 3);
        assert!(set.iter().all(|c| got.iter().any(|g| near(*c, *g, 0.02))), "{got:?}");
        assert_eq!(extract(&r, 9).len(), 3, "no more colours than there are");
        let bw = Palette {
            colors: vec![[0; 3], [255; 3]],
            ..Default::default()
        };
        let mut grey = Raster::new(64, 64);
        grey.data.fill([0.5, 0.5, 0.5, 0.7]);
        for d in 1..DITHERS.len() {
            let o = reduce(&grey, &bw, d, 1.0);
            assert!(o.data.iter().all(|p| (p[0] == 0.0 || p[0] == 1.0) && p[3] == 1.0));
            let share = o.data.iter().filter(|p| p[0] == 1.0).count() as f32 / 4096.0;
            assert!((share - 0.5).abs() < 0.13, "{}: {share}", DITHERS[d]);
        }
    }

    #[test]
    fn the_wheel_finds_what_it_shows() {
        for filled in [false, true] {
            for hsv in [[40.0, 0.6, 0.9], [200.0, 0.9, 0.9], [330.0, 0.2, 0.9]] {
                let m = wheel_marks(hsv, filled);
                let mut part = None;
                let mut got = wheel_pick(m[0].0, m[0].1, [0.0, hsv[1], hsv[2]], filled, &mut part);
                if !filled {
                    got = wheel_pick(m[1].0, m[1].1, got, filled, &mut None);
                }
                assert!(near(got, hsv, 0.1), "{hsv:?} {got:?}");
            }
        }
        assert_eq!(hsv_to_rgb([120.0, 1.0, 1.0]), [0.0, 1.0, 0.0]);
        assert_eq!(wheel(50, [0.0, 1.0, 1.0], false).len(), 10_000);
    }
}
