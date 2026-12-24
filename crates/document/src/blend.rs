//! Blend modes, following the W3C "Compositing and Blending Level 1" formulas (plus linear burn).
//!
//! Colours passed in are straight (not premultiplied). [`over`] does the alpha compositing on premultiplied values.

use crate::Rgba;
use serde::{Deserialize, Serialize};

type Rgb = [f32; 3];

macro_rules! modes {
    ($($v:ident = $n:literal $label:literal),* $(,)?) => {
        /// The numeric value is shared with the WGSL compositor.
        #[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
        #[repr(u32)]
        pub enum BlendMode { $($v = $n),* }
        impl BlendMode {
            pub const ALL: &[BlendMode] = &[$(BlendMode::$v),*];
            pub fn label(self) -> &'static str { match self { $(BlendMode::$v => $label),* } }
        }
    };
}
modes! {
    Normal = 0 "Normal", Darken = 1 "Darken", Multiply = 2 "Multiply", ColorBurn = 3 "Color burn",
    LinearBurn = 4 "Linear burn", Lighten = 5 "Lighten", Screen = 6 "Screen", ColorDodge = 7 "Color dodge",
    LinearDodge = 8 "Linear dodge (add)", Overlay = 9 "Overlay", SoftLight = 10 "Soft light",
    HardLight = 11 "Hard light", Difference = 12 "Difference", Exclusion = 13 "Exclusion", Hue = 14 "Hue",
    Saturation = 15 "Saturation", Color = 16 "Color", Luminosity = 17 "Luminosity",
    LinearLight = 18 "Linear light",
}

pub fn lum(c: Rgb) -> f32 {
    0.3 * c[0] + 0.59 * c[1] + 0.11 * c[2]
}
fn clip_color(c: Rgb) -> Rgb {
    let l = lum(c);
    let n = c[0].min(c[1]).min(c[2]);
    let x = c[0].max(c[1]).max(c[2]);
    let mut c = c;
    if n < 0.0 {
        c = c.map(|v| l + (v - l) * l / (l - n));
    }
    if x > 1.0 {
        c = c.map(|v| l + (v - l) * (1.0 - l) / (x - l));
    }
    c
}
fn set_lum(c: Rgb, l: f32) -> Rgb {
    let d = l - lum(c);
    clip_color(c.map(|v| v + d))
}
fn sat(c: Rgb) -> f32 {
    c[0].max(c[1]).max(c[2]) - c[0].min(c[1]).min(c[2])
}
fn set_sat(c: Rgb, s: f32) -> Rgb {
    let n = c[0].min(c[1]).min(c[2]);
    let range = sat(c);
    if range > 0.0 {
        c.map(|v| (v - n) * s / range)
    } else {
        [0.0; 3]
    }
}

/// `B(cb, cs)`. `hdr` documents may hold values above one, so linear dodge only clamps when it is false.
pub fn blend(mode: BlendMode, cb: Rgb, cs: Rgb, hdr: bool) -> Rgb {
    use BlendMode::*;
    let each = |f: fn(f32, f32) -> f32| [f(cb[0], cs[0]), f(cb[1], cs[1]), f(cb[2], cs[2])];
    fn hard(b: f32, s: f32) -> f32 {
        if s <= 0.5 {
            b * 2.0 * s
        } else {
            screen(b, 2.0 * s - 1.0)
        }
    }
    fn screen(b: f32, s: f32) -> f32 {
        b + s - b * s
    }
    match mode {
        Normal => cs,
        Darken => each(f32::min),
        Lighten => each(f32::max),
        Multiply => each(|b, s| b * s),
        Screen => each(screen),
        ColorBurn => each(|b, s| {
            if b >= 1.0 {
                1.0
            } else if s <= 0.0 {
                0.0
            } else {
                1.0 - ((1.0 - b) / s).min(1.0)
            }
        }),
        ColorDodge => each(|b, s| {
            if b <= 0.0 {
                0.0
            } else if s >= 1.0 {
                1.0
            } else {
                (b / (1.0 - s)).min(1.0)
            }
        }),
        LinearBurn => each(|b, s| (b + s - 1.0).max(0.0)),
        LinearDodge if hdr => each(|b, s| b + s),
        LinearDodge => each(|b, s| (b + s).min(1.0)),
        Overlay => each(|b, s| hard(s, b)),
        HardLight => each(hard),
        SoftLight => each(|b, s| {
            if s <= 0.5 {
                b - (1.0 - 2.0 * s) * b * (1.0 - b)
            } else {
                let d = if b <= 0.25 {
                    ((16.0 * b - 12.0) * b + 4.0) * b
                } else {
                    b.max(0.0).sqrt()
                };
                b + (2.0 * s - 1.0) * (d - b)
            }
        }),
        Difference => each(|b, s| (b - s).abs()),
        Exclusion => each(|b, s| b + s - 2.0 * b * s),
        Hue => set_lum(set_sat(cs, sat(cb)), lum(cb)),
        Saturation => set_lum(set_sat(cb, sat(cs)), lum(cb)),
        Color => set_lum(cs, lum(cb)),
        Luminosity => set_lum(cb, lum(cs)),
        LinearLight if hdr => each(|b, s| (b + 2.0 * s - 1.0).max(0.0)),
        LinearLight => each(|b, s| (b + 2.0 * s - 1.0).clamp(0.0, 1.0)),
    }
}

/// Composite a straight source colour with alpha `sa` over a premultiplied backdrop.
/// With `atop`, the backdrop keeps its own alpha (clipped layers and adjustments).
#[inline]
pub fn over(back: Rgba, src: Rgb, sa: f32, mode: BlendMode, atop: bool, hdr: bool) -> Rgba {
    let ab = back[3];
    let cb = if ab > 0.0 {
        [back[0] / ab, back[1] / ab, back[2] / ab]
    } else {
        [0.0; 3]
    };
    let b = if mode == BlendMode::Normal {
        src
    } else {
        blend(mode, cb, src, hdr)
    };
    let mut out = [0.0; 4];
    for i in 0..3 {
        let outside = if atop { 0.0 } else { sa * (1.0 - ab) * src[i] };
        out[i] = outside + sa * ab * b[i] + (1.0 - sa) * back[i];
    }
    out[3] = if atop { ab } else { sa + ab * (1.0 - sa) };
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use BlendMode::*;

    fn near(a: Rgb, b: Rgb) -> bool {
        a.iter().zip(b).all(|(a, b)| (a - b).abs() < 1e-5)
    }

    /// Values worked out by hand from the published formulas.
    #[test]
    fn reference_values() {
        let (cb, cs) = ([0.2, 0.5, 0.8], [0.6, 0.25, 0.9]);
        for (mode, want) in [
            (Normal, [0.6, 0.25, 0.9]),
            (Darken, [0.2, 0.25, 0.8]),
            (Lighten, [0.6, 0.5, 0.9]),
            (Multiply, [0.12, 0.125, 0.72]),
            (Screen, [0.68, 0.625, 0.98]),
            (ColorBurn, [0.0, 0.0, 0.777_777_8]),
            (ColorDodge, [0.5, 0.666_666_7, 1.0]),
            (LinearBurn, [0.0, 0.0, 0.7]),
            (LinearDodge, [0.8, 0.75, 1.0]),
            (Overlay, [0.24, 0.25, 0.96]),
            (HardLight, [0.36, 0.25, 0.96]),
            (SoftLight, [0.249_6, 0.375, 0.875_541_8]),
            (Difference, [0.4, 0.25, 0.1]),
            (Exclusion, [0.56, 0.5, 0.26]),
        ] {
            let got = blend(mode, cb, cs, false);
            assert!(near(got, want), "{mode:?}: {got:?} != {want:?}");
        }
    }

    #[test]
    fn non_separable_modes_keep_the_right_component() {
        let (cb, cs) = ([0.2, 0.5, 0.8], [0.6, 0.25, 0.4]);
        for m in [Hue, Saturation, Color] {
            assert!((lum(blend(m, cb, cs, false)) - lum(cb)).abs() < 1e-5, "{m:?}");
        }
        assert!((lum(blend(Luminosity, cb, cs, false)) - lum(cs)).abs() < 1e-5);
        // A grey source has no hue or saturation to give.
        assert!(near(blend(Color, cb, [0.5; 3], false), [lum(cb); 3]));
        // Hand-worked: sat(cs)=0.35, cb scaled to range 0.35 is [0, .175, .35], lum .14175, shifted to lum(cb)=.443.
        assert!(near(blend(Saturation, cb, cs, false), [0.301_25, 0.476_25, 0.651_25]));
    }

    #[test]
    fn dodge_and_burn_edges() {
        assert_eq!(blend(ColorDodge, [0.0; 3], [1.0; 3], false), [0.0; 3]);
        assert_eq!(blend(ColorBurn, [1.0; 3], [0.0; 3], false), [1.0; 3]);
        assert_eq!(blend(LinearDodge, [0.8; 3], [0.7; 3], true), [1.5; 3]);
    }

    #[test]
    fn alpha_compositing() {
        // Half-transparent red over opaque blue.
        assert_eq!(
            over([0.0, 0.0, 1.0, 1.0], [1.0, 0.0, 0.0], 0.5, Normal, false, false),
            [0.5, 0.0, 0.5, 1.0]
        );
        // Over nothing, any mode gives the source itself.
        for &m in BlendMode::ALL {
            assert_eq!(
                over([0.0; 4], [0.4, 0.2, 1.0], 0.5, m, false, false),
                [0.2, 0.1, 0.5, 0.5],
                "{m:?}"
            );
        }
        // Zero alpha changes nothing; atop never changes the backdrop's alpha.
        let b = [0.1, 0.2, 0.3, 0.5];
        for &m in BlendMode::ALL {
            assert_eq!(over(b, [0.9, 0.1, 0.4], 0.0, m, false, false), b);
            assert_eq!(over(b, [0.9, 0.1, 0.4], 0.7, m, true, false)[3], 0.5);
        }
    }
}
