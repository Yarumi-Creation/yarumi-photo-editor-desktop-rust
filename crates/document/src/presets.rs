//! Named brushes: the collection that comes with the program, files of one's own, and pictures of their strokes.

use crate::brush::{Brush, Engine, Grain, Link, Sensor, Stamp, Steady, Target, Tip};
use crate::paint::{Mode, Stroke};
use crate::steady::Sample;
use crate::{Depth, Raster, Rect, TileMap};
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Preset {
    pub name: String,
    pub category: String,
    pub tags: Vec<String>,
    /// Which tool it belongs to: `brush`, `eraser`, `smudge` or `mixer`.
    pub tool: String,
    pub brush: Brush,
    /// Counts up on every change; the versions before are kept in `older`, latest last.
    pub version: u32,
    pub older: Vec<Brush>,
}
impl Default for Preset {
    fn default() -> Self {
        Self {
            name: String::new(),
            category: "My brushes".into(),
            tags: Vec::new(),
            tool: "brush".into(),
            brush: Brush::default(),
            version: 1,
            older: Vec::new(),
        }
    }
}

const KEEP: usize = 12;

impl Preset {
    /// Replace the brush and keep the one before.
    pub fn change(&mut self, b: Brush) {
        if b != self.brush {
            self.older.push(std::mem::replace(&mut self.brush, b));
            if self.older.len() > KEEP {
                self.older.remove(0);
            }
            self.version += 1;
        }
    }
    /// Bring an older version back; the present one is kept too.
    pub fn restore(&mut self, i: usize) {
        if let Some(b) = self.older.get(i).cloned() {
            self.change(b);
        }
    }
    pub fn matches(&self, search: &str) -> bool {
        let all = format!("{} {} {}", self.name, self.category, self.tags.join(" ")).to_lowercase();
        search.to_lowercase().split_whitespace().all(|w| all.contains(w))
    }
}

/// Several presets in one file.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Bundle {
    pub yarumi_brushes: u32,
    pub presets: Vec<Preset>,
}
impl Bundle {
    pub fn write(presets: Vec<Preset>) -> Vec<u8> {
        let b = Bundle {
            yarumi_brushes: 1,
            presets,
        };
        serde_json::to_vec(&b).unwrap_or_default()
    }
    pub fn read(data: &[u8]) -> Result<Vec<Preset>, String> {
        let b: Bundle = serde_json::from_slice(data).map_err(|e| format!("This is not a brush file: {e}"))?;
        if b.yarumi_brushes > 1 {
            return Err("These brushes were made by a newer version".into());
        }
        Ok(b.presets)
    }
}

fn link(s: Sensor, t: Target, amount: f32) -> Link {
    Link::new(s, t, amount)
}

/// The brushes that come with the program. All were made for it.
pub fn collection() -> Vec<Preset> {
    use Sensor::*;
    use Target::*;
    let mut v = Vec::new();
    let mut put = |category: &str, tool: &str, tags: &str, list: Vec<(&str, Brush)>| {
        for (name, brush) in list {
            v.push(Preset {
                name: name.into(),
                category: category.into(),
                tags: tags.split(' ').map(String::from).collect(),
                tool: tool.into(),
                brush,
                ..Default::default()
            });
        }
    };
    let b = Brush::default;
    let lead = |size: f32, texture: f32, flow: f32| Brush {
        size,
        flow,
        hardness: 0.7,
        spacing: 0.12,
        texture,
        grain: Grain::Paper,
        links: vec![
            link(Pressure, Flow, 0.9),
            link(Pressure, Size, 0.25),
            link(Tilt, Texture, 0.3),
        ],
        ..b()
    };
    put(
        "Sketching",
        "brush",
        "pencil graphite drawing dry",
        vec![
            ("Pencil HB", lead(4.0, 0.75, 0.75)),
            ("Pencil 2H fine", lead(2.5, 0.7, 0.45)),
            ("Pencil 6B soft", lead(9.0, 0.9, 0.95)),
            (
                "Graphite side",
                Brush {
                    roundness: 0.35,
                    links: vec![
                        link(Pressure, Flow, 0.9),
                        link(TiltDirection, Angle, 1.0),
                        link(Tilt, Size, 0.6),
                    ],
                    ..lead(46.0, 1.0, 0.5)
                },
            ),
            (
                "Mechanical pencil",
                Brush {
                    hardness: 1.0,
                    links: vec![link(Pressure, Flow, 0.6)],
                    ..lead(2.0, 0.4, 0.9)
                },
            ),
            (
                "Blue pencil",
                Brush {
                    links: vec![link(Pressure, Flow, 0.8), link(Pressure, Size, 0.4)],
                    ..lead(6.0, 0.8, 0.6)
                },
            ),
            (
                "Construction line",
                Brush {
                    opacity: 0.4,
                    steady: Steady::Weighted,
                    smoothing: 0.4,
                    links: vec![link(Pressure, Flow, 0.7)],
                    ..lead(3.0, 0.5, 0.6)
                },
            ),
        ],
    );
    let coal = |size: f32, grain: Grain, texture: f32| Brush {
        size,
        tip: Tip::Chalk,
        flow: 0.55,
        hardness: 0.75,
        spacing: 0.08,
        texture,
        grain,
        grain_scale: 1.5,
        links: vec![link(Pressure, Flow, 0.9), link(Direction, Angle, 1.0)],
        ..b()
    };
    put(
        "Charcoal, chalk and pastel",
        "brush",
        "charcoal chalk pastel dry texture",
        vec![
            ("Charcoal stick", coal(34.0, Grain::Rough, 0.95)),
            (
                "Charcoal willow",
                Brush {
                    flow: 0.35,
                    angle_jitter: 0.1,
                    ..coal(16.0, Grain::Paper, 0.9)
                },
            ),
            (
                "Compressed charcoal",
                Brush {
                    flow: 0.95,
                    hardness: 0.9,
                    ..coal(24.0, Grain::Rough, 0.7)
                },
            ),
            (
                "Chalk",
                Brush {
                    hardness: 0.95,
                    ..coal(28.0, Grain::Paper, 1.0)
                },
            ),
            (
                "Soft pastel",
                Brush {
                    flow: 0.4,
                    grain_scale: 1.0,
                    light_jitter: 0.06,
                    ..coal(60.0, Grain::Paper, 0.8)
                },
            ),
            (
                "Oil pastel",
                Brush {
                    engine: Engine::Oil,
                    pigment: true,
                    wetness: 0.35,
                    opacity: 0.8,
                    flow: 0.8,
                    ..coal(38.0, Grain::Rough, 0.75)
                },
            ),
            (
                "Conté crayon",
                Brush {
                    tip: Tip::Square,
                    roundness: 0.5,
                    ..coal(20.0, Grain::Canvas, 0.85)
                },
            ),
        ],
    );
    let pen = |size: f32| Brush {
        size,
        hardness: 0.96,
        spacing: 0.04,
        steady: Steady::Weighted,
        smoothing: 0.25,
        corners: true,
        links: vec![link(Pressure, Size, 0.85)],
        ..b()
    };
    put(
        "Inking",
        "brush",
        "ink pen line comic manga calligraphy",
        vec![
            (
                "Technical pen",
                Brush {
                    links: Vec::new(),
                    ..pen(4.0)
                },
            ),
            ("G-pen", pen(9.0)),
            (
                "Mapping pen",
                Brush {
                    links: vec![Link {
                        curve: [0.1, 0.3, 0.6],
                        ..link(Pressure, Size, 0.9)
                    }],
                    ..pen(5.0)
                },
            ),
            (
                "Brush pen",
                Brush {
                    taper_in: 30.0,
                    taper_out: 60.0,
                    links: vec![link(Pressure, Size, 0.95), link(Speed, Size, -0.35)],
                    ..pen(22.0)
                },
            ),
            (
                "Tapered liner",
                Brush {
                    taper_in: 60.0,
                    taper_out: 90.0,
                    ..pen(7.0)
                },
            ),
            (
                "Curve-fitted liner",
                Brush {
                    steady: Steady::Bezier,
                    smoothing: 0.5,
                    ..pen(6.0)
                },
            ),
            (
                "Calligraphy nib",
                Brush {
                    roundness: 0.14,
                    angle: -40.0,
                    spacing: 0.02,
                    links: vec![link(Pressure, Size, 0.2)],
                    ..pen(26.0)
                },
            ),
            (
                "Turning nib",
                Brush {
                    roundness: 0.16,
                    spacing: 0.02,
                    links: vec![link(Pressure, Size, 0.3), link(Rotation, Angle, 1.0)],
                    ..pen(24.0)
                },
            ),
            (
                "Dry ink brush",
                Brush {
                    tip: Tip::Bristles,
                    texture: 0.6,
                    grain: Grain::Rough,
                    taper_out: 80.0,
                    links: vec![
                        link(Pressure, Size, 0.5),
                        link(Direction, Angle, 1.0),
                        link(Distance, Flow, -0.7),
                    ],
                    ..pen(40.0)
                },
            ),
        ],
    );
    let oil = |size: f32, wetness: f32, load: f32| Brush {
        size,
        engine: Engine::Oil,
        pigment: true,
        wetness,
        load,
        hardness: 0.85,
        spacing: 0.05,
        tip: Tip::Bristles,
        grain: Grain::Canvas,
        links: vec![link(Direction, Angle, 1.0), link(Pressure, Flow, 0.5)],
        ..b()
    };
    put(
        "Oil and acrylic",
        "brush",
        "oil acrylic paint wet mixing bristle",
        vec![
            ("Oil round", oil(42.0, 0.45, 0.7)),
            (
                "Oil flat",
                Brush {
                    tip: Tip::Square,
                    second: Some((Tip::Bristles, 1.0)),
                    roundness: 0.45,
                    angle: 90.0,
                    ..oil(60.0, 0.5, 0.6)
                },
            ),
            ("Oil dry brush", oil(70.0, 0.15, 0.12)),
            (
                "Oil thick",
                Brush {
                    light_jitter: 0.05,
                    ..oil(54.0, 0.2, 1.0)
                },
            ),
            (
                "Acrylic flat",
                Brush {
                    tip: Tip::Square,
                    roundness: 0.5,
                    angle: 90.0,
                    ..oil(56.0, 0.08, 0.5)
                },
            ),
            (
                "Acrylic round",
                Brush {
                    tip: Tip::Round,
                    ..oil(36.0, 0.1, 0.8)
                },
            ),
            (
                "Palette knife",
                Brush {
                    tip: Tip::Square,
                    roundness: 0.22,
                    angle: 90.0,
                    hardness: 1.0,
                    ..oil(64.0, 0.75, 0.35)
                },
            ),
        ],
    );
    let wash = |size: f32, opacity: f32, wetness: f32, texture: f32| Brush {
        size,
        opacity,
        wetness,
        texture,
        engine: Engine::Wash,
        grain: Grain::Paper,
        grain_scale: 1.5,
        hardness: 0.92,
        spacing: 0.06,
        flow: 0.7,
        links: vec![link(Pressure, Size, 0.6), link(Pressure, Flow, 0.4)],
        ..b()
    };
    put(
        "Watercolour",
        "brush",
        "watercolor watercolour wash wet glaze",
        vec![
            ("Watercolour round", wash(44.0, 0.55, 0.7, 0.2)),
            ("Wet wash", wash(130.0, 0.35, 1.0, 0.3)),
            ("Granulating wash", wash(90.0, 0.5, 0.7, 0.9)),
            (
                "Glaze",
                Brush {
                    flow: 1.0,
                    ..wash(80.0, 0.25, 0.0, 0.0)
                },
            ),
            (
                "Watercolour detail",
                Brush {
                    taper_out: 30.0,
                    ..wash(12.0, 0.75, 0.5, 0.1)
                },
            ),
            (
                "Dry watercolour",
                Brush {
                    tip: Tip::Bristles,
                    grain: Grain::Rough,
                    links: vec![link(Direction, Angle, 1.0), link(Pressure, Flow, 0.7)],
                    ..wash(60.0, 0.6, 0.3, 0.9)
                },
            ),
        ],
    );
    let air = |size: f32, flow: f32| Brush {
        size,
        flow,
        hardness: 0.0,
        spacing: 0.06,
        airbrush: true,
        links: vec![link(Pressure, Flow, 0.9)],
        ..b()
    };
    let spray = |size: f32, particles: u16, particle_size: f32| Brush {
        particles,
        particle_size,
        hardness: 0.6,
        spacing: 0.2,
        ..air(size, 0.6)
    };
    put(
        "Airbrush and spray",
        "brush",
        "airbrush spray soft particle",
        vec![
            ("Airbrush soft", air(160.0, 0.08)),
            ("Airbrush dense", air(70.0, 0.25)),
            ("Spray can", spray(110.0, 40, 0.035)),
            (
                "Splatter",
                Brush {
                    tip: Tip::Splatter,
                    spacing: 0.7,
                    angle_jitter: 1.0,
                    size_jitter: 0.5,
                    scatter: 0.4,
                    airbrush: false,
                    ..air(90.0, 1.0)
                },
            ),
            ("Fine mist", spray(200.0, 90, 0.012)),
            (
                "Snow and sparks",
                Brush {
                    light_jitter: 0.4,
                    spacing: 0.5,
                    ..spray(220.0, 6, 0.06)
                },
            ),
        ],
    );
    let block = |size: f32, hardness: f32| Brush {
        size,
        hardness,
        spacing: 0.06,
        links: vec![link(Pressure, Flow, 0.6)],
        ..b()
    };
    put(
        "Illustration",
        "brush",
        "illustration colour paint shading",
        vec![
            ("Hard round", block(30.0, 0.95)),
            ("Soft round", block(60.0, 0.1)),
            (
                "Gouache",
                Brush {
                    tip: Tip::Chalk,
                    texture: 0.35,
                    grain: Grain::Paper,
                    pigment: true,
                    ..block(48.0, 0.9)
                },
            ),
            (
                "Flat marker",
                Brush {
                    tip: Tip::Square,
                    roundness: 0.4,
                    angle: -30.0,
                    opacity: 0.55,
                    links: Vec::new(),
                    blend: crate::BlendMode::Multiply,
                    ..block(34.0, 0.97)
                },
            ),
            (
                "Cel shading",
                Brush {
                    steady: Steady::Lazy,
                    smoothing: 0.25,
                    corners: true,
                    links: vec![link(Pressure, Size, 0.7)],
                    ..block(26.0, 0.97)
                },
            ),
            (
                "Hair strands",
                Brush {
                    tip: Tip::Bristles,
                    taper_in: 40.0,
                    taper_out: 120.0,
                    spacing: 0.03,
                    links: vec![link(Direction, Angle, 1.0), link(Pressure, Size, 0.6)],
                    ..block(34.0, 0.9)
                },
            ),
        ],
    );
    put(
        "Concept art",
        "brush",
        "concept texture environment foliage rock",
        vec![
            (
                "Block-in",
                Brush {
                    tip: Tip::Square,
                    texture: 0.4,
                    grain: Grain::Rough,
                    grain_scale: 3.0,
                    links: vec![link(Direction, Angle, 1.0), link(Pressure, Opacity, 0.5)],
                    ..block(90.0, 0.95)
                },
            ),
            (
                "Foliage",
                Brush {
                    tip: Tip::Splatter,
                    spacing: 0.25,
                    angle_jitter: 1.0,
                    size_jitter: 0.6,
                    scatter: 0.35,
                    hue_jitter: 0.08,
                    light_jitter: 0.25,
                    ..block(80.0, 0.9)
                },
            ),
            (
                "Rock face",
                Brush {
                    tip: Tip::Chalk,
                    second: Some((Tip::Splatter, 0.8)),
                    angle_jitter: 1.0,
                    light_jitter: 0.3,
                    spacing: 0.2,
                    grain: Grain::Rough,
                    texture: 0.6,
                    grain_scale: 2.0,
                    ..block(110.0, 0.9)
                },
            ),
            (
                "Clouds",
                Brush {
                    tip: Tip::Chalk,
                    flow: 0.12,
                    angle_jitter: 1.0,
                    size_jitter: 0.6,
                    scatter: 0.25,
                    spacing: 0.12,
                    ..block(170.0, 0.1)
                },
            ),
            (
                "Broken texture",
                Brush {
                    second: Some((Tip::Chalk, 0.35)),
                    texture: 0.8,
                    grain: Grain::Rough,
                    grain_scale: 4.0,
                    ..block(120.0, 0.7)
                },
            ),
            (
                "Speed lines",
                Brush {
                    tip: Tip::Bristles,
                    roundness: 0.8,
                    spacing: 0.02,
                    links: vec![link(Direction, Angle, 1.0)],
                    ..block(140.0, 1.0)
                },
            ),
        ],
    );
    let px = |size: f32| Brush {
        size,
        hardness: 1.0,
        engine: Engine::Pixel,
        tip: Tip::Square,
        pencil: true,
        corners: true,
        grain: Grain::Dither,
        ..b()
    };
    put(
        "Pixel art",
        "brush",
        "pixel sprite retro",
        vec![
            ("Pixel", px(1.0)),
            ("Pixel block 2", px(2.0)),
            ("Pixel block 4", px(4.0)),
            (
                "Pixel round 7",
                Brush {
                    tip: Tip::Round,
                    ..px(7.0)
                },
            ),
            (
                "Dither 25%",
                Brush {
                    texture: 0.75,
                    ..px(8.0)
                },
            ),
            (
                "Dither 50%",
                Brush {
                    texture: 0.5,
                    ..px(8.0)
                },
            ),
            (
                "Dither 75%",
                Brush {
                    texture: 0.25,
                    ..px(8.0)
                },
            ),
        ],
    );
    put(
        "Blending",
        "smudge",
        "smudge blend soften",
        vec![
            (
                "Finger",
                Brush {
                    opacity: 0.75,
                    ..block(40.0, 0.4)
                },
            ),
            (
                "Paper stump",
                Brush {
                    opacity: 0.6,
                    texture: 0.4,
                    grain: Grain::Paper,
                    ..block(26.0, 0.6)
                },
            ),
            (
                "Bristle blender",
                Brush {
                    tip: Tip::Bristles,
                    opacity: 0.85,
                    links: vec![link(Direction, Angle, 1.0)],
                    ..block(70.0, 0.8)
                },
            ),
        ],
    );
    put(
        "Blending",
        "mixer",
        "mixing blend colour",
        vec![(
            "Colour mixer",
            Brush {
                pigment: true,
                opacity: 0.6,
                ..block(46.0, 0.5)
            },
        )],
    );
    put(
        "Erasers",
        "eraser",
        "eraser rubber",
        vec![
            ("Hard eraser", block(40.0, 0.95)),
            ("Soft eraser", block(90.0, 0.0)),
            (
                "Kneaded eraser",
                Brush {
                    tip: Tip::Chalk,
                    flow: 0.3,
                    texture: 0.6,
                    grain: Grain::Paper,
                    ..block(44.0, 0.5)
                },
            ),
            ("Pixel eraser", px(1.0)),
        ],
    );
    v
}

/// What a stroke of the brush looks like, on `paper`, with the pen pressed harder in the middle.
pub fn preview(p: &Preset, width: u32, height: u32, ink: [f32; 3], paper: [f32; 3]) -> Raster {
    // Drawn larger and then reduced: every brush keeps its proportions, only huge and tiny ones are brought closer.
    let up = 2;
    let (w, h) = (width as i32 * up, height as i32 * up);
    let mut b = p.brush.clone();
    let k = (h as f32 * 0.42 / b.size.max(1.0)).min(if b.engine == Engine::Pixel { 1.0 } else { 3.0 });
    let k = if b.engine == Engine::Pixel { 1.0 } else { k };
    b.size *= k;
    b.taper_in = (b.taper_in * k).min(w as f32 * 0.25);
    b.taper_out = (b.taper_out * k).min(w as f32 * 0.3);
    b.symmetry = crate::brush::Symmetry::None;
    let canvas = Rect::new(0, 0, w, h);
    let mixes = p.tool == "smudge" || p.tool == "mixer";
    let base = if p.tool == "eraser" {
        TileMap::generate(Depth::U8, canvas, |_, _| [ink[0], ink[1], ink[2], 1.0])
    } else if mixes || b.engine == Engine::Oil {
        // Something to drag along and to pick up.
        TileMap::generate(Depth::U8, canvas, |x, _| {
            let on = (x * 6 / w) % 2 == 1;
            let c = if on { [0.93, 0.74, 0.2] } else { paper };
            [c[0], c[1], c[2], 1.0]
        })
    } else {
        TileMap::generate(Depth::U8, canvas, |_, _| [paper[0], paper[1], paper[2], 1.0])
    };
    let mode = match p.tool.as_str() {
        "eraser" => Mode::Erase,
        "smudge" => Mode::Smudge { paint: None },
        "mixer" => Mode::Smudge { paint: Some(ink) },
        _ => Mode::Paint(ink),
    };
    let mut s = Stroke::new(b, mode, base.clone(), Depth::U8, (0, 0), canvas, None, false);
    let n = 48;
    for i in 0..=n {
        let t = i as f32 / n as f32;
        s.push(Sample {
            x: w as f32 * (0.08 + 0.84 * t),
            y: h as f32 * (0.5 - 0.2 * (t * std::f32::consts::TAU).sin()),
            pressure: (t * std::f32::consts::PI).sin().powf(0.7).max(0.05),
            tilt: 0.3,
            time: t as f64 * 0.8,
            rotation: t * 90.0,
            ..Default::default()
        });
    }
    s.finish();
    let mut m = base;
    m.set(s.take());
    let r = m.to_raster(canvas);
    let mut out = Raster::new(width, height);
    for (i, o) in out.data.iter_mut().enumerate() {
        let (x, y) = ((i as u32 % width) as i32 * up, (i as u32 / width) as i32 * up);
        let mut sum = [0.0f32; 3];
        for (dx, dy) in [(0, 0), (1, 0), (0, 1), (1, 1)] {
            let q = r.clamped(x + dx, y + dy);
            (0..3).for_each(|j| sum[j] += (q[j] * q[3] + paper[j] * (1.0 - q[3])) / 4.0);
        }
        *o = [sum[0], sum[1], sum[2], 1.0];
    }
    out
}

/// Read a MyPaint brush (`.myb`, version 3). Notes tell what has no counterpart here.
pub fn from_mypaint(name: &str, text: &str) -> Result<(Preset, Vec<String>), String> {
    use Sensor as S;
    use Target as T;
    let v: serde_json::Value = serde_json::from_str(text).map_err(|e| format!("This is not a MyPaint brush: {e}"))?;
    let set = v
        .get("settings")
        .and_then(|s| s.as_object())
        .ok_or("This is not a MyPaint brush of version 3")?;
    let base = |id: &str, or: f64| {
        set.get(id)
            .and_then(|s| s.get("base_value"))
            .and_then(|v| v.as_f64())
            .filter(|v| v.is_finite())
            .unwrap_or(or) as f32
    };
    let radius = base("radius_logarithmic", 2.0).clamp(-2.0, 6.0).exp();
    let per = (base("dabs_per_actual_radius", 2.0) + base("dabs_per_basic_radius", 0.0)).max(0.2);
    let mut b = Brush {
        size: (radius * 2.0).clamp(1.0, 1000.0),
        hardness: base("hardness", 0.8).clamp(0.0, 1.0),
        flow: base("opaque", 1.0).clamp(0.0, 1.0),
        // Two dabs per radius is a dab every quarter of the size.
        spacing: (0.5 / per).clamp(0.01, 1.0),
        roundness: (1.0 / base("elliptical_dab_ratio", 1.0).max(1.0)).clamp(0.02, 1.0),
        angle: base("elliptical_dab_angle", 0.0),
        scatter: base("offset_by_random", 0.0).max(0.0) * 0.5,
        size_jitter: base("radius_by_random", 0.0).clamp(0.0, 1.0),
        smoothing: (base("slow_tracking", 0.0) / 10.0).clamp(0.0, 1.0),
        ..Default::default()
    };
    let smudge = base("smudge", 0.0);
    if smudge > 0.0 {
        b.engine = Engine::Oil;
        b.wetness = smudge.clamp(0.0, 1.0);
        b.pigment = base("paint_mode", 0.0) > 0.5;
    }
    if base("eraser", 0.0) > 0.5 {
        b.engine = Engine::Stamp;
    }
    let mut notes = Vec::new();
    for (id, target) in [
        ("radius_logarithmic", T::Size),
        ("opaque", T::Flow),
        ("opaque_multiply", T::Flow),
        ("hardness", T::Hardness),
        ("smudge", T::Wetness),
        ("elliptical_dab_angle", T::Angle),
        ("offset_by_random", T::Scatter),
        ("color_h", T::Hue),
        ("change_color_v", T::Light),
    ] {
        let Some(inputs) = set.get(id).and_then(|s| s.get("inputs")).and_then(|i| i.as_object()) else {
            continue;
        };
        for (input, points) in inputs {
            let sensor = match input.as_str() {
                "pressure" => S::Pressure,
                "speed1" | "speed2" => S::Speed,
                "random" => S::Random,
                "stroke" => S::Distance,
                "direction" | "direction_angle" => S::Direction,
                "tilt_declination" => S::Tilt,
                "tilt_ascension" => S::TiltDirection,
                "barrel_rotation" => S::Rotation,
                other => {
                    notes.push(format!("\"{other}\" has no counterpart here and was left out"));
                    continue;
                }
            };
            let pts: Vec<(f32, f32)> = points
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(|p| Some((p.get(0)?.as_f64()? as f32, p.get(1)?.as_f64()? as f32)))
                .collect();
            let (Some(first), Some(last)) = (pts.first(), pts.last()) else {
                continue;
            };
            if last.0 <= first.0 {
                continue;
            }
            let at = |t: f32| {
                let x = first.0 + (last.0 - first.0) * t;
                pts.windows(2).find(|w| x <= w[1].0).map_or(last.1, |w| {
                    w[0].1 + (w[1].1 - w[0].1) * (x - w[0].0) / (w[1].0 - w[0].0).max(1e-6)
                })
            };
            // Their inputs add to the setting, some of them on a logarithmic scale; ours multiply.
            let real = |y: f32| match id {
                "radius_logarithmic" => y.exp(),
                "opaque_multiply" => y.max(0.0),
                "elliptical_dab_angle" => y,
                _ => (base(id, 0.0) + y).max(0.0),
            };
            let (a, z) = (real(at(0.0)), real(at(1.0)));
            if target == T::Angle {
                b.links.push(link(sensor, T::Angle, ((z - a) / 360.0).clamp(-1.0, 1.0)));
                continue;
            }
            let top = a.max(z);
            if top <= 1e-4 || (a - z).abs() < top * 0.01 {
                continue;
            }
            let amount = ((z - a) / top).clamp(-1.0, 1.0);
            let step = |t: f32| ((real(at(t)) - a) / (z - a)).clamp(0.0, 1.0);
            b.links.push(Link {
                sensor,
                target,
                amount,
                curve: [step(0.25), step(0.5), step(0.75)],
            });
            // The setting is meant for light pressure there and for full pressure here.
            match target {
                T::Size => b.size = (b.size * top).clamp(1.0, 1000.0),
                T::Flow if id == "opaque" => b.flow = top.min(1.0),
                _ => {}
            }
        }
    }
    let p = Preset {
        name: name.into(),
        category: "MyPaint".into(),
        tags: vec!["mypaint".into(), "imported".into()],
        tool: if base("eraser", 0.0) > 0.5 { "eraser" } else { "brush" }.into(),
        brush: b,
        ..Default::default()
    };
    notes.sort();
    notes.dedup();
    Ok((p, notes))
}

/// Read the tip in a GIMP brush (`.gbr`, versions 1 and 2) with its name and spacing.
pub fn from_gbr(data: &[u8]) -> Result<Preset, String> {
    let bad = "This is not a GIMP brush";
    let at = |i: usize| {
        data.get(i * 4..i * 4 + 4)
            .map(|b| u32::from_be_bytes([b[0], b[1], b[2], b[3]]))
            .ok_or(bad)
    };
    let (head, version, w, h, bytes) = (at(0)? as usize, at(1)?, at(2)?, at(3)?, at(4)?);
    let name_at = match version {
        1 => 20,
        2 if data.get(20..24) == Some(b"GIMP") => 28,
        _ => return Err(bad.into()),
    };
    let name = data.get(name_at..head).ok_or(bad)?;
    let name = String::from_utf8_lossy(name).trim_end_matches('\0').trim().to_string();
    let n = (w as usize)
        .checked_mul(h as usize)
        .and_then(|n| n.checked_mul(bytes as usize))
        .ok_or(bad)?;
    let px = head.checked_add(n).and_then(|e| data.get(head..e)).ok_or(bad)?;
    let tip = Stamp::new(w, h, px.to_vec()).ok_or("The tip is larger than 1024 pixels or in an unknown form")?;
    let spacing = if version == 2 { at(6)? as f32 / 100.0 } else { 0.25 };
    Ok(Preset {
        name: if name.is_empty() { "GIMP brush".into() } else { name },
        category: "GIMP".into(),
        tags: vec!["gimp".into(), "imported".into()],
        brush: Brush {
            size: w.max(h) as f32,
            spacing: spacing.clamp(0.01, 10.0),
            tip: Tip::Image,
            tip_image: Some(tip),
            ..Default::default()
        },
        ..Default::default()
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_brush_of_the_collection_leaves_a_mark_of_its_own() {
        let all = collection();
        assert!(all.len() >= 60, "{}", all.len());
        let mut seen: Vec<(String, Vec<[f32; 4]>)> = Vec::new();
        for p in &all {
            let r = preview(p, 90, 30, [0.1, 0.12, 0.3], [1.0; 3]);
            let spread = r
                .data
                .iter()
                .map(|c| c[0])
                .fold((1.0f32, 0.0f32), |m, v| (m.0.min(v), m.1.max(v)));
            assert!(spread.1 - spread.0 > 0.04, "{} leaves nothing: {spread:?}", p.name);
            assert!(!seen.iter().any(|(_, o)| *o == r.data), "{} is a twin", p.name);
            assert!(!seen.iter().any(|(n, _)| *n == p.name), "{} is there twice", p.name);
            seen.push((p.name.clone(), r.data));
        }
        assert!(all[0].matches("graphite hb") && !all[0].matches("oil"));
        let back = Bundle::read(&Bundle::write(all.clone())).unwrap();
        assert_eq!(back, all);
        assert!(Bundle::read(b"{}").is_err());
    }

    #[test]
    fn versions_are_kept_and_come_back() {
        let mut p = Preset::default();
        for i in 1..=20 {
            p.change(Brush {
                size: i as f32,
                ..Default::default()
            });
        }
        assert_eq!((p.version, p.older.len()), (21, KEEP));
        p.restore(KEEP - 1);
        assert_eq!((p.brush.size, p.older.last().unwrap().size), (19.0, 20.0));
    }

    #[test]
    fn foreign_brushes_are_understood_or_refused() {
        let t = r#"{"version":3,"settings":{
            "radius_logarithmic":{"base_value":1.0,"inputs":{"pressure":[[0,-1.0],[1,0.5]],"wheel":[[0,0],[1,1]]}},
            "opaque":{"base_value":0.8,"inputs":{}},"hardness":{"base_value":0.4,"inputs":{}},
            "elliptical_dab_ratio":{"base_value":4.0,"inputs":{}},"smudge":{"base_value":0.5,"inputs":{}}}}"#;
        let (p, notes) = from_mypaint("x", t).unwrap();
        assert!((p.brush.size - 2.0 * 1.5f32.exp()).abs() < 0.01, "{}", p.brush.size);
        assert_eq!(
            (p.brush.hardness, p.brush.roundness, p.brush.engine),
            (0.4, 0.25, Engine::Oil)
        );
        assert_eq!((p.brush.links.len(), notes.len()), (1, 1));
        // At no pressure the radius is e^-1.5 of the full one.
        assert!((1.0 - p.brush.links[0].amount - (-1.5f32).exp()).abs() < 0.01);
        assert!(from_mypaint("x", "{}").is_err());
        let mut g = Vec::new();
        for v in [34u32, 2, 3, 2, 1] {
            g.extend(v.to_be_bytes());
        }
        g.extend(b"GIMP");
        g.extend(20u32.to_be_bytes());
        g.extend(b"Leaf\0\0");
        g.extend([0, 128, 255, 255, 128, 0]);
        let p = from_gbr(&g).unwrap();
        assert_eq!((p.name.as_str(), p.brush.size, p.brush.spacing), ("Leaf", 3.0, 0.2));
        assert!(from_gbr(&g[..36]).is_err() && from_gbr(b"").is_err());
    }
}
