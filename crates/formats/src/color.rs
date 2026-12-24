//! Colour management through Little CMS.

use lcms2::{
    CIExyY, CIExyYTRIPLE, DisallowCache, Flags, GlobalContext, Intent, PixelFormat, Profile, ToneCurve, Transform,
};
use rayon::prelude::*;
use yarumi_document::ColorSpace;

#[derive(Debug, thiserror::Error)]
#[error("Colour profile problem: {0}")]
pub struct ColorError(String);
impl From<lcms2::Error> for ColorError {
    fn from(e: lcms2::Error) -> Self {
        Self(e.to_string())
    }
}

/// RGB spaces that can be created without a profile file.
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum Named {
    Srgb,
    LinearSrgb,
    DisplayP3,
    AdobeRgb,
    ProPhoto,
    Rec2020,
}

/// CIE Lab with a D50 white, as ICC profiles use.
pub type Lab = [f32; 3];

impl Named {
    pub const ALL: [Named; 6] = [
        Named::Srgb,
        Named::DisplayP3,
        Named::AdobeRgb,
        Named::ProPhoto,
        Named::Rec2020,
        Named::LinearSrgb,
    ];
    pub fn label(self) -> &'static str {
        match self {
            Named::Srgb => "sRGB",
            Named::LinearSrgb => "Linear sRGB",
            Named::DisplayP3 => "Display P3",
            Named::AdobeRgb => "Adobe RGB (1998) compatible",
            Named::ProPhoto => "ProPhoto RGB",
            Named::Rec2020 => "Rec. 2020",
        }
    }
    pub fn profile(self) -> Result<Profile, ColorError> {
        let srgb_curve = || ToneCurve::new_parametric(4, &[2.4, 1.0 / 1.055, 0.055 / 1.055, 1.0 / 12.92, 0.04045]);
        let xy = |x, y| CIExyY { x, y, Y: 1.0 };
        let (d65, d50) = (xy(0.3127, 0.3290), xy(0.3457, 0.3585));
        let bt709 = [(0.64, 0.33), (0.30, 0.60), (0.15, 0.06)];
        let (white, p, curve) = match self {
            Named::Srgb => return Ok(Profile::new_srgb()),
            Named::LinearSrgb => (d65, bt709, ToneCurve::new(1.0)),
            Named::DisplayP3 => (d65, [(0.680, 0.320), (0.265, 0.690), (0.150, 0.060)], srgb_curve()?),
            Named::AdobeRgb => (
                d65,
                [(0.64, 0.33), (0.21, 0.71), (0.15, 0.06)],
                ToneCurve::new(563.0 / 256.0),
            ),
            Named::ProPhoto => (
                d50,
                [(0.734_699, 0.265_301), (0.159_597, 0.840_403), (0.036_598, 0.000_105)],
                ToneCurve::new(1.8),
            ),
            // The 2.4 display gamma of BT.1886; photographs have no camera OETF to undo.
            Named::Rec2020 => (
                d65,
                [(0.708, 0.292), (0.170, 0.797), (0.131, 0.046)],
                ToneCurve::new(2.4),
            ),
        };
        let prim = CIExyYTRIPLE {
            Red: xy(p[0].0, p[0].1),
            Green: xy(p[1].0, p[1].1),
            Blue: xy(p[2].0, p[2].1),
        };
        Ok(Profile::new_rgb(&white, &prim, &[&curve, &curve, &curve])?)
    }
    pub fn space(self) -> Result<ColorSpace, ColorError> {
        Ok(match self {
            Named::Srgb => ColorSpace::Srgb,
            Named::LinearSrgb => ColorSpace::LinearSrgb,
            other => ColorSpace::Icc(std::sync::Arc::new(other.profile()?.icc()?)),
        })
    }
}

pub fn profile_of(c: &ColorSpace) -> Result<Profile, ColorError> {
    match c {
        ColorSpace::Srgb => Named::Srgb.profile(),
        ColorSpace::LinearSrgb => Named::LinearSrgb.profile(),
        ColorSpace::Icc(d) => Ok(Profile::new_icc(d)?),
    }
}

/// Name to show for a colour space.
pub fn describe(c: &ColorSpace) -> String {
    match c {
        ColorSpace::Srgb => "sRGB".into(),
        ColorSpace::LinearSrgb => "Linear sRGB".into(),
        ColorSpace::Icc(d) => Profile::new_icc(d)
            .ok()
            .and_then(|p| p.info(lcms2::InfoType::Description, lcms2::Locale::none()))
            .filter(|s| !s.trim().is_empty())
            .unwrap_or_else(|| "Embedded profile".into()),
    }
}

/// Accept only RGB profiles that Little CMS can read.
pub fn usable_rgb(icc: &[u8]) -> Result<(), &'static str> {
    let p = Profile::new_icc(icc).map_err(|_| "the embedded colour profile is damaged")?;
    if p.color_space() != lcms2::ColorSpaceSignature::RgbData {
        return Err("the embedded colour profile is not an RGB profile");
    }
    Ok(())
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum Rendering {
    Perceptual,
    RelativeColorimetric,
    Saturation,
    AbsoluteColorimetric,
}
impl Rendering {
    pub const ALL: [Rendering; 4] = [
        Rendering::RelativeColorimetric,
        Rendering::Perceptual,
        Rendering::Saturation,
        Rendering::AbsoluteColorimetric,
    ];
    pub fn label(self) -> &'static str {
        match self {
            Rendering::Perceptual => "Perceptual",
            Rendering::RelativeColorimetric => "Relative colorimetric",
            Rendering::Saturation => "Saturation",
            Rendering::AbsoluteColorimetric => "Absolute colorimetric",
        }
    }
    fn intent(self) -> Intent {
        match self {
            Rendering::Perceptual => Intent::Perceptual,
            Rendering::RelativeColorimetric => Intent::RelativeColorimetric,
            Rendering::Saturation => Intent::Saturation,
            Rendering::AbsoluteColorimetric => Intent::AbsoluteColorimetric,
        }
    }
}

type T = Transform<[f32; 3], [f32; 3], GlobalContext, DisallowCache>;

/// Converts straight colours between two spaces; usable from several threads.
pub struct Converter(Option<T>);

fn flags() -> Flags<DisallowCache> {
    Flags::NO_CACHE | Flags::BLACKPOINT_COMPENSATION
}

impl Converter {
    pub fn new(from: &ColorSpace, to: &ColorSpace, intent: Rendering) -> Result<Self, ColorError> {
        if from == to {
            return Ok(Self(None));
        }
        Self::between(&profile_of(from)?, &profile_of(to)?, intent)
    }
    pub fn between(from: &Profile, to: &Profile, intent: Rendering) -> Result<Self, ColorError> {
        let f = PixelFormat::RGB_FLT;
        Ok(Self(Some(Transform::new_flags_context(
            GlobalContext::new(),
            from,
            f,
            to,
            f,
            intent.intent(),
            flags(),
        )?)))
    }
    /// What `via` (a printer or another screen) would make of the image, shown in `to`.
    pub fn proof(
        from: &Profile,
        via: &Profile,
        to: &Profile,
        intent: Rendering,
        gamut: bool,
    ) -> Result<Self, ColorError> {
        let f = PixelFormat::RGB_FLT;
        let mut fl = flags() | Flags::SOFT_PROOFING;
        if gamut {
            fl = fl | Flags::GAMUT_CHECK;
        }
        let t = Transform::new_proofing_context(
            GlobalContext::new(),
            from,
            f,
            to,
            f,
            via,
            intent.intent(),
            Intent::RelativeColorimetric,
            fl,
        )?;
        Ok(Self(Some(t)))
    }
    pub fn to_lab(from: &ColorSpace) -> Result<Self, ColorError> {
        let lab = Profile::new_lab4_context(
            GlobalContext::new(),
            &CIExyY {
                x: 0.3457,
                y: 0.3585,
                Y: 1.0,
            },
        )?;
        let (f, l) = (PixelFormat::RGB_FLT, PixelFormat::Lab_FLT);
        let t = Transform::new_flags_context(
            GlobalContext::new(),
            &profile_of(from)?,
            f,
            &lab,
            l,
            Intent::RelativeColorimetric,
            Flags::NO_CACHE,
        )?;
        Ok(Self(Some(t)))
    }
    pub fn color(&self, c: [f32; 3]) -> [f32; 3] {
        let mut o = [c];
        if let Some(t) = &self.0 {
            t.transform_pixels(&[c], &mut o);
        }
        o[0]
    }
    /// Convert in place; alpha is untouched.
    pub fn pixels(&self, px: &mut [[f32; 4]]) {
        let Some(t) = &self.0 else { return };
        px.par_chunks_mut(4096).for_each(|c| {
            let src: Vec<[f32; 3]> = c.iter().map(|p| [p[0], p[1], p[2]]).collect();
            let mut dst = vec![[0.0f32; 3]; src.len()];
            t.transform_pixels(&src, &mut dst);
            for (p, d) in c.iter_mut().zip(dst) {
                (p[0], p[1], p[2]) = (d[0], d[1], d[2]);
            }
        });
    }
    /// Sample the conversion into an `n`³ table, red fastest. For linear input the table is indexed by the sRGB
    /// encoding of the value, so that dark tones get enough entries.
    pub fn table(&self, n: usize, linear_input: bool) -> Vec<[f32; 3]> {
        let v = |i: usize| {
            let x = i as f32 / (n - 1) as f32;
            if linear_input {
                yarumi_document::edit::srgb_to_linear(x)
            } else {
                x
            }
        };
        let mut px: Vec<[f32; 4]> = (0..n * n * n)
            .map(|i| [v(i % n), v(i / n % n), v(i / (n * n)), 1.0])
            .collect();
        self.pixels(&mut px);
        px.into_iter()
            .map(|p| [p[0], p[1], p[2]].map(|c| c.clamp(0.0, 1.0)))
            .collect()
    }
}

/// Convert every stored colour of a document. Blending happens in the document's space, so overlapping
/// semi-transparent layers can look slightly different afterwards.
pub fn convert_document(
    d: &yarumi_document::Document,
    to: ColorSpace,
    intent: Rendering,
) -> Result<yarumi_document::Document, ColorError> {
    let c = Converter::new(&d.color, &to, intent)?;
    let mut out = d.clone();
    yarumi_document::edit::convert_layers(&mut out, d.depth, &|p| c.color(p));
    out.color = to;
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn near(a: [f32; 3], b: [f32; 3], tol: f32) -> bool {
        a.iter().zip(b).all(|(a, b)| (a - b).abs() < tol)
    }

    #[test]
    fn known_conversions() {
        let to = |a: Named, b: Named, c| {
            Converter::new(
                &a.space().unwrap(),
                &b.space().unwrap(),
                Rendering::RelativeColorimetric,
            )
            .unwrap()
            .color(c)
        };
        // sRGB red in Display P3 is (0.9175, 0.2003, 0.1386): the CSS Color 4 reference value.
        let r = to(Named::Srgb, Named::DisplayP3, [1.0, 0.0, 0.0]);
        assert!(near(r, [0.9175, 0.2003, 0.1386], 0.003), "{r:?}");
        let g = to(Named::Srgb, Named::LinearSrgb, [0.5; 3]);
        assert!(near(g, [0.2140; 3], 0.001), "{g:?}");
        // Neutral stays neutral and everything comes back.
        for n in Named::ALL {
            let w = to(Named::Srgb, n, [1.0; 3]);
            assert!(near(w, [1.0; 3], 0.002), "{n:?} {w:?}");
            let there = to(Named::Srgb, n, [0.2, 0.6, 0.4]);
            assert!(near(to(n, Named::Srgb, there), [0.2, 0.6, 0.4], 0.002), "{n:?}");
        }
    }

    #[test]
    fn lab_values() {
        let c = Converter::to_lab(&ColorSpace::Srgb).unwrap();
        // sRGB red, D50-adapted: L 54.29, a 80.81, b 69.89 (Lindbloom).
        assert!(
            near(c.color([1.0, 0.0, 0.0]), [54.29, 80.81, 69.89], 0.3),
            "{:?}",
            c.color([1.0, 0.0, 0.0])
        );
        assert!(near(c.color([1.0; 3]), [100.0, 0.0, 0.0], 0.1));
    }

    #[test]
    fn rejects_rubbish_profiles() {
        assert!(usable_rgb(b"not a profile").is_err());
        assert!(usable_rgb(&Named::AdobeRgb.profile().unwrap().icc().unwrap()).is_ok());
    }
}
