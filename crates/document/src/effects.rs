//! Non-destructive filters and layer styles. They run on the CPU over a layer's stored pixels and leave those alone;
//! the result is cached in [`Layer::fx`] and rebuilt when the layer or its settings change.

use crate::adjust::{Param, p};
use crate::blend::lum;
use crate::composite::unpremultiply;
use crate::{Depth, Document, Layer, Raster, Rect, Rgba, TileMap};
use rayon::prelude::*;
use serde::{Deserialize, Serialize};
use std::hash::{DefaultHasher, Hash, Hasher};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum EffectKind {
    GaussianBlur,
    BoxBlur,
    MotionBlur,
    ZoomBlur,
    SpinBlur,
    SurfaceBlur,
    LensBlur,
    UnsharpMask,
    HighPass,
    Median,
    Bloom,
    Vignette,
    Grain,
    ChromaticAberration,
    LensDistortion,
    Pixelate,
    EdgeDetect,
    Emboss,
    OilPaint,
    Halftone,
    Wave,
    DropShadow,
    InnerShadow,
    OuterGlow,
    InnerGlow,
    Stroke,
    Bevel,
    ColorOverlay,
    GradientOverlay,
}

impl EffectKind {
    pub const FILTERS: &[EffectKind] = {
        use EffectKind::*;
        &[
            GaussianBlur,
            BoxBlur,
            MotionBlur,
            ZoomBlur,
            SpinBlur,
            SurfaceBlur,
            LensBlur,
            UnsharpMask,
            HighPass,
            Median,
            Bloom,
            Vignette,
            Grain,
            ChromaticAberration,
            LensDistortion,
            Pixelate,
            EdgeDetect,
            Emboss,
            OilPaint,
            Halftone,
            Wave,
        ]
    };
    pub const STYLES: &[EffectKind] = {
        use EffectKind::*;
        &[
            DropShadow,
            InnerShadow,
            OuterGlow,
            InnerGlow,
            Stroke,
            Bevel,
            ColorOverlay,
            GradientOverlay,
        ]
    };
    pub fn label(self) -> &'static str {
        use EffectKind::*;
        match self {
            GaussianBlur => "Gaussian blur",
            BoxBlur => "Box blur",
            MotionBlur => "Motion blur",
            ZoomBlur => "Zoom blur",
            SpinBlur => "Spin blur",
            SurfaceBlur => "Surface blur / noise reduction",
            LensBlur => "Lens blur",
            UnsharpMask => "Sharpen (unsharp mask)",
            HighPass => "High pass",
            Median => "Median",
            Bloom => "Bloom",
            Vignette => "Vignette",
            Grain => "Film grain",
            ChromaticAberration => "Chromatic aberration",
            LensDistortion => "Lens distortion",
            Pixelate => "Pixelate",
            EdgeDetect => "Edge detection",
            Emboss => "Emboss",
            OilPaint => "Oil paint",
            Halftone => "Halftone",
            Wave => "Wave displacement",
            DropShadow => "Drop shadow",
            InnerShadow => "Inner shadow",
            OuterGlow => "Outer glow",
            InnerGlow => "Inner glow",
            Stroke => "Stroke",
            Bevel => "Bevel and emboss",
            ColorOverlay => "Color overlay",
            GradientOverlay => "Gradient overlay",
        }
    }
    pub fn params(self) -> &'static [Param] {
        use EffectKind::*;
        const RADIUS: Param = p!("Radius", 0.0, 250.0, 8.0);
        const SMALL: Param = p!("Radius", 1.0, 12.0, 3.0);
        const ANGLE: Param = p!("Angle", -180.0, 180.0, 120.0);
        const OPACITY: Param = p!("Opacity", 0.0, 100.0, 60.0);
        match self {
            GaussianBlur | BoxBlur => &[RADIUS],
            MotionBlur => &[p!("Angle", -180.0, 180.0, 0.0), p!("Distance", 0.0, 300.0, 30.0)],
            ZoomBlur | SpinBlur => &[p!("Amount", 0.0, 100.0, 15.0)],
            SurfaceBlur => &[SMALL, p!("Threshold", 1.0, 100.0, 12.0)],
            LensBlur => &[p!("Radius", 0.0, 40.0, 8.0)],
            UnsharpMask => &[
                p!("Amount", 0.0, 500.0, 100.0),
                p!("Radius", 0.1, 50.0, 1.5),
                p!("Threshold", 0.0, 100.0, 0.0),
            ],
            HighPass => &[RADIUS],
            Median => &[p!("Radius", 1.0, 5.0, 2.0)],
            Bloom => &[
                p!("Threshold", 0.0, 100.0, 70.0),
                p!("Radius", 0.0, 250.0, 30.0),
                p!("Amount", 0.0, 200.0, 60.0),
            ],
            Vignette => &[p!("Amount", -100.0, 100.0, -50.0), p!("Midpoint", 0.0, 100.0, 50.0)],
            Grain => &[p!("Amount", 0.0, 100.0, 20.0), p!("Size", 1.0, 8.0, 1.0)],
            ChromaticAberration => &[p!("Amount", -20.0, 20.0, 3.0)],
            LensDistortion => &[p!("Amount", -100.0, 100.0, 20.0)],
            Pixelate => &[p!("Cell size", 2.0, 200.0, 12.0)],
            EdgeDetect => &[p!("Strength", 10.0, 500.0, 100.0)],
            Emboss => &[ANGLE, p!("Height", 1.0, 20.0, 2.0), p!("Amount", 10.0, 500.0, 100.0)],
            OilPaint => &[p!("Radius", 1.0, 10.0, 4.0)],
            Halftone => &[p!("Dot size", 3.0, 60.0, 8.0), p!("Angle", -90.0, 90.0, 45.0)],
            Wave => &[p!("Amplitude", 0.0, 100.0, 8.0), p!("Wavelength", 4.0, 500.0, 60.0)],
            DropShadow | InnerShadow => &[
                ANGLE,
                p!("Distance", 0.0, 200.0, 10.0),
                p!("Size", 0.0, 200.0, 10.0),
                OPACITY,
            ],
            OuterGlow | InnerGlow => &[p!("Size", 0.0, 200.0, 15.0), OPACITY],
            Stroke => &[p!("Size", 1.0, 60.0, 3.0), p!("Opacity", 0.0, 100.0, 100.0)],
            Bevel => &[ANGLE, p!("Size", 1.0, 60.0, 6.0), p!("Strength", 0.0, 200.0, 80.0)],
            ColorOverlay => &[p!("Opacity", 0.0, 100.0, 100.0)],
            GradientOverlay => &[p!("Angle", -180.0, 180.0, 90.0), p!("Opacity", 0.0, 100.0, 100.0)],
        }
    }
    /// Number of colours the effect uses.
    pub fn colors(self) -> usize {
        use EffectKind::*;
        match self {
            DropShadow | InnerShadow | OuterGlow | InnerGlow | Stroke | ColorOverlay => 1,
            GradientOverlay => 2,
            _ => 0,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Effect {
    pub kind: EffectKind,
    pub enabled: bool,
    pub params: Vec<f32>,
    pub colors: [[f32; 3]; 2],
}

impl Effect {
    pub fn new(kind: EffectKind) -> Self {
        let glow = matches!(
            kind,
            EffectKind::OuterGlow | EffectKind::InnerGlow | EffectKind::ColorOverlay
        );
        Self {
            kind,
            enabled: true,
            params: kind.params().iter().map(|p| p.default).collect(),
            colors: [if glow { [0.75, 0.6, 1.0] } else { [0.0; 3] }, [1.0; 3]],
        }
    }
    pub fn validate(&mut self) {
        let specs = self.kind.params();
        self.params.resize(specs.len(), f32::NAN);
        for (v, s) in self.params.iter_mut().zip(specs) {
            *v = if v.is_finite() {
                v.clamp(s.min, s.max)
            } else {
                s.default
            };
        }
        for c in self.colors.iter_mut().flatten() {
            *c = if c.is_finite() { c.clamp(0.0, 1.0) } else { 0.0 };
        }
    }
    /// How far the result can reach outside the layer's pixels.
    pub fn reach(&self) -> i32 {
        use EffectKind::*;
        let v = &self.params;
        (match self.kind {
            GaussianBlur => v[0] * 1.5 + 2.0,
            BoxBlur | LensBlur => v[0] + 1.0,
            MotionBlur => v[1] / 2.0 + 1.0,
            Bloom => v[1] * 1.5,
            DropShadow => v[1] + v[2] * 1.5 + 2.0,
            OuterGlow => v[0] * 1.5 + 2.0,
            Stroke => v[0] + 1.0,
            ChromaticAberration => v[0].abs() + 1.0,
            Wave => v[0] + 1.0,
            _ => 0.0,
        })
        .ceil() as i32
    }
}

/// Premultiplied working image.
struct Work {
    w: usize,
    h: usize,
    px: Vec<Rgba>,
    /// Canvas centre and half-diagonal in this image's coordinates.
    center: [f32; 2],
    half: f32,
    seed: (i32, i32),
}

/// Three box passes per axis approximate a Gaussian of this sigma closely, at a cost that does not grow with it.
pub fn gaussian(px: &mut [Rgba], w: usize, h: usize, sigma: f32) {
    if sigma < 0.05 || w == 0 || h == 0 {
        return;
    }
    if sigma < 3.0 {
        let r = (sigma * 3.0).ceil() as i32;
        let mut k: Vec<f32> = (-r..=r)
            .map(|i| (-((i * i) as f32) / (2.0 * sigma * sigma)).exp())
            .collect();
        let sum: f32 = k.iter().sum();
        k.iter_mut().for_each(|v| *v /= sum);
        for (w, h) in [(w, h), (h, w)] {
            rows_transposed(px, w, h, |src, out| {
                for (x, o) in out.iter_mut().enumerate() {
                    let mut a = [0.0; 4];
                    for (j, kv) in k.iter().enumerate() {
                        let s = src[(x as i32 + j as i32 - r).clamp(0, w as i32 - 1) as usize];
                        (0..4).for_each(|c| a[c] += s[c] * kv);
                    }
                    *o = a;
                }
            });
        }
        return;
    }
    // Box widths whose variances add up to sigma².
    let ideal = (12.0 * sigma * sigma / 3.0 + 1.0).sqrt();
    let mut lo = ideal.floor() as i32;
    lo -= (lo + 1) % 2;
    let m =
        ((12.0 * sigma * sigma - 3.0 * (lo * lo) as f32 - 12.0 * lo as f32 - 9.0) / (-4.0 * lo as f32 - 4.0)).round();
    for i in 0..3 {
        box_blur(px, w, h, (if (i as f32) < m { lo } else { lo + 2 }) / 2);
    }
}

/// Box average of `2r+1` pixels per axis with clamped edges, by running sums.
pub fn box_blur(px: &mut [Rgba], w: usize, h: usize, r: i32) {
    if r < 1 {
        return;
    }
    let inv = 1.0 / (2 * r + 1) as f64;
    for (w, h) in [(w, h), (h, w)] {
        rows_transposed(px, w, h, |src, out| {
            let at = |i: i32| src[i.clamp(0, w as i32 - 1) as usize].map(f64::from);
            let mut sum = [0.0f64; 4];
            for i in -r..=r {
                let s = at(i);
                (0..4).for_each(|c| sum[c] += s[c]);
            }
            for (x, o) in out.iter_mut().enumerate() {
                *o = sum.map(|v| (v * inv) as f32);
                let (a, b) = (at(x as i32 + r + 1), at(x as i32 - r));
                (0..4).for_each(|c| sum[c] += a[c] - b[c]);
            }
        });
    }
}

/// Run `f` on every row, then transpose. Two calls restore the orientation.
fn rows_transposed(px: &mut [Rgba], w: usize, h: usize, f: impl Fn(&[Rgba], &mut [Rgba]) + Sync) {
    let mut tmp = vec![[0.0; 4]; w * h];
    tmp.par_chunks_mut(w).zip(px.par_chunks(w)).for_each(|(o, s)| f(s, o));
    px.par_chunks_mut(h).enumerate().for_each(|(x, col)| {
        for (y, p) in col.iter_mut().enumerate() {
            *p = tmp[y * w + x];
        }
    });
}

impl Work {
    fn at(&self, x: i32, y: i32) -> Rgba {
        self.px[y.clamp(0, self.h as i32 - 1) as usize * self.w + x.clamp(0, self.w as i32 - 1) as usize]
    }
    fn sample(&self, x: f32, y: f32) -> Rgba {
        let (fx, fy) = (x.floor(), y.floor());
        let (tx, ty) = (x - fx, y - fy);
        let (x, y) = (fx as i32, fy as i32);
        let (a, b, c, d) = (
            self.at(x, y),
            self.at(x + 1, y),
            self.at(x, y + 1),
            self.at(x + 1, y + 1),
        );
        std::array::from_fn(|i| (a[i] * (1.0 - tx) + b[i] * tx) * (1.0 - ty) + (c[i] * (1.0 - tx) + d[i] * tx) * ty)
    }
    fn map(&mut self, f: impl Fn(&Work, i32, i32) -> Rgba + Sync) {
        let mut out = vec![[0.0; 4]; self.px.len()];
        let this = &*self;
        out.par_chunks_mut(this.w).enumerate().for_each(|(y, row)| {
            for (x, o) in row.iter_mut().enumerate() {
                *o = f(this, x as i32, y as i32);
            }
        });
        self.px = out;
    }
    /// A copy blurred with `sigma`.
    fn blurred(&self, sigma: f32) -> Vec<Rgba> {
        let mut p = self.px.clone();
        gaussian(&mut p, self.w, self.h, sigma);
        p
    }
    /// The layer's alpha in every channel, moved by `(dx, dy)` and blurred. `invert` takes one minus alpha.
    fn alpha(&self, dx: f32, dy: f32, sigma: f32, invert: bool) -> Vec<f32> {
        let mut px: Vec<Rgba> = (0..self.px.len())
            .into_par_iter()
            .map(|i| {
                let (x, y) = ((i % self.w) as f32 - dx, (i / self.w) as f32 - dy);
                let inside = x >= 0.0 && y >= 0.0 && x < self.w as f32 && y < self.h as f32;
                let a = if inside { self.sample(x, y)[3] } else { 0.0 };
                [if invert { 1.0 - a } else { a }; 4]
            })
            .collect();
        gaussian(&mut px, self.w, self.h, sigma);
        px.into_iter().map(|p| p[0]).collect()
    }
    fn i(&self, x: i32, y: i32) -> usize {
        y as usize * self.w + x as usize
    }
    fn luma(&self, x: i32, y: i32) -> f32 {
        let p = self.at(x, y);
        lum([p[0], p[1], p[2]])
    }
}

/// Repeatable noise in 0..1 from integer coordinates.
fn noise(x: i32, y: i32, k: u32) -> f32 {
    let mut h =
        (x as u32).wrapping_mul(0x9E37_79B1) ^ (y as u32).wrapping_mul(0x85EB_CA77) ^ k.wrapping_mul(0xC2B2_AE3D);
    h = (h ^ (h >> 15)).wrapping_mul(0x2C1B_3C6D);
    h = (h ^ (h >> 12)).wrapping_mul(0x297A_2D39);
    (h ^ (h >> 15)) as f32 / u32::MAX as f32
}

fn premul(c: [f32; 3], a: f32) -> Rgba {
    [c[0] * a, c[1] * a, c[2] * a, a]
}
fn over(top: Rgba, under: Rgba) -> Rgba {
    std::array::from_fn(|i| top[i] + under[i] * (1.0 - top[3]))
}

fn apply(w: &mut Work, e: &Effect) {
    use EffectKind::*;
    let v = &e.params;
    let c0 = e.colors[0];
    let rad = |deg: f32| deg.to_radians();
    match e.kind {
        GaussianBlur => {
            let (wd, h) = (w.w, w.h);
            gaussian(&mut w.px, wd, h, v[0] / 2.0);
        }
        BoxBlur => {
            let (wd, h) = (w.w, w.h);
            box_blur(&mut w.px, wd, h, v[0].round() as i32);
        }
        MotionBlur => {
            let n = v[1].ceil().max(1.0) as i32;
            let (s, c) = rad(v[0]).sin_cos();
            w.map(|w, x, y| {
                let mut a = [0.0; 4];
                for i in 0..=n {
                    let t = (i as f32 / n as f32 - 0.5) * v[1];
                    let q = w.sample(x as f32 + c * t, y as f32 - s * t);
                    (0..4).for_each(|k| a[k] += q[k]);
                }
                a.map(|v| v / (n + 1) as f32)
            });
        }
        ZoomBlur | SpinBlur => w.map(|w, x, y| {
            let d = [x as f32 - w.center[0], y as f32 - w.center[1]];
            let len = d[0].hypot(d[1]);
            let reach = len * v[0] / 100.0 * if e.kind == SpinBlur { 0.8 } else { 0.5 };
            let n = (reach.ceil() as i32).clamp(1, 128);
            let mut a = [0.0; 4];
            for i in 0..=n {
                let t = i as f32 / n as f32 - 0.5;
                let q = if e.kind == ZoomBlur {
                    let k = 1.0 + t * v[0] / 200.0;
                    w.sample(w.center[0] + d[0] * k, w.center[1] + d[1] * k)
                } else {
                    let (s, c) = (t * v[0] / 125.0).sin_cos();
                    w.sample(w.center[0] + d[0] * c - d[1] * s, w.center[1] + d[0] * s + d[1] * c)
                };
                (0..4).for_each(|k| a[k] += q[k]);
            }
            a.map(|v| v / (n + 1) as f32)
        }),
        SurfaceBlur => {
            let r = v[0].round() as i32;
            let (ss, sr) = (2.0 * (v[0] * 0.6).powi(2), 2.0 * (v[1] / 200.0).powi(2));
            w.map(|w, x, y| {
                let c = w.at(x, y);
                let (mut a, mut sum) = ([0.0; 4], 0.0);
                for dy in -r..=r {
                    for dx in -r..=r {
                        let q = w.at(x + dx, y + dy);
                        let d: f32 = (0..4).map(|i| (q[i] - c[i]).powi(2)).sum();
                        let k = (-((dx * dx + dy * dy) as f32) / ss - d / sr).exp();
                        (0..4).for_each(|i| a[i] += q[i] * k);
                        sum += k;
                    }
                }
                a.map(|v| v / sum)
            });
        }
        LensBlur => {
            let r = v[0];
            let ri = r.ceil() as i32;
            // Rows of a disc as running sums keep the cost linear in the radius.
            let (wd, h) = (w.w, w.h);
            let mut sums = vec![[0.0f64; 4]; (wd + 1) * h];
            sums.par_chunks_mut(wd + 1).zip(w.px.par_chunks(wd)).for_each(|(s, p)| {
                for x in 0..wd {
                    s[x + 1] = std::array::from_fn(|i| s[x][i] + p[x][i] as f64);
                }
            });
            w.map(|_, x, y| {
                let (mut a, mut n) = ([0.0f64; 4], 0.0f64);
                for dy in -ri..=ri {
                    let half = (r * r - (dy * dy) as f32).max(0.0).sqrt() as i32;
                    let row = (y + dy).clamp(0, h as i32 - 1) as usize * (wd + 1);
                    let (x0, x1) = ((x - half).max(0) as usize, (x + half + 1).min(wd as i32) as usize);
                    (0..4).for_each(|i| a[i] += sums[row + x1][i] - sums[row + x0][i]);
                    n += (x1 - x0) as f64;
                }
                a.map(|v| (v / n) as f32)
            });
        }
        UnsharpMask => {
            let b = w.blurred(v[1]);
            w.map(|w, x, y| {
                let (p, b) = (w.at(x, y), b[w.i(x, y)]);
                let mut o = p;
                for i in 0..3 {
                    let d = p[i] - b[i];
                    if d.abs() * 100.0 >= v[2] {
                        o[i] = (p[i] + d * v[0] / 100.0).max(0.0);
                    }
                }
                o
            });
        }
        HighPass => {
            let b = w.blurred(v[0] / 2.0);
            w.map(|w, x, y| {
                let (p, b) = (w.at(x, y), b[w.i(x, y)]);
                let mut o = p;
                (0..3).for_each(|i| o[i] = (p[i] - b[i] + 0.5 * p[3]).max(0.0));
                o
            });
        }
        Median => {
            let r = v[0].round() as i32;
            w.map(|w, x, y| {
                let mut ch: [Vec<f32>; 4] = Default::default();
                for dy in -r..=r {
                    for dx in -r..=r {
                        let q = w.at(x + dx, y + dy);
                        (0..4).for_each(|i| ch[i].push(q[i]));
                    }
                }
                ch.map(|mut c| {
                    let m = c.len() / 2;
                    *c.select_nth_unstable_by(m, f32::total_cmp).1
                })
            });
        }
        Bloom => {
            let t = v[0] / 100.0;
            let mut b: Vec<Rgba> =
                w.px.par_iter()
                    .map(|p| {
                        let l = lum([p[0], p[1], p[2]]);
                        let k = ((l - t) / (1.0 - t).max(0.01)).clamp(0.0, 1.0);
                        p.map(|v| v * k)
                    })
                    .collect();
            gaussian(&mut b, w.w, w.h, v[1] / 2.0);
            w.map(|w, x, y| {
                let (p, b) = (w.at(x, y), b[w.i(x, y)].map(|q| q * v[2] / 100.0));
                // Screen the glow in, so highlights approach white instead of clipping.
                std::array::from_fn(|i| p[i] + b[i] * (1.0 - p[i].min(1.0)))
            });
        }
        Vignette => w.map(|w, x, y| {
            let d = (x as f32 - w.center[0]).hypot(y as f32 - w.center[1]) / w.half;
            let start = v[1] / 100.0;
            let t = ((d - start * 0.8) / (1.2 - start * 0.8)).clamp(0.0, 1.0);
            let k = t * t * (3.0 - 2.0 * t) * v[0] / 100.0;
            let p = w.at(x, y);
            let f = |c: f32| if k < 0.0 { c * (1.0 + k) } else { c + (p[3] - c) * k };
            [f(p[0]), f(p[1]), f(p[2]), p[3]]
        }),
        Grain => w.map(|w, x, y| {
            let p = w.at(x, y);
            let g = |ox: i32, oy: i32| noise(ox, oy, 1) + noise(ox, oy, 2) - 1.0;
            let (gx, gy) = ((x + w.seed.0) as f32 / v[1], (y + w.seed.1) as f32 / v[1]);
            let (ix, iy) = (gx.floor(), gy.floor());
            let (tx, ty) = (gx - ix, gy - iy);
            let (ix, iy) = (ix as i32, iy as i32);
            let n = if v[1] <= 1.0 {
                g(ix, iy)
            } else {
                (g(ix, iy) * (1.0 - tx) + g(ix + 1, iy) * tx) * (1.0 - ty)
                    + (g(ix, iy + 1) * (1.0 - tx) + g(ix + 1, iy + 1) * tx) * ty
            };
            // Film shows grain most in the midtones.
            let l = lum([p[0], p[1], p[2]]).clamp(0.0, 1.0);
            let k = n * v[0] / 100.0 * (0.3 + 2.8 * l * (1.0 - l)) * p[3] * 0.6;
            [(p[0] + k).max(0.0), (p[1] + k).max(0.0), (p[2] + k).max(0.0), p[3]]
        }),
        ChromaticAberration => w.map(|w, x, y| {
            let d = [(x as f32 - w.center[0]) / w.half, (y as f32 - w.center[1]) / w.half];
            let (fx, fy) = (x as f32, y as f32);
            let (r, g, b) = (
                w.sample(fx + d[0] * v[0], fy + d[1] * v[0]),
                w.at(x, y),
                w.sample(fx - d[0] * v[0], fy - d[1] * v[0]),
            );
            [r[0], g[1], b[2], g[3].max(r[3]).max(b[3])]
        }),
        LensDistortion => w.map(|w, x, y| {
            let d = [(x as f32 - w.center[0]) / w.half, (y as f32 - w.center[1]) / w.half];
            let k = 1.0 + v[0] / 200.0 * (d[0] * d[0] + d[1] * d[1]);
            w.sample(w.center[0] + d[0] * k * w.half, w.center[1] + d[1] * k * w.half)
        }),
        Pixelate => {
            let s = v[0].round() as usize;
            let (cw, ch) = (w.w.div_ceil(s), w.h.div_ceil(s));
            let cells: Vec<Rgba> = (0..cw * ch)
                .into_par_iter()
                .map(|i| {
                    let (cx, cy) = (i % cw * s, i / cw * s);
                    let (mut a, mut n) = ([0.0; 4], 0.0);
                    for y in cy..(cy + s).min(w.h) {
                        for x in cx..(cx + s).min(w.w) {
                            (0..4).for_each(|k| a[k] += w.px[y * w.w + x][k]);
                            n += 1.0;
                        }
                    }
                    a.map(|v| v / n)
                })
                .collect();
            w.map(|_, x, y| cells[y as usize / s * cw + x as usize / s]);
        }
        EdgeDetect => w.map(|w, x, y| {
            let l = |dx, dy| w.luma(x + dx, y + dy);
            let gx = l(1, -1) + 2.0 * l(1, 0) + l(1, 1) - l(-1, -1) - 2.0 * l(-1, 0) - l(-1, 1);
            let gy = l(-1, 1) + 2.0 * l(0, 1) + l(1, 1) - l(-1, -1) - 2.0 * l(0, -1) - l(1, -1);
            let a = w.at(x, y)[3];
            premul([(gx.hypot(gy) * v[0] / 100.0).min(1.0); 3], a)
        }),
        Emboss => {
            let (s, c) = rad(v[0]).sin_cos();
            w.map(|w, x, y| {
                let (fx, fy) = (x as f32, y as f32);
                let a = w.sample(fx + c * v[1], fy - s * v[1]);
                let b = w.sample(fx - c * v[1], fy + s * v[1]);
                let d = lum([b[0] - a[0], b[1] - a[1], b[2] - a[2]]) * v[2] / 100.0;
                premul([(0.5 + d).clamp(0.0, 1.0); 3], w.at(x, y)[3])
            });
        }
        OilPaint => {
            let r = v[0].round() as i32;
            w.map(|w, x, y| {
                let mut bins = [([0.0f32; 4], 0.0f32); 16];
                for dy in -r..=r {
                    for dx in -r..=r {
                        if dx * dx + dy * dy <= r * r {
                            let q = w.at(x + dx, y + dy);
                            let b = &mut bins[(lum([q[0], q[1], q[2]]).clamp(0.0, 1.0) * 15.0) as usize];
                            (0..4).for_each(|i| b.0[i] += q[i]);
                            b.1 += 1.0;
                        }
                    }
                }
                let best = bins
                    .iter()
                    .max_by(|a, b| a.1.total_cmp(&b.1))
                    .copied()
                    .unwrap_or_default();
                best.0.map(|v| v / best.1.max(1.0))
            });
        }
        Halftone => {
            let (s, c) = rad(v[1]).sin_cos();
            w.map(|w, x, y| {
                let (fx, fy) = (x as f32, y as f32);
                let (u, q) = ((fx * c + fy * s) / v[0], (-fx * s + fy * c) / v[0]);
                let (cu, cq) = (u.floor() + 0.5, q.floor() + 0.5);
                let center = w.sample((cu * c - cq * s) * v[0], (cu * s + cq * c) * v[0]);
                let dark = 1.0 - lum([center[0], center[1], center[2]]).clamp(0.0, 1.0);
                let radius = (dark / std::f32::consts::PI).sqrt() * 1.13;
                let edge = ((radius - (u - cu).hypot(q - cq)) * v[0] + 0.5).clamp(0.0, 1.0);
                premul([1.0 - edge; 3], w.at(x, y)[3])
            });
        }
        Wave => w.map(|w, x, y| {
            let k = std::f32::consts::TAU / v[1];
            let (fx, fy) = ((x + w.seed.0) as f32, (y + w.seed.1) as f32);
            w.sample(x as f32 + (fy * k).sin() * v[0], y as f32 + (fx * k).cos() * v[0])
        }),
        DropShadow | OuterGlow => {
            let (dx, dy, size, op) = if e.kind == DropShadow {
                let (s, c) = rad(v[0]).sin_cos();
                (-c * v[1], s * v[1], v[2], v[3])
            } else {
                (0.0, 0.0, v[0], v[1])
            };
            let a = w.alpha(dx, dy, size / 2.0, false);
            w.map(|w, x, y| over(w.at(x, y), premul(c0, a[w.i(x, y)] * op / 100.0)));
        }
        InnerShadow | InnerGlow => {
            let (dx, dy, size, op) = if e.kind == InnerShadow {
                let (s, c) = rad(v[0]).sin_cos();
                (-c * v[1], s * v[1], v[2], v[3])
            } else {
                (0.0, 0.0, v[0], v[1])
            };
            let a = w.alpha(dx, dy, size / 2.0, true);
            w.map(|w, x, y| {
                let p = w.at(x, y);
                let k = a[w.i(x, y)] * op / 100.0;
                let mut o = p;
                (0..3).for_each(|i| o[i] = p[i] * (1.0 - k) + c0[i] * p[3] * k);
                o
            });
        }
        Stroke => {
            let d = distance_to(&w.px.iter().map(|p| p[3]).collect::<Vec<_>>(), w.w, w.h, true);
            w.map(|w, x, y| {
                let k = (v[0] + 0.5 - d[w.i(x, y)]).clamp(0.0, 1.0) * v[1] / 100.0;
                over(w.at(x, y), premul(c0, k))
            });
        }
        Bevel => {
            let a = w.alpha(0.0, 0.0, v[1] / 2.0, false);
            let (s, c) = rad(v[0]).sin_cos();
            let (wd, h) = (w.w as i32, w.h as i32);
            let at = |x: i32, y: i32| a[(y.clamp(0, h - 1) * wd + x.clamp(0, wd - 1)) as usize];
            w.map(|w, x, y| {
                let g = [at(x + 1, y) - at(x - 1, y), at(x, y + 1) - at(x, y - 1)];
                let k = ((-g[0] * c + g[1] * s) * v[1] * v[2] / 100.0).clamp(-1.0, 1.0);
                let p = w.at(x, y);
                let f = |c: f32| if k > 0.0 { c + (p[3] - c) * k } else { c * (1.0 + k) };
                [f(p[0]), f(p[1]), f(p[2]), p[3]]
            });
        }
        ColorOverlay | GradientOverlay => {
            let solid = e.kind == ColorOverlay;
            let op = v[if solid { 0 } else { 1 }] / 100.0;
            let (s, c) = rad(if solid { 0.0 } else { v[0] }).sin_cos();
            let extent = (w.w as f32 * c).abs() + (w.h as f32 * s).abs();
            w.map(|w, x, y| {
                let p = w.at(x, y);
                let q = [x as f32 - w.w as f32 / 2.0, y as f32 - w.h as f32 / 2.0];
                let t = if solid {
                    0.0
                } else {
                    ((q[0] * c - q[1] * s) / extent + 0.5).clamp(0.0, 1.0)
                };
                let mut o = p;
                for i in 0..3 {
                    let g = c0[i] + (e.colors[1][i] - c0[i]) * t;
                    o[i] = p[i] * (1.0 - op) + g * p[3] * op;
                }
                o
            });
        }
    }
}

/// Distance in pixels to the nearest value of at least one half (`inside`) or below it, by Felzenszwalb's exact transform.
pub fn distance_to(v: &[f32], w: usize, h: usize, inside: bool) -> Vec<f32> {
    const FAR: f32 = 1e12;
    let mut f: Vec<Rgba> = v
        .iter()
        .map(|p| [if (*p >= 0.5) == inside { 0.0 } else { FAR }; 4])
        .collect();
    for (n, h) in [(w, h), (h, w)] {
        rows_transposed(&mut f, n, h, |src, out| {
            let g = |q: usize| src[q][0] as f64;
            let (mut v, mut z) = (vec![0usize; n], vec![0.0f64; n + 1]);
            let mut k = 0usize;
            (z[0], z[1]) = (f64::NEG_INFINITY, f64::INFINITY);
            for q in 1..n {
                loop {
                    let r = v[k];
                    let s = ((g(q) + (q * q) as f64) - (g(r) + (r * r) as f64)) / (2.0 * (q as f64 - r as f64));
                    if s <= z[k] && k > 0 {
                        k -= 1;
                        continue;
                    }
                    k += 1;
                    (v[k], z[k], z[k + 1]) = (q, s, f64::INFINITY);
                    break;
                }
            }
            let mut k = 0;
            for (q, o) in out.iter_mut().enumerate() {
                while z[k + 1] < q as f64 {
                    k += 1;
                }
                let d = q as f64 - v[k] as f64;
                *o = [(d * d + g(v[k])) as f32; 4];
            }
        });
    }
    f.into_iter().map(|p| p[0].sqrt()).collect()
}

/// Identifies the inputs a cached result was made from. `None` when the layer needs no effects pass.
pub fn key(l: &Layer, canvas: Rect) -> Option<u64> {
    let src = l.source_tiles()?;
    if !l.effects.iter().any(|e| e.enabled) {
        return None;
    }
    let mut h = DefaultHasher::new();
    for e in l.effects.iter().filter(|e| e.enabled) {
        e.kind.hash(&mut h);
        e.params
            .iter()
            .chain(e.colors.iter().flatten())
            .for_each(|v| v.to_bits().hash(&mut h));
    }
    src.tiles.iter().for_each(|(c, t)| (c, t.id).hash(&mut h));
    let c = canvas.offset(-l.offset.0, -l.offset.1);
    (c.x0, c.y0, c.x1, c.y1).hash(&mut h);
    Some(h.finish())
}

/// Apply a layer's enabled effects. `canvas` is in the layer's coordinates.
pub fn render(src: &TileMap, effects: &[Effect], canvas: Rect, depth: Depth) -> TileMap {
    let effects: Vec<Effect> = effects
        .iter()
        .filter(|e| e.enabled)
        .cloned()
        .map(|mut e| {
            e.validate();
            e
        })
        .collect();
    let b = src.bounds();
    if b.is_empty() {
        return TileMap::default();
    }
    let reach: i32 = effects.iter().map(Effect::reach).sum();
    // A photograph filling the canvas keeps opaque edges when blurred: pad only the sides that end inside it.
    let area = Rect::new(
        if b.x0 <= canvas.x0 { b.x0 } else { b.x0 - reach },
        if b.y0 <= canvas.y0 { b.y0 } else { b.y0 - reach },
        if b.x1 >= canvas.x1 { b.x1 } else { b.x1 + reach },
        if b.y1 >= canvas.y1 { b.y1 } else { b.y1 + reach },
    );
    let r = src.to_raster(area);
    let mut w = Work {
        w: r.width as usize,
        h: r.height as usize,
        px: r.data.into_iter().map(|p| premul([p[0], p[1], p[2]], p[3])).collect(),
        center: [
            (canvas.x0 + canvas.x1) as f32 / 2.0 - area.x0 as f32,
            (canvas.y0 + canvas.y1) as f32 / 2.0 - area.y0 as f32,
        ],
        half: (canvas.width() as f32).hypot(canvas.height() as f32) / 2.0,
        seed: (area.x0, area.y0),
    };
    for e in &effects {
        apply(&mut w, e);
    }
    TileMap::generate(depth, area, |x, y| unpremultiply(w.px[w.i(x - area.x0, y - area.y0)]))
}

/// Bring every layer's cached effects up to date. Slow; call it off the UI thread.
pub fn refresh(doc: &mut Document) {
    let (canvas, depth) = (doc.canvas(), doc.depth);
    let stale: Vec<_> = doc
        .walk()
        .iter()
        .filter_map(|(_, l)| (l.fx.as_ref().map(|f| f.0) != key(l, canvas)).then_some(l.id))
        .collect();
    for id in stale {
        if let Some(l) = doc.layer_mut(id) {
            l.fx = key(l, canvas).zip(
                l.source_tiles()
                    .map(|s| render(s, &l.effects, canvas.offset(-l.offset.0, -l.offset.1), depth)),
            );
        }
    }
}

/// Standalone filter for a whole image (batch tools, retouching).
pub fn filter_raster(r: &Raster, e: &Effect) -> Raster {
    let full = Rect::new(0, 0, r.width as i32, r.height as i32);
    render(
        &TileMap::from_raster(Depth::F32, r),
        std::slice::from_ref(e),
        full,
        Depth::F32,
    )
    .to_raster(full)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::LayerKind;

    fn ramp(w: u32, h: u32) -> Raster {
        let mut r = Raster::new(w, h);
        for (i, p) in r.data.iter_mut().enumerate() {
            let (x, y) = (i as u32 % w, i as u32 / w);
            *p = [
                x as f32 / w as f32,
                y as f32 / h as f32,
                ((x / 8 + y / 8) % 2) as f32,
                1.0,
            ];
        }
        // A speck, which a median must remove (it rightly leaves ramps and checks alone).
        r.data[30 * w as usize + 30] = [1.0, 0.0, 1.0, 1.0];
        r
    }

    #[test]
    fn every_effect_runs_and_changes_the_picture() {
        let r = ramp(96, 64);
        for &k in EffectKind::FILTERS.iter().chain(EffectKind::STYLES) {
            let out = filter_raster(&r, &Effect::new(k));
            assert_eq!((out.width, out.height), (96, 64));
            assert!(out.data.iter().flatten().all(|v| v.is_finite()), "{k:?}");
            // These only show at the outline, which an opaque picture filling the canvas does not have.
            use EffectKind::*;
            let outline = matches!(k, DropShadow | OuterGlow | InnerGlow | Stroke | Bevel);
            assert_eq!(out != r, !outline, "{k:?}");
        }
    }

    #[test]
    fn blurs_keep_flat_areas_and_total_light() {
        for sigma in [1.0, 2.9, 3.1, 12.0] {
            let mut px = vec![[0.0f32; 4]; 129 * 129];
            px[64 * 129 + 64] = [1.0; 4];
            gaussian(&mut px, 129, 129, sigma);
            let sum: f32 = px.iter().map(|p| p[0]).sum();
            assert!((sum - 1.0).abs() < 1e-3, "sigma {sigma}: {sum}");
            // Variance along x is sigma².
            let var: f32 = px
                .iter()
                .enumerate()
                .map(|(i, p)| p[0] * ((i % 129) as f32 - 64.0).powi(2))
                .sum();
            assert!(
                (var.sqrt() - sigma).abs() < 0.12 * sigma,
                "sigma {sigma}: {}",
                var.sqrt()
            );
            let mut flat = vec![[0.3f32; 4]; 40 * 30];
            gaussian(&mut flat, 40, 30, sigma);
            assert!(flat.iter().all(|p| (p[0] - 0.3).abs() < 1e-5));
        }
    }

    #[test]
    fn styles_reach_outside_and_source_is_untouched() {
        let mut d = Document::new(200, 200, Depth::U8);
        let tiles = TileMap::generate(Depth::U8, Rect::new(80, 80, 120, 120), |_, _| [1.0, 1.0, 1.0, 1.0]);
        let mut l = Layer::new("box", LayerKind::Raster(tiles.clone()));
        l.effects.push(Effect::new(EffectKind::Stroke));
        let id = d.push(l);
        refresh(&mut d);
        let l = d.layer(id).unwrap();
        assert_eq!(l.source_tiles().unwrap().bounds(), Rect::new(80, 80, 120, 120));
        let out = l.tiles().unwrap();
        assert_eq!(out.get(78, 100), [0.0, 0.0, 0.0, 1.0]);
        assert_eq!(out.get(76, 100)[3], 0.0);
        assert_eq!(out.get(100, 100), [1.0; 4]);
        // Cache is reused until something changes.
        let before = d.layer(id).unwrap().fx.as_ref().unwrap().0;
        refresh(&mut d);
        assert_eq!(d.layer(id).unwrap().fx.as_ref().unwrap().0, before);
        d.layer_mut(id).unwrap().effects.clear();
        refresh(&mut d);
        assert!(d.layer(id).unwrap().fx.is_none());
    }

    #[test]
    fn blurring_a_full_canvas_photo_keeps_opaque_edges() {
        let out = filter_raster(&ramp(64, 64), &Effect::new(EffectKind::GaussianBlur));
        assert!(out.data.iter().all(|p| (p[3] - 1.0).abs() < 1e-4));
    }
}
