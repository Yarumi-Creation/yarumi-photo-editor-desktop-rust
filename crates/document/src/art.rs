//! Vector drawings: the tree of editable objects one layer keeps. Only data and tree operations live here; outlines,
//! drawing and SVG are in `yarumi-vector`.
//!
//! Objects are shared through `Arc`, so a change copies only the objects above it and history stays small.
//! All lengths are in the drawing's own units; [`crate::layer::Source::xform`] maps them to pixels.

use crate::kit::KitId;
use crate::{BlendMode, Rgba};
use serde::{Deserialize, Serialize};
use std::collections::HashSet;
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering::Relaxed};

pub type ObjectId = u64;
/// `[a b c d e f]` as in SVG: `x' = a x + c y + e`, `y' = b x + d y + f`.
pub type Affine = [f64; 6];
pub const STILL: Affine = [1.0, 0.0, 0.0, 1.0, 0.0, 0.0];

/// Groups inside groups deeper than this are refused: project files are JSON, whose reader stops at 128 levels.
pub const MAX_DEPTH: usize = 32;

fn yes() -> bool {
    true
}
fn one() -> f32 {
    1.0
}
fn is_one(v: &f32) -> bool {
    *v == 1.0
}
fn still() -> Affine {
    STILL
}
fn is_still(a: &Affine) -> bool {
    *a == STILL
}
fn normal() -> BlendMode {
    BlendMode::Normal
}
fn is_normal(b: &BlendMode) -> bool {
    *b == BlendMode::Normal
}
fn is_true(b: &bool) -> bool {
    *b
}
fn is_false(b: &bool) -> bool {
    !*b
}

#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
pub struct Art {
    /// Bottom to top.
    pub objects: Vec<Arc<Object>>,
    #[serde(default)]
    pub next_id: ObjectId,
    /// How the SVG file this came from described its page, so it can be written the same way.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub page: Option<Page>,
    #[serde(skip)]
    pub last: Last,
}

/// Where the last object was found on the upper levels. Only a hint for the next search, whatever changed since.
#[derive(Debug, Default)]
pub struct Last([AtomicUsize; 4]);
impl Clone for Last {
    fn clone(&self) -> Self {
        Self::default()
    }
}
impl PartialEq for Last {
    fn eq(&self, _: &Self) -> bool {
        true
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Page {
    /// Attributes of the root element: `width`, `height`, `viewBox` and what else was there.
    pub attrs: Vec<(String, String)>,
    /// Canvas and layer transform the attributes stand for; they no longer hold once these change.
    pub canvas: [u32; 2],
    pub xform: [f64; 9],
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Object {
    #[serde(default)]
    pub id: ObjectId,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub name: String,
    #[serde(default = "yes", skip_serializing_if = "is_true")]
    pub visible: bool,
    #[serde(default, skip_serializing_if = "is_false")]
    pub locked: bool,
    /// To the coordinates of the object around it.
    #[serde(default = "still", skip_serializing_if = "is_still")]
    pub xform: Affine,
    #[serde(default = "one", skip_serializing_if = "is_one")]
    pub opacity: f32,
    #[serde(default = "normal", skip_serializing_if = "is_normal")]
    pub blend: BlendMode,
    pub kind: Kind,
    /// Makes a group one shape out of what it holds, drawn with the group's own fills and strokes.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub combine: Option<Combine>,
    /// Makes a group draw something generated from what it holds, for as long as this is here.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub make: Option<Arc<Make>>,
    /// The symbol of the document a group is a copy of.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub symbol: Option<KitId>,
    /// The style its fills and strokes come from.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub style: Option<KitId>,
    /// Fills and strokes, bottom first.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub looks: Vec<Look>,
    /// Live changes to its outlines, then to its pixels, in order. The object itself stays as it is.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub effects: Vec<Effect>,
    /// Only what lies inside this object's outlines is shown. In this object's own coordinates.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub clip: Option<Arc<Object>>,
    /// Shown as strongly as this is bright.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mask: Option<Arc<Object>>,
    /// SVG attributes without a meaning here, kept for writing them back.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub attrs: Vec<(String, String)>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub outputs: Vec<crate::kit::Output>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum Combine {
    Unite,
    Intersect,
    /// The lowest without all above it.
    Subtract,
    /// Where an odd number of shapes lie.
    Exclude,
}

/// What a group generates.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub enum Make {
    /// Shapes between each object and the next. Along a line, the topmost object is that line and is not shown.
    Blend { steps: u32, along: bool },
    /// Everything in the group again and again.
    Copies(Copies),
    /// Drawn from its own table; the group holds nothing.
    Chart(Chart),
}
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub enum Copies {
    /// `x` and `y` go from one copy to the next, `shift` moves every other row by a share of `x`.
    Grid {
        columns: u32,
        rows: u32,
        x: f64,
        y: f64,
        shift: f64,
    },
    /// Around a middle `r` below the first copy.
    Ring { n: u32, r: f64, sweep: f64, turn: bool },
    /// To the right, below, or both, with a gap between.
    Mirror { across: bool, down: bool, gap: f64 },
    /// Along the topmost object, which is not shown.
    Line { n: u32, turn: bool },
}
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum ChartKind {
    Bars,
    Stacked,
    /// Bars from left to right.
    Across,
    Lines,
    Area,
    Pie,
    Donut,
    /// Each row a point: its first number across, the others up.
    Scatter,
    /// Boxes joined by arrows, from rows of "from, to, words".
    Flow,
    /// Boxes below the one they belong to, from rows of "name, above, words".
    Tree,
}
/// Lengths are in the object's own units.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Chart {
    pub kind: ChartKind,
    /// The table as text: a heading, then one row per line, split by tabs, semicolons or commas.
    pub table: String,
    pub w: f64,
    pub h: f64,
    /// For the first series, the second and so on, then from the start again.
    pub colors: Vec<Rgba>,
    /// Letters and axes.
    pub ink: Rgba,
    #[serde(default)]
    pub font: String,
    pub size: f64,
    #[serde(default)]
    pub title: String,
    pub legend: bool,
    /// The numbers beside what they are drawn as.
    pub values: bool,
    pub grid: bool,
    /// Between groups of bars, or between boxes, as a share of the room.
    pub gap: f64,
    /// The ends of the axis of values, instead of what fits the numbers.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub low: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub high: Option<f64>,
}
pub const MAX_STEPS: u32 = 200;
/// Longer tables are refused.
pub const MAX_TABLE: usize = 1 << 20;
impl Make {
    fn is_sound(&self) -> bool {
        let ok = |v: &[f64]| v.iter().all(|v| v.is_finite() && v.abs() < 1e9);
        match self {
            Make::Blend { steps, .. } => *steps <= MAX_STEPS,
            Make::Copies(Copies::Grid {
                columns,
                rows,
                x,
                y,
                shift,
            }) => columns.saturating_mul(*rows) <= MAX_COPIES && ok(&[*x, *y, *shift]),
            Make::Copies(Copies::Ring { n, r, sweep, .. }) => *n <= MAX_COPIES && ok(&[*r, *sweep]),
            Make::Copies(Copies::Mirror { gap, .. }) => ok(&[*gap]),
            Make::Copies(Copies::Line { n, .. }) => *n <= MAX_COPIES,
            Make::Chart(c) => {
                ok(&[c.w, c.h, c.size, c.gap, c.low.unwrap_or(0.0), c.high.unwrap_or(0.0)])
                    && c.table.len() <= MAX_TABLE
                    && c.colors.iter().chain([&c.ink]).flatten().all(|v| v.is_finite())
            }
        }
    }
    pub fn label(&self) -> &'static str {
        match self {
            Make::Blend { .. } => "Blend",
            Make::Copies(_) => "Copies",
            Make::Chart(c) if matches!(c.kind, ChartKind::Flow | ChartKind::Tree) => "Diagram",
            Make::Chart(_) => "Chart",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub enum Kind {
    Group(Vec<Arc<Object>>),
    Shape(Figure),
    /// A `yarumi_vector::TextSpec`; its own fill and outline are not used.
    Text(serde_json::Value),
    Picture(Picture),
}

/// An embedded PNG, JPEG, GIF or WebP file, drawn from the origin.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Picture {
    pub w: f64,
    pub h: f64,
    #[serde(with = "base64")]
    pub data: Arc<Vec<u8>>,
}

/// A point of a path with its two handles.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct Anchor {
    pub at: [f64; 2],
    pub before: [f64; 2],
    pub after: [f64; 2],
    #[serde(default, skip_serializing_if = "Joint::is_corner")]
    pub joint: Joint,
}

/// What a handle does to the one opposite.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum Joint {
    #[default]
    Corner,
    /// Keeps the direction, each handle with its own length.
    Smooth,
    /// The same direction and length.
    Mirrored,
}
impl Joint {
    fn is_corner(&self) -> bool {
        *self == Joint::Corner
    }
}

impl Anchor {
    pub fn corner(x: f64, y: f64) -> Self {
        Self {
            at: [x, y],
            before: [x, y],
            after: [x, y],
            joint: Joint::Corner,
        }
    }
    pub fn map(&self, f: impl Fn([f64; 2]) -> [f64; 2]) -> Self {
        Self {
            at: f(self.at),
            before: f(self.before),
            after: f(self.after),
            joint: self.joint,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
pub struct Contour {
    pub nodes: Vec<Anchor>,
    pub closed: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum CornerKind {
    Round,
    /// Cut off straight.
    Chamfer,
    /// Rounded inwards.
    Inverted,
}
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct Corner {
    pub size: f64,
    pub kind: CornerKind,
}
impl Default for Corner {
    fn default() -> Self {
        Self {
            size: 0.0,
            kind: CornerKind::Round,
        }
    }
}

/// What an arc's two ends are joined by.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum ArcEnds {
    Open,
    Chord,
    Pie,
}

/// Figures keep their numbers until they are turned into paths on request. They start at the origin.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub enum Figure {
    Rect {
        w: f64,
        h: f64,
        /// From the top left clockwise.
        corners: [Corner; 4],
    },
    Ellipse {
        w: f64,
        h: f64,
    },
    /// Part of an ellipse; degrees, clockwise from the right.
    Arc {
        w: f64,
        h: f64,
        start: f64,
        sweep: f64,
        ends: ArcEnds,
    },
    /// `inner` below 1 makes a star.
    Polygon {
        r: f64,
        sides: u32,
        inner: f64,
    },
    Line {
        x: f64,
        y: f64,
    },
    Spiral {
        r: f64,
        inner: f64,
        turns: f64,
    },
    Grid {
        w: f64,
        h: f64,
        columns: u32,
        rows: u32,
    },
    Path(Vec<Contour>),
}

impl Figure {
    pub fn label(&self) -> &'static str {
        match self {
            Figure::Rect { .. } => "Rectangle",
            Figure::Ellipse { .. } => "Ellipse",
            Figure::Arc { .. } => "Arc",
            Figure::Polygon { inner, .. } if *inner < 0.999 => "Star",
            Figure::Polygon { .. } => "Polygon",
            Figure::Line { .. } => "Line",
            Figure::Spiral { .. } => "Spiral",
            Figure::Grid { .. } => "Grid",
            Figure::Path(_) => "Path",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Look {
    #[serde(default = "yes", skip_serializing_if = "is_true")]
    pub on: bool,
    #[serde(default = "one", skip_serializing_if = "is_one")]
    pub opacity: f32,
    pub paint: Paint,
    pub place: Place,
    /// The swatch of the document the paint comes from.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub swatch: Option<KitId>,
}
impl Look {
    pub fn is_sound(&self) -> bool {
        self.sound(0)
    }
    fn sound(&self, depth: usize) -> bool {
        let ok = |v: &[f64]| v.iter().all(|v| v.is_finite() && v.abs() < 1e12);
        let part = |t: &Option<Tip>| {
            t.as_ref().is_none_or(|t| {
                ok(&[t.size])
                    && match &t.shape {
                        TipShape::Own(c) => path_sound(c),
                        _ => true,
                    }
            })
        };
        self.opacity.is_finite()
            && match &self.paint {
                Paint::Flat(c) => c.iter().all(|v| v.is_finite()),
                Paint::Ramp(r) => {
                    !r.stops.is_empty()
                        && ok(&r.xform)
                        && r.stops
                            .iter()
                            .all(|s| s.at.is_finite() && s.color.iter().all(|v| v.is_finite()))
                        && r.stops.is_sorted_by(|a, b| a.at <= b.at)
                        && r.focus.is_none_or(|f| ok(&f))
                }
                Paint::Net(n) => n.is_sound(),
                Paint::Tile(t) => {
                    ok(&[t.w, t.h, t.shift])
                        && ok(&t.xform)
                        && t.step().iter().all(|v| *v > 1e-6 && *v < 1e9)
                        // These lie deeper in the file than what a group holds.
                        && t.parts.iter().all(|o| o.sound(depth + 2))
                }
            }
            && self.pen().is_none_or(|p| {
                ok(&[p.width, p.miter, p.dash_offset])
                    && p.width >= 0.0
                    && ok(&p.dash)
                    && p.dash.iter().all(|d| *d >= 0.0)
                    && p.widths.iter().all(|w| ok(w) && w[1] >= 0.0)
                    && p.widths.is_sorted_by(|a, b| a[0] <= b[0])
                    && p.nib.is_none_or(|n| ok(&n))
                    && part(&p.start)
                    && part(&p.end)
                    && p.brush.as_ref().is_none_or(|b| {
                        ok(&[b.gap, b.stray, b.vary, b.turn]) && b.parts.iter().all(|o| o.sound(depth + 2))
                    })
            })
    }
    pub fn fill(paint: Paint) -> Self {
        Self {
            on: true,
            opacity: 1.0,
            paint,
            place: Place::Fill { evenodd: false },
            swatch: None,
        }
    }
    pub fn stroke(paint: Paint, pen: Pen) -> Self {
        Self {
            place: Place::Stroke(pen),
            ..Self::fill(paint)
        }
    }
    pub fn pen(&self) -> Option<&Pen> {
        match &self.place {
            Place::Stroke(p) => Some(p),
            Place::Fill { .. } => None,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Effect {
    #[serde(default = "yes", skip_serializing_if = "is_true")]
    pub on: bool,
    pub what: What,
}
/// Lengths are in the object's own units, angles in degrees clockwise.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub enum What {
    /// Grow, or shrink when negative.
    Offset {
        by: f64,
        join: Join,
    },
    /// Round every corner.
    Round {
        r: f64,
    },
    /// Move points at random, about every `step`.
    Roughen {
        size: f64,
        step: f64,
        smooth: bool,
        seed: u32,
    },
    Zigzag {
        size: f64,
        step: f64,
        smooth: bool,
    },
    /// Turned most in the middle.
    Twist {
        angle: f64,
    },
    /// Along x, waves of this length.
    Wave {
        size: f64,
        length: f64,
    },
    /// Blown up in the middle, or drawn in when negative.
    Bulge {
        by: f64,
    },
    /// Bent by a net. Its points are shares of the box, row by row, one more than cells each way.
    Net {
        cells: [u32; 2],
        points: Vec<[f64; 2]>,
    },
    /// Seen at an angle: where the corners of the box go, as shares of it, from the top left clockwise.
    Corners([[f64; 2]; 4]),
    /// Moved about the middle; with copies the object stays and each copy is moved once more than the last.
    Repeat {
        x: f64,
        y: f64,
        angle: f64,
        scale: f64,
        copies: u32,
    },
    /// The filters and styles that layers have. Their lengths are in pixels of the canvas.
    Pixels(crate::effects::Effect),
}
impl What {
    pub fn label(&self) -> &'static str {
        match self {
            What::Offset { .. } => "Offset",
            What::Round { .. } => "Round corners",
            What::Roughen { .. } => "Roughen",
            What::Zigzag { .. } => "Zigzag",
            What::Twist { .. } => "Twist",
            What::Wave { .. } => "Wave",
            What::Bulge { .. } => "Bulge",
            What::Net { .. } => "Warp",
            What::Corners(_) => "Perspective",
            What::Repeat { .. } => "Transform and repeat",
            What::Pixels(e) => e.kind.label(),
        }
    }
    fn is_sound(&self) -> bool {
        let v = match self {
            What::Offset { by, .. } | What::Bulge { by } => vec![*by],
            What::Round { r } => vec![*r],
            What::Roughen { size, step, .. } | What::Zigzag { size, step, .. } => vec![*size, *step],
            What::Twist { angle } => vec![*angle],
            What::Wave { size, length } => vec![*size, *length],
            What::Repeat {
                x,
                y,
                angle,
                scale,
                copies,
            } if *copies <= MAX_COPIES => vec![*x, *y, *angle, *scale],
            What::Repeat { .. } => return false,
            What::Net { cells: [c, r], points } => {
                if !(1..=16).contains(c) || !(1..=16).contains(r) || points.len() != ((c + 1) * (r + 1)) as usize {
                    return false;
                }
                points.iter().flatten().copied().collect()
            }
            What::Corners(q) => q.iter().flatten().copied().collect(),
            What::Pixels(e) => e.params.iter().map(|v| *v as f64).collect(),
        };
        v.iter().all(|v| v.is_finite() && v.abs() < 1e9)
    }
}
pub const MAX_COPIES: u32 = 1000;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub enum Place {
    Fill {
        #[serde(default, skip_serializing_if = "is_false")]
        evenodd: bool,
    },
    Stroke(Pen),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum Cap {
    #[default]
    Butt,
    Round,
    Square,
}
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum Join {
    #[default]
    Miter,
    Round,
    Bevel,
}
/// Where a stroke lies on a closed outline; open ones are always centred.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum Side {
    #[default]
    Center,
    Inside,
    Outside,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Pen {
    pub width: f64,
    pub cap: Cap,
    pub join: Join,
    pub miter: f64,
    /// Lengths of dashes and gaps in turn; empty for a solid line.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub dash: Vec<f64>,
    pub dash_offset: f64,
    pub side: Side,
    /// The same width on the page however the object is scaled.
    #[serde(skip_serializing_if = "is_false")]
    pub fixed: bool,
    /// Places along the line from 0 to 1, in order, and how much of the width it has there.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub widths: Vec<[f64; 2]>,
    /// A flat pen: its angle in degrees and how thin it is, from 0 to 1.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub nib: Option<[f64; 2]>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub start: Option<Tip>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub end: Option<Tip>,
    /// Drawn with these objects instead of a plain line.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub brush: Option<Arc<Brush>>,
}
/// What an open line ends with. Its size is a multiple of the line's width.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Tip {
    pub shape: TipShape,
    pub size: f64,
}
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub enum TipShape {
    Arrow,
    Open,
    Stealth,
    Circle,
    Square,
    Diamond,
    Bar,
    /// An outline of one's own that points to the right.
    Own(Vec<Contour>),
}
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum Laid {
    /// Once, as long as the line.
    #[default]
    Stretched,
    /// One after the other, bent along.
    Repeated,
    /// Strewn around the line without bending.
    Strewn,
}
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Brush {
    pub laid: Laid,
    /// Drawn from left to right along the line. Only outlines, fills and strokes count.
    pub parts: Vec<Arc<Object>>,
    /// In the stroke's colour instead of their own.
    pub tint: bool,
    /// Between two copies, in lengths of one.
    pub gap: f64,
    /// Chance, all from 0 to 1: away from the line, in size, in direction.
    pub stray: f64,
    pub vary: f64,
    pub turn: f64,
    pub seed: u32,
}
impl Default for Pen {
    fn default() -> Self {
        Self {
            width: 1.0,
            cap: Cap::Butt,
            join: Join::Miter,
            miter: 4.0,
            dash: Vec::new(),
            dash_offset: 0.0,
            side: Side::Center,
            fixed: false,
            widths: Vec::new(),
            nib: None,
            start: None,
            end: None,
            brush: None,
        }
    }
}

/// Colours are straight RGBA in the document's own colour space.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub enum Paint {
    Flat(Rgba),
    Ramp(Ramp),
    Tile(Arc<Tile>),
    Net(Arc<Net>),
}

/// A gradient over a net of points, each with its colour. In the coordinates of the painted object.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Net {
    pub cells: [u32; 2],
    /// Row by row, one more than cells each way.
    pub knots: Vec<Knot>,
}
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct Knot {
    pub at: [f64; 2],
    pub color: Rgba,
    /// From the point to its handles left, up, right and down; without them the lines are as smooth as they can be.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub arms: Option<[[f64; 2]; 4]>,
}
pub const MAX_NET: u32 = 32;
impl Net {
    pub fn index(&self, i: usize, j: usize) -> usize {
        j * (self.cells[0] as usize + 1) + i
    }
    pub fn is_sound(&self) -> bool {
        let ok = |v: &[f64]| v.iter().all(|v| v.is_finite() && v.abs() < 1e12);
        let [c, r] = self.cells;
        (1..=MAX_NET).contains(&c)
            && (1..=MAX_NET).contains(&r)
            && self.knots.len() == ((c + 1) * (r + 1)) as usize
            && self
                .knots
                .iter()
                .all(|k| ok(&k.at) && k.color.iter().all(|v| v.is_finite()) && k.arms.iter().flatten().all(|a| ok(a)))
    }
    /// The colour in the middle, where only one can be shown.
    pub fn sample(&self) -> Rgba {
        let n = self.knots.len().max(1) as f32;
        let sum = self
            .knots
            .iter()
            .fold([0.0; 4], |s: Rgba, k| std::array::from_fn(|i| s[i] + k.color[i]));
        sum.map(|v| v / n)
    }
}

/// Objects repeated over the plane.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Tile {
    /// What repeats: the area from the origin to here. Parts may reach over its edges.
    pub w: f64,
    pub h: f64,
    #[serde(default)]
    pub gap: [f64; 2],
    /// How far each row lies to the right of the one above, in lengths of a row's step.
    #[serde(default)]
    pub shift: f64,
    pub parts: Vec<Arc<Object>>,
    /// To the coordinates of the painted object.
    #[serde(default = "still")]
    pub xform: Affine,
}
impl Tile {
    /// From one copy to the next.
    pub fn step(&self) -> [f64; 2] {
        [self.w + self.gap[0], self.h + self.gap[1]]
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum RampKind {
    /// From x = 0 to x = 1.
    Linear,
    /// From the origin to the circle with radius 1.
    Radial,
    /// Once around the origin, clockwise from the right.
    Conic,
}
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum Spread {
    #[default]
    Pad,
    Repeat,
    Reflect,
}
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct Stop {
    pub at: f32,
    pub color: Rgba,
}

/// A gradient drawn in a unit space and placed in the object by `xform`, which also makes ellipses.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Ramp {
    pub kind: RampKind,
    /// At least one, in rising order.
    pub stops: Vec<Stop>,
    #[serde(default)]
    pub spread: Spread,
    pub xform: Affine,
    /// Where a radial gradient starts, in unit space.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub focus: Option<[f64; 2]>,
}

impl Ramp {
    /// Between two points of the object.
    pub fn between(a: [f64; 2], b: [f64; 2], stops: Vec<Stop>) -> Self {
        let d = [b[0] - a[0], b[1] - a[1]];
        Self {
            kind: RampKind::Linear,
            stops,
            spread: Spread::Pad,
            xform: [d[0], d[1], -d[1], d[0], a[0], a[1]],
            focus: None,
        }
    }
    /// The colour at a point in unit space.
    pub fn eval(&self, x: f64, y: f64) -> Rgba {
        let t = match self.kind {
            RampKind::Linear => x,
            RampKind::Conic => (y.atan2(x) / std::f64::consts::TAU).rem_euclid(1.0),
            RampKind::Radial => match self.focus {
                None => x.hypot(y),
                Some(f) => {
                    // Along the ray from the focus through the point to the unit circle.
                    let (dx, dy) = (x - f[0], y - f[1]);
                    let a = dx * dx + dy * dy;
                    let b = f[0] * dx + f[1] * dy;
                    let c = f[0] * f[0] + f[1] * f[1] - 1.0;
                    let k = (-b + (b * b - a * c).max(0.0).sqrt()) / a.max(1e-30);
                    if k > 0.0 { 1.0 / k } else { 0.0 }
                }
            },
        };
        self.color(t)
    }
    pub fn color(&self, t: f64) -> Rgba {
        let t = match self.spread {
            Spread::Pad => t.clamp(0.0, 1.0),
            Spread::Repeat => t.rem_euclid(1.0),
            Spread::Reflect => {
                let r = t.rem_euclid(2.0);
                if r > 1.0 { 2.0 - r } else { r }
            }
        } as f32;
        let Some(first) = self.stops.first() else {
            return [0.0; 4];
        };
        let i = self.stops.partition_point(|s| s.at <= t);
        if i == 0 {
            return first.color;
        }
        let a = self.stops[i - 1];
        let Some(b) = self.stops.get(i) else { return a.color };
        let k = (t - a.at) / (b.at - a.at).max(1e-9);
        std::array::from_fn(|n| a.color[n] + (b.color[n] - a.color[n]) * k)
    }
}

impl Object {
    pub fn new(kind: Kind) -> Self {
        Self {
            id: 0,
            name: String::new(),
            visible: true,
            locked: false,
            xform: STILL,
            opacity: 1.0,
            blend: BlendMode::Normal,
            kind,
            combine: None,
            make: None,
            symbol: None,
            style: None,
            looks: Vec::new(),
            effects: Vec::new(),
            clip: None,
            mask: None,
            attrs: Vec::new(),
            outputs: Vec::new(),
        }
    }
    pub fn label(&self) -> &'static str {
        match &self.kind {
            Kind::Group(_) if self.symbol.is_some() => "Symbol",
            Kind::Group(_) if self.combine.is_some() => "Combined shape",
            Kind::Group(_) => self.make.as_ref().map_or("Group", |m| m.label()),
            Kind::Shape(f) => f.label(),
            Kind::Text(_) => "Text",
            Kind::Picture(_) => "Picture",
        }
    }
    pub fn children(&self) -> &[Arc<Object>] {
        if let Kind::Group(c) = &self.kind { c } else { &[] }
    }
    /// Change every colour in the object and what belongs to it.
    pub fn recolor(&mut self, f: &impl Fn([f32; 3]) -> [f32; 3]) {
        let one = |c: &mut Rgba| {
            let n = f([c[0], c[1], c[2]]);
            c[..3].copy_from_slice(&n);
        };
        let all = |v: &mut Vec<Arc<Object>>| v.iter_mut().for_each(|o| Arc::make_mut(o).recolor(f));
        for l in &mut self.looks {
            match &mut l.paint {
                Paint::Flat(c) => one(c),
                Paint::Ramp(r) => r.stops.iter_mut().for_each(|s| one(&mut s.color)),
                Paint::Tile(t) => all(&mut Arc::make_mut(t).parts),
                Paint::Net(n) => Arc::make_mut(n).knots.iter_mut().for_each(|k| one(&mut k.color)),
            }
            if let Place::Stroke(Pen { brush: Some(b), .. }) = &mut l.place {
                all(&mut Arc::make_mut(b).parts);
            }
        }
        for e in &mut self.effects {
            if let What::Pixels(e) = &mut e.what {
                e.colors = e.colors.map(f);
            }
        }
        if let Some(Make::Chart(c)) = self.make.as_mut().map(Arc::make_mut) {
            c.colors.iter_mut().chain([&mut c.ink]).for_each(one);
        }
        // A mask's brightness is a number, not a colour that is seen: it stays.
        if let Kind::Group(c) = &mut self.kind {
            all(c);
        }
    }
    pub fn is_sound(&self) -> bool {
        self.sound(0)
    }
    fn sound(&self, depth: usize) -> bool {
        self.alone(depth) && self.children().iter().all(|o| o.sound(depth + 1))
    }
    /// The same without looking at what a group holds.
    fn alone(&self, depth: usize) -> bool {
        let ok = |v: &[f64]| v.iter().all(|v| v.is_finite() && v.abs() < 1e12);
        let figure = |f: &Figure| match f {
            Figure::Rect { w, h, corners } => ok(&[*w, *h]) && corners.iter().all(|c| ok(&[c.size])),
            Figure::Ellipse { w, h } => ok(&[*w, *h]),
            Figure::Grid { w, h, columns, rows } => ok(&[*w, *h]) && *columns <= 1000 && *rows <= 1000,
            Figure::Arc { w, h, start, sweep, .. } => ok(&[*w, *h, *start, *sweep]),
            Figure::Polygon { r, sides, inner } => ok(&[*r, *inner]) && (3..=1000).contains(sides),
            Figure::Line { x, y } => ok(&[*x, *y]),
            Figure::Spiral { r, inner, turns } => ok(&[*r, *inner, *turns]) && turns.abs() <= 1000.0,
            Figure::Path(c) => path_sound(c),
        };
        depth < MAX_DEPTH
            && ok(&self.xform)
            && self.opacity.is_finite()
            && self.looks.iter().all(|l| l.sound(depth))
            && self.effects.iter().all(|e| e.what.is_sound())
            && self.make.as_ref().is_none_or(|m| m.is_sound())
            && self.clip.iter().chain(&self.mask).all(|o| o.sound(depth + 1))
            && match &self.kind {
                Kind::Group(_) => true,
                Kind::Shape(f) => figure(f),
                Kind::Text(_) => true,
                Kind::Picture(p) => ok(&[p.w, p.h]),
            }
    }
}

fn path_sound(c: &[Contour]) -> bool {
    let ok = |v: &[f64]| v.iter().all(|v| v.is_finite() && v.abs() < 1e12);
    c.iter()
        .flat_map(|c| &c.nodes)
        .all(|n| ok(&n.at) && ok(&n.before) && ok(&n.after))
}

impl Art {
    /// Whether a drawing read from a file holds only values that can be worked with.
    pub fn is_sound(&self) -> bool {
        self.objects.iter().all(|o| o.sound(0))
    }
    /// Drop what cannot be worked with and make sure every number is used once.
    pub fn repair(&mut self) {
        // Leaves room to count on without overflowing.
        const LAST: ObjectId = 1 << 52;
        fn go(list: &mut Vec<Arc<Object>>, depth: usize, seen: &mut HashSet<ObjectId>, next: &mut ObjectId) {
            list.retain(|o| o.alone(depth));
            for o in list {
                if o.id == 0 || o.id > LAST || !seen.insert(o.id) {
                    *next += 1;
                    Arc::make_mut(o).id = *next;
                    seen.insert(*next);
                }
                if !o.children().is_empty()
                    && let Kind::Group(c) = &mut Arc::make_mut(o).kind
                {
                    go(c, depth + 1, seen, next);
                }
            }
        }
        let used = self.walk().into_iter().map(|(_, o)| o.id).filter(|i| *i <= LAST);
        let mut next = used.max().unwrap_or(0).max(self.next_id.min(LAST));
        go(&mut self.objects, 0, &mut HashSet::new(), &mut next);
        self.next_id = next;
    }
    /// Give an object and everything in it new numbers.
    pub fn number(&mut self, o: &mut Object) {
        self.next_id += 1;
        o.id = self.next_id;
        if let Kind::Group(c) = &mut o.kind {
            c.iter_mut().for_each(|c| self.number(Arc::make_mut(c)));
        }
    }
    /// Put an object on top of the drawing, or on top of a group.
    pub fn add(&mut self, mut o: Object, into: Option<ObjectId>) -> ObjectId {
        self.number(&mut o);
        let id = o.id;
        let o = Arc::new(o);
        match into.and_then(|g| self.get_mut(g)).map(|g| &mut g.kind) {
            Some(Kind::Group(c)) => c.push(o),
            _ => self.objects.push(o),
        }
        id
    }
    /// Where an object is: the groups around it, outermost first, and itself.
    pub fn trail(&self, id: ObjectId) -> Vec<&Arc<Object>> {
        let mut list = &self.objects[..];
        self.way(id)
            .into_iter()
            .map(|i| {
                let o = &list[i];
                list = o.children();
                o
            })
            .collect()
    }
    /// The place in each list on the way to an object; empty if there is none.
    fn way(&self, id: ObjectId) -> Vec<usize> {
        fn go(list: &[Arc<Object>], id: ObjectId, last: &[AtomicUsize], out: &mut Vec<usize>) -> bool {
            let (from, deeper) = match last.split_first() {
                Some((a, more)) => (a.load(Relaxed).min(list.len()), more),
                None => (0, last),
            };
            // Outwards from where the last one was, so that going through many objects in order takes no time.
            let mut order = (0..=list.len()).flat_map(|d| [Some(from + d), from.checked_sub(d + 1)]);
            order.any(|i| {
                let Some((i, o)) = i.and_then(|i| Some((i, list.get(i)?))) else {
                    return false;
                };
                out.push(i);
                let found = o.id == id || go(o.children(), id, deeper, out);
                if !found {
                    out.pop();
                } else if let Some(a) = last.first() {
                    a.store(i, Relaxed);
                }
                found
            })
        }
        let mut out = Vec::new();
        go(&self.objects, id, &self.last.0, &mut out);
        out
    }
    pub fn get(&self, id: ObjectId) -> Option<&Arc<Object>> {
        self.trail(id).pop()
    }
    /// The list an object is in, and its place there. Copies only the groups on the way.
    pub fn siblings_mut(&mut self, id: ObjectId) -> Option<(&mut Vec<Arc<Object>>, usize)> {
        let way = self.way(id);
        let (i, groups) = way.split_last()?;
        let mut list = &mut self.objects;
        for g in groups {
            let Kind::Group(c) = &mut Arc::make_mut(&mut list[*g]).kind else {
                return None;
            };
            list = c;
        }
        Some((list, *i))
    }
    pub fn get_mut(&mut self, id: ObjectId) -> Option<&mut Object> {
        let (list, i) = self.siblings_mut(id)?;
        Some(Arc::make_mut(&mut list[i]))
    }
    pub fn remove(&mut self, id: ObjectId) -> Option<Arc<Object>> {
        let (list, i) = self.siblings_mut(id)?;
        Some(list.remove(i))
    }
    /// Every object, top first, with its nesting level.
    pub fn walk(&self) -> Vec<(usize, &Arc<Object>)> {
        fn go<'a>(list: &'a [Arc<Object>], level: usize, out: &mut Vec<(usize, &'a Arc<Object>)>) {
            for o in list.iter().rev() {
                out.push((level, o));
                go(o.children(), level + 1, out);
            }
        }
        let mut out = Vec::new();
        go(&self.objects, 0, &mut out);
        out
    }
    /// Objects from a list, in drawing order, without those inside another of the list.
    pub fn outermost(&self, ids: &[ObjectId]) -> Vec<ObjectId> {
        fn go(list: &[Arc<Object>], ids: &HashSet<ObjectId>, out: &mut Vec<ObjectId>) {
            for o in list {
                if ids.contains(&o.id) {
                    out.push(o.id);
                } else {
                    go(o.children(), ids, out);
                }
            }
        }
        let mut out = Vec::new();
        go(&self.objects, &ids.iter().copied().collect(), &mut out);
        out
    }
    /// Objects from a list and everything inside them, top first.
    pub fn within(&self, ids: &[ObjectId]) -> Vec<&Arc<Object>> {
        let ids: HashSet<ObjectId> = ids.iter().copied().collect();
        let mut inside = None;
        let mut v = self.walk();
        v.retain(|(level, o)| {
            // What is deeper than a chosen one belongs to it, up to the next of the same level.
            if inside.is_some_and(|l| *level > l) {
                return true;
            }
            inside = ids.contains(&o.id).then_some(*level);
            inside.is_some()
        });
        v.into_iter().map(|(_, o)| o).collect()
    }
    /// Put objects into a new group where the topmost of them was. They must be in the same group, or lie freely.
    pub fn group(&mut self, ids: &[ObjectId]) -> Option<ObjectId> {
        let ids = self.outermost(ids);
        let top = *ids.last()?;
        let parent = |a: &Art, id| a.trail(id).iter().rev().nth(1).map(|o| o.id);
        let home = parent(self, top);
        if ids.iter().any(|i| parent(self, *i) != home) {
            return None;
        }
        self.next_id += 1;
        let id = self.next_id;
        let (list, _) = self.siblings_mut(top)?;
        let at = list.iter().position(|o| o.id == top)? + 1 - ids.len();
        let of: HashSet<ObjectId> = ids.iter().copied().collect();
        let (inside, rest): (Vec<_>, Vec<_>) = std::mem::take(list).into_iter().partition(|o| of.contains(&o.id));
        *list = rest;
        let mut g = Object::new(Kind::Group(inside));
        g.id = id;
        list.insert(at, Arc::new(g));
        Some(id)
    }
}

/// Numbers in JSON would make embedded files four times as large.
mod base64 {
    use serde::{Deserialize, Deserializer, Serializer};
    use std::sync::Arc;
    pub fn serialize<S: Serializer>(v: &Arc<Vec<u8>>, s: S) -> Result<S::Ok, S::Error> {
        s.serialize_str(&super::to_base64(v))
    }
    pub fn deserialize<'de, D: Deserializer<'de>>(d: D) -> Result<Arc<Vec<u8>>, D::Error> {
        let s = String::deserialize(d)?;
        super::from_base64(&s)
            .map(Arc::new)
            .ok_or_else(|| serde::de::Error::custom("not base64"))
    }
}

const DIGITS: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
pub fn to_base64(v: &[u8]) -> String {
    let mut out = String::with_capacity(v.len().div_ceil(3) * 4);
    for c in v.chunks(3) {
        let n = c.iter().fold(0u32, |n, b| n << 8 | *b as u32) << (8 * (3 - c.len()));
        for i in 0..4 {
            out.push(if i <= c.len() {
                DIGITS[(n >> (18 - 6 * i) & 63) as usize] as char
            } else {
                '='
            });
        }
    }
    out
}
/// Skips white space, as in data URLs.
pub fn from_base64(s: &str) -> Option<Vec<u8>> {
    let (mut out, mut n, mut bits) = (Vec::with_capacity(s.len() / 4 * 3), 0u32, 0);
    for b in s.bytes().filter(|b| !b.is_ascii_whitespace()) {
        let v = match b {
            b'A'..=b'Z' => b - b'A',
            b'a'..=b'z' => b - b'a' + 26,
            b'0'..=b'9' => b - b'0' + 52,
            b'+' => 62,
            b'/' => 63,
            b'=' => break,
            _ => return None,
        };
        n = n << 6 | v as u32;
        bits += 6;
        if bits >= 8 {
            bits -= 8;
            out.push((n >> bits) as u8);
            n &= (1 << bits) - 1;
        }
    }
    Some(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn dot(name: &str) -> Object {
        Object {
            name: name.into(),
            ..Object::new(Kind::Shape(Figure::Ellipse { w: 1.0, h: 1.0 }))
        }
    }
    fn names(a: &Art) -> String {
        let v: Vec<_> = a
            .walk()
            .iter()
            .map(|(n, o)| format!("{n}{}", if o.name.is_empty() { "g" } else { &o.name }))
            .collect();
        v.join(" ")
    }

    #[test]
    fn everything_is_found_from_everywhere() {
        let mut a = Art::default();
        let ids: Vec<_> = (0..12).map(|i| a.add(dot(&format!("{i}")), None)).collect();
        let g = a.group(&ids[3..9]).unwrap();
        let h = a.group(&[ids[1], ids[2]]).unwrap();
        let all: Vec<_> = a.walk().iter().map(|(_, o)| o.id).collect();
        for from in &all {
            for to in &all {
                a.get(*from);
                assert_eq!(a.trail(*to).last().unwrap().id, *to);
                a.get(*from);
                assert!(a.get(999).is_none());
            }
        }
        assert_eq!(a.trail(ids[4]).iter().map(|o| o.id).collect::<Vec<_>>(), [g, ids[4]]);
        // The place that was remembered may be gone.
        a.get(ids[11]);
        a.objects.truncate(2);
        assert!(a.get(ids[11]).is_none() && a.get(ids[2]).is_some());
        let v: Vec<_> = a.within(&[h, ids[0], ids[1]]).iter().map(|o| o.id).collect();
        assert_eq!(v, [h, ids[2], ids[1], ids[0]]);
    }
    #[test]
    fn groups_keep_order_and_share_what_did_not_change() {
        let mut a = Art::default();
        let ids: Vec<_> = ["a", "b", "c", "d"].iter().map(|n| a.add(dot(n), None)).collect();
        let before = a.clone();
        let g = a.group(&[ids[2], ids[0]]).unwrap();
        assert_eq!(names(&a), "0d 0g 1c 1a 0b");
        assert!(Arc::ptr_eq(a.get(ids[0]).unwrap(), before.get(ids[0]).unwrap()));
        // Objects of different groups cannot be grouped, an object inside a listed one is part of it.
        assert_eq!(a.group(&[ids[0], ids[1]]), None);
        assert_eq!(a.outermost(&[ids[0], g, ids[3]]), [g, ids[3]]);
        let e = a.add(dot("e"), Some(g));
        assert_eq!(a.trail(e).iter().map(|o| o.id).collect::<Vec<_>>(), [g, e]);
        a.get_mut(ids[0]).unwrap().name = "x".into();
        assert_eq!(names(&a), "0d 0g 1e 1c 1x 0b");
        assert!(a.remove(g).is_some() && a.get(e).is_none());
    }

    #[test]
    fn drawings_survive_json_and_bad_numbers_are_found() {
        let mut a = Art::default();
        let mut o = Object::new(Kind::Picture(Picture {
            w: 3.0,
            h: 2.0,
            data: Arc::new((0..=255).collect()),
        }));
        o.looks
            .push(Look::stroke(Paint::Flat([0.1, 0.2, 0.3, 0.4]), Pen::default()));
        a.add(o, None);
        let back: Art = serde_json::from_str(&serde_json::to_string(&a).unwrap()).unwrap();
        assert_eq!(a, back);
        assert!(a.is_sound());
        a.get_mut(1).unwrap().xform[4] = f64::NAN;
        assert!(!a.is_sound());
        for n in 0..5 {
            let v: Vec<u8> = (0..n).collect();
            assert_eq!(from_base64(&to_base64(&v)), Some(v));
        }
        let mut deep = dot("x");
        for _ in 0..MAX_DEPTH {
            deep = Object::new(Kind::Group(vec![Arc::new(deep)]));
        }
        assert!(
            !Art {
                objects: vec![Arc::new(deep)],
                ..Default::default()
            }
            .is_sound()
        );
    }

    #[test]
    fn gradients_follow_their_stops() {
        let s = |at, v| Stop { at, color: [v; 4] };
        let mut r = Ramp::between([10.0, 0.0], [20.0, 0.0], vec![s(0.0, 0.0), s(0.5, 1.0), s(1.0, 0.5)]);
        assert_eq!([r.color(0.25)[0], r.color(0.75)[0], r.color(3.0)[0]], [0.5, 0.75, 0.5]);
        r.spread = Spread::Reflect;
        assert_eq!(r.color(1.75)[0], 0.5);
        r.kind = RampKind::Radial;
        assert_eq!(r.eval(0.0, 0.5)[0], 1.0);
        r.focus = Some([0.5, 0.0]);
        assert_eq!((r.eval(0.5, 0.0)[0], r.eval(0.75, 0.0)[0]), (0.0, 1.0));
    }
}
