//! Develop settings: plain numbers under stable names, so presets, copying of groups and old files all stay simple.

use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use yarumi_document::adjust::{Cube, CurvePoints};
use yarumi_document::transform::Mat3;

pub struct Spec {
    pub id: &'static str,
    pub label: &'static str,
    pub min: f32,
    pub max: f32,
    pub default: f32,
    pub decimals: i32,
}

pub struct Group {
    pub name: &'static str,
    pub specs: &'static [Spec],
}

macro_rules! s {
    ($id:literal $label:literal) => {
        s!($id $label, -100.0, 100.0, 0.0)
    };
    ($id:literal $label:literal, $min:expr, $max:expr, $def:expr) => {
        s!($id $label, $min, $max, $def, 0)
    };
    ($id:literal $label:literal, $min:expr, $max:expr, $def:expr, $dec:expr) => {
        Spec { id: $id, label: $label, min: $min, max: $max, default: $def, decimals: $dec }
    };
}

pub const BANDS: [&str; 8] = ["Red", "Orange", "Yellow", "Green", "Aqua", "Blue", "Purple", "Magenta"];

pub static GROUPS: &[Group] = &[
    Group {
        name: "Basic",
        specs: &[
            s!("temp" "Temperature"),
            s!("tint" "Tint"),
            s!("exposure" "Exposure", -5.0, 5.0, 0.0, 2),
            s!("contrast" "Contrast"),
            s!("highlights" "Highlights"),
            s!("shadows" "Shadows"),
            s!("whites" "Whites"),
            s!("blacks" "Blacks"),
            s!("texture" "Texture"),
            s!("clarity" "Clarity"),
            s!("dehaze" "Dehaze"),
            s!("vibrance" "Vibrance"),
            s!("saturation" "Saturation"),
        ],
    },
    Group {
        name: "Tone curve",
        specs: &[
            s!("curve_shadows" "Shadows"),
            s!("curve_darks" "Darks"),
            s!("curve_lights" "Lights"),
            s!("curve_highlights" "Highlights"),
        ],
    },
    Group {
        name: "Colour mixer",
        specs: &[
            s!("hue0" "Red hue"),
            s!("hue1" "Orange hue"),
            s!("hue2" "Yellow hue"),
            s!("hue3" "Green hue"),
            s!("hue4" "Aqua hue"),
            s!("hue5" "Blue hue"),
            s!("hue6" "Purple hue"),
            s!("hue7" "Magenta hue"),
            s!("sat0" "Red saturation"),
            s!("sat1" "Orange saturation"),
            s!("sat2" "Yellow saturation"),
            s!("sat3" "Green saturation"),
            s!("sat4" "Aqua saturation"),
            s!("sat5" "Blue saturation"),
            s!("sat6" "Purple saturation"),
            s!("sat7" "Magenta saturation"),
            s!("lum0" "Red luminance"),
            s!("lum1" "Orange luminance"),
            s!("lum2" "Yellow luminance"),
            s!("lum3" "Green luminance"),
            s!("lum4" "Aqua luminance"),
            s!("lum5" "Blue luminance"),
            s!("lum6" "Purple luminance"),
            s!("lum7" "Magenta luminance"),
        ],
    },
    Group {
        name: "Colour grading",
        specs: &[
            s!("grade_sh_hue" "Shadows", 0.0, 360.0, 0.0),
            s!("grade_sh_sat" "", 0.0, 100.0, 0.0),
            s!("grade_sh_lum" "Shadow luminance"),
            s!("grade_mid_hue" "Midtones", 0.0, 360.0, 0.0),
            s!("grade_mid_sat" "", 0.0, 100.0, 0.0),
            s!("grade_mid_lum" "Midtone luminance"),
            s!("grade_hi_hue" "Highlights", 0.0, 360.0, 0.0),
            s!("grade_hi_sat" "", 0.0, 100.0, 0.0),
            s!("grade_hi_lum" "Highlight luminance"),
            s!("grade_all_hue" "Global", 0.0, 360.0, 0.0),
            s!("grade_all_sat" "", 0.0, 100.0, 0.0),
            s!("grade_all_lum" "Global luminance"),
            s!("grade_balance" "Balance"),
            s!("grade_blend" "Blending", 0.0, 100.0, 50.0),
        ],
    },
    Group {
        name: "Detail",
        specs: &[
            s!("sharpen" "Sharpening", 0.0, 150.0, 0.0),
            s!("sharpen_radius" "Radius", 0.5, 3.0, 1.0, 1),
            s!("sharpen_detail" "Detail", 0.0, 100.0, 25.0),
            s!("sharpen_mask" "Masking", 0.0, 100.0, 0.0),
            s!("nr_luma" "Luminance noise", 0.0, 100.0, 0.0),
            s!("nr_color" "Colour noise", 0.0, 100.0, 0.0),
            s!("hot_pixels" "Hot pixel removal", 0.0, 100.0, 0.0),
        ],
    },
    Group {
        name: "Optics",
        specs: &[
            s!("distortion" "Distortion"),
            s!("ca_red" "Red / cyan fringe"),
            s!("ca_blue" "Blue / yellow fringe"),
            s!("defringe" "Defringe", 0.0, 100.0, 0.0),
            s!("lens_vignette" "Vignetting"),
        ],
    },
    Group {
        name: "Geometry",
        specs: &[
            s!("rotate" "Straighten", -45.0, 45.0, 0.0, 2),
            s!("vertical" "Vertical"),
            s!("horizontal" "Horizontal"),
            s!("aspect" "Aspect"),
            s!("scale" "Scale", 50.0, 200.0, 100.0),
            s!("shift_x" "Offset X"),
            s!("shift_y" "Offset Y"),
        ],
    },
    Group {
        name: "Effects",
        specs: &[
            s!("vignette" "Vignette"),
            s!("vignette_mid" "Vignette midpoint", 0.0, 100.0, 50.0),
            s!("grain" "Grain", 0.0, 100.0, 0.0),
            s!("grain_size" "Grain size", 1.0, 6.0, 1.5, 1),
            s!("lut_strength" "LUT strength", 0.0, 100.0, 100.0),
        ],
    },
    Group {
        name: "Calibration",
        specs: &[
            s!("cal_shadow_tint" "Shadow tint"),
            s!("cal_r_hue" "Red primary hue"),
            s!("cal_r_sat" "Red primary saturation"),
            s!("cal_g_hue" "Green primary hue"),
            s!("cal_g_sat" "Green primary saturation"),
            s!("cal_b_hue" "Blue primary hue"),
            s!("cal_b_sat" "Blue primary saturation"),
        ],
    },
];

/// What a local adjustment can change.
pub const LOCAL: [&str; 13] = [
    "exposure",
    "contrast",
    "highlights",
    "shadows",
    "whites",
    "blacks",
    "temp",
    "tint",
    "saturation",
    "texture",
    "clarity",
    "dehaze",
    "local_sharp",
];

pub static LOCAL_SHARP: Spec = s!("local_sharp" "Sharpness");

pub fn spec(id: &str) -> Option<&'static Spec> {
    if id == "local_sharp" {
        return Some(&LOCAL_SHARP);
    }
    GROUPS.iter().flat_map(|g| g.specs).find(|s| s.id == id)
}

/// Rendering styles made for this program; they are not reproductions of any camera maker's looks.
pub const PROFILES: [&str; 5] = ["Linear", "Standard", "Vivid", "Soft", "Monochrome"];

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub enum Shape {
    /// Full effect at `from`, none at `to`.
    Linear { from: [f32; 2], to: [f32; 2] },
    /// Centre, radii and rotation in degrees; `feather` 0..1. Radii are fractions of the longer edge.
    Radial {
        center: [f32; 2],
        radius: [f32; 2],
        angle: f32,
        feather: f32,
    },
    /// Dabs of x, y, radius, strength; negative strength erases.
    Brush { dabs: Vec<[f32; 4]>, hardness: f32 },
    /// By brightness and hue of the photo itself. `hue_width` 180 accepts every hue.
    Range {
        low: f32,
        high: f32,
        soft: f32,
        hue: f32,
        hue_width: f32,
    },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum Join {
    Add,
    Subtract,
    Intersect,
}

/// A mask with its own settings. Coordinates are fractions of the uncropped photo, so masks survive cropping.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Local {
    pub name: String,
    pub enabled: bool,
    pub invert: bool,
    pub parts: Vec<(Join, Shape)>,
    pub values: BTreeMap<String, f32>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    pub version: u32,
    /// Only values that differ from their default.
    pub values: BTreeMap<String, f32>,
    /// Index into [`PROFILES`]; `None` picks one by file type.
    pub profile: Option<usize>,
    /// All, red, green, blue.
    pub curves: [CurvePoints; 4],
    /// Name and contents of a 3D LUT.
    pub lut: Option<std::sync::Arc<Cube>>,
    pub locals: Vec<Local>,
    /// Left, top, right, bottom as fractions.
    pub crop: [f64; 4],
}

impl Default for Settings {
    fn default() -> Self {
        let line = || vec![[0.0, 0.0], [1.0, 1.0]];
        Self {
            version: 1,
            values: BTreeMap::new(),
            profile: None,
            curves: [line(), line(), line(), line()],
            lut: None,
            locals: Vec::new(),
            crop: [0.0, 0.0, 1.0, 1.0],
        }
    }
}

impl Settings {
    pub fn get(&self, id: &str) -> f32 {
        self.values
            .get(id)
            .copied()
            .unwrap_or_else(|| spec(id).map_or(0.0, |s| s.default))
    }
    pub fn set(&mut self, id: &str, v: f32) {
        let Some(s) = spec(id) else { return };
        let v = if v.is_finite() {
            v.clamp(s.min, s.max)
        } else {
            s.default
        };
        if v == s.default {
            self.values.remove(id);
        } else {
            self.values.insert(id.into(), v);
        }
    }
    /// Take over some groups from another photo's settings; the rest stays.
    pub fn paste(&mut self, from: &Settings, groups: &[&str]) {
        for g in GROUPS.iter().filter(|g| groups.contains(&g.name)) {
            for s in g.specs {
                self.set(s.id, from.get(s.id));
            }
            match g.name {
                "Basic" => self.profile = from.profile,
                "Tone curve" => self.curves = from.curves.clone(),
                "Effects" => self.lut = from.lut.clone(),
                "Geometry" => self.crop = from.crop,
                _ => {}
            }
        }
        if groups.contains(&"Masks") {
            self.locals = from.locals.clone();
        }
    }
    pub fn is_default(&self) -> bool {
        *self
            == Self {
                version: self.version,
                ..Default::default()
            }
    }
}

/// Where a pixel of the developed picture comes from.
#[derive(Clone)]
pub struct Geometry {
    /// Size of the whole photo and of the result.
    pub src: (f64, f64),
    pub out: (u32, u32),
    inverse: Mat3,
    forward: Mat3,
    /// Radial distortion and the extra scale of red and blue.
    pub k: f64,
    pub ca: [f64; 3],
    pub plain: bool,
}

impl Geometry {
    pub fn new(s: &Settings, w: u32, h: u32) -> Self {
        let (fw, fh) = (w as f64, h as f64);
        let g = |id: &str| s.get(id) as f64;
        let c = s.crop;
        let (x0, y0) = (c[0].clamp(0.0, 1.0) * fw, c[1].clamp(0.0, 1.0) * fh);
        let ow = ((c[2].clamp(0.0, 1.0) * fw - x0).round()).max(1.0);
        let oh = ((c[3].clamp(0.0, 1.0) * fh - y0).round()).max(1.0);
        let z = g("scale") / 100.0;
        let aspect = 2f64.powf(g("aspect") / 200.0);
        // Perspective about the centre, in units of the longer edge.
        let e = fw.max(fh);
        let persp = Mat3([
            1.0,
            0.0,
            0.0,
            0.0,
            1.0,
            0.0,
            g("horizontal") / 100.0 * 0.6 / e,
            g("vertical") / 100.0 * 0.6 / e,
            1.0,
        ]);
        let m = Mat3::translate(
            fw / 2.0 + g("shift_x") / 100.0 * fw / 2.0,
            fh / 2.0 + g("shift_y") / 100.0 * fh / 2.0,
        )
        .then_after(&Mat3::scale(z * aspect, z / aspect))
        .then_after(&Mat3::rotate(g("rotate")))
        .then_after(&persp)
        .then_after(&Mat3::translate(-fw / 2.0, -fh / 2.0));
        let forward = Mat3::translate(-x0.round(), -y0.round()).then_after(&m);
        let ids = [
            "rotate",
            "vertical",
            "horizontal",
            "aspect",
            "scale",
            "shift_x",
            "shift_y",
            "distortion",
            "ca_red",
            "ca_blue",
        ];
        let still = ids.iter().all(|i| !s.values.contains_key(*i));
        Self {
            src: (fw, fh),
            out: (ow as u32, oh as u32),
            inverse: forward.inverse().unwrap_or(Mat3::IDENTITY),
            forward,
            k: g("distortion") / 100.0 * 0.25,
            ca: [
                1.0 + g("ca_red") / 100.0 * 0.003,
                1.0,
                1.0 + g("ca_blue") / 100.0 * 0.003,
            ],
            plain: still,
        }
    }
    /// Source position of an output position, before colour fringes are corrected.
    pub fn to_source(&self, x: f64, y: f64) -> (f64, f64) {
        let p = self.inverse.apply(x, y);
        if self.k == 0.0 {
            return p;
        }
        let (cx, cy) = (self.src.0 / 2.0, self.src.1 / 2.0);
        let r = cx.hypot(cy);
        let (dx, dy) = ((p.0 - cx) / r, (p.1 - cy) / r);
        let f = 1.0 + self.k * (dx * dx + dy * dy) - self.k.max(0.0);
        (cx + dx * f * r, cy + dy * f * r)
    }
    pub fn to_output(&self, x: f64, y: f64) -> (f64, f64) {
        if self.k == 0.0 {
            return self.forward.apply(x, y);
        }
        let (cx, cy) = (self.src.0 / 2.0, self.src.1 / 2.0);
        let r = cx.hypot(cy);
        let (tx, ty) = ((x - cx) / r, (y - cy) / r);
        let (mut dx, mut dy) = (tx, ty);
        for _ in 0..12 {
            let f = 1.0 + self.k * (dx * dx + dy * dy) - self.k.max(0.0);
            (dx, dy) = (tx / f, ty / f);
        }
        self.forward.apply(cx + dx * r, cy + dy * r)
    }
}
