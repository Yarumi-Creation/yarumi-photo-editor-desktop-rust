//! Per-pixel colour adjustments. [`Adjustment::prepare`] turns the typed settings into the numbers both the CPU and
//! the WGSL compositor evaluate, so the two can be compared in tests.

use crate::blend::lum;
use crate::{BlendMode, blend};
use serde::{Deserialize, Serialize};

/// One slider: name, range and default.
#[derive(Debug, Clone, Copy)]
pub struct Param {
    pub name: &'static str,
    pub min: f32,
    pub max: f32,
    pub default: f32,
}
/// A literal, so slices of these can be `'static`.
macro_rules! p {
    ($name:literal, $min:expr, $max:expr, $default:expr) => {
        Param {
            name: $name,
            min: $min,
            max: $max,
            default: $default,
        }
    };
}
pub(crate) use p;

/// The numeric value is shared with the WGSL compositor.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[repr(u32)]
pub enum AdjustKind {
    BrightnessContrast = 1,
    Levels = 2,
    Curves = 3,
    Exposure = 4,
    HueSaturation = 5,
    Vibrance = 6,
    ColorBalance = 7,
    BlackWhite = 8,
    ChannelMixer = 9,
    Invert = 10,
    Posterize = 11,
    Threshold = 12,
    GradientMap = 13,
    PhotoFilter = 14,
    /// A 3D lookup table loaded from a `.cube` file.
    Lut = 15,
}

impl AdjustKind {
    pub const ALL: &[AdjustKind] = {
        use AdjustKind::*;
        &[
            BrightnessContrast,
            Levels,
            Curves,
            Exposure,
            HueSaturation,
            Vibrance,
            ColorBalance,
            BlackWhite,
            ChannelMixer,
            Invert,
            Posterize,
            Threshold,
            GradientMap,
            PhotoFilter,
            Lut,
        ]
    };
    pub fn label(self) -> &'static str {
        use AdjustKind::*;
        match self {
            BrightnessContrast => "Brightness / contrast",
            Levels => "Levels",
            Curves => "Curves",
            Exposure => "Exposure",
            HueSaturation => "Hue / saturation",
            Vibrance => "Vibrance",
            ColorBalance => "Color balance",
            BlackWhite => "Black and white",
            ChannelMixer => "Channel mixer",
            Invert => "Invert",
            Posterize => "Posterize",
            Threshold => "Threshold",
            GradientMap => "Gradient map",
            PhotoFilter => "Photo filter",
            Lut => "Color lookup",
        }
    }
    pub fn params(self) -> &'static [Param] {
        use AdjustKind::*;
        match self {
            BrightnessContrast => &[p!("Brightness", -100.0, 100.0, 0.0), p!("Contrast", -100.0, 100.0, 0.0)],
            Levels => &[
                p!("Input black", 0.0, 254.0, 0.0),
                p!("Input white", 1.0, 255.0, 255.0),
                p!("Gamma", 0.1, 5.0, 1.0),
                p!("Output black", 0.0, 255.0, 0.0),
                p!("Output white", 0.0, 255.0, 255.0),
            ],
            Curves => &[],
            Exposure => &[
                p!("Exposure", -5.0, 5.0, 0.0),
                p!("Offset", -0.5, 0.5, 0.0),
                p!("Gamma", 0.1, 5.0, 1.0),
            ],
            HueSaturation => &[
                p!("Hue", -180.0, 180.0, 0.0),
                p!("Saturation", -100.0, 100.0, 0.0),
                p!("Lightness", -100.0, 100.0, 0.0),
            ],
            Vibrance => &[p!("Vibrance", -100.0, 100.0, 0.0), p!("Saturation", -100.0, 100.0, 0.0)],
            ColorBalance => &[
                p!("Shadows: cyan / red", -100.0, 100.0, 0.0),
                p!("Shadows: magenta / green", -100.0, 100.0, 0.0),
                p!("Shadows: yellow / blue", -100.0, 100.0, 0.0),
                p!("Midtones: cyan / red", -100.0, 100.0, 0.0),
                p!("Midtones: magenta / green", -100.0, 100.0, 0.0),
                p!("Midtones: yellow / blue", -100.0, 100.0, 0.0),
                p!("Highlights: cyan / red", -100.0, 100.0, 0.0),
                p!("Highlights: magenta / green", -100.0, 100.0, 0.0),
                p!("Highlights: yellow / blue", -100.0, 100.0, 0.0),
            ],
            BlackWhite => &[
                p!("Red", -200.0, 300.0, 30.0),
                p!("Green", -200.0, 300.0, 59.0),
                p!("Blue", -200.0, 300.0, 11.0),
                p!("Sepia tint", 0.0, 100.0, 0.0),
            ],
            ChannelMixer => &[
                p!("Red from red", -200.0, 200.0, 100.0),
                p!("Red from green", -200.0, 200.0, 0.0),
                p!("Red from blue", -200.0, 200.0, 0.0),
                p!("Green from red", -200.0, 200.0, 0.0),
                p!("Green from green", -200.0, 200.0, 100.0),
                p!("Green from blue", -200.0, 200.0, 0.0),
                p!("Blue from red", -200.0, 200.0, 0.0),
                p!("Blue from green", -200.0, 200.0, 0.0),
                p!("Blue from blue", -200.0, 200.0, 100.0),
            ],
            Invert => &[],
            Posterize => &[p!("Levels", 2.0, 64.0, 4.0)],
            Threshold => &[p!("Threshold", 0.0, 255.0, 128.0)],
            GradientMap => &[
                p!("Shadow red", 0.0, 255.0, 20.0),
                p!("Shadow green", 0.0, 255.0, 0.0),
                p!("Shadow blue", 0.0, 255.0, 60.0),
                p!("Highlight red", 0.0, 255.0, 255.0),
                p!("Highlight green", 0.0, 255.0, 230.0),
                p!("Highlight blue", 0.0, 255.0, 200.0),
            ],
            PhotoFilter => &[
                p!("Red", 0.0, 255.0, 236.0),
                p!("Green", 0.0, 255.0, 138.0),
                p!("Blue", 0.0, 255.0, 0.0),
                p!("Density", 0.0, 100.0, 25.0),
            ],
            Lut => &[p!("Strength", 0.0, 100.0, 100.0)],
        }
    }
}

/// A 3D lookup table; `data` is red-fastest, `size`³ entries.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Cube {
    pub name: String,
    pub size: u32,
    pub data: Vec<[f32; 3]>,
}

impl Cube {
    /// Parse an Adobe/Resolve `.cube` 3D table.
    pub fn parse(name: &str, text: &str) -> Result<Self, String> {
        let (mut size, mut data) = (0u32, Vec::new());
        for line in text
            .lines()
            .map(str::trim)
            .filter(|l| !l.is_empty() && !l.starts_with('#'))
        {
            let mut w = line.split_whitespace();
            let first = w.next().unwrap_or_default();
            match first {
                "LUT_3D_SIZE" => {
                    size = w.next().and_then(|v| v.parse().ok()).ok_or("bad LUT_3D_SIZE")?;
                    if !(2..=129).contains(&size) {
                        return Err(format!("unsupported table size {size}"));
                    }
                }
                "LUT_1D_SIZE" => return Err("1D tables are not supported; use a 3D .cube".into()),
                "DOMAIN_MIN" | "DOMAIN_MAX" => {
                    let want = if first == "DOMAIN_MIN" { 0.0 } else { 1.0 };
                    if w.any(|v| v.parse::<f32>().ok() != Some(want)) {
                        return Err("only the 0..1 domain is supported".into());
                    }
                }
                _ if first.starts_with(|c: char| c.is_ascii_digit() || c == '-' || c == '.') => {
                    let v: Vec<f32> = line.split_whitespace().filter_map(|v| v.parse().ok()).collect();
                    data.push(<[f32; 3]>::try_from(v).map_err(|_| "a table row needs three numbers")?);
                    if data.len() > 129usize.pow(3) {
                        return Err("too many rows".into());
                    }
                }
                _ => {} // TITLE and vendor keywords
            }
        }
        if size == 0 || data.len() != (size as usize).pow(3) || data.iter().flatten().any(|v| !v.is_finite()) {
            return Err(format!(
                "expected {} finite rows, found {}",
                (size as usize).pow(3),
                data.len()
            ));
        }
        Ok(Self {
            name: name.into(),
            size,
            data,
        })
    }
}

/// Curve control points per channel: master, red, green, blue. Points are `(input, output)` in 0..1, sorted by input.
pub type CurvePoints = Vec<[f32; 2]>;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Adjustment {
    pub kind: AdjustKind,
    pub params: Vec<f32>,
    #[serde(default)]
    pub curves: [CurvePoints; 4],
    #[serde(default)]
    pub cube: Option<std::sync::Arc<Cube>>,
}

/// Entries in the per-channel tables.
pub const TABLE: usize = 1024;

/// What the pixel loops evaluate.
#[derive(Debug, Clone)]
pub struct Prepared {
    pub kind: AdjustKind,
    pub v: [f32; 16],
    /// `TABLE` rows for curve-like kinds, or the cube's rows for `Lut`.
    pub table: Vec<[f32; 4]>,
}

/// Monotone cubic interpolation (Fritsch–Carlson) through sorted points; flat beyond the ends.
pub fn curve_eval(pts: &[[f32; 2]], x: f32) -> f32 {
    match pts {
        [] => x,
        [only] => only[1],
        _ => {
            let last = pts.len() - 1;
            if x <= pts[0][0] {
                return pts[0][1];
            }
            if x >= pts[last][0] {
                return pts[last][1];
            }
            let i = pts.iter().rposition(|p| p[0] <= x).unwrap_or(0).min(last - 1);
            let slope = |i: usize| (pts[i + 1][1] - pts[i][1]) / (pts[i + 1][0] - pts[i][0]).max(1e-6);
            let tangent = |k: usize| {
                if k == 0 {
                    slope(0)
                } else if k == last {
                    slope(last - 1)
                } else {
                    let (a, b) = (slope(k - 1), slope(k));
                    if a * b <= 0.0 { 0.0 } else { 2.0 * a * b / (a + b) }
                }
            };
            let h = (pts[i + 1][0] - pts[i][0]).max(1e-6);
            let t = (x - pts[i][0]) / h;
            let (t2, t3) = (t * t, t * t * t);
            (2.0 * t3 - 3.0 * t2 + 1.0) * pts[i][1]
                + (t3 - 2.0 * t2 + t) * h * tangent(i)
                + (3.0 * t2 - 2.0 * t3) * pts[i + 1][1]
                + (t3 - t2) * h * tangent(i + 1)
        }
    }
}

impl Adjustment {
    pub fn new(kind: AdjustKind) -> Self {
        let line = vec![[0.0, 0.0], [1.0, 1.0]];
        Self {
            kind,
            params: kind.params().iter().map(|p| p.default).collect(),
            curves: if kind == AdjustKind::Curves {
                [line.clone(), line.clone(), line.clone(), line]
            } else {
                Default::default()
            },
            cube: None,
        }
    }
    /// Force every value into its documented range (files are not trusted).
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
        for c in &mut self.curves {
            c.retain(|p| p[0].is_finite() && p[1].is_finite());
            c.iter_mut().for_each(|p| *p = p.map(|v| v.clamp(0.0, 1.0)));
            c.sort_by(|a, b| a[0].total_cmp(&b[0]));
            c.dedup_by(|a, b| a[0] == b[0]);
            c.truncate(64);
        }
        if self
            .cube
            .as_ref()
            .is_some_and(|c| !(2..=129).contains(&c.size) || c.data.len() != (c.size as usize).pow(3))
        {
            self.cube = None;
        }
    }

    pub fn prepare(&self) -> Prepared {
        use AdjustKind::*;
        let mut a = self.clone();
        a.validate();
        let mut v = [0.0; 16];
        v[..a.params.len()].copy_from_slice(&a.params);
        let table_of = |f: &dyn Fn(usize, f32) -> f32| {
            (0..TABLE)
                .map(|i| {
                    let x = i as f32 / (TABLE - 1) as f32;
                    [f(0, x), f(1, x), f(2, x), 1.0]
                })
                .collect::<Vec<_>>()
        };
        let q = a.params.clone();
        let table = match self.kind {
            BrightnessContrast => {
                let b = q[0] / 200.0;
                let c = q[1] / 100.0;
                let slope = if c >= 0.0 { 1.0 / (1.0 - c * 0.99) } else { 1.0 + c };
                table_of(&|_, x| ((x + b - 0.5) * slope + 0.5).clamp(0.0, 1.0))
            }
            Levels => {
                let (ib, iw) = (q[0] / 255.0, q[1] / 255.0);
                let (ob, ow) = (q[3] / 255.0, q[4] / 255.0);
                table_of(&|_, x| {
                    let t = ((x - ib) / (iw - ib).max(1.0 / 255.0)).clamp(0.0, 1.0);
                    ob + (ow - ob) * t.powf(1.0 / q[2])
                })
            }
            Curves => table_of(&|ch, x| {
                curve_eval(&a.curves[0], curve_eval(&a.curves[ch + 1], x).clamp(0.0, 1.0)).clamp(0.0, 1.0)
            }),
            Lut => match &a.cube {
                Some(c) => {
                    v[1] = c.size as f32;
                    c.data.iter().map(|d| [d[0], d[1], d[2], 1.0]).collect()
                }
                None => Vec::new(),
            },
            _ => Vec::new(),
        };
        match self.kind {
            Exposure => (v[0], v[2]) = (q[0].exp2(), 1.0 / q[2]),
            HueSaturation => (v[0], v[1], v[2]) = (q[0] / 360.0, q[1] / 100.0, q[2] / 100.0),
            Threshold => v[0] = q[0] / 255.0,
            Posterize => v[0] = q[0].round(),
            GradientMap => v.iter_mut().for_each(|x| *x /= 255.0),
            PhotoFilter => {
                v[..3].iter_mut().for_each(|x| *x /= 255.0);
                v[3] = q[3] / 100.0;
            }
            Vibrance | ColorBalance | BlackWhite | ChannelMixer | Lut => {
                let size = v[1];
                v.iter_mut().for_each(|x| *x /= 100.0);
                if self.kind == Lut {
                    v[1] = size;
                }
            }
            _ => {}
        }
        Prepared {
            kind: self.kind,
            v,
            table,
        }
    }
}

fn mix(a: f32, b: f32, t: f32) -> f32 {
    a + (b - a) * t
}
fn mix3(a: [f32; 3], b: [f32; 3], t: f32) -> [f32; 3] {
    [mix(a[0], b[0], t), mix(a[1], b[1], t), mix(a[2], b[2], t)]
}

pub fn rgb_to_hsl(c: [f32; 3]) -> [f32; 3] {
    let (mx, mn) = (c[0].max(c[1]).max(c[2]), c[0].min(c[1]).min(c[2]));
    let (l, d) = ((mx + mn) / 2.0, mx - mn);
    if d <= 1e-7 {
        return [0.0, 0.0, l];
    }
    let s = d / (1.0 - (2.0 * l - 1.0).abs()).max(1e-6);
    let h = if mx == c[0] {
        (c[1] - c[2]) / d
    } else if mx == c[1] {
        (c[2] - c[0]) / d + 2.0
    } else {
        (c[0] - c[1]) / d + 4.0
    };
    [(h / 6.0).rem_euclid(1.0), s, l]
}
pub fn hsl_to_rgb(c: [f32; 3]) -> [f32; 3] {
    let a = c[1] * c[2].min(1.0 - c[2]);
    let f = |n: f32| {
        let k = (n + c[0] * 12.0).rem_euclid(12.0);
        c[2] - a * (k - 3.0).min(9.0 - k).clamp(-1.0, 1.0)
    };
    [f(0.0), f(8.0), f(4.0)]
}

impl Prepared {
    fn curve(&self, ch: usize, x: f32) -> f32 {
        let last = TABLE - 1;
        // Above the table (HDR), continue with the slope of the last segment instead of clipping.
        if x > 1.0 {
            let (a, b) = (self.table[last - 1][ch], self.table[last][ch]);
            return b + (x - 1.0) * (b - a) * last as f32;
        }
        let f = x.max(0.0) * last as f32;
        let i = (f as usize).min(last - 1);
        mix(self.table[i][ch], self.table[i + 1][ch], f - i as f32)
    }
    fn cube(&self, c: [f32; 3]) -> [f32; 3] {
        let n = self.v[1] as usize;
        let mut idx = [0usize; 3];
        let mut fr = [0.0; 3];
        for i in 0..3 {
            let f = c[i].clamp(0.0, 1.0) * (n - 1) as f32;
            idx[i] = (f as usize).min(n - 2);
            fr[i] = f - idx[i] as f32;
        }
        let at = |r: usize, g: usize, b: usize| {
            let t = self.table[(idx[0] + r) + n * ((idx[1] + g) + n * (idx[2] + b))];
            [t[0], t[1], t[2]]
        };
        let plane = |b| {
            mix3(
                mix3(at(0, 0, b), at(1, 0, b), fr[0]),
                mix3(at(0, 1, b), at(1, 1, b), fr[0]),
                fr[1],
            )
        };
        mix3(plane(0), plane(1), fr[2])
    }

    /// Evaluate on a straight colour in the document's encoding.
    pub fn apply(&self, c: [f32; 3], hdr: bool) -> [f32; 3] {
        use AdjustKind::*;
        let v = &self.v;
        let out = match self.kind {
            BrightnessContrast | Levels | Curves => [self.curve(0, c[0]), self.curve(1, c[1]), self.curve(2, c[2])],
            Exposure => c.map(|x| (x * v[0] + v[1]).max(0.0).powf(v[2])),
            HueSaturation => {
                let mut h = rgb_to_hsl(c);
                h[0] = (h[0] + v[0]).rem_euclid(1.0);
                h[1] = (h[1]
                    * if v[1] > 0.0 {
                        1.0 / (1.0 - v[1] * 0.99)
                    } else {
                        1.0 + v[1]
                    })
                .min(1.0);
                let rgb = hsl_to_rgb(h);
                mix3(rgb, [if v[2] > 0.0 { 1.0 } else { 0.0 }; 3], v[2].abs())
            }
            Vibrance => {
                let l = lum(c);
                let s = c[0].max(c[1]).max(c[2]) - c[0].min(c[1]).min(c[2]);
                let k = (1.0 + v[0] * (1.0 - s.min(1.0))) * (1.0 + v[1]);
                c.map(|x| l + (x - l) * k)
            }
            ColorBalance => {
                let l = lum(c).clamp(0.0, 1.0);
                let (sh, hi) = ((1.0 - l) * (1.0 - l), l * l);
                let mid = 1.0 - sh - hi;
                std::array::from_fn(|i| c[i] + 0.5 * (v[i] * sh + v[3 + i] * mid + v[6 + i] * hi))
            }
            BlackWhite => {
                let g = c[0] * v[0] + c[1] * v[1] + c[2] * v[2];
                mix3([g; 3], [g * 1.08, g * 0.93, g * 0.72], v[3])
            }
            ChannelMixer => std::array::from_fn(|i| c[0] * v[3 * i] + c[1] * v[3 * i + 1] + c[2] * v[3 * i + 2]),
            Invert => c.map(|x| 1.0 - x),
            Posterize => c.map(|x| (x.clamp(0.0, 0.999_99) * v[0]).floor() / (v[0] - 1.0)),
            Threshold => [if lum(c) >= v[0] { 1.0 } else { 0.0 }; 3],
            GradientMap => mix3([v[0], v[1], v[2]], [v[3], v[4], v[5]], lum(c).clamp(0.0, 1.0)),
            PhotoFilter => {
                let tinted = [c[0] * v[0], c[1] * v[1], c[2] * v[2]];
                blend::blend(BlendMode::Luminosity, mix3(c, tinted, v[3]), c, hdr)
            }
            Lut if self.table.is_empty() => c,
            Lut => mix3(c, self.cube(c), v[0]),
        };
        if hdr {
            out.map(|x| x.max(0.0))
        } else {
            out.map(|x| x.clamp(0.0, 1.0))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn defaults_change_nothing() {
        use AdjustKind::*;
        for k in [
            BrightnessContrast,
            Levels,
            Curves,
            Exposure,
            HueSaturation,
            Vibrance,
            ColorBalance,
            ChannelMixer,
            Lut,
        ] {
            let p = Adjustment::new(k).prepare();
            for c in [[0.0, 0.5, 1.0], [0.13, 0.9, 0.4], [0.7, 0.7, 0.7]] {
                let o = p.apply(c, false);
                assert!(
                    o.iter().zip(c).all(|(a, b)| (a - b).abs() < 2e-3),
                    "{k:?} {c:?} -> {o:?}"
                );
            }
        }
    }

    #[test]
    fn known_results() {
        let at = |k, params: &[f32], c| {
            let mut a = Adjustment::new(k);
            a.params = params.to_vec();
            a.prepare().apply(c, false)
        };
        let near = |a: [f32; 3], b: [f32; 3]| a.iter().zip(b).all(|(a, b)| (a - b).abs() < 2e-3);
        assert!(near(
            at(AdjustKind::Exposure, &[1.0, 0.0, 1.0], [0.2, 0.3, 0.6]),
            [0.4, 0.6, 1.0]
        ));
        assert!(near(
            at(AdjustKind::HueSaturation, &[120.0, 0.0, 0.0], [1.0, 0.0, 0.0]),
            [0.0, 1.0, 0.0]
        ));
        assert!(near(
            at(AdjustKind::HueSaturation, &[0.0, -100.0, 0.0], [1.0, 0.0, 0.0]),
            [0.5; 3]
        ));
        assert!(near(at(AdjustKind::Threshold, &[128.0], [0.6, 0.6, 0.6]), [1.0; 3]));
        assert!(near(
            at(AdjustKind::Posterize, &[2.0], [0.4, 0.6, 1.0]),
            [0.0, 1.0, 1.0]
        ));
        assert!(near(
            at(AdjustKind::Levels, &[51.0, 204.0, 1.0, 0.0, 255.0], [0.2, 0.5, 0.8]),
            [0.0, 0.5, 1.0]
        ));
    }

    #[test]
    fn curves_pass_through_points_and_stay_monotone() {
        let pts = [[0.0, 0.0], [0.25, 0.1], [0.75, 0.9], [1.0, 1.0]];
        for q in pts {
            assert!((curve_eval(&pts, q[0]) - q[1]).abs() < 1e-5);
        }
        let mut last = -1.0;
        for i in 0..=1000 {
            let y = curve_eval(&pts, i as f32 / 1000.0);
            assert!(y >= last - 1e-6);
            last = y;
        }
    }

    #[test]
    fn cube_files() {
        let mut t = String::from("TITLE \"swap\"\nLUT_3D_SIZE 2\n");
        for i in 0..8 {
            // Output swaps red and blue.
            t += &format!("{} {} {}\n", i >> 2 & 1, i >> 1 & 1, i & 1);
        }
        let mut a = Adjustment::new(AdjustKind::Lut);
        a.cube = Some(std::sync::Arc::new(Cube::parse("swap", &t).unwrap()));
        let o = a.prepare().apply([0.1, 0.5, 0.9], false);
        assert!(
            o.iter().zip([0.9, 0.5, 0.1]).all(|(a, b)| (a - b).abs() < 1e-5),
            "{o:?}"
        );
        assert!(Cube::parse("x", "LUT_3D_SIZE 2\n0 0 0\n").is_err());
        assert!(Cube::parse("x", "LUT_3D_SIZE 100000\n").is_err());
    }

    #[test]
    fn hostile_settings_are_forced_into_range() {
        let mut a = Adjustment::new(AdjustKind::Levels);
        a.params = vec![f32::NAN, 1e30];
        a.curves[0] = vec![[0.9, 5.0], [f32::NAN, 0.0], [0.1, -1.0]];
        a.validate();
        assert_eq!(a.params, [0.0, 255.0, 1.0, 0.0, 255.0]);
        assert_eq!(a.curves[0], [[0.1, 0.0], [0.9, 1.0]]);
    }
}
