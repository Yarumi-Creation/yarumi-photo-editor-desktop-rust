//! What a brush is: its tip, its grain, how pen and hand drive it, and how its paint behaves.

use crate::BlendMode;
use serde::{Deserialize, Deserializer, Serialize, Serializer};
use std::sync::{Arc, OnceLock};

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Brush {
    /// Diameter in pixels.
    pub size: f32,
    pub hardness: f32,
    pub opacity: f32,
    /// How much of the opacity one dab lays down.
    pub flow: f32,
    /// Distance between dabs as a fraction of the size.
    pub spacing: f32,
    /// 0 follows the pointer exactly, 1 trails far behind it.
    pub smoothing: f32,
    pub steady: Steady,
    /// Sharp turns are kept while smoothing.
    pub corners: bool,
    /// Height divided by width of the tip.
    pub roundness: f32,
    pub angle: f32,
    pub scatter: f32,
    pub size_jitter: f32,
    pub angle_jitter: f32,
    pub opacity_jitter: f32,
    pub hue_jitter: f32,
    pub light_jitter: f32,
    /// How strongly the grain breaks up the paint.
    pub texture: f32,
    pub grain: Grain,
    /// Size of the grain; 1 is one grain pixel per picture pixel.
    pub grain_scale: f32,
    /// An own grain picture, repeated.
    pub grain_image: Option<Stamp>,
    pub pressure_size: bool,
    pub pressure_opacity: bool,
    /// What else pen and hand control.
    pub links: Vec<Link>,
    /// Hard, aliased edges.
    pub pencil: bool,
    pub tip: Tip,
    /// Picture of the tip for [`Tip::Image`].
    pub tip_image: Option<Stamp>,
    /// A second tip the first one paints through, and its size compared with the first.
    pub second: Option<(Tip, f32)>,
    /// Small dabs thrown around by every dab, and their size compared with the brush.
    pub particles: u16,
    pub particle_size: f32,
    pub engine: Engine,
    /// How much colour the brush takes up from the picture (mixing engines), or how far a wash spreads.
    pub wetness: f32,
    /// How long a loaded brush paints; 1 never runs dry.
    pub load: f32,
    /// Colours mix like pigments rather than like light.
    pub pigment: bool,
    /// Length of the thin start and end of a stroke, in pixels.
    pub taper_in: f32,
    pub taper_out: f32,
    /// Keeps spraying while held still.
    pub airbrush: bool,
    /// The tip's own colours, repeated over the picture.
    pub pattern: Option<Stamp>,
    pub symmetry: Symmetry,
    pub blend: BlendMode,
}

impl Default for Brush {
    fn default() -> Self {
        Self {
            size: 40.0,
            hardness: 0.8,
            opacity: 1.0,
            flow: 1.0,
            spacing: 0.1,
            smoothing: 0.0,
            steady: Steady::Basic,
            corners: false,
            roundness: 1.0,
            angle: 0.0,
            scatter: 0.0,
            size_jitter: 0.0,
            angle_jitter: 0.0,
            opacity_jitter: 0.0,
            hue_jitter: 0.0,
            light_jitter: 0.0,
            texture: 0.0,
            grain: Grain::Noise,
            grain_scale: 1.0,
            grain_image: None,
            pressure_size: false,
            pressure_opacity: false,
            links: Vec::new(),
            pencil: false,
            tip: Tip::Round,
            tip_image: None,
            second: None,
            particles: 0,
            particle_size: 0.1,
            engine: Engine::Stamp,
            wetness: 0.5,
            load: 1.0,
            pigment: false,
            taper_in: 0.0,
            taper_out: 0.0,
            airbrush: false,
            pattern: None,
            symmetry: Symmetry::None,
            blend: BlendMode::Normal,
        }
    }
}

macro_rules! choices {
    ($(#[$m:meta])* $name:ident { $($v:ident $label:literal),* $(,)? }) => {
        $(#[$m])*
        #[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
        pub enum $name { $($v),* }
        impl $name {
            pub const ALL: &'static [$name] = &[$($name::$v),*];
            pub fn label(self) -> &'static str { match self { $($name::$v => $label),* } }
        }
    };
}

choices!(
    /// How paint gets onto the picture.
    Engine {
        Stamp "Stamp",
        Oil "Oil and acrylic",
        Wash "Watercolour",
        Pixel "Pixels",
    }
);
choices!(Tip {
    Round "Round",
    Square "Square",
    Bristles "Bristles",
    Chalk "Broken edge",
    Splatter "Splatter",
    Image "Picture",
});
choices!(
    /// The surface painted on.
    Grain {
        Noise "Fine noise",
        Paper "Paper",
        Canvas "Canvas weave",
        Rough "Rough paper",
        Dither "Dither pattern",
        Image "Picture",
    }
);
choices!(
    /// Ways to calm the hand.
    Steady {
        Basic "Basic",
        Weighted "Weighted",
        Dynamic "Dynamic",
        Predictive "Predictive",
        Lazy "Lazy brush",
        Trailing "Trailing",
        Bezier "Curve fitting",
    }
);
choices!(Sensor {
    Pressure "Pressure",
    Tilt "Tilt",
    TiltDirection "Tilt direction",
    Rotation "Pen rotation",
    Speed "Speed",
    Direction "Stroke direction",
    Distance "Distance",
    Random "Random",
});
choices!(Target {
    Size "Size",
    Opacity "Opacity",
    Flow "Flow",
    Hardness "Hardness",
    Angle "Angle",
    Roundness "Roundness",
    Scatter "Scatter",
    Texture "Grain",
    Wetness "Wetness",
    Load "Paint load",
    Hue "Hue",
    Light "Lightness",
});

/// One property driven by one sensor.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct Link {
    pub sensor: Sensor,
    pub target: Target,
    /// 0 no influence, 1 the whole range; negative turns the sensor around.
    pub amount: f32,
    /// The response at a quarter, half and three quarters of the way.
    #[serde(default = "straight")]
    pub curve: [f32; 3],
}
fn straight() -> [f32; 3] {
    [0.25, 0.5, 0.75]
}
impl Link {
    pub fn new(sensor: Sensor, target: Target, amount: f32) -> Self {
        Self {
            sensor,
            target,
            amount,
            curve: straight(),
        }
    }
}

/// A response curve through five evenly spaced heights, the ends at 0 and 1.
pub fn response(curve: &[f32; 3], v: f32) -> f32 {
    let p = [0.0, curve[0], curve[1], curve[2], 1.0];
    let t = v.clamp(0.0, 1.0) * 4.0;
    let i = (t as usize).min(3);
    p[i] + (p[i + 1] - p[i]) * (t - i as f32)
}

/// What the sensors say at one point of a stroke, each 0 to 1.
#[derive(Debug, Clone, Copy, Default)]
pub struct Reading {
    pub pressure: f32,
    pub tilt: f32,
    /// Degrees.
    pub tilt_direction: f32,
    pub rotation: f32,
    pub direction: f32,
    pub speed: f32,
    pub distance: f32,
    pub random: f32,
}

/// Factors and additions for one dab.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Drive {
    pub size: f32,
    pub opacity: f32,
    pub flow: f32,
    pub hardness: f32,
    pub roundness: f32,
    pub texture: f32,
    pub wetness: f32,
    pub load: f32,
    /// Degrees to add.
    pub angle: f32,
    /// Fractions to add.
    pub scatter: f32,
    pub hue: f32,
    pub light: f32,
}

impl Brush {
    pub fn drive(&self, r: &Reading) -> Drive {
        let mut d = Drive {
            size: 1.0,
            opacity: 1.0,
            flow: 1.0,
            hardness: 1.0,
            roundness: 1.0,
            texture: 1.0,
            wetness: 1.0,
            load: 1.0,
            angle: 0.0,
            scatter: 0.0,
            hue: 0.0,
            light: 0.0,
        };
        if self.pressure_size {
            d.size *= r.pressure;
        }
        if self.pressure_opacity {
            d.flow *= r.pressure;
        }
        for l in &self.links {
            let turn = matches!(l.sensor, Sensor::TiltDirection | Sensor::Rotation | Sensor::Direction);
            let v = match l.sensor {
                Sensor::Pressure => r.pressure,
                Sensor::Tilt => r.tilt,
                Sensor::TiltDirection => r.tilt_direction / 360.0,
                Sensor::Rotation => r.rotation / 360.0,
                Sensor::Direction => r.direction / 360.0,
                Sensor::Speed => r.speed,
                Sensor::Distance => r.distance,
                Sensor::Random => r.random,
            };
            // An angle must come through as it is; a curve would tear it at the seam.
            if turn && l.target == Target::Angle {
                d.angle += v.rem_euclid(1.0) * 360.0 * l.amount;
                continue;
            }
            let v = response(&l.curve, v.rem_euclid(1.0 + 1e-6));
            let v = if l.amount < 0.0 { 1.0 - v } else { v };
            let k = l.amount.abs().min(1.0);
            let factor = 1.0 - k + k * v;
            match l.target {
                Target::Size => d.size *= factor,
                Target::Opacity => d.opacity *= factor,
                Target::Flow => d.flow *= factor,
                Target::Hardness => d.hardness *= factor,
                Target::Roundness => d.roundness *= factor,
                Target::Texture => d.texture *= factor,
                Target::Wetness => d.wetness *= factor,
                Target::Load => d.load *= factor,
                Target::Angle => d.angle += (v - 0.5) * 360.0 * k,
                Target::Scatter => d.scatter += v * k,
                Target::Hue => d.hue += (v - 0.5) * k,
                Target::Light => d.light += (v - 0.5) * k,
            }
        }
        d
    }
}

/// Mirroring about an axis.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum Symmetry {
    None,
    Vertical,
    Horizontal,
    Both,
    /// Rotated copies.
    Radial(u8),
    /// Rotated copies, every other one mirrored.
    Kaleidoscope(u8),
}

/// A small picture stored inside a brush: one value per pixel, or four (red, green, blue, alpha).
#[derive(Debug, Clone, PartialEq)]
pub struct Stamp {
    pub width: u32,
    pub height: u32,
    pub data: Arc<[u8]>,
}

impl Stamp {
    /// `None` unless the data fits the size and the size is reasonable for a brush.
    pub fn new(width: u32, height: u32, data: Vec<u8>) -> Option<Self> {
        let n = width as usize * height as usize;
        ((1..=1024).contains(&width) && (1..=1024).contains(&height) && (data.len() == n || data.len() == n * 4)).then(
            || Self {
                width,
                height,
                data: data.into(),
            },
        )
    }
    pub fn channels(&self) -> usize {
        self.data.len() / (self.width as usize * self.height as usize)
    }
    /// How opaque the stamp is, `u` and `v` running from 0 to 1.
    #[inline]
    fn cover(&self, u: f32, v: f32) -> f32 {
        let ch = self.channels();
        let (w, h) = (self.width as i32, self.height as i32);
        let (x, y) = (u * w as f32 - 0.5, v * h as f32 - 0.5);
        let (ix, iy) = (x.floor(), y.floor());
        let (tx, ty) = (x - ix, y - iy);
        let at = |x: i32, y: i32| {
            if x < 0 || y < 0 || x >= w || y >= h {
                0.0
            } else {
                self.data[(y * w + x) as usize * ch + ch - 1] as f32 / 255.0
            }
        };
        let (ix, iy) = (ix as i32, iy as i32);
        let (a, b) = (at(ix, iy), at(ix + 1, iy));
        let (c, d) = (at(ix, iy + 1), at(ix + 1, iy + 1));
        let (top, low) = (a + (b - a) * tx, c + (d - c) * tx);
        top + (low - top) * ty
    }
    /// The pixel at a place of the endlessly repeated stamp.
    #[inline]
    pub fn repeated(&self, x: i32, y: i32) -> [f32; 4] {
        let ch = self.channels();
        let i = (y.rem_euclid(self.height as i32) * self.width as i32 + x.rem_euclid(self.width as i32)) as usize * ch;
        if ch == 1 {
            [0.0, 0.0, 0.0, self.data[i] as f32 / 255.0]
        } else {
            std::array::from_fn(|k| self.data[i + k] as f32 / 255.0)
        }
    }
}

const DIGITS: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";

impl Serialize for Stamp {
    fn serialize<S: Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        let mut t = String::with_capacity(self.data.len() * 4 / 3 + 4);
        for c in self.data.chunks(3) {
            let v = c.iter().fold(0u32, |v, b| v << 8 | *b as u32) << (8 * (3 - c.len()));
            for i in 0..=c.len() {
                t.push(DIGITS[(v >> (18 - 6 * i)) as usize & 63] as char);
            }
        }
        (self.width, self.height, t).serialize(s)
    }
}
impl<'de> Deserialize<'de> for Stamp {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        let (w, h, t) = <(u32, u32, String)>::deserialize(d)?;
        let bad = || serde::de::Error::custom("damaged brush picture");
        let digits: Option<Vec<u32>> = t
            .bytes()
            .map(|b| DIGITS.iter().position(|d| *d == b).map(|p| p as u32))
            .collect();
        let mut out = Vec::with_capacity(t.len() * 3 / 4);
        for c in digits.ok_or_else(bad)?.chunks(4) {
            let v = c.iter().fold(0u32, |v, b| v << 6 | b) << (6 * (4 - c.len()));
            (0..c.len().saturating_sub(1)).for_each(|i| out.push((v >> (16 - 8 * i)) as u8));
        }
        Stamp::new(w, h, out).ok_or_else(bad)
    }
}

/// Repeatable pseudo-random value from 0 to 1.
#[inline]
pub(crate) fn hash(x: i32, y: i32, k: u32) -> f32 {
    let mut h =
        (x as u32).wrapping_mul(0x9E37_79B1) ^ (y as u32).wrapping_mul(0x85EB_CA77) ^ k.wrapping_mul(0xC2B2_AE3D);
    h = (h ^ (h >> 15)).wrapping_mul(0x2C1B_3C6D);
    h = (h ^ (h >> 12)).wrapping_mul(0x297A_2D39);
    (h ^ (h >> 15)) as f32 / u32::MAX as f32
}
/// Smooth noise that repeats after `period` cells.
fn cloud(x: f32, y: f32, period: i32, k: u32) -> f32 {
    let (ix, iy) = (x.floor() as i32, y.floor() as i32);
    let s = |t: f32| t * t * (3.0 - 2.0 * t);
    let (tx, ty) = (s(x - ix as f32), s(y - iy as f32));
    let at = |x: i32, y: i32| hash(x.rem_euclid(period), y.rem_euclid(period), k);
    let top = at(ix, iy) + (at(ix + 1, iy) - at(ix, iy)) * tx;
    let low = at(ix, iy + 1) + (at(ix + 1, iy + 1) - at(ix, iy + 1)) * tx;
    top + (low - top) * ty
}

const SHEET: usize = 256;

/// Fixed unevenness of a tip, worked out once and then looked up: streaks, a ragged edge, a blotchy face.
fn worn(which: usize, u: f32, v: f32) -> f32 {
    static MAPS: [OnceLock<Vec<f32>>; 3] = [const { OnceLock::new() }; 3];
    const N: usize = 256;
    let map = MAPS[which].get_or_init(|| {
        (0..N * N)
            .map(|i| {
                let at = |i: usize| (i as f32 / (N - 1) as f32 - 0.5) * 2.4;
                let (u, v) = (at(i % N), at(i / N));
                let c = |su: f32, sv: f32, k: u32| cloud(u * su + 60.0, v * sv + 60.0, 512, k);
                match which {
                    0 => ((c(1.5, 14.0, 11) * 0.6 + c(3.0, 30.0, 12) * 0.4 - 0.3) * 3.2).clamp(0.0, 1.0),
                    1 => c(5.0, 5.0, 13),
                    _ => 0.55 + 0.45 * c(11.0, 11.0, 14),
                }
            })
            .collect()
    });
    let to = |t: f32| ((t / 2.4 + 0.5) * (N - 1) as f32).clamp(0.0, (N - 1) as f32 - 0.001);
    let (x, y) = (to(u), to(v));
    let (ix, iy) = (x as usize, y as usize);
    let (tx, ty) = (x - ix as f32, y - iy as f32);
    let m = |x: usize, y: usize| map[y * N + x];
    let top = m(ix, iy) + (m(ix + 1, iy) - m(ix, iy)) * tx;
    let low = m(ix, iy + 1) + (m(ix + 1, iy + 1) - m(ix, iy + 1)) * tx;
    top + (low - top) * ty
}

/// Heights of a surface from 0 to 1, spread evenly, repeating every 256 pixels.
fn sheet(g: Grain) -> &'static [f32] {
    static SHEETS: [OnceLock<Vec<f32>>; 5] = [const { OnceLock::new() }; 5];
    let slot = match g {
        Grain::Noise | Grain::Image => 0,
        Grain::Paper => 1,
        Grain::Canvas => 2,
        Grain::Rough => 3,
        Grain::Dither => 4,
    };
    SHEETS[slot].get_or_init(|| {
        let at = |i: usize| ((i % SHEET) as i32, (i / SHEET) as i32);
        if slot == 4 {
            // An 8 by 8 Bayer matrix.
            return (0..SHEET * SHEET)
                .map(|i| {
                    let (x, y) = at(i);
                    let mut v = 0;
                    for b in 0..3 {
                        let (bx, by) = (x >> b & 1, y >> b & 1);
                        v = v << 2 | (bx ^ by) << 1 | by;
                    }
                    (v as f32 + 0.5) / 64.0
                })
                .collect();
        }
        let mut v: Vec<f32> = (0..SHEET * SHEET)
            .map(|i| {
                let (x, y) = at(i);
                let (fx, fy) = (x as f32, y as f32);
                let c = |cell: f32, k: u32| cloud(fx / cell, fy / cell, (SHEET as f32 / cell) as i32, k);
                match slot {
                    1 => c(4.0, 1) * 0.5 + c(2.0, 2) * 0.35 + hash(x, y, 3) * 0.15,
                    2 => {
                        // Threads going over and under each other.
                        let (cx, cy) = (x / 4, y / 4);
                        let (u, w) = ((x % 4) as f32 / 3.0 - 0.5, (y % 4) as f32 / 3.0 - 0.5);
                        let along = if (cx + cy) % 2 == 0 { u } else { w };
                        1.0 - along * along * 2.4 + c(8.0, 4) * 0.35 + hash(x, y, 5) * 0.15
                    }
                    3 => c(16.0, 6) * 0.4 + c(8.0, 7) * 0.35 + c(4.0, 8) * 0.2 + hash(x, y, 9) * 0.05,
                    _ => hash(x, y, 0),
                }
            })
            .collect();
        // Ranked, so that equal pressure covers an equal share of any surface.
        let mut order: Vec<u32> = (0..v.len() as u32).collect();
        order.sort_unstable_by(|a, b| v[*a as usize].total_cmp(&v[*b as usize]));
        for (rank, i) in order.into_iter().enumerate() {
            v[i as usize] = (rank as f32 + 0.5) / (SHEET * SHEET) as f32;
        }
        v
    })
}

/// Tip and grain with everything looked up once per batch of dabs.
pub(crate) struct Look<'a> {
    b: &'a Brush,
    sheet: &'static [f32],
    step: f32,
}

/// One touch of the brush, in layer coordinates.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Dab {
    pub x: f32,
    pub y: f32,
    pub r: f32,
    pub angle: f32,
    pub alpha: f32,
    pub hue: f32,
    pub light: f32,
    pub hardness: f32,
    pub roundness: f32,
    pub texture: f32,
    pub wetness: f32,
    pub load: f32,
    /// Mirrored copies turn the tip around too.
    pub flip: bool,
    /// Distance travelled since the last dab.
    pub moved: f32,
}

impl<'a> Look<'a> {
    pub fn new(b: &'a Brush) -> Self {
        Self {
            b,
            sheet: sheet(b.grain),
            step: 1.0 / b.grain_scale.clamp(0.1, 50.0),
        }
    }

    /// Height of the surface at a pixel.
    pub fn height(&self, x: f32, y: f32) -> f32 {
        if self.b.grain == Grain::Image
            && let Some(s) = &self.b.grain_image
        {
            let p = s.repeated((x * self.step) as i32, (y * self.step) as i32);
            return if s.channels() == 1 {
                p[3]
            } else {
                crate::blend::lum([p[0], p[1], p[2]])
            };
        }
        let at = |v: f32| (v * self.step).floor() as i32 as usize & (SHEET - 1);
        self.sheet[at(y) * SHEET + at(x)]
    }

    fn shape(&self, tip: Tip, u: f32, v: f32, r: f32, hardness: f32) -> f32 {
        // `u` and `v` run from -1 to 1 across the tip, `r` is its radius in pixels.
        let soft = |dist: f32| {
            let edge = ((1.0 - dist) * r + 0.5).clamp(0.0, 1.0);
            if dist > hardness && hardness < 1.0 {
                let t = ((dist - hardness) / (1.0 - hardness)).min(1.0);
                edge * (1.0 - t * t * (3.0 - 2.0 * t))
            } else {
                edge
            }
        };
        match tip {
            Tip::Round => soft(u.hypot(v)),
            Tip::Square => soft(u.abs().max(v.abs())),
            Tip::Bristles => {
                // Every bristle keeps its place in the brush, which leaves streaks along the stroke.
                soft(u.hypot(v)) * worn(0, u, v)
            }
            Tip::Chalk => {
                let rough = u.hypot(v) + (worn(1, u, v) - 0.5) * 0.55;
                soft(rough.max(0.0)) * worn(2, u, v)
            }
            Tip::Splatter => {
                let mut best = 0.0f32;
                for i in 0..14 {
                    let a = hash(i, 0, 15) * std::f32::consts::TAU;
                    let far = hash(i, 1, 15).sqrt() * 0.85;
                    let size = 0.05 + 0.16 * hash(i, 2, 15) * (1.1 - far);
                    let d = (u - a.cos() * far).hypot(v - a.sin() * far) / size;
                    best = best.max(((1.0 - d) * r * size + 0.5).clamp(0.0, 1.0));
                }
                best
            }
            Tip::Image => match &self.b.tip_image {
                Some(s) => {
                    // The longer side fills the tip; the picture keeps its shape.
                    let long = s.width.max(s.height) as f32;
                    s.cover(
                        u * long / s.width as f32 / 2.0 + 0.5,
                        v * long / s.height as f32 / 2.0 + 0.5,
                    )
                }
                None => soft(u.hypot(v)),
            },
        }
    }

    /// How much of the dab lands on the pixel whose middle is at `x`, `y`.
    #[inline]
    pub fn at(&self, d: &Dab, x: f32, y: f32) -> f32 {
        let b = self.b;
        let (dx, dy) = (x - d.x, y - d.y);
        let (mut u, mut v) = (dx, dy);
        if d.roundness < 0.999 || d.angle != 0.0 {
            let (s, c) = d.angle.to_radians().sin_cos();
            (u, v) = (dx * c + dy * s, (-dx * s + dy * c) / d.roundness.max(0.02));
        }
        if d.flip {
            v = -v;
        }
        (u, v) = (u / d.r, v / d.r);
        // The corners of a square tip lie outside its circle; everything else ends at the circle.
        let long = u.abs().max(v.abs());
        if long > 1.0 + 1.0 / d.r {
            return 0.0;
        }
        let mut k = if b.pencil && matches!(b.tip, Tip::Round | Tip::Square) {
            let dist = if b.tip == Tip::Square { long } else { u.hypot(v) };
            if dist <= 1.0 { 1.0 } else { 0.0 }
        } else {
            self.shape(b.tip, u, v, d.r, d.hardness)
        };
        if k > 0.0
            && let Some((tip, size)) = b.second
        {
            let size = size.max(0.05);
            // The second tip repeats inside the first, a little different from dab to dab.
            let w = |t: f32| (t / size + 1.0).rem_euclid(2.0) - 1.0;
            k *= self.shape(tip, w(u), w(v), d.r * size, d.hardness);
        }
        if k > 0.0 && d.texture > 0.0 {
            let h = self.height(x, y);
            let t = if b.pencil || b.grain == Grain::Dither {
                // On or off, by share of the surface.
                f32::from(h > d.texture)
            } else if b.grain == Grain::Noise {
                1.0 - d.texture * h
            } else {
                // A light touch only reaches the high spots of the surface.
                let reach = (k * d.alpha.max(0.05)).sqrt() * 1.15;
                let hit = ((h - (1.0 - reach)) * 4.0 + 0.5).clamp(0.0, 1.0);
                1.0 - d.texture + d.texture * hit
            };
            k *= t;
        }
        if b.pencil { f32::from(k >= 0.5) } else { k }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sensors_drive_properties_through_curves() {
        let b = Brush {
            links: vec![
                Link::new(Sensor::Pressure, Target::Size, 0.5),
                Link::new(Sensor::Pressure, Target::Opacity, -1.0),
                Link {
                    curve: [0.0, 0.0, 0.5],
                    ..Link::new(Sensor::Speed, Target::Flow, 1.0)
                },
                Link::new(Sensor::Direction, Target::Angle, 1.0),
            ],
            ..Default::default()
        };
        let r = Reading {
            pressure: 0.5,
            speed: 0.5,
            direction: 90.0,
            ..Default::default()
        };
        let d = b.drive(&r);
        assert!((d.size - 0.75).abs() < 1e-5 && (d.opacity - 0.5).abs() < 1e-5);
        assert_eq!((d.flow, d.angle), (0.0, 90.0));
        assert_eq!(
            (response(&[0.1, 0.2, 0.9], 0.0), response(&[0.1, 0.2, 0.9], 1.0)),
            (0.0, 1.0)
        );
        assert!((response(&[0.1, 0.2, 0.9], 0.625) - 0.55).abs() < 1e-5);
    }

    #[test]
    fn stamps_survive_being_saved_and_damage_is_an_error() {
        for n in [4usize, 5, 6] {
            let s = Stamp::new(n as u32, 1, (0..n).map(|v| (v * 50) as u8).collect()).unwrap();
            let t = serde_json::to_string(&s).unwrap();
            assert_eq!(serde_json::from_str::<Stamp>(&t).unwrap(), s);
        }
        assert!(serde_json::from_str::<Stamp>(r#"[4,4,"AAAA"]"#).is_err());
        assert!(serde_json::from_str::<Stamp>(r#"[1,1,"!!"]"#).is_err());
        // Brushes saved by the first version still load.
        let old: Brush = serde_json::from_str(r#"{"size":12.0,"pressure_size":true,"symmetry":{"Radial":6}}"#).unwrap();
        assert_eq!(
            (old.size, old.engine, old.symmetry),
            (12.0, Engine::Stamp, Symmetry::Radial(6))
        );
    }

    #[test]
    fn surfaces_cover_an_even_share() {
        for g in [Grain::Paper, Grain::Canvas, Grain::Rough, Grain::Dither] {
            let s = sheet(g);
            let share = s.iter().filter(|h| **h > 0.75).count() as f32 / s.len() as f32;
            assert!((share - 0.25).abs() < 0.01, "{g:?}: {share}");
        }
    }
}
