//! Non-destructive photo development. The original file is only ever read; a [`Settings`] value describes the result.

pub mod photo;
pub mod render;
pub mod settings;

pub use photo::{Photo, PhotoError, is_raw, raw_extensions};
pub use render::{mask_overlay, render};
pub use settings::{Geometry, Join, Local, Settings, Shape};

use serde::{Deserialize, Serialize};
use yarumi_document::ColorSpace;
use yarumi_document::edit::linear_to_srgb;
use yarumi_formats::color::Named;

/// Colour space of the developed picture.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum Output {
    Srgb,
    DisplayP3,
    AdobeRgb,
}

impl Output {
    pub fn space(self) -> ColorSpace {
        match self {
            Output::Srgb => ColorSpace::Srgb,
            Output::DisplayP3 => Named::DisplayP3.space().unwrap_or_default(),
            Output::AdobeRgb => Named::AdobeRgb.space().unwrap_or_default(),
        }
    }
    fn from_srgb(self) -> Option<[[f32; 3]; 3]> {
        match self {
            Output::Srgb => None,
            Output::DisplayP3 => Some([
                [0.822_462, 0.177_538, 0.0],
                [0.033_194, 0.966_806, 0.0],
                [0.017_083, 0.072_397, 0.910_52],
            ]),
            Output::AdobeRgb => Some([
                [0.715_146, 0.284_854, 0.0],
                [0.0, 1.0, 0.0],
                [0.0, 0.041_166, 0.958_834],
            ]),
        }
    }
    fn encode(self, v: f32) -> f32 {
        let v = v.max(0.0);
        if self == Output::AdobeRgb {
            v.powf(256.0 / 563.0)
        } else {
            linear_to_srgb(v)
        }
    }
}

/// Temperature and tint that make this scene-linear colour neutral.
pub fn neutral(c: [f32; 3]) -> Option<(f32, f32)> {
    if c.iter().any(|v| *v <= 1e-5) {
        return None;
    }
    let l = c.map(f32::log2);
    // r + 0.6t = b - 0.6t, and g - 0.4u equals both.
    let t = (l[2] - l[0]) / 1.2;
    let u = (l[1] - (l[0] + 0.6 * t)) / 0.4;
    Some(((t * 100.0).clamp(-100.0, 100.0), (u * 100.0).clamp(-100.0, 100.0)))
}

/// A starting point from the picture's own statistics: average colour for white balance, percentiles for tone.
pub fn auto(photo: &Photo) -> Settings {
    let mut s = Settings::default();
    let step = (photo.data.len() / 50_000).max(1);
    let lum = |p: &[f32; 3]| 0.2126 * p[0] + 0.7152 * p[1] + 0.0722 * p[2];
    let some: Vec<[f32; 3]> = photo.data.iter().step_by(step).copied().collect();
    let mid: Vec<_> = some.iter().filter(|p| (0.01..0.9).contains(&lum(p))).collect();
    if !mid.is_empty() {
        let mean: [f32; 3] =
            std::array::from_fn(|c| (mid.iter().map(|p| p[c].max(1e-4).ln()).sum::<f32>() / mid.len() as f32).exp());
        // Grey-world overshoots on colourful scenes; go half way.
        if let Some((t, u)) = neutral(mean) {
            s.set("temp", (t * 0.5).round());
            s.set("tint", (u * 0.5).round());
        }
    }
    let mut l: Vec<f32> = some.iter().map(lum).collect();
    l.sort_by(f32::total_cmp);
    let at = |q: f32| l[((l.len() - 1) as f32 * q) as usize].max(1e-4);
    let e = (0.18 / at(0.5)).log2().clamp(-2.0, 2.5) * 0.7;
    let room = (1.6 / at(0.99)).log2();
    s.set("exposure", (e.min(room.max(0.0) + 0.3) * 100.0).round() / 100.0);
    s.set("highlights", if at(0.98) * 2f32.powf(e) > 0.9 { -35.0 } else { 0.0 });
    s.set("shadows", if at(0.1) * 2f32.powf(e) < 0.02 { 25.0 } else { 0.0 });
    s
}

#[cfg(test)]
mod tests;
