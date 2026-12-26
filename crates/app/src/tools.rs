//! The tools of the canvas: what the pointer does.

use crate::params::{self as p, Param};
use crate::state::{App, Doc};
use std::collections::BTreeMap;
use std::f64::consts::PI;
use std::fmt::Write;
use std::sync::Arc;
use yarumi_develop::Shape as Local;
use yarumi_document::assist::Snap;
use yarumi_document::composite::{flatten, flatten_area};
use yarumi_document::layer::Source;
use yarumi_document::paint::{Brush, Mode, Stroke, Symmetry, Warp};
use yarumi_document::select::{self, Combine};
use yarumi_document::steady::Sample;
use yarumi_document::transform::Mat3;
use yarumi_document::{
    BlendMode, Command, Document, Layer, LayerId, LayerKind, Plane, Raster, Rect, TileMap, edit, retouch,
};
use yarumi_ui::{Label, ToolInfo};
use yarumi_vector::shape::Node;
use yarumi_vector::{Figure, Paint, SHAPE, ShapeSpec, TEXT, TextSpec};

type P = (f64, f64);

pub struct Tool {
    pub id: &'static str,
    pub label: &'static str,
    pub key: &'static str,
    pub icon: &'static str,
    /// What to do with it, for the options bar.
    pub help: &'static str,
}
macro_rules! t {
    ($id:literal $label:literal $key:literal $icon:literal $help:literal) => {
        Tool {
            id: $id,
            label: $label,
            key: $key,
            icon: $icon,
            help: $help,
        }
    };
}

pub const TOOLS: &[Tool] = &[
    t!("move" "Move" "V" "M 8 1.5 L 8 14.5 M 1.5 8 L 14.5 8 M 6 3.5 L 8 1.5 L 10 3.5 M 6 12.5 L 8 14.5 L 10 12.5 M 3.5 6 L 1.5 8 L 3.5 10 M 12.5 6 L 14.5 8 L 12.5 10" "Drag to move the selected layers. Arrow keys move by one pixel, with Shift by ten."),
    t!("arrow" "Select objects" "V" "M 4 2 L 4 13 L 7 10.2 L 9 14.5 L 10.8 13.7 L 8.9 9.5 L 12.8 9.2 Z" "Click an object, Shift adds, Ctrl reaches into groups, Alt+drag copies. Drag handles to scale, near a corner to turn."),
    t!("artboard" "Artboard" "Shift+O" "M 4 4 L 12 4 L 12 12 L 4 12 Z M 4 1 L 4 2.5 M 1 4 L 2.5 4 M 12 1 L 12 2.5 M 15 4 L 13.5 4 M 4 15 L 4 13.5 M 1 12 L 2.5 12 M 12 15 L 12 13.5 M 15 12 L 13.5 12" "Draw an artboard, or click one to move and size it; its settings are in the panel on the right."),
    t!("node" "Edit points" "A" "M 3 2 L 3 11 L 5.5 8.8 L 9.5 8.6 Z M 10 11 L 13 11 L 13 14 L 10 14 Z M 11.5 11 Q 11.5 7 14.5 5" "Click a path, then drag points, handles or lines. Double-click a line to add a point, a point to round or sharpen it. Alt moves one handle or one corner alone."),
    t!("transform" "Transform" "" "M 3 3 L 13 3 L 13 13 L 3 13 Z M 1.5 1.5 L 4.5 1.5 L 4.5 4.5 L 1.5 4.5 Z M 11.5 11.5 L 14.5 11.5 L 14.5 14.5 L 11.5 14.5 Z" "Drag corners to scale, outside to rotate, Ctrl+corner to distort. Enter applies, Esc cancels."),
    t!("crop" "Crop" "C" "M 4 1 L 4 12 L 15 12 M 1 4 L 12 4 L 12 15" "Drag the frame, then press Enter. Esc cancels."),
    t!("straighten" "Straighten" "" "M 1.5 11 L 14.5 5 M 1.5 13.5 L 14.5 13.5" "Drag along something that should be level or upright."),
    t!("rect-select" "Rectangular selection" "M" "M 2 3 L 5 3 M 7 3 L 10 3 M 12 3 L 14 3 L 14 5 M 14 7 L 14 10 M 14 12 L 14 13 L 11 13 M 9 13 L 6 13 M 4 13 L 2 13 L 2 11 M 2 9 L 2 6" "Shift adds, Alt subtracts; Shift while dragging keeps it square."),
    t!("ellipse-select" "Elliptical selection" "M" "M 8 3 Q 14 3 14 8 M 13 11 Q 11 13 8 13 M 5.5 12.5 Q 2 11 2 8 M 2.8 5.3 Q 4 3.6 6 3.2" "Shift adds, Alt subtracts; Shift while dragging keeps it round."),
    t!("lasso" "Lasso" "L" "M 5 11 Q 1 9 2 6 Q 4 2 9 2.5 Q 14 3 14 6.5 Q 13 10.5 7 10.5 Q 4 10 4.5 12 Q 6 14 3 14.5" "Draw around an area."),
    t!("polygon-lasso" "Polygonal lasso" "L" "M 3 12 L 2 5 L 8 2 L 14 5 L 11 10 L 6 9 Z M 3 12 L 5 14.5" "Click corners; double-click or Enter closes the area."),
    t!("magnetic-lasso" "Magnetic lasso" "L" "M 3 2 L 3 8 Q 3 13 8 13 Q 13 13 13 8 L 13 2 L 10 2 L 10 8 Q 10 10 8 10 Q 6 10 6 8 L 6 2 Z M 3 5 L 6 5 M 10 5 L 13 5" "Click along an edge; the line follows it. Double-click or Enter closes the area."),
    t!("wand" "Magic wand" "W" "M 2 14 L 10 6 M 11 2 L 11 4.5 M 14 5 L 11.5 5 M 13.5 2.5 L 12 4 M 9 3 L 10 4 M 13 8 L 12 7" "Click a colour to select what looks like it."),
    t!("quick-select" "Quick selection" "W" "M 2 14 L 7 9 M 6 8 L 8 10 L 13 5 Q 14 2 11 3 Z M 2 5 L 5 5 M 3.5 3.5 L 3.5 6.5" "Paint over an object; the selection spreads to its edges."),
    t!("brush" "Brush" "B" "M 2 14 Q 6 14 6 11 Q 5 9 3.5 10 Q 2.5 11 2 14 M 6 10.5 L 13.5 2 L 14 2.5 L 6.5 11.5" "Alt+click picks a colour, [ and ] change the size, Shift+click draws a straight line."),
    t!("pencil" "Pencil" "B" "M 2 14 L 3 10.5 L 11.5 2 L 14 4.5 L 5.5 13 Z M 10 3.5 L 12.5 6" "Hard edges without smoothing."),
    t!("mixer" "Mixer brush" "B" "M 3 13 Q 7 13 7 9 L 13 3 M 2 6 Q 4 3 6 5 Q 8 7 10 5" "Mixes the foreground colour with what is there."),
    t!("eraser" "Eraser" "E" "M 6 13.5 L 2 9.5 L 9 2.5 L 14 7.5 L 8 13.5 Z M 5 6.5 L 10 11.5 M 8 13.5 L 14 13.5" "Makes pixels transparent."),
    t!("gradient" "Gradient" "G" "M 2 3 L 14 3 L 14 13 L 2 13 Z M 5 3 L 5 13 M 7.5 3 L 7.5 13 M 9.3 3 L 9.3 13 M 10.6 3 L 10.6 13 M 11.6 3 L 11.6 13" "Drag from the first colour to the second."),
    t!("bucket" "Paint bucket" "G" "M 7 2 L 13 8 L 7.5 13.5 L 2 8 Z M 2 8 L 13 8 M 14 10 Q 15.5 13 14 13.5 Q 12.5 13 14 10" "Fills the area that looks like the clicked point."),
    t!("enclose" "Enclose and fill" "" "M 8 2 Q 14 2 14 8 Q 14 14 8 14 Q 2 14 2 8 Q 2 4 5 2.6 M 5.5 8 L 8 5.5 L 10.5 8 L 8 10.5 Z" "Draw around line art: every closed area inside is filled."),
    t!("recolor" "Colour replacement" "" "M 3 13 L 9 7 M 8 4 L 12 8 L 14 6 Q 15 4 13.5 2.5 Q 12 1 10 2 Z M 2 3 L 6 3 M 4 1 L 4 5" "Paints your colour over the colour you start on; light and shade stay."),
    t!("clone" "Clone stamp" "S" "M 3 14 L 13 14 M 3 11.5 L 13 11.5 L 13 9.5 L 9.5 9.5 Q 9 7 10.5 5 Q 10.5 2 8 2 Q 5.5 2 5.5 5 Q 7 7 6.5 9.5 L 3 9.5 Z" "Alt+click where to copy from, then paint."),
    t!("heal" "Healing brush" "J" "M 2.5 9 L 9 2.5 L 13.5 7 L 7 13.5 Z M 8 6 L 8 10 M 6 8 L 10 8" "Alt+click a clean spot, then paint; texture is copied and colour adapted."),
    t!("spot-heal" "Spot removal" "J" "M 8 3 Q 13 3 13 8 Q 13 13 8 13 Q 3 13 3 8 Q 3 3 8 3 M 8 6 L 8 10 M 6 8 L 10 8" "Paint over a flaw; it is replaced with matching surroundings."),
    t!("patch" "Patch" "J" "M 2 5 L 7 3 L 9 7 L 4 10 Z M 9 9 L 13 8 L 14 12 L 10 13 Z M 8 7.5 L 10 9" "Select a flaw first, then drag the selection to a clean area."),
    t!("red-eye" "Red eye" "J" "M 1.5 8 Q 8 2 14.5 8 Q 8 14 1.5 8 M 8 6 Q 10 6 10 8 Q 10 10 8 10 Q 6 10 6 8 Q 6 6 8 6" "Paint over the red pupils."),
    t!("smudge" "Smudge" "" "M 3 13 Q 4 9 8 8 L 12 3 Q 14 3 13 5 L 9.5 10 Q 7 13 3 13" "Drags colours along."),
    t!("warp" "Warp" "" "M 2 4 Q 6 1 8 4 Q 10 7 14 4 M 2 8 Q 6 5 8 8 Q 10 11 14 8 M 2 12 Q 6 9 8 12 Q 10 15 14 12" "Push, grow, shrink or twist the picture under the brush."),
    t!("mesh" "Bend with a net" "" "M 2 3 Q 8 1 14 3 M 2 8 Q 8 6 14 8 M 2 13 Q 8 11 14 13 M 2 3 L 2 13 M 8 2 L 8 12 M 14 3 L 14 13" "Drag the points of the net. Enter applies, Esc cancels."),
    t!("tiles" "Place tiles" "" "M 2 2 L 7 2 L 7 7 L 2 7 Z M 9 2 L 14 2 L 14 7 L 9 7 Z M 2 9 L 7 9 L 7 14 L 2 14 Z M 11.5 9 L 11.5 14 M 9 11.5 L 14 11.5" "Places the tile chosen in the Studio panel; Alt+click takes the one that is there."),
    t!("panel-cut" "Panel knife" "" "M 2 2 L 14 2 L 14 14 L 2 14 Z M 1 11 L 15 5" "Drag a line through a comic panel to divide it. Shift keeps it level or upright."),
    t!("bubble" "Speech bubble" "" "M 8 2 Q 14.5 2 14.5 6.5 Q 14.5 11 8 11 L 4 14.5 L 5 10.5 Q 1.5 9.5 1.5 6.5 Q 1.5 2 8 2" "Drag a bubble; drag the end of its tail to point it."),
    t!("board" "References" "" "M 2 3 L 10 3 L 10 10 L 2 10 Z M 6 6 L 14 6 L 14 13 L 6 13 Z" "Drag a reference to move it, a corner to scale it, with Ctrl to turn it."),
    t!("blur" "Blur" "" "M 8 2 Q 13 8 12.5 10.5 Q 11.5 14 8 14 Q 4.5 14 3.5 10.5 Q 3 8 8 2" "Softens details under the brush."),
    t!("sharpen" "Sharpen" "" "M 8 2 L 13.5 13 L 2.5 13 Z" "Strengthens details under the brush."),
    t!("dodge" "Dodge" "O" "M 9.5 8 Q 9.5 11 6 11 Q 2.5 11 2.5 7.5 Q 2.5 4 6 4 Q 9.5 4 9.5 8 M 9 10 L 14 14" "Lightens."),
    t!("burn" "Burn" "O" "M 3 9 Q 3 5 7 5 L 12 5 Q 14 5 13 7 L 10 7 Q 11 12 7 13 Q 3 13 3 9" "Darkens."),
    t!("sponge" "Sponge" "O" "M 3 5 Q 8 2 13 5 L 13 11 Q 8 14 3 11 Z M 6 6 L 6 7 M 9 8 L 9 9 M 11 6 L 11 7 M 6 10 L 6 11" "Raises or lowers saturation."),
    t!("text" "Text" "T" "M 3 3 L 13 3 M 8 3 L 8 13 M 6 13 L 10 13 M 3 3 L 3 5 M 13 3 L 13 5" "Click to place text and type in the panel on the right. In the Vector Studio, drag an area that it flows in."),
    t!("rect" "Rectangle" "U" "M 2 4 L 14 4 L 14 12 L 2 12 Z" "Drag; Shift keeps it square."),
    t!("ellipse" "Ellipse" "U" "M 8 3 Q 14.5 3 14.5 8 Q 14.5 13 8 13 Q 1.5 13 1.5 8 Q 1.5 3 8 3" "Drag; Shift keeps it round."),
    t!("polygon" "Polygon or star" "U" "M 8 1.5 L 10 6 L 14.5 6.3 L 11 9.5 L 12 14 L 8 11.5 L 4 14 L 5 9.5 L 1.5 6.3 L 6 6 Z" "Drag from the centre."),
    t!("line" "Line" "U" "M 2 14 L 14 2" "Drag; Shift keeps to steps of 45 degrees."),
    t!("arc" "Arc or slice" "U" "M 2 12 Q 2 3 13 3 M 2 12 L 13 12 L 13 3" "Drag; Shift keeps it round. Start, length and ends stay editable."),
    t!("spiral" "Spiral" "U" "M 8 8 Q 9.5 8 9.5 9.5 Q 9 11.5 7 11 Q 4.5 10 5 7.5 Q 6 4.5 9 4.7 Q 13 5.5 12.7 9.5 Q 12 14 7.5 14" "Drag from the centre."),
    t!("grid" "Grid" "U" "M 2 2 L 14 2 L 14 14 L 2 14 Z M 6 2 L 6 14 M 10 2 L 10 14 M 2 6 L 14 6 M 2 10 L 14 10" "Drag; the number of columns and rows stays editable."),
    t!("pen" "Pen" "P" "M 3 13 L 5 6 L 10 3 L 13 6 L 10 11 Z M 3 13 L 7.5 8.5 M 9 2 L 14 7" "Click for corners, drag for curves; click the first point to close, Enter to finish."),
    t!("freehand" "Pencil" "N" "M 2 14 L 3 10.5 L 11.5 2 L 14 4.5 L 5.5 13 Z M 2 5 Q 4 1 6 4 Q 7 6 9 3" "Draw freely; the line becomes a path. End where you began to close it."),
    t!("ink" "Vector brush" "B" "M 2 14 Q 6 14 6 11 Q 5 9 3.5 10 Q 2.5 11 2 14 M 6 10.5 L 13.5 2 L 14 2.5 L 6.5 11.5 M 9 14 L 11 14 M 10 13 L 10 15" "Draw; the line stays an editable path. The pressure of a pen becomes its width."),
    t!("width" "Width" "Shift+W" "M 1.5 8 Q 8 1 14.5 8 Q 8 15 1.5 8 M 8 4.6 L 8 11.4" "Pull away from a line to make it wider or thinner there. Double-click a point to remove it."),
    t!("net" "Warp and mesh" "Shift+M" "M 2 3 Q 8 1 14 3 Q 12 8 14 13 Q 8 11 2 13 Q 4 8 2 3 M 8 2 Q 7 7 8 12 M 3 8 Q 8 6.5 13 8" "Drag the points of a warp, a perspective or a colour mesh. Double-click a mesh to add lines."),
    t!("rub" "Vector eraser" "E" "M 6 13.5 L 2 9.5 L 9 2.5 L 14 7.5 L 8 13.5 Z M 5 6.5 L 10 11.5 M 8 13.5 L 14 13.5" "Rubs parts of the chosen objects away, or of all when nothing is chosen. What it touches becomes plain shapes."),
    t!("builder" "Shape builder" "M" "M 6 2 Q 10 2 10 6 Q 10 10 6 10 Q 2 10 2 6 Q 2 2 6 2 M 10 6 Q 14 6 14 10 Q 14 14 10 14 Q 6 14 6 10 M 7 7 L 9 9" "Choose overlapping objects, then drag across areas to join them. Alt removes them. Shift+click chooses more objects."),
    t!("knife" "Knife" "K" "M 2 14 L 10 6 L 14 2 Q 14.5 6 11 9 L 7 11 M 10 6 L 12 8" "Drag across objects to cut them; Shift cuts straight. With nothing chosen it cuts everything on its way."),
    t!("scissors" "Scissors" "K" "M 5 5 L 14 13 M 5 11 L 14 3 M 4 2 Q 6 2 6 4 Q 6 6 4 6 Q 2 6 2 4 Q 2 2 4 2 M 4 10 Q 6 10 6 12 Q 6 14 4 14 Q 2 14 2 12 Q 2 10 4 10" "Click an outline to cut it there."),
    t!("eyedropper" "Colour picker" "I" "M 2 14 L 3 11 L 8.5 5.5 L 10.5 7.5 L 5 13 Z M 8 4 L 12 8 M 10 6 L 12.5 2.5 Q 14 2 13.5 3.5 Z" "Click to pick the foreground colour, with Alt the background."),
    t!("sampler" "Colour samples" "I" "M 8 2 L 8 6 M 8 10 L 8 14 M 2 8 L 6 8 M 10 8 L 14 8 M 8 7 L 9 8 L 8 9 L 7 8 Z" "Click to watch a point in the Info panel (up to four); Alt+click removes it."),
    t!("guide" "Drawing guides" "" "M 1.5 8 L 14.5 2.5 M 1.5 8 L 14.5 13.5 M 1.5 8 L 14.5 8 M 10 4.4 L 10 11.6" "Drag the handles; Shift turns in steps. Add guides in the Guides panel of the Painting Studio."),
    t!("measure" "Measure" "I" "M 1.5 10.5 L 10.5 1.5 L 14.5 5.5 L 5.5 14.5 Z M 4 8 L 5.5 9.5 M 6 6 L 8 8 M 8 4 L 9.5 5.5" "Drag to measure distance and angle."),
    t!("hand" "Pan" "H" "M 4 9 L 4 5 M 6 8 L 6 2.5 M 8 8 L 8 2 M 10 8 L 10 3 M 12 9 L 12 5 M 4 9 L 2.5 8 L 5 13.5 L 11 13.5 Q 12.5 11 12 9" "Drag to move the view; Space does this with any tool."),
    t!("zoom" "Zoom" "Z" "M 10.3 10.3 L 14.5 14.5 M 11.5 6.8 Q 11.5 11.5 6.8 11.5 Q 2 11.5 2 6.8 Q 2 2 6.8 2 Q 11.5 2 11.5 6.8 M 5 6.8 L 8.6 6.8 M 6.8 5 L 6.8 8.6" "Click to enlarge, Alt+click to reduce."),
    t!("rotate-view" "Rotate view" "R" "M 13 8 Q 13 13 8 13 Q 3 13 3 8 Q 3 3 8 3 L 11 3 M 9 1 L 11 3 L 9 5" "Turns only the view; double-click sets it straight."),
];

const PAINTING: &[&str] = &[
    "brush",
    "pencil",
    "mixer",
    "eraser",
    "clone",
    "heal",
    "spot-heal",
    "red-eye",
    "smudge",
    "recolor",
    "warp",
    "blur",
    "sharpen",
    "dodge",
    "burn",
    "sponge",
    "quick-select",
    "local-brush",
];

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Target {
    Layer(LayerId),
    Mask(LayerId),
    Selection,
}

pub struct Painting {
    pub stroke: Stroke,
    target: Target,
    /// Drawing guides the stroke follows.
    snap: Option<Snap>,
    fed: bool,
}

impl Painting {
    fn feed(&mut self, s: Sample) {
        let Some(k) = &mut self.snap else {
            self.fed = true;
            return self.stroke.push(s);
        };
        // Which line to follow is known once the stroke has a direction.
        if let Some((first, q)) = k.at([s.x as f64, s.y as f64]) {
            for q in first.into_iter().chain([q]) {
                self.fed = true;
                self.stroke.push(Sample {
                    x: q[0] as f32,
                    y: q[1] as f32,
                    ..s
                });
            }
        }
    }
    fn finish(&mut self) {
        if let (false, Some(k)) = (self.fed, &self.snap) {
            let q = k.tap();
            self.stroke.add(q[0] as f32, q[1] as f32, 1.0);
        }
        self.stroke.finish();
    }
}

pub enum Drag {
    None,
    Objects(Box<crate::art::Grip>),
    Nodes(Box<crate::nodes::NodeGrip>),
    Sheet(Box<crate::sheets::SheetGrip>),
    Width(Box<crate::looks::WidthGrip>),
    Points(Box<crate::shaping::NetGrip>),
    /// A line of the vector brush.
    Ink(Vec<Sample>),
    /// Choosing the objects in an area.
    Area {
        from: P,
        to: P,
    },
    /// A new shape of a drawing.
    New {
        from: P,
        to: P,
        center: bool,
    },
    Pan(P),
    Turn {
        from: f64,
        angle: f64,
    },
    Split,
    Paint(Box<Painting>),
    /// Two corners or ends, for everything dragged from one point to another.
    Span {
        from: P,
        to: P,
    },
    Path(Vec<P>),
    Move {
        from: P,
        ids: Vec<LayerId>,
        snap: Vec<(bool, f64)>,
    },
    Frame {
        handle: usize,
        from: P,
        quad: [P; 4],
    },
    Guide(usize),
    Assist {
        guide: usize,
        /// One handle, or all of it.
        part: Option<usize>,
        from: P,
        points: Vec<[f64; 2]>,
    },
    /// A point of the bending net.
    Net(usize),
    /// The end of a speech bubble's tail.
    Tail,
    Tiles,
    Board {
        i: usize,
        /// 0 moves, 1 scales, 2 turns.
        part: u8,
        from: P,
        was: Box<yarumi_document::layer::Reference>,
    },
    Handle(usize),
    Node {
        i: usize,
        part: u8,
    },
    Pen,
    Dabs(Vec<[f32; 4]>),
    MoveShape {
        from: P,
        shape: Local,
    },
}

/// The frame of the crop and transform tools.
#[derive(Clone, Debug)]
pub struct Frame {
    pub crop: bool,
    pub develop: bool,
    pub quad: [P; 4],
    /// Where the corners came from.
    pub start: [P; 4],
    /// Corners were moved one by one.
    pub free: bool,
}

pub struct State {
    pub id: String,
    held: Option<String>,
    pub brushes: BTreeMap<String, Brush>,
    pub opts: BTreeMap<String, f32>,
    pub drag: Drag,
    pub frame: Option<Frame>,
    pub bend: Option<crate::fills::Bend>,
    poly: Vec<P>,
    pub pen: Vec<Node>,
    /// Last pointer position in window units, if over the canvas.
    pub at: Option<P>,
    last: Option<P>,
    clone_from: Option<P>,
    clone_off: Option<(i32, i32)>,
    measured: Option<(P, P)>,
    picture: Option<(Arc<Document>, Arc<Raster>)>,
    pub curve_point: Option<usize>,
    pub extend_mask: bool,
    pub grid: bool,
    pub clipping: bool,
    pub quick_mask: bool,
    /// Show the picture without colours.
    pub grey: bool,
}

impl Default for State {
    fn default() -> Self {
        Self {
            id: "brush".into(),
            held: None,
            brushes: BTreeMap::new(),
            opts: BTreeMap::new(),
            drag: Drag::None,
            frame: None,
            bend: None,
            poly: Vec::new(),
            pen: Vec::new(),
            at: None,
            last: None,
            clone_from: None,
            clone_off: None,
            measured: None,
            picture: None,
            curve_point: None,
            extend_mask: false,
            grid: false,
            clipping: false,
            quick_mask: false,
            grey: false,
        }
    }
}

const OPTIONS: &[(&str, f32)] = &[
    ("tolerance", 20.0),
    ("contiguous", 1.0),
    ("sheet-with", 1.0),
    ("swatch-link", 1.0),
    ("all", 1.0),
    ("snap", 1.0),
    ("dim-to", 1.0),
    ("shape-fill", 1.0),
    ("shape-stroke", 0.0),
    ("points", 5.0),
    ("text-size", 64.0),
    ("aligned", 1.0),
    ("pick-size", 1.0),
    ("follow", 1.0),
    ("mesh-cells", 3.0),
    ("fill-scale", 24.0),
    ("panel-gap", 24.0),
    ("arc-sweep", 270.0),
    ("arc-ends", 2.0),
    ("turns", 4.0),
    ("free-smooth", 2.0),
    ("ink-size", 12.0),
    ("ink-press", 1.0),
    ("ink-profile", 1.0),
    ("rub-size", 24.0),
    ("columns", 4.0),
    ("rows", 4.0),
];

impl State {
    pub fn opt(&self, id: &str) -> f32 {
        self.opts
            .get(id)
            .copied()
            .unwrap_or_else(|| OPTIONS.iter().find(|o| o.0 == id).map_or(0.0, |o| o.1))
    }
    pub fn on(&self, id: &str) -> bool {
        self.opt(id) > 0.5
    }
    /// Use another tool until [`App::release`].
    pub fn hold(&mut self, id: &str) {
        if self.held.is_none() && matches!(self.drag, Drag::None) {
            self.held = Some(std::mem::replace(&mut self.id, id.into()));
        }
    }
    pub fn stroking(&self) -> bool {
        matches!(self.drag, Drag::Paint(_))
    }
    pub fn brush(&self) -> Brush {
        self.brushes
            .get(&self.id)
            .cloned()
            .unwrap_or_else(|| start_brush(&self.id))
    }
    pub fn uses_brush(&self) -> bool {
        PAINTING.contains(&self.id.as_str())
    }
}

fn start_brush(id: &str) -> Brush {
    let b = Brush::default();
    match id {
        "pencil" => Brush {
            size: 3.0,
            hardness: 1.0,
            pencil: true,
            ..b
        },
        "eraser" => Brush { size: 60.0, ..b },
        "dodge" | "burn" | "sponge" => Brush {
            size: 80.0,
            hardness: 0.2,
            opacity: 0.3,
            ..b
        },
        "blur" | "sharpen" => Brush {
            hardness: 0.3,
            opacity: 0.6,
            ..b
        },
        "smudge" | "mixer" => Brush {
            hardness: 0.6,
            opacity: 0.7,
            spacing: 0.06,
            ..b
        },
        "warp" => Brush {
            size: 160.0,
            hardness: 0.3,
            spacing: 0.04,
            ..b
        },
        "heal" | "clone" => Brush { hardness: 0.7, ..b },
        "spot-heal" => Brush {
            size: 30.0,
            hardness: 1.0,
            ..b
        },
        "red-eye" => Brush { size: 30.0, ..b },
        "local-brush" => Brush {
            size: 240.0,
            hardness: 0.4,
            ..b
        },
        _ => b,
    }
}

const SYMMETRY: [(&str, Symmetry); 7] = [
    ("No symmetry", Symmetry::None),
    ("Left / right", Symmetry::Vertical),
    ("Top / bottom", Symmetry::Horizontal),
    ("Four ways", Symmetry::Both),
    ("Radial, 6", Symmetry::Radial(6)),
    ("Radial, 12", Symmetry::Radial(12)),
    ("Kaleidoscope", Symmetry::Kaleidoscope(6)),
];
const RATIOS: [(&str, f64); 10] = [
    ("Any shape", 0.0),
    ("Original", -1.0),
    ("1 : 1", 1.0),
    ("5 : 4", 1.25),
    ("4 : 3", 4.0 / 3.0),
    ("3 : 2", 1.5),
    ("16 : 9", 16.0 / 9.0),
    ("4 : 5", 0.8),
    ("2 : 3", 2.0 / 3.0),
    ("9 : 16", 9.0 / 16.0),
];

/// What the Painting Studio shows at first.
const PAINT_TOOLS: &[&str] = &[
    "brush",
    "pencil",
    "eraser",
    "smudge",
    "mixer",
    "recolor",
    "eyedropper",
    "bucket",
    "enclose",
    "gradient",
    "lasso",
    "polygon-lasso",
    "rect-select",
    "wand",
    "move",
    "transform",
    "warp",
    "mesh",
    "line",
    "rect",
    "ellipse",
    "polygon",
    "pen",
    "text",
    "bubble",
    "panel-cut",
    "tiles",
    "board",
    "guide",
    "hand",
    "zoom",
    "rotate-view",
    "crop",
];

/// Tools of the Vector Studio, and those that only make sense there.
const VECTOR_TOOLS: &[&str] = &[
    "arrow",
    "node",
    "pen",
    "freehand",
    "ink",
    "width",
    "net",
    "line",
    "rect",
    "ellipse",
    "polygon",
    "arc",
    "spiral",
    "grid",
    "text",
    "gradient",
    "builder",
    "knife",
    "scissors",
    "rub",
    "artboard",
    "eyedropper",
    "measure",
    "guide",
    "crop",
    "hand",
    "zoom",
    "rotate-view",
];
const VECTOR_ONLY: &[&str] = &[
    "arrow", "node", "freehand", "builder", "knife", "scissors", "arc", "spiral", "grid", "artboard", "ink", "width",
    "net", "rub",
];

/// Whether a tool can be used in a studio.
pub fn fits(workspace: &str, id: &str) -> bool {
    if workspace == "vector" {
        VECTOR_TOOLS.contains(&id)
    } else {
        !VECTOR_ONLY.contains(&id)
    }
}

pub fn shown_in_paint(chosen: &[String], id: &str) -> bool {
    if chosen.is_empty() {
        PAINT_TOOLS.contains(&id)
    } else {
        chosen.iter().any(|c| c == id)
    }
}

pub fn rows(shown: impl Fn(&str) -> bool) -> Vec<ToolInfo> {
    TOOLS
        .iter()
        .filter(|t| shown(t.id))
        .map(|t| ToolInfo {
            id: t.id.into(),
            label: t.label.into(),
            icon: t.icon.into(),
            shortcut: t.key.into(),
            separator: false,
        })
        .collect()
}

pub fn params(a: &App) -> Vec<Param> {
    let t = &a.tool;
    let mut v = Vec::new();
    let combine = || {
        p::choice(
            "combine",
            "",
            ["New selection", "Add", "Subtract", "Intersect"],
            t.opt("combine") as usize,
        )
    };
    let feather = || p::slider("feather", "Soft edge", t.opt("feather"), 0.0, 200.0, 0.0, 0);
    let tolerance = || p::slider("tolerance", "Tolerance", t.opt("tolerance"), 0.0, 100.0, 20.0, 0);
    let all = || p::toggle("all", "All layers", t.on("all"));
    let layers: Vec<(LayerId, String)> = a.d().map_or(Vec::new(), |d| {
        let list = d.doc().walk();
        list.iter().map(|(_, l)| (l.id, l.name.clone())).collect()
    });
    // Line art may sit on any layer, whichever is painted on.
    let look = || {
        let now = t.opt("all") as LayerId;
        let at = match now {
            0 | 1 => now as usize,
            n => layers.iter().position(|l| l.0 + 2 == n).map_or(1, |i| i + 2),
        };
        let names = ["This layer", "All layers"].into_iter().map(String::from);
        let more = layers.iter().map(|l| format!("Reference: {}", l.1));
        p::choice("look", "Look at", names.chain(more), at)
    };
    let id = t.id.as_str();
    match id {
        "move" => {
            v.push(p::toggle("auto", "Pick the layer under the pointer", t.on("auto")));
            v.push(p::toggle("snap", "Snap", t.on("snap")));
        }
        "crop" => {
            v.push(p::choice(
                "ratio",
                "Shape",
                RATIOS.iter().map(|r| r.0),
                t.opt("ratio") as usize,
            ));
            if a.studio() {
                v.push(p::toggle("perspective", "Perspective", t.on("perspective")));
            }
            v.push(p::primary("apply", "Crop"));
            v.push(p::button("cancel", "Cancel"));
        }
        "transform" => {
            v.push(p::primary("apply", "Apply"));
            v.push(p::button("cancel", "Cancel"));
            v.push(p::button("flip-h", "Flip across"));
            v.push(p::button("flip-v", "Flip upright"));
        }
        "rect-select" | "ellipse-select" | "lasso" | "polygon-lasso" | "magnetic-lasso" => {
            v.extend([combine(), feather()])
        }
        "wand" => {
            v.extend([
                combine(),
                tolerance(),
                p::toggle("contiguous", "Connected only", t.on("contiguous")),
                all(),
            ]);
        }
        "net" => v.push(p::tip(
            p::choice(
                "net-what",
                "Points of",
                ["Warp", "Colour mesh"],
                t.opt("net-what") as usize,
            ),
            "Where an object has both",
        )),
        "gradient" if a.in_vector() => {
            let kinds = ["Linear", "Radial", "Conic"];
            v.push(p::choice("ramp-kind", "New ones", kinds, t.opt("ramp-kind") as usize));
        }
        "gradient" => {
            v.push(p::choice("radial", "", ["Linear", "Radial"], t.opt("radial") as usize));
            v.push(p::toggle("clear", "Fade to transparent", t.on("clear")));
            v.push(p::toggle("as-layer", "As its own layer", t.on("as-layer")));
        }
        "recolor" => v.push(tolerance()),
        "bucket" | "enclose" => {
            v.push(tolerance());
            if id == "bucket" {
                v.push(p::toggle("contiguous", "Connected only", t.on("contiguous")));
            }
            v.push(p::slider("gap", "Close gaps", t.opt("gap"), 0.0, 40.0, 0.0, 0));
            v.push(p::slider("grow", "Expand", t.opt("grow"), -10.0, 20.0, 0.0, 0));
            v.push(look());
            v.push(p::choice(
                "fill-with",
                "With",
                crate::fills::FILLS,
                t.opt("fill-with") as usize,
            ));
            if t.opt("fill-with") > 1.0 {
                v.push(p::slider(
                    "fill-scale",
                    "Repeat, pixels",
                    t.opt("fill-scale"),
                    2.0,
                    400.0,
                    24.0,
                    0,
                ));
            }
        }
        "mesh" => {
            v.push(p::slider(
                "mesh-cells",
                "Points",
                t.opt("mesh-cells"),
                1.0,
                10.0,
                3.0,
                0,
            ));
            v.push(p::button("apply", "Apply"));
            v.push(p::button("cancel", "Cancel"));
        }
        "bubble" => v.push(p::choice(
            "balloon",
            "Shape",
            yarumi_vector::comic::Balloon::ALL.iter().map(|b| b.1),
            t.opt("balloon") as usize,
        )),
        "panel-cut" => v.push(p::slider("panel-gap", "Gap", t.opt("panel-gap"), 0.0, 200.0, 24.0, 0)),
        "text" => v.push(p::slider("text-size", "Size", t.opt("text-size"), 4.0, 500.0, 64.0, 0)),
        "artboard" => v.push(p::toggle("sheet-with", "Move what lies on it", t.on("sheet-with"))),
        "ink" => v.extend(a.ink_options()),
        "rub" => v.push(p::slider("rub-size", "Size", t.opt("rub-size"), 1.0, 300.0, 24.0, 0)),
        "arrow" => v.push(p::tip(
            p::toggle("scale-strokes", "Strokes and corners grow along", t.on("scale-strokes")),
            "Scaling an object also scales the width of its strokes and its corners",
        )),
        "node" if a.in_vector() => {
            for (id, t) in [
                ("node-corner", "Corner"),
                ("node-smooth", "Smooth"),
                ("node-mirror", "Mirrored"),
                ("node-auto", "Automatic"),
                ("node-add", "Add"),
                ("node-delete", "Delete"),
                ("node-cut", "Cut"),
                ("node-join", "Join"),
            ] {
                v.push(p::button(id, t));
            }
        }
        "rect" | "ellipse" | "polygon" | "pen" | "line" | "arc" | "spiral" | "grid" | "freehand" => {
            if id == "freehand" {
                v.push(p::slider(
                    "free-smooth",
                    "Smoothing",
                    t.opt("free-smooth"),
                    0.2,
                    12.0,
                    2.0,
                    1,
                ));
            }
            if !["line", "spiral", "grid"].contains(&id) {
                v.push(p::toggle("shape-fill", "Fill", t.on("shape-fill")));
            }
            v.push(p::slider(
                "shape-stroke",
                "Outline",
                t.opt("shape-stroke"),
                0.0,
                100.0,
                0.0,
                0,
            ));
            if id == "polygon" {
                v.push(p::slider("points", "Points", t.opt("points"), 3.0, 24.0, 5.0, 0));
                v.push(p::slider("star", "Star depth", t.opt("star"), 0.0, 95.0, 0.0, 0));
            }
            match id {
                "rect" if a.in_vector() => v.push(p::slider("corner", "Corners", t.opt("corner"), 0.0, 200.0, 0.0, 0)),
                "arc" => {
                    v.push(p::slider(
                        "arc-start",
                        "Start",
                        t.opt("arc-start"),
                        -360.0,
                        360.0,
                        0.0,
                        0,
                    ));
                    v.push(p::slider(
                        "arc-sweep",
                        "Length",
                        t.opt("arc-sweep"),
                        -360.0,
                        360.0,
                        270.0,
                        0,
                    ));
                    let ends = crate::art::ENDS.iter().map(|e| e.0);
                    v.push(p::choice("arc-ends", "", ends, t.opt("arc-ends") as usize));
                }
                "spiral" => v.push(p::slider("turns", "Turns", t.opt("turns"), 0.5, 20.0, 4.0, 1)),
                "grid" => {
                    v.push(p::slider("columns", "Columns", t.opt("columns"), 1.0, 50.0, 4.0, 0));
                    v.push(p::slider("rows", "Rows", t.opt("rows"), 1.0, 50.0, 4.0, 0));
                }
                _ => {}
            }
        }
        "eyedropper" => v.push(p::choice(
            "pick-size",
            "Average",
            ["1 pixel", "3 × 3", "5 × 5", "11 × 11"],
            t.opt("pick-size") as usize,
        )),
        _ => {}
    }
    if t.uses_brush() {
        let b = t.brush();
        v.push(p::slider("b-size", "Size", b.size, 1.0, 1000.0, 40.0, 0));
        if id == "quick-select" {
            v.extend([combine(), tolerance()]);
        } else {
            v.push(p::slider(
                "b-hardness",
                "Hardness",
                b.hardness * 100.0,
                0.0,
                100.0,
                80.0,
                0,
            ));
            if id != "spot-heal" {
                v.push(p::slider(
                    "b-opacity",
                    "Strength",
                    b.opacity * 100.0,
                    0.0,
                    100.0,
                    100.0,
                    0,
                ));
            }
        }
        if id == "local-brush" {
            v.push(p::toggle("erase", "Erase", t.on("erase")));
        }
        if ["brush", "pencil", "eraser"].contains(&id) {
            v.push(p::choice(
                "b-symmetry",
                "",
                SYMMETRY.iter().map(|s| s.0),
                SYMMETRY.iter().position(|s| s.1 == b.symmetry).unwrap_or(0),
            ));
            if id != "eraser" {
                v.push(p::choice(
                    "b-blend",
                    "",
                    BlendMode::ALL.iter().map(|b| b.label()),
                    BlendMode::ALL.iter().position(|m| *m == b.blend).unwrap_or(0),
                ));
            }
            if a.workspace() == "edit" {
                v.push(p::button("b-more", "Brush settings…"));
            }
        }
        if ["brush", "pencil", "mixer", "clone"].contains(&id) {
            v.push(p::toggle("lock-alpha", "Keep transparency", t.on("lock-alpha")));
        }
        if ["clone", "heal"].contains(&id) {
            v.push(p::toggle("aligned", "Source moves along", t.on("aligned")));
        }
        if id == "warp" {
            v.push(p::choice(
                "warp",
                "",
                ["Push", "Grow", "Shrink", "Twist"],
                t.opt("warp") as usize,
            ));
        }
        if id == "sponge" {
            v.push(p::toggle("desaturate", "Less colour", t.on("desaturate")));
        }
    }
    if let Some(t) = TOOLS.iter().find(|t| t.id == id) {
        v.push(p::note(t.help));
    } else if id.starts_with("local-") {
        v.push(p::note("Drag on the photo to place the mask."));
    } else if id == "wb" {
        v.push(p::note("Click something that should be neutral grey."));
    }
    v
}

pub fn dist(a: P, b: P) -> f64 {
    (a.0 - b.0).hypot(a.1 - b.1)
}
fn add(a: P, b: P, k: f64) -> P {
    (a.0 + b.0 * k, a.1 + b.1 * k)
}
fn sub(a: P, b: P) -> P {
    (a.0 - b.0, a.1 - b.1)
}
fn unit(a: P) -> P {
    let l = a.0.hypot(a.1).max(1e-9);
    (a.0 / l, a.1 / l)
}
fn dot(a: P, b: P) -> f64 {
    a.0 * b.0 + a.1 * b.1
}
fn mid(q: &[P; 4]) -> P {
    q.iter().fold((0.0, 0.0), |s, p| (s.0 + p.0 / 4.0, s.1 + p.1 / 4.0))
}
fn corners(r: &Rect) -> [P; 4] {
    let (a, b, c, d) = (r.x0 as f64, r.y0 as f64, r.x1 as f64, r.y1 as f64);
    [(a, b), (c, b), (c, d), (a, d)]
}
/// Which part of a frame is at `p`: 0-3 corners, 4-7 edges, 8 inside, 9 outside.
pub fn hit(q: &[P; 4], p: P, reach: f64) -> usize {
    if let Some(i) = (0..4).find(|i| dist(q[*i], p) < reach) {
        return i;
    }
    let edge = |i: usize| {
        let (a, b) = (q[i], q[(i + 1) % 4]);
        let d = sub(b, a);
        let t = dot(sub(p, a), d) / dot(d, d).max(1e-9);
        (0.0..=1.0).contains(&t) && dist(add(a, d, t), p) < reach * 0.7
    };
    if let Some(i) = (0..4).find(|i| edge(*i)) {
        return 4 + i;
    }
    let side = |i: usize| {
        let (a, b) = (q[i], q[(i + 1) % 4]);
        (b.0 - a.0) * (p.1 - a.1) - (b.1 - a.1) * (p.0 - a.0)
    };
    let s = (0..4).map(side).collect::<Vec<_>>();
    if s.iter().all(|v| *v >= 0.0) || s.iter().all(|v| *v <= 0.0) {
        8
    } else {
        9
    }
}

/// New corners after dragging one part of a frame. `ratio` keeps width / height; `center` scales about the middle.
pub fn drag_frame(q: &[P; 4], handle: usize, from: P, to: P, ratio: Option<f64>, center: bool, step: bool) -> [P; 4] {
    let (u, v) = (unit(sub(q[1], q[0])), unit(sub(q[3], q[0])));
    let (w, h) = (dist(q[0], q[1]), dist(q[0], q[3]));
    let m = mid(q);
    match handle {
        8 => q.map(|c| add(c, sub(to, from), 1.0)),
        9 => {
            let ang = |p: P| (p.1 - m.1).atan2(p.0 - m.0);
            let mut a = ang(to) - ang(from);
            if step {
                let now = u.1.atan2(u.0);
                a = ((now + a) / (PI / 12.0)).round() * (PI / 12.0) - now;
            }
            let (s, c) = a.sin_cos();
            q.map(|p| {
                let d = sub(p, m);
                (m.0 + d.0 * c - d.1 * s, m.1 + d.0 * s + d.1 * c)
            })
        }
        _ => {
            // Which sides move: -1 left/top, 1 right/bottom, 0 neither.
            let (sx, sy) = [
                (-1.0, -1.0),
                (1.0, -1.0),
                (1.0, 1.0),
                (-1.0, 1.0),
                (0.0, -1.0),
                (1.0, 0.0),
                (0.0, 1.0),
                (-1.0, 0.0),
            ][handle];
            let anchor = if center {
                m
            } else {
                add(add(m, u, -sx * w / 2.0), v, -sy * h / 2.0)
            };
            let k = if center { 2.0 } else { 1.0 };
            let d = sub(to, anchor);
            let mut nw = if sx == 0.0 { w } else { (dot(d, u) * sx * k).max(1.0) };
            let mut nh = if sy == 0.0 { h } else { (dot(d, v) * sy * k).max(1.0) };
            if let Some(r) = ratio {
                if sx == 0.0 || (sy != 0.0 && nh * r > nw) {
                    nw = nh * r;
                } else {
                    nh = nw / r;
                }
            }
            let c = if center {
                m
            } else {
                add(add(anchor, u, sx * nw / 2.0), v, sy * nh / 2.0)
            };
            let at = |x: f64, y: f64| add(add(c, u, x * nw / 2.0), v, y * nh / 2.0);
            [at(-1.0, -1.0), at(1.0, -1.0), at(1.0, 1.0), at(-1.0, 1.0)]
        }
    }
}

/// Largest upright rectangle of the same proportions inside a `w` by `h` picture turned by `deg`.
pub fn inscribed(w: f64, h: f64, deg: f64) -> P {
    let (s, c) = deg.to_radians().abs().sin_cos();
    let k = (w / (w * c + h * s)).min(h / (w * s + h * c));
    (w * k, h * k)
}

pub fn round(p: P) -> (i32, i32) {
    (p.0.floor() as i32, p.1.floor() as i32)
}
pub fn poly(points: &[P], canvas: Rect) -> Plane {
    select::polygon(
        &[points.iter().map(|p| [p.0 as f32, p.1 as f32]).collect()],
        canvas,
        true,
    )
}

impl App {
    pub fn pos(&self, x: f64, y: f64) -> Option<P> {
        Some(self.d()?.view.to_canvas(x * self.scale, y * self.scale))
    }
    pub fn screen(&self, d: &Doc, p: P) -> P {
        let s = d.view.to_screen(p.0, p.1);
        (s.0 / self.scale, s.1 / self.scale)
    }
    /// A distance on screen, in canvas pixels.
    pub fn reach(&self, px: f64) -> f64 {
        self.d().map_or(px, |d| px * self.scale / d.view.zoom)
    }
    fn combine(&self, shift: bool, alt: bool) -> Combine {
        match (shift, alt) {
            (true, true) => Combine::Intersect,
            (true, _) => Combine::Add,
            (_, true) => Combine::Subtract,
            _ => [Combine::New, Combine::Add, Combine::Subtract, Combine::Intersect]
                [(self.tool.opt("combine") as usize).min(3)],
        }
    }
    pub fn select(&mut self, name: &'static str, plane: Plane, op: Combine) {
        let feather = self.tool.opt("feather");
        let Some(doc) = self.d().map(|d| d.doc().clone()) else {
            return;
        };
        let plane = if feather > 0.0 {
            select::feather(&plane, doc.canvas(), feather)
        } else {
            plane
        };
        let plane = select::combine(doc.selection.as_ref(), plane, op, doc.canvas());
        self.exec(Command::Select {
            name,
            plane: (!plane.is_empty()).then_some(plane),
        });
    }

    pub fn set_tool(&mut self, id: &str) {
        if self.tool.id == id {
            return;
        }
        // Finish what is under way: an open crop or transform is applied, not lost.
        if self.tool.frame.as_ref().is_some_and(|f| f.quad != f.start) {
            self.tool_apply();
        }
        if self.tool.bend.is_some() {
            self.end_bend(true);
        }
        self.tool_cancel();
        self.tool.id = id.into();
        match id {
            "crop" => self.begin_crop(),
            "transform" => self.begin_transform(),
            "mesh" => self.begin_bend(),
            _ => {}
        }
        let cursor = match id {
            "hand" => "grab",
            "move" => "move",
            "arrow" | "node" => "default",
            "text" => "text",
            _ => "crosshair",
        };
        self.global(|g| g.set_cursor(cursor.into()));
        self.dirty.panels = true;
        self.dirty.overlay = true;
    }
    pub fn leave_develop_tools(&mut self) {
        if self.dev.show_mask {
            self.dev.show_mask = false;
            self.refresh_sources();
        }
        if self.tool.id.starts_with("local-")
            || self.tool.id == "wb"
            || self.tool.frame.as_ref().is_some_and(|f| f.develop)
        {
            self.set_tool("hand");
        }
    }

    pub fn tool_param(&mut self, id: &str, v: f32, _t: &str) {
        self.dirty.panels = true;
        self.dirty.overlay = true;
        let Some(b) = id.strip_prefix("b-") else {
            match id {
                "apply" => return self.tool_apply(),
                "ink-brush" => return self.choose_ink(v),
                _ if id.starts_with("node-") => return self.path_command(id),
                "cancel" => return self.tool_cancel_frame(),
                "look" => {
                    let n = v as usize;
                    let l = n.checked_sub(2).and_then(|n| {
                        let d = self.d()?;
                        d.doc().walk().get(n).map(|l| l.1.id + 2)
                    });
                    self.tool
                        .opts
                        .insert("all".into(), l.unwrap_or(n.min(1) as LayerId) as f32);
                    return;
                }
                "mesh-cells" => {
                    self.tool.opts.insert(id.into(), v);
                    self.end_bend(false);
                    return self.begin_bend();
                }
                "flip-h" | "flip-v" => {
                    if let Some(f) = &mut self.tool.frame {
                        let q = f.quad;
                        f.quad = if id == "flip-h" {
                            [q[1], q[0], q[3], q[2]]
                        } else {
                            [q[3], q[2], q[1], q[0]]
                        };
                        self.preview_transform();
                    }
                    return;
                }
                _ => {}
            }
            self.tool.opts.insert(id.into(), v);
            if id == "ratio" {
                self.fit_ratio();
            }
            return;
        };
        let mut brush = self.tool.brush();
        match b {
            "size" => brush.size = v,
            "hardness" => brush.hardness = v / 100.0,
            "opacity" => brush.opacity = v / 100.0,
            "symmetry" => brush.symmetry = SYMMETRY[(v as usize).min(SYMMETRY.len() - 1)].1,
            "blend" => brush.blend = BlendMode::ALL[(v as usize).min(BlendMode::ALL.len() - 1)],
            "more" => {
                self.open_groups.insert("brush Tip".into());
                return self.set_workspace("paint");
            }
            _ => return,
        }
        self.tool.brushes.insert(self.tool.id.clone(), brush);
    }

    /// The whole picture as pixels, kept until the document changes.
    fn picture(&mut self) -> Option<Arc<Raster>> {
        let doc = self.d()?.seen();
        if let Some((k, r)) = &self.tool.picture
            && Arc::ptr_eq(k, &doc)
        {
            return Some(r.clone());
        }
        let r = Arc::new(flatten(&doc));
        self.tool.picture = Some((doc, r.clone()));
        Some(r)
    }

    pub fn color_at(&self, p: P, size: i32) -> Option<[f32; 4]> {
        let d = self.d()?;
        let doc = &d.preview.as_ref().map_or_else(|| d.seen(), |p| p.doc.clone());
        let k = doc.width as f64 / d.shown_size().0;
        let (x, y) = round((p.0 * k, p.1 * k));
        let r = Rect::new(x - size / 2, y - size / 2, x + size / 2 + 1, y + size / 2 + 1).intersect(&doc.canvas());
        if r.is_empty() {
            return None;
        }
        let px = flatten_area(doc, r).data;
        let a: f32 = px.iter().map(|p| p[3]).sum();
        let c = |i: usize| px.iter().map(|p| p[i] * p[3]).sum::<f32>() / a.max(1e-6);
        Some([c(0), c(1), c(2), a / px.len() as f32])
    }

    // ---- Pointer ----------------------------------------------------------------------------------------------

    #[allow(clippy::too_many_arguments)] // one per value of the window event
    pub fn pointer(&mut self, kind: &str, button: &str, x: f32, y: f32, shift: bool, ctrl: bool, alt: bool) {
        let s = (x as f64, y as f64);
        self.dirty.overlay = true;
        if kind == "leave" {
            self.tool.at = None;
            return;
        }
        self.tool.at = Some(s);
        if self.read_pen(kind, s.0, s.1) {
            return;
        }
        let Some(p) = self.pos(s.0, s.1) else { return };
        match (kind, button) {
            ("down", "middle") => self.tool.drag = Drag::Pan(s),
            ("down", "left") => self.down(s, p, shift, ctrl, alt),
            ("down", _) if self.workspace() == "paint" => self.open_radial(s.0, s.1),
            ("down", _) => {}
            ("move", _) => self.moved(s, p, shift, ctrl, alt),
            ("up", _) => {
                self.moved(s, p, shift, ctrl, alt);
                self.up(p, shift, alt);
                if self.tool.held.is_some() && self.tool.id == "eraser" {
                    self.release();
                }
            }
            ("double", _) => match self.tool.id.as_str() {
                "polygon-lasso" | "magnetic-lasso" | "pen" => self.tool_apply(),
                "rotate-view" => {
                    if let Some(d) = self.dm() {
                        d.view.angle = 0.0;
                    }
                    self.dirty.canvas = true;
                }
                "hand" => self.fit_view(),
                "arrow" => self.object_double(p),
                "node" => self.node_double(p),
                "gradient" if self.in_vector() => self.ramp_double(p),
                "width" => self.width_double(p),
                "net" => self.net_double(p),
                _ => {}
            },
            ("cancel", _) => {
                self.tool.drag = Drag::None;
                if let Some(d) = self.dm() {
                    d.ed.cancel_live();
                }
            }
            _ => {}
        }
    }

    pub fn fit_view(&mut self) {
        if let Some(d) = self.dm() {
            d.fit = true;
        }
        self.dirty.canvas = true;
    }

    fn down(&mut self, s: P, p: P, shift: bool, ctrl: bool, alt: bool) {
        if self.jobs.iter().any(|j| j.name == RETOUCH) {
            return;
        }
        if self.split < 1.0 && (s.0 - self.split as f64 * self.size.0).abs() < 8.0 {
            self.tool.drag = Drag::Split;
            return;
        }
        let id = self.tool.id.clone();
        if self.tool.uses_brush() && alt && !["quick-select", "local-brush"].contains(&id.as_str()) {
            if ["clone", "heal"].contains(&id.as_str()) {
                (self.tool.clone_from, self.tool.clone_off) = (Some(p), None);
                self.say("Source set");
            } else {
                self.pick_near(p);
            }
            return;
        }
        let vector = self.in_vector();
        let Some(d) = self.d() else { return };
        let canvas = d.doc().canvas();
        match id.as_str() {
            "arrow" => self.object_down(p, shift, ctrl),
            "artboard" => self.sheet_down(p),
            "node" => self.node_down(p, shift, ctrl),
            "gradient" if vector => self.ramp_down(p),
            "freehand" | "knife" | "rub" => self.tool.drag = Drag::Path(vec![p]),
            "ink" => self.tool.drag = Drag::Ink(std::mem::take(&mut self.stylus.samples)),
            "width" => self.width_down(p),
            "net" => self.net_down(p, shift),
            "scissors" => self.snip(p),
            "builder" => self.build_down(p, shift),
            "text" | "rect" | "ellipse" | "polygon" | "line" | "arc" | "spiral" | "grid" if vector => {
                self.tool.drag = Drag::New {
                    from: p,
                    to: p,
                    center: alt,
                }
            }
            "hand" => self.tool.drag = Drag::Pan(s),
            "zoom" => {
                let scale = self.scale;
                if let Some(d) = self.dm() {
                    d.view.zoom_at(s.0 * scale, s.1 * scale, if alt { 0.5 } else { 2.0 });
                }
                self.dirty.canvas = true;
            }
            "rotate-view" => {
                let c = (self.size.0 / 2.0, self.size.1 / 2.0);
                self.tool.drag = Drag::Turn {
                    from: (s.1 - c.1).atan2(s.0 - c.0),
                    angle: d.view.angle,
                };
            }
            "crop" | "transform" => {
                let Some(f) = &self.tool.frame else {
                    if id == "crop" {
                        self.begin_crop()
                    } else {
                        self.begin_transform()
                    }
                    return;
                };
                let mut h = hit(&f.quad, p, self.reach(9.0));
                if h == 9 && f.crop && f.develop {
                    h = 8;
                }
                self.tool.drag = Drag::Frame {
                    handle: h,
                    from: p,
                    quad: f.quad,
                };
            }
            "move" => self.begin_move(p, ctrl),
            "rect-select" | "ellipse-select" | "gradient" | "rect" | "ellipse" | "polygon" | "line" | "measure"
            | "panel-cut" | "straighten" | "local-linear" | "local-radial" => {
                if let Some(i) = self.local_handle(p) {
                    self.tool.drag = i;
                    return;
                }
                self.tool
                    .opts
                    .insert("op".into(), self.combine(shift, alt) as u8 as f32);
                self.tool.drag = Drag::Span { from: p, to: p };
            }
            "patch" => {
                if d.doc()
                    .selection
                    .as_ref()
                    .is_some_and(|s| s.get(round(p).0, round(p).1) > 0.0)
                {
                    self.tool.drag = Drag::Span { from: p, to: p };
                } else {
                    self.tool.opts.insert("op".into(), 0.0);
                    self.tool.drag = Drag::Path(vec![p]);
                }
            }
            "enclose" => self.tool.drag = Drag::Path(vec![p]),
            "lasso" | "quick-select" => {
                self.tool
                    .opts
                    .insert("op".into(), self.combine(shift, alt) as u8 as f32);
                self.tool.drag = Drag::Path(vec![p]);
            }
            "polygon-lasso" => {
                if self.tool.poly.is_empty() {
                    self.tool
                        .opts
                        .insert("op".into(), self.combine(shift, alt) as u8 as f32);
                }
                if self.tool.poly.len() > 2 && dist(self.tool.poly[0], p) < self.reach(8.0) {
                    self.tool_apply();
                } else {
                    self.tool.poly.push(p);
                }
            }
            "magnetic-lasso" => {
                if self.tool.poly.is_empty() {
                    self.tool
                        .opts
                        .insert("op".into(), self.combine(shift, alt) as u8 as f32);
                    self.tool.poly.push(p);
                } else if self.tool.poly.len() > 8 && dist(self.tool.poly[0], p) < self.reach(8.0) {
                    self.tool_apply();
                } else if let Some(way) = self.magnetic(p) {
                    self.tool.poly.extend(way);
                }
            }
            "wand" => {
                let (Some(pic), (x, y)) = (self.source_picture(), round(p)) else {
                    return;
                };
                if !canvas.contains(x, y) {
                    return;
                }
                let (tol, near) = (self.tool.opt("tolerance") / 100.0, self.tool.on("contiguous"));
                let op = self.combine(shift, alt);
                self.job(
                    "Selecting",
                    move |_| Ok(select::wand(&pic(), x, y, tol, near)),
                    move |a, plane| a.select("Magic wand", plane, op),
                );
            }
            "bucket" => self.bucket(p, None),
            "mesh" => self.bend_down(p),
            "tiles" => {
                self.place_tile(p, alt);
                if !alt {
                    self.tool.drag = Drag::Tiles;
                }
            }
            "bubble" => self.bubble_down(p),
            "board" => self.board_down(p, ctrl),
            "text" => self.place_text(p),
            "pen" => self.pen_down(p),
            "eyedropper" => {
                let n = [1, 3, 5, 11][(self.tool.opt("pick-size") as usize).min(3)];
                let own = self.color_at(p, n).map(|c| self.doc_to_screen([c[0], c[1], c[2]]));
                if let Some(c) = self.reference_color(p).or(own) {
                    if alt {
                        self.bg = c
                    } else {
                        self.set_fg(c)
                    }
                    self.dirty.panels = true;
                }
            }
            "sampler" => {
                let r = self.reach(10.0);
                if let Some(d) = self.dm() {
                    if alt {
                        d.samples.retain(|q| dist((q.0 as f64, q.1 as f64), p) > r);
                    } else if canvas.contains(round(p).0, round(p).1) {
                        d.samples.push(round(p));
                        if d.samples.len() > 4 {
                            d.samples.remove(0);
                        }
                    }
                }
            }
            "wb" => self.pick_white(p),
            "guide" => self.guide_down(p),
            "local-brush" => {
                self.tool.drag = Drag::Dabs(Vec::new());
                self.local_dab(p, true);
            }
            _ if self.tool.uses_brush() => self.begin_stroke(p, shift),
            _ => {}
        }
    }

    fn moved(&mut self, s: P, p: P, shift: bool, ctrl: bool, alt: bool) {
        let scale = self.scale;
        self.files.objects.loose = ctrl;
        let p = if !shift && matches!(self.tool.drag, Drag::New { .. }) {
            self.snap_point(p, &[])
        } else {
            p
        };
        match &mut self.tool.drag {
            Drag::None if self.tool.id == "builder" => drop(self.find_regions()),
            Drag::None => {}
            Drag::Nodes(_) => self.node_drag(p, shift, alt),
            Drag::Width(_) => self.width_drag(p),
            Drag::Points(_) => self.net_drag(p),
            Drag::Ink(v) => {
                for s in std::mem::take(&mut self.stylus.samples) {
                    if v.last().is_none_or(|l| (l.x - s.x).hypot(l.y - s.y) > 0.3) {
                        v.push(s);
                    }
                }
            }
            Drag::Objects(_) => self.object_drag(p, shift, alt),
            Drag::Sheet(_) => self.sheet_drag(p, shift, alt),
            Drag::Area { to, .. } => *to = p,
            Drag::New { from, center, .. } => {
                let (from, line) = (*from, self.tool.id == "line");
                *center = alt;
                let d = sub(p, from);
                let held = (line && !shift && !ctrl).then(|| self.along_guides(from, p)).flatten();
                let Drag::New { to, .. } = &mut self.tool.drag else {
                    return;
                };
                *to = match shift {
                    false => held.unwrap_or(p),
                    true if line => {
                        let a = (d.1.atan2(d.0) / (PI / 4.0)).round() * PI / 4.0;
                        let l = d.0.hypot(d.1);
                        (from.0 + a.cos() * l, from.1 + a.sin() * l)
                    }
                    true => {
                        let m = d.0.abs().max(d.1.abs());
                        (from.0 + m * d.0.signum(), from.1 + m * d.1.signum())
                    }
                };
            }
            Drag::Pan(last) => {
                let d = sub(s, *last);
                *last = s;
                if let Some(doc) = self.dm() {
                    doc.view.pan(d.0 * scale, d.1 * scale);
                }
                self.dirty.canvas = true;
            }
            Drag::Turn { from, angle } => {
                let (from, angle) = (*from, *angle);
                let c = (self.size.0 / 2.0, self.size.1 / 2.0);
                let mut a = angle + ((s.1 - c.1).atan2(s.0 - c.0) - from).to_degrees();
                if shift {
                    a = (a / 15.0).round() * 15.0;
                }
                if let Some(d) = self.dm() {
                    d.view.angle = a.rem_euclid(360.0);
                }
                self.dirty.canvas = true;
            }
            Drag::Split => {
                self.split = (s.0 / self.size.0).clamp(0.02, 0.98) as f32;
                self.dirty.canvas = true;
            }
            Drag::Paint(pt) => {
                for s in std::mem::take(&mut self.stylus.samples) {
                    pt.feed(s);
                }
                self.show_stroke();
            }
            Drag::Span { from, to } => {
                let from = *from;
                *to = p;
                let d = sub(p, from);
                if shift {
                    *to = match self.tool.id.as_str() {
                        "line" | "gradient" | "measure" | "panel-cut" => {
                            let a = (d.1.atan2(d.0) / (PI / 4.0)).round() * PI / 4.0;
                            let l = d.0.hypot(d.1);
                            (from.0 + a.cos() * l, from.1 + a.sin() * l)
                        }
                        _ => {
                            let m = d.0.abs().max(d.1.abs());
                            (from.0 + m * d.0.signum(), from.1 + m * d.1.signum())
                        }
                    };
                }
                let to = *to;
                match self.tool.id.as_str() {
                    "measure" => self.tool.measured = Some((from, to)),
                    "local-linear" | "local-radial" => self.drag_local(from, to, false),
                    "gradient" => {
                        self.drag_gradient_layer(from, to, false);
                    }
                    _ => {}
                }
            }
            Drag::Path(v) => {
                if v.last().is_none_or(|l| dist(*l, p) > 0.8) {
                    v.push(p);
                }
            }
            Drag::Move { .. } => self.drag_move(p, shift),
            Drag::Frame { handle, from, quad } => {
                let (h, from, quad) = (*handle, *from, *quad);
                // Moving by whole pixels keeps the picture sharp.
                let p = if h == 8 {
                    (from.0 + (p.0 - from.0).round(), from.1 + (p.1 - from.1).round())
                } else {
                    p
                };
                let ratio = self.ratio();
                let perspective = self.tool.on("perspective");
                let Some(f) = &mut self.tool.frame else { return };
                if h < 4 && ((!f.crop && ctrl) || f.free || (f.crop && perspective && !f.develop)) {
                    f.quad = quad;
                    f.quad[h] = p;
                    f.free = true;
                } else {
                    let own = dist(quad[0], quad[1]) / dist(quad[0], quad[3]).max(1e-9);
                    let r = if f.crop {
                        ratio
                    } else {
                        (h < 4 && !shift).then_some(own)
                    };
                    f.quad = drag_frame(&quad, h, from, p, r, alt, shift);
                }
                if f.develop {
                    self.keep_inside();
                }
                self.preview_transform();
            }
            Drag::Guide(i) => {
                let i = *i;
                if let Some(g) = self.dm().and_then(|d| d.guides.get_mut(i)) {
                    g.1 = if g.0 { p.1 } else { p.0 }.round();
                }
            }
            Drag::Assist { .. } => self.guide_drag(p, shift),
            Drag::Net(i) => {
                let i = *i;
                self.bend_drag(i, p);
            }
            Drag::Tail => self.drag_tail(p, false),
            Drag::Tiles => self.place_tile(p, false),
            Drag::Board { .. } => self.board_drag(p, shift),
            Drag::Handle(h) => {
                let h = *h;
                self.move_local_handle(h, p, false);
            }
            Drag::MoveShape { from, shape } => {
                let (from, shape) = (*from, shape.clone());
                self.move_shape(from, p, shape, false);
            }
            Drag::Node { i, part } => {
                let (i, part) = (*i, *part);
                self.move_node(i, part, p, false);
            }
            Drag::Pen => {
                if let Some(n) = self.tool.pen.last_mut() {
                    n.after = [p.0, p.1];
                    n.before = [2.0 * n.at[0] - p.0, 2.0 * n.at[1] - p.1];
                }
            }
            Drag::Dabs(_) => self.local_dab(p, false),
        }
    }

    fn up(&mut self, p: P, shift: bool, alt: bool) {
        let drag = std::mem::replace(&mut self.tool.drag, Drag::None);
        self.files.objects.aim = None;
        let op = [Combine::New, Combine::Add, Combine::Subtract, Combine::Intersect][self.tool.opt("op") as usize & 3];
        let Some(doc) = self.d().map(|d| d.doc().clone()) else {
            return;
        };
        let canvas = doc.canvas();
        match drag {
            Drag::Paint(pt) => self.end_stroke(*pt),
            Drag::Objects(g) => self.object_drop(&g),
            Drag::Sheet(g) => self.sheet_drop(&g),
            Drag::Nodes(g) => self.node_drop(&g),
            Drag::Width(g) => self.width_drop(&g),
            Drag::Points(g) => self.net_drop(&g, shift),
            Drag::Ink(v) => self.draw_ink(&v),
            Drag::Area { from, to } => {
                if dist(from, to) < self.reach(3.0) {
                    // A click beside everything; dragging would have chosen points.
                    if self.tool.id == "node" && !shift && self.pick_object(to, true).is_none() {
                        self.choose_objects(Vec::new());
                    }
                    return;
                }
                if self.tool.id == "node" && !self.chosen().is_empty() {
                    self.choose_nodes_in(from, to, shift);
                } else {
                    self.choose_area(from, to, shift);
                }
            }
            Drag::New { from, to, center } => {
                if self.tool.id == "text" {
                    self.draw_text(from, to);
                } else if dist(from, to) >= self.reach(3.0) {
                    self.draw_figure(from, to, center);
                }
            }
            Drag::Span { from, to } => {
                let small = dist(from, to) < self.reach(3.0);
                let r = Rect::from_corners(
                    (from.0.round() as i32, from.1.round() as i32),
                    (to.0.round() as i32, to.1.round() as i32),
                );
                match self.tool.id.as_str() {
                    "rect-select" | "ellipse-select" if small || r.is_empty() => {
                        if op == Combine::New && doc.selection.is_some() {
                            self.exec(Command::Select {
                                name: "Deselect",
                                plane: None,
                            });
                        }
                    }
                    "rect-select" => self.select("Rectangular selection", select::rect(r, canvas), op),
                    "ellipse-select" => self.select("Elliptical selection", select::ellipse(r, canvas), op),
                    "patch" if !small => self.patch(sub(to, from)),
                    "local-linear" | "local-radial" if !small => self.drag_local(from, to, true),
                    "gradient" if !small => self.gradient(from, to),
                    "straighten" if !small => self.straighten(from, to),
                    "rect" | "ellipse" | "polygon" | "line" if !small => self.place_figure(from, to, alt),
                    "panel-cut" if !small => self.cut_panels(from, to),
                    "bubble" if !small => self.place_bubble(from, to),
                    _ => {}
                }
            }
            Drag::Path(v) => match self.tool.id.as_str() {
                "freehand" => self.draw_free(&v),
                "knife" => self.cut_with(&v, shift),
                "rub" => self.rub_out(&v),
                "builder" => self.build(&v, alt),
                "quick-select" => {
                    let Some(pic) = self.source_picture() else { return };
                    let r = (self.tool.brush().size as f64 / 2.0 * 0.6).max(1.0);
                    let mut seeds = Vec::new();
                    for q in &v {
                        for k in 0..9 {
                            let (s, c) = (k as f64 * PI / 4.0).sin_cos();
                            let l = if k == 8 { 0.0 } else { r };
                            let q = round((q.0 + c * l, q.1 + s * l));
                            if canvas.contains(q.0, q.1) {
                                seeds.push(q);
                            }
                        }
                    }
                    if seeds.is_empty() {
                        return;
                    }
                    let tol = self.tool.opt("tolerance") / 100.0;
                    // Painting on extends what is there, as people expect from this tool.
                    let op = if op == Combine::New && doc.selection.is_some() {
                        Combine::Add
                    } else {
                        op
                    };
                    self.job(
                        "Selecting",
                        move |_| Ok(select::quick(&pic(), &seeds, tol)),
                        move |a, plane| a.select("Quick selection", plane, op),
                    );
                }
                "enclose" => {
                    if v.len() > 2 {
                        self.bucket(v[0], Some(v));
                    }
                }
                name if v.len() > 2 => {
                    let label = if name == "patch" { "Area to patch" } else { "Lasso" };
                    self.select(label, poly(&v, canvas), op);
                }
                _ if op == Combine::New && doc.selection.is_some() => {
                    self.exec(Command::Select {
                        name: "Deselect",
                        plane: None,
                    });
                }
                _ => {}
            },
            Drag::Move { .. } => {
                if let Some(d) = self.dm() {
                    d.ed.commit("Move");
                }
            }
            Drag::Assist { .. } => {
                if let Some(d) = self.dm() {
                    d.ed.commit("Move guide");
                }
            }
            Drag::Net(_) => self.preview_bend(),
            Drag::Tail => self.drag_tail(p, true),
            Drag::Tiles => {
                if let Some(d) = self.dm() {
                    d.ed.commit("Place tiles");
                }
            }
            Drag::Board { .. } => {
                if let Some(d) = self.dm() {
                    d.ed.commit("Move reference");
                }
            }
            Drag::Handle(h) => self.move_local_handle(h, p, true),
            Drag::MoveShape { from, shape } => self.move_shape(from, p, shape, true),
            Drag::Node { i, part } => self.move_node(i, part, p, true),
            Drag::Dabs(_) => self.develop("Mask brush", true, |_| {}),
            Drag::Guide(i) => {
                // Dropped outside the picture: remove it.
                if let Some(d) = self.dm() {
                    let (w, h) = (d.doc().width as f64, d.doc().height as f64);
                    if d.guides
                        .get(i)
                        .is_some_and(|g| g.1 < 0.0 || g.1 > if g.0 { h } else { w })
                    {
                        d.guides.remove(i);
                    }
                }
            }
            Drag::Pen | Drag::None | Drag::Pan(_) | Drag::Turn { .. } | Drag::Split | Drag::Frame { .. } => {}
        }
        let _ = shift;
    }

    #[allow(clippy::too_many_arguments)] // one per value of the window event
    pub fn wheel(&mut self, x: f32, y: f32, dx: f32, dy: f32, shift: bool, ctrl: bool, alt: bool) {
        let scale = self.scale;
        self.dirty.overlay = true;
        if alt && self.tool.uses_brush() {
            self.brush_size(if dy + dx > 0.0 { 1.1 } else { 1.0 / 1.1 });
            return;
        }
        let Some(d) = self.dm() else { return };
        if ctrl || shift || dx.abs() > dy.abs() {
            let (dx, dy) = if shift && dx == 0.0 { (dy, 0.0) } else { (dx, dy) };
            d.view.pan(dx as f64 * scale, dy as f64 * scale);
        } else {
            d.view
                .zoom_at(x as f64 * scale, y as f64 * scale, 1.0018f64.powf(dy as f64 * 1.4));
        }
        self.dirty.canvas = true;
    }

    pub fn brush_size(&mut self, k: f32) {
        let mut b = self.tool.brush();
        let n = (b.size * k).clamp(1.0, 1000.0);
        b.size = if (n - b.size).abs() < 1.0 {
            (b.size + if k > 1.0 { 1.0 } else { -1.0 }).clamp(1.0, 1000.0)
        } else {
            n.round()
        };
        self.tool.brushes.insert(self.tool.id.clone(), b);
        self.dirty.panels = true;
        self.dirty.overlay = true;
    }

    /// Space held down turns any tool into the hand.
    pub fn hold_hand(&mut self, on: bool) {
        if on {
            self.tool.hold("hand");
        } else {
            self.release();
        }
    }
    /// Back to the tool from before one was held.
    fn release(&mut self) {
        if let Some(t) = self.tool.held.take() {
            self.tool.id = t;
            if matches!(self.tool.drag, Drag::Pan(_)) {
                self.tool.drag = Drag::None;
            }
        }
    }
    pub fn pick_at(&mut self, x: f64, y: f64) {
        if let Some(p) = self.pos(x, y) {
            self.pick_near(p);
        }
    }
    /// The colour seen at a place, on a reference or in the picture.
    fn pick_near(&mut self, p: P) {
        let own = self.color_at(p, 1).map(|c| self.doc_to_screen([c[0], c[1], c[2]]));
        if let Some(c) = self.reference_color(p).or(own) {
            self.set_fg(c);
        }
    }

    /// Stop whatever is in progress without applying it.
    pub fn tool_cancel(&mut self) {
        self.tool.drag = Drag::None;
        self.tool.poly.clear();
        self.tool.pen.clear();
        self.tool.bend = None;
        let was = self.tool.frame.take();
        if let Some(d) = self.dm() {
            d.ed.cancel_live();
            d.fit |= was.as_ref().is_some_and(|f| f.develop);
        }
        if was.is_some_and(|f| f.develop) {
            self.refresh_sources();
        }
        self.dirty.canvas = true;
        self.dirty.overlay = true;
        self.dirty.panels = true;
    }
    fn tool_cancel_frame(&mut self) {
        if self.tool.bend.is_some() {
            return self.escape();
        }
        self.tool_cancel();
        self.set_tool(match self.workspace().as_str() {
            "develop" => "hand",
            "vector" => "arrow",
            _ => "move",
        });
    }
    pub fn escape(&mut self) {
        if self.in_vector() && self.object_escape() {
            return;
        }
        if self.tool.bend.is_some() {
            self.end_bend(false);
            return self.set_tool("brush");
        }
        let busy = self.tool.frame.is_some() || !self.tool.poly.is_empty() || !self.tool.pen.is_empty();
        if self.tool.frame.is_some() {
            self.tool_cancel_frame();
        } else if busy || !matches!(self.tool.drag, Drag::None) {
            self.tool_cancel();
        }
    }
    /// Backspace takes back the last point; returns whether there was one.
    pub fn pop_point(&mut self) -> bool {
        self.dirty.overlay = true;
        self.tool.pen.pop().is_some() || self.tool.poly.pop().is_some()
    }

    /// Enter: finish the open frame, path or outline.
    pub fn tool_apply(&mut self) {
        if self.tool.bend.is_some() {
            self.end_bend(true);
            return self.set_tool("brush");
        }
        let Some(doc) = self.d().map(|d| d.doc().clone()) else {
            return;
        };
        if self.tool.poly.len() > 2 {
            let v = std::mem::take(&mut self.tool.poly);
            let op =
                [Combine::New, Combine::Add, Combine::Subtract, Combine::Intersect][self.tool.opt("op") as usize & 3];
            self.select("Lasso", poly(&v, doc.canvas()), op);
            return;
        }
        if self.tool.pen.len() > 1 {
            self.finish_pen(false);
            return;
        }
        let Some(f) = self.tool.frame.take() else { return };
        self.dirty.canvas = true;
        if f.develop {
            let (w, h) = self.d().map_or((1.0, 1.0), Doc::shown_size);
            let c = [f.quad[0].0 / w, f.quad[0].1 / h, f.quad[2].0 / w, f.quad[2].1 / h];
            self.develop("Crop", true, |s| s.crop = c);
            self.fit_view();
            self.refresh_sources();
            self.set_tool("hand");
        } else if f.crop {
            let q = f.quad;
            let level = (q[0].1 - q[1].1).abs() < 0.01 && (q[0].0 - q[3].0).abs() < 0.01 && !f.free;
            if level {
                let at = |p: P| (p.0.round() as i32, p.1.round() as i32);
                let r = Rect::from_corners(at(q[0]), at(q[2]));
                if r != doc.canvas() {
                    self.exec(Command::Crop(r));
                }
            } else {
                let w = ((dist(q[0], q[1]) + dist(q[3], q[2])) / 2.0).round().max(1.0);
                let h = ((dist(q[0], q[3]) + dist(q[1], q[2])) / 2.0).round().max(1.0);
                match Mat3::from_quads(q, [(0.0, 0.0), (w, 0.0), (w, h), (0.0, h)]) {
                    Some(matrix) => drop(self.exec(Command::WarpCanvas {
                        matrix,
                        width: w as u32,
                        height: h as u32,
                    })),
                    None => self.fail("That frame cannot be used: its corners cross"),
                }
            }
            self.fit_view();
            self.set_tool(if self.in_vector() { "arrow" } else { "move" });
        } else {
            if let Some(d) = self.dm() {
                d.ed.cancel_live();
            }
            if f.quad != f.start {
                let ids = self.d().map(|d| d.selected.clone()).unwrap_or_default();
                let Some(matrix) = Mat3::from_quads(f.start, f.quad) else {
                    self.fail("That transform is not possible: its corners cross");
                    return;
                };
                let before = self.d().map_or(0, |d| d.ed.position());
                let mut error = None;
                if let Some(d) = self.dm() {
                    d.ed.edit_live(|doc| {
                        for id in ids {
                            if let Err(e) = edit::apply(doc, Command::Transform { id, matrix }) {
                                error = Some(e.to_string());
                            }
                        }
                    });
                    match &error {
                        None => d.ed.commit("Transform"),
                        Some(_) => d.ed.cancel_live(),
                    }
                }
                debug_assert!(error.is_some() || self.d().is_none_or(|d| d.ed.position() >= before));
                if let Some(e) = error {
                    self.fail(&e);
                }
            }
            self.tool.id = "transform".into();
            self.set_tool("move");
        }
    }

    // ---- Crop and transform -------------------------------------------------------------------------------------

    fn begin_crop(&mut self) {
        let develop = self.workspace() == "develop";
        let Some(d) = self.d() else { return };
        let mut q = corners(&d.doc().canvas());
        if develop {
            let (Some(s), Some((w, h))) = (self.photo_spec(), self.photo_size()) else {
                return;
            };
            let (c, w, h) = (s.settings.crop, w as f64, h as f64);
            q = [
                (c[0] * w, c[1] * h),
                (c[2] * w, c[1] * h),
                (c[2] * w, c[3] * h),
                (c[0] * w, c[3] * h),
            ];
        } else if let Some(s) = &d.doc().selection {
            // A selection suggests the frame.
            let b = s.bounds().intersect(&d.doc().canvas());
            if !b.is_empty() {
                q = corners(&b);
            }
        }
        self.tool.frame = Some(Frame {
            crop: true,
            develop,
            quad: q,
            start: q,
            free: false,
        });
        if develop {
            self.fit_view();
            self.refresh_sources();
        }
        self.fit_ratio();
    }

    pub fn begin_transform(&mut self) {
        // With a selection only the selected pixels are transformed, on a layer of their own.
        self.float_selection();
        let Some(d) = self.d() else { return };
        let doc = d.doc();
        let b = d
            .selected
            .iter()
            .filter_map(|i| doc.layer(*i))
            .fold(Rect::new(0, 0, 0, 0), |r, l| {
                r.union(&edit::layer_bounds(l, doc.canvas()))
            });
        if b.is_empty() {
            self.say("There is nothing on this layer to transform");
            return;
        }
        if let Some(l) = d.layer().filter(|l| l.locked) {
            let t = format!("The layer \"{}\" is locked", l.name);
            self.say(&t);
            return;
        }
        let q = corners(&b);
        self.tool.id = "transform".into();
        self.tool.frame = Some(Frame {
            crop: false,
            develop: false,
            quad: q,
            start: q,
            free: false,
        });
        self.dirty.panels = true;
        self.dirty.overlay = true;
    }

    /// Move the selected pixels of the active layer to a new layer.
    pub fn float_selection(&mut self) {
        let Some(d) = self.d() else { return };
        let (Some(l), Some(_)) = (d.layer(), &d.doc().selection) else {
            return;
        };
        if !matches!(l.kind, LayerKind::Raster(_)) || l.locked {
            return;
        }
        self.layer_from_selection(true);
    }

    fn ratio(&self) -> Option<f64> {
        let r = RATIOS[(self.tool.opt("ratio") as usize).min(RATIOS.len() - 1)].1;
        if r < 0.0 {
            let (w, h) = self.d()?.shown_size();
            return Some(w / h);
        }
        (r > 0.0).then_some(r)
    }
    fn fit_ratio(&mut self) {
        let Some(r) = self.ratio() else { return };
        let Some(f) = self.tool.frame.as_mut().filter(|f| f.crop) else {
            return;
        };
        let q = f.quad;
        let (w, h) = (dist(q[0], q[1]), dist(q[0], q[3]));
        let (nw, nh) = if w / h > r { (h * r, h) } else { (w, w / r) };
        let (u, v, m) = (unit(sub(q[1], q[0])), unit(sub(q[3], q[0])), mid(&q));
        let at = |x: f64, y: f64| add(add(m, u, x * nw / 2.0), v, y * nh / 2.0);
        f.quad = [at(-1.0, -1.0), at(1.0, -1.0), at(1.0, 1.0), at(-1.0, 1.0)];
        self.dirty.overlay = true;
    }
    /// Photos can only be cropped to what they contain.
    fn keep_inside(&mut self) {
        let Some((w, h)) = self.d().map(Doc::shown_size) else {
            return;
        };
        let ratio = self.ratio();
        let Some(f) = &mut self.tool.frame else { return };
        let (mut a, mut b) = (f.quad[0], f.quad[2]);
        if matches!(self.tool.drag, Drag::Frame { handle: 8, .. }) {
            let dx = (-a.0).max(0.0) - (b.0 - w).max(0.0);
            let dy = (-a.1).max(0.0) - (b.1 - h).max(0.0);
            (a, b) = ((a.0 + dx, a.1 + dy), (b.0 + dx, b.1 + dy));
        }
        (a, b) = ((a.0.max(0.0), a.1.max(0.0)), (b.0.min(w), b.1.min(h)));
        if let Some(r) = ratio {
            let (cw, ch) = (b.0 - a.0, b.1 - a.1);
            let k = (cw / r).min(ch);
            b = (a.0 + k * r, a.1 + k);
        }
        f.quad = [a, (b.0, a.1), b, (a.0, b.1)];
    }

    /// Show the transform while it is dragged; the result replaces the live edit when ready.
    pub fn preview_transform(&mut self) {
        self.dirty.overlay = true;
        let Some(f) = self.tool.frame.clone().filter(|f| !f.crop) else {
            return;
        };
        let Some(matrix) = Mat3::from_quads(f.start, f.quad) else {
            return;
        };
        let Some(d) = self.d() else { return };
        let (uid, base, ids) = (d.uid, d.ed.committed().clone(), d.selected.clone());
        self.quiet(
            "transform",
            move || {
                let mut doc = (*base).clone();
                for id in ids {
                    let _ = edit::apply(&mut doc, Command::Transform { id, matrix });
                }
                (base, doc)
            },
            move |a, (base, doc)| {
                // Applied or cancelled in the meantime?
                if a.tool.frame.as_ref().is_none_or(|f| f.crop) {
                    return;
                }
                if let Some(d) = a.by_uid(uid).filter(|d| Arc::ptr_eq(d.ed.committed(), &base)) {
                    d.ed.edit_live(|x| *x = doc);
                }
            },
        );
    }

    fn straighten(&mut self, a: P, b: P) {
        let d = sub(b, a);
        let mut deg = d.1.atan2(d.0).to_degrees();
        // Nearest axis: lines close to upright are made upright.
        deg -= (deg / 90.0).round() * 90.0;
        if deg.abs() < 0.01 {
            return;
        }
        if self.workspace() == "develop" {
            let Some((w, h)) = self.photo_size() else { return };
            self.develop("Straighten", true, |s| {
                let total = s.get("rotate") as f64 - deg;
                s.set("rotate", total as f32);
                let (iw, ih) = inscribed(w as f64, h as f64, total);
                let (x, y) = ((1.0 - iw / w as f64) / 2.0, (1.0 - ih / h as f64) / 2.0);
                s.crop = [x, y, 1.0 - x, 1.0 - y];
            });
            self.fit_view();
            self.set_tool("hand");
            return;
        }
        let Some(doc) = self.d().map(|d| d.doc().clone()) else {
            return;
        };
        let (w, h) = (doc.width as f64, doc.height as f64);
        let (nw, nh) = inscribed(w, h, deg);
        let (nw, nh) = (nw.floor().max(1.0), nh.floor().max(1.0));
        let m = Mat3::translate(nw / 2.0, nh / 2.0)
            .then_after(&Mat3::rotate(-deg))
            .then_after(&Mat3::translate(-w / 2.0, -h / 2.0));
        self.exec(Command::WarpCanvas {
            matrix: m,
            width: nw as u32,
            height: nh as u32,
        });
        self.fit_view();
    }

    // ---- Moving -------------------------------------------------------------------------------------------------

    fn begin_move(&mut self, p: P, ctrl: bool) {
        let r = self.reach(5.0);
        let Some(d) = self.dm() else { return };
        if let Some(i) = d
            .guides
            .iter()
            .position(|g| (if g.0 { p.1 } else { p.0 } - g.1).abs() < r)
        {
            self.tool.drag = Drag::Guide(i);
            return;
        }
        if self.tool.on("auto") != ctrl
            && let Some(l) = self.layer_at(p)
            && let Some(d) = self.dm()
            && !d.selected.contains(&l)
        {
            d.selected = vec![l];
            self.dirty.panels = true;
        }
        self.float_selection();
        let Some(d) = self.d() else { return };
        if let Some(l) = d.selected.iter().filter_map(|i| d.doc().layer(*i)).find(|l| l.locked) {
            let t = format!("The layer \"{}\" is locked", l.name);
            self.say(&t);
            return;
        }
        let ids = d.selected.clone();
        self.tool.drag = Drag::Move {
            from: p,
            ids,
            snap: Vec::new(),
        };
    }

    /// The topmost visible layer with something at this point.
    fn layer_at(&self, p: P) -> Option<LayerId> {
        let (x, y) = round(p);
        let doc = self.d()?.doc();
        doc.walk()
            .into_iter()
            .find(|(_, l)| {
                l.visible
                    && l.tiles()
                        .is_some_and(|t| t.get(x - l.offset.0, y - l.offset.1)[3] > 0.1)
            })
            .map(|(_, l)| l.id)
    }

    fn drag_move(&mut self, p: P, shift: bool) {
        let near = self.reach(6.0);
        let snap = self.tool.on("snap") && self.settings.snapping;
        let grid = self.tool.grid.then_some(self.settings.grid.max(1.0) as f64);
        let Drag::Move { from, ids, .. } = &self.tool.drag else {
            return;
        };
        let (from, ids) = (*from, ids.clone());
        let mut d = sub(p, from);
        if shift {
            if d.0.abs() > d.1.abs() { d.1 = 0.0 } else { d.0 = 0.0 }
        }
        let mut lines = Vec::new();
        let Some(doc) = self.docs.get_mut(self.cur) else { return };
        if snap {
            let base = doc.ed.committed().clone();
            let canvas = base.canvas();
            let bounds = |l: &Layer| edit::layer_bounds(l, canvas);
            let b = ids
                .iter()
                .filter_map(|i| base.layer(*i))
                .fold(Rect::new(0, 0, 0, 0), |r, l| r.union(&bounds(l)));
            // Targets: canvas, guides, and the other layers' edges and centres.
            let mut to: Vec<(bool, f64)> = doc.guides.clone();
            let mut push = |r: Rect| {
                for (h, a, b) in [(false, r.x0, r.x1), (true, r.y0, r.y1)] {
                    to.extend([(h, a as f64), (h, b as f64), (h, (a + b) as f64 / 2.0)]);
                }
            };
            push(canvas);
            base.layers
                .iter()
                .filter(|l| !ids.contains(&l.id) && l.visible && l.tiles().is_some())
                .for_each(|l| push(bounds(l)));
            for (h, lo, hi, v) in [(false, b.x0, b.x1, &mut d.0), (true, b.y0, b.y1, &mut d.1)] {
                let own = [lo as f64, hi as f64, (lo + hi) as f64 / 2.0];
                let mut best: Option<(f64, f64)> = None;
                for o in own {
                    let at = o + *v;
                    let line = grid.map(|g| (h, (at / g).round() * g));
                    for t in to.iter().chain(line.iter()).filter(|t| t.0 == h) {
                        if (t.1 - at).abs() < near && best.is_none_or(|b| (t.1 - at).abs() < b.0.abs()) {
                            best = Some((t.1 - at, t.1));
                        }
                    }
                }
                if let Some((by, line)) = best {
                    *v += by;
                    lines.push((h, line));
                }
            }
        }
        let (dx, dy) = (d.0.round() as i32, d.1.round() as i32);
        doc.ed.cancel_live();
        if dx != 0 || dy != 0 {
            doc.ed.edit_live(|x| {
                for id in ids {
                    let _ = edit::apply(x, Command::Move { id, dx, dy });
                }
            });
        }
        if let Drag::Move { snap, .. } = &mut self.tool.drag {
            *snap = lines;
        }
        self.dirty.canvas = true;
    }

    pub fn nudge(&mut self, dx: i32, dy: i32) {
        if self.nudge_objects(dx, dy) {
            return;
        }
        let ids = self.d().map(|d| d.selected.clone()).unwrap_or_default();
        for id in ids {
            self.exec_merged(Command::Move { id, dx, dy }, "nudge", false);
        }
    }

    // ---- Painting -----------------------------------------------------------------------------------------------

    /// The pixel layer to work on. Painting tools make one when something else is selected.
    pub fn pixel_layer(&mut self, make: bool) -> Option<LayerId> {
        if let Some(id) = self.drawing_for_paint() {
            let ok = self
                .d()
                .and_then(|d| d.doc().layer(id))
                .is_some_and(|l| !l.locked && l.visible);
            if ok {
                return Some(id);
            }
        }
        let d = self.d()?;
        match d.layer() {
            Some(l) if l.locked => {
                let t = format!("The layer \"{}\" is locked", l.name);
                self.say(&t);
                None
            }
            Some(l) if !l.visible => {
                self.say("This layer is hidden. Show it before painting on it");
                None
            }
            Some(l) if matches!(l.kind, LayerKind::Raster(_)) => Some(l.id),
            Some(l)
                if self.tool.uses_brush()
                    && !["heal", "spot-heal"].contains(&self.tool.id.as_str())
                    && crate::pixels::map_of(l).is_some() =>
            {
                Some(l.id)
            }
            _ if make => {
                let above = d.active();
                let layer = Layer::new("Painting", LayerKind::Raster(TileMap::default()));
                self.exec(Command::Add {
                    layer: Box::new(layer),
                    above,
                })
            }
            _ => {
                self.say("This tool changes pixels: select a pixel layer, or rasterize this one (Layer menu)");
                None
            }
        }
    }

    fn begin_stroke(&mut self, p: P, line: bool) {
        let id = self.tool.id.clone();
        let mut brush = self.tool.brush();
        let (snap, mirror) = self.stroke_guides(p);
        let axis = mirror.filter(|_| brush.symmetry == Symmetry::None).map(|m| {
            brush.symmetry = m.symmetry;
            m.axis()
        });
        let only = self.d().and_then(|d| d.doc().palette.as_ref()).filter(|p| p.only);
        let fg = only.and_then(|p| Some(yarumi_document::palette::float(p.colors[p.nearest(self.fg)?])));
        let fg = self.to_doc(fg.unwrap_or(self.fg));
        let Some(d) = self.d() else { return };
        let (doc, sel) = (d.doc().clone(), d.doc().selection.clone());
        let gray = [yarumi_document::blend::lum(self.fg); 3];
        let on_mask = |mode| if id == "eraser" { Mode::Paint([0.0; 3]) } else { mode };
        let simple = ["brush", "pencil", "eraser"].contains(&id.as_str());
        let (stroke, target) = if self.tool.quick_mask && simple {
            let plane = sel.unwrap_or_default();
            (
                Stroke::on_mask(brush, on_mask(Mode::Paint(gray)), plane, (0, 0), doc.canvas(), None),
                Target::Selection,
            )
        } else if d.mask_active && simple {
            let Some(l) = d.layer() else { return };
            let Some(m) = &l.mask else { return };
            (
                Stroke::on_mask(
                    brush,
                    on_mask(Mode::Paint(gray)),
                    m.plane.clone(),
                    l.offset,
                    doc.canvas(),
                    sel,
                ),
                Target::Mask(l.id),
            )
        } else {
            let make = ["brush", "pencil", "mixer"].contains(&id.as_str());
            let Some(l) = self.pixel_layer(make) else { return };
            let Some(doc) = self.d().map(|d| d.doc().clone()) else {
                return;
            };
            let Some(layer) = doc.layer(l) else { return };
            let base = match &layer.kind {
                LayerKind::Raster(t) => t,
                LayerKind::Derived { tiles, .. } => tiles,
                _ => return,
            };
            let mode = match id.as_str() {
                "eraser" => Mode::Erase,
                "clone" | "heal" => {
                    let Some(from) = self.tool.clone_from else {
                        self.say("First Alt+click the place to copy from");
                        return;
                    };
                    let off = self.tool.clone_off.filter(|_| self.tool.on("aligned"));
                    let (dx, dy) = off.unwrap_or(((from.0 - p.0).round() as i32, (from.1 - p.1).round() as i32));
                    self.tool.clone_off = Some((dx, dy));
                    Mode::Clone {
                        source: base.clone(),
                        dx,
                        dy,
                    }
                }
                // Shows where; the pixels are replaced when the stroke ends.
                "spot-heal" => Mode::Paint(self.to_doc([0.55, 0.36, 0.96])),
                "red-eye" => Mode::RedEye,
                "recolor" => {
                    let Some(c) = self.color_at(p, 1) else { return };
                    Mode::Recolor {
                        color: fg,
                        from: [c[0], c[1], c[2]],
                        tolerance: (self.tool.opt("tolerance") / 100.0 * 1.7).max(0.02),
                    }
                }
                "smudge" => Mode::Smudge { paint: None },
                "warp" => Mode::Warp(match self.tool.opt("warp") as u8 {
                    1 => Warp::Grow,
                    2 => Warp::Shrink,
                    3 => Warp::Twist,
                    _ => Warp::Push,
                }),
                "mixer" => Mode::Smudge { paint: Some(fg) },
                "blur" => Mode::Blur,
                "sharpen" => Mode::Sharpen,
                "dodge" => Mode::Dodge,
                "burn" => Mode::Burn,
                "sponge" if self.tool.on("desaturate") => Mode::Desaturate,
                "sponge" => Mode::Saturate,
                _ => Mode::Paint(fg),
            };
            let lock =
                self.tool.on("lock-alpha") && make || matches!(id.as_str(), "dodge" | "burn" | "sponge" | "red-eye");
            let s = Stroke::new(
                brush,
                mode,
                base.clone(),
                doc.depth,
                layer.offset,
                doc.canvas(),
                sel,
                lock,
            );
            (s, Target::Layer(l))
        };
        let mut pt = Painting {
            stroke,
            target,
            snap: snap.filter(|_| !line),
            fed: false,
        };
        pt.stroke.set_unit(self.reach(1.0) as f32);
        pt.stroke.set_wrap(self.tool.on("wrap"));
        if let Some((x, y, a)) = axis {
            pt.stroke.set_axis(x as f32, y as f32, a as f32);
        }
        if line && let (Some(l), Some(s)) = (self.tool.last, self.stylus.samples.first()) {
            pt.stroke.push(Sample {
                x: l.0 as f32,
                y: l.1 as f32,
                ..*s
            });
        }
        std::mem::take(&mut self.stylus.samples)
            .into_iter()
            .for_each(|s| pt.feed(s));
        if ["brush", "pencil", "mixer"].contains(&id.as_str()) {
            self.remember_color();
        }
        self.tool.drag = Drag::Paint(Box::new(pt));
        self.show_stroke();
    }

    fn show_stroke(&mut self) {
        let Drag::Paint(pt) = &mut self.tool.drag else { return };
        let Some(d) = self.docs.get_mut(self.cur) else { return };
        put_stroke(d, pt);
        self.dirty.canvas = true;
    }

    /// An airbrush sprays on while the pointer rests.
    pub fn hold_stroke(&mut self) {
        if self.stylus.fed.elapsed().as_millis() < 45 {
            return;
        }
        if let Drag::Paint(pt) = &mut self.tool.drag
            && pt.stroke.brush().airbrush
        {
            pt.stroke.hold(0.033);
            self.show_stroke();
        }
    }

    fn end_stroke(&mut self, mut pt: Painting) {
        self.tool.last = self.tool.at.and_then(|s| self.pos(s.0, s.1));
        pt.finish();
        let Some(d) = self.docs.get_mut(self.cur) else { return };
        put_stroke(d, &mut pt);
        self.dirty.panels = true;
        let name = TOOLS.iter().find(|t| t.id == self.tool.id).map_or("Paint", |t| t.label);
        let Target::Layer(id) = pt.target else {
            d.ed.commit(if pt.target == Target::Selection {
                "Paint selection"
            } else {
                "Paint mask"
            });
            return;
        };
        if self.tool.id != "heal" && self.tool.id != "spot-heal" {
            let before = d.ed.committed().layer(id).and_then(|l| l.tiles().cloned());
            let map = d
                .doc()
                .layer(id)
                .and_then(|l| crate::pixels::absorb(l, &before.unwrap_or_default()));
            if let Some(m) = map {
                return self.put_map(id, &m, true);
            }
            d.ed.commit(name);
            return;
        }
        // Coverage and pixels in layer coordinates.
        let cover = pt.stroke.coverage();
        let inner = cover.bounds();
        let base = d.ed.committed().clone();
        let old = base
            .layer(id)
            .and_then(|l| l.source_tiles().cloned())
            .unwrap_or_default();
        let (dx, dy) = self.tool.clone_off.unwrap_or_default();
        let off = base.layer(id).map_or((0, 0), |l| l.offset);
        let (fill, uid, depth) = (self.tool.id == "spot-heal", d.uid, base.depth);
        if inner.is_empty() {
            d.ed.cancel_live();
            return;
        }
        // Filling looks for material around the hole; healing needs only its border.
        let margin = if fill {
            (inner.width().max(inner.height()) * 2).clamp(64, 600)
        } else {
            4
        };
        let area = inner.grow(margin).intersect(&base.canvas().offset(-off.0, -off.1));
        self.job(
            RETOUCH,
            move |_| {
                let (before, mask) = (old.to_raster(area), cover.to_vec(area));
                let new = if fill {
                    retouch::fill(&before, &mask)
                } else {
                    // The untouched source, not the painted stroke: that one has no difference left at its border.
                    retouch::heal(&before, &old.to_raster(area.offset(dx, dy)), &mask)
                };
                let mut t = old.clone();
                let patch = TileMap::generate(depth, area, |x, y| {
                    new.data[(y - area.y0) as usize * new.width as usize + (x - area.x0) as usize]
                });
                merge(&mut t, patch, area, depth);
                Ok(t)
            },
            move |a, tiles| {
                if let Some(d) = a.by_uid(uid) {
                    d.ed.cancel_live();
                }
                if a.d().is_some_and(|d| d.uid == uid) {
                    a.exec(Command::SetPixels { id, name, tiles });
                }
            },
        );
    }

    fn patch(&mut self, by: P) {
        let Some(id) = self.pixel_layer(false) else { return };
        let Some(d) = self.d() else { return };
        let (doc, uid) = (d.doc().clone(), d.uid);
        let (dx, dy) = (by.0.round() as i32, by.1.round() as i32);
        self.job(
            RETOUCH,
            move |_| {
                let l = doc.layer(id).ok_or("The layer is gone")?;
                let (LayerKind::Raster(t), Some(sel)) = (&l.kind, &doc.selection) else {
                    return Err("Nothing is selected".into());
                };
                let off = l.offset;
                let area = sel.bounds().grow(4).intersect(&doc.canvas()).offset(-off.0, -off.1);
                let mask: Vec<f32> = sel.to_vec(area.offset(off.0, off.1));
                let new = retouch::heal(&t.to_raster(area), &t.to_raster(area.offset(dx, dy)), &mask);
                let patch = TileMap::generate(doc.depth, area, |x, y| {
                    new.data[(y - area.y0) as usize * new.width as usize + (x - area.x0) as usize]
                });
                let mut t = t.clone();
                merge(&mut t, patch, area, doc.depth);
                Ok(t)
            },
            move |a, tiles| {
                if a.d().is_some_and(|d| d.uid == uid) {
                    a.exec(Command::SetPixels {
                        id,
                        name: "Patch",
                        tiles,
                    });
                    a.exec(Command::Select {
                        name: "Deselect",
                        plane: None,
                    });
                }
            },
        );
    }

    /// Replace the selected part of the layer with matching surroundings.
    pub fn fill_from_surroundings(&mut self) {
        let Some(id) = self.pixel_layer(false) else { return };
        let Some(d) = self.d() else { return };
        let (doc, uid) = (d.doc().clone(), d.uid);
        self.job(
            RETOUCH,
            move |_| {
                let l = doc.layer(id).ok_or("The layer is gone")?;
                let (LayerKind::Raster(t), Some(sel)) = (&l.kind, &doc.selection) else {
                    return Err("Select the area to replace first".into());
                };
                let off = l.offset;
                let inner = sel.bounds();
                let margin = (inner.width().max(inner.height())).clamp(64, 800);
                let area = inner.grow(margin).intersect(&doc.canvas()).offset(-off.0, -off.1);
                let new = retouch::fill(&t.to_raster(area), &sel.to_vec(area.offset(off.0, off.1)));
                let patch = TileMap::generate(doc.depth, area, |x, y| {
                    new.data[(y - area.y0) as usize * new.width as usize + (x - area.x0) as usize]
                });
                let mut t = t.clone();
                merge(&mut t, patch, area, doc.depth);
                Ok(t)
            },
            move |a, tiles| {
                if a.d().is_some_and(|d| d.uid == uid) {
                    a.exec(Command::SetPixels {
                        id,
                        name: "Fill from surroundings",
                        tiles,
                    });
                }
            },
        );
    }

    pub fn colors(&self) -> ([f32; 4], [f32; 4]) {
        let (a, b) = (self.to_doc(self.fg), self.to_doc(self.bg));
        let clear = self.tool.on("clear");
        (
            [a[0], a[1], a[2], 1.0],
            if clear {
                [a[0], a[1], a[2], 0.0]
            } else {
                [b[0], b[1], b[2], 1.0]
            },
        )
    }
    /// On a gradient layer the drag moves that layer's gradient.
    fn drag_gradient_layer(&mut self, from: P, to: P, done: bool) -> bool {
        let Some(Layer {
            id,
            kind: LayerKind::Gradient(mut g),
            ..
        }) = self.d().and_then(Doc::layer).cloned()
        else {
            return false;
        };
        (g.from, g.to) = ([from.0 as f32, from.1 as f32], [to.0 as f32, to.1 as f32]);
        self.exec_merged(Command::SetGradient(id, g), "gradient drag", done);
        true
    }
    fn gradient(&mut self, from: P, to: P) {
        if self.drag_gradient_layer(from, to, true) {
            return;
        }
        let (a, b) = self.colors();
        let g = edit::linear_gradient(
            [from.0 as f32, from.1 as f32],
            [to.0 as f32, to.1 as f32],
            a,
            b,
            self.tool.opt("radial") > 0.5,
        );
        if self.tool.on("as-layer") {
            let above = self.d().and_then(Doc::active);
            let mut l = Layer::new("Gradient", LayerKind::Gradient(g));
            l.mask = self
                .d()
                .and_then(|d| d.doc().selection.clone())
                .map(yarumi_document::Mask::new);
            self.exec(Command::Add {
                layer: Box::new(l),
                above,
            });
            return;
        }
        let Some(id) = self.pixel_layer(true) else { return };
        let area = self.area();
        let Some(tiles) = self
            .d()
            .and_then(|d| edit::fill_pixels(d.doc(), id, &area, |x, y| g.eval(x as f32 + 0.5, y as f32 + 0.5)))
        else {
            return;
        };
        self.exec(Command::SetPixels {
            id,
            name: "Gradient",
            tiles,
        });
    }

    fn magnetic(&mut self, p: P) -> Option<Vec<P>> {
        let pic = self.picture()?;
        let last = *self.tool.poly.last()?;
        let inside = |p: P| {
            (
                p.0.clamp(0.0, pic.width as f64 - 1.0) as i32,
                p.1.clamp(0.0, pic.height as f64 - 1.0) as i32,
            )
        };
        Some(
            select::live_wire(&pic, inside(last), inside(p))
                .into_iter()
                .map(|q| (q.0 as f64 + 0.5, q.1 as f64 + 0.5))
                .collect(),
        )
    }

    // ---- Text and shapes ----------------------------------------------------------------------------------------

    pub fn add_derived(
        &mut self,
        name: &str,
        kind: &str,
        spec: &impl serde::Serialize,
        xform: Mat3,
    ) -> Option<LayerId> {
        let above = self.d().and_then(Doc::active);
        let source = Source {
            kind: kind.into(),
            spec: serde_json::to_value(spec).unwrap_or_default(),
            xform,
            stale: true,
            art: None,
            drawn: Default::default(),
        };
        let l = Layer::new(
            name,
            LayerKind::Derived {
                source,
                tiles: TileMap::default(),
            },
        );
        self.exec(Command::Add {
            layer: Box::new(l),
            above,
        })
    }

    fn place_text(&mut self, p: P) {
        let is_text = |l: &Layer| matches!(&l.kind, LayerKind::Derived { source, .. } if source.kind == TEXT);
        if let Some(id) = self.layer_at(p)
            && let Some(d) = self.dm()
            && d.doc().layer(id).is_some_and(is_text)
        {
            d.selected = vec![id];
            self.dirty.panels = true;
            return;
        }
        let c = self.to_doc(self.fg);
        let size = self.tool.opt("text-size");
        let spec = TextSpec {
            text: "Text".into(),
            size,
            fill: Paint::Solid([c[0], c[1], c[2], 1.0]),
            ..Default::default()
        };
        self.add_derived("Text", TEXT, &spec, Mat3::translate(p.0, p.1 - size as f64));
        self.say("Type the text in the Properties panel");
    }

    fn shape_style(&self, line: bool) -> (Option<Paint>, Option<yarumi_vector::Stroke>) {
        let (f, b) = (self.to_doc(self.fg), self.to_doc(self.bg));
        let w = self.tool.opt("shape-stroke");
        let c = |c: [f32; 3]| [c[0], c[1], c[2], 1.0];
        let fill = (!line && (self.tool.on("shape-fill") || w <= 0.0)).then(|| Paint::Solid(c(f)));
        let color = c(if fill.is_some() { b } else { f });
        let stroke = (line || w > 0.0).then(|| yarumi_vector::Stroke {
            width: if w > 0.0 { w } else { 4.0 },
            color,
            dash: Vec::new(),
            round: false,
        });
        (fill, stroke)
    }

    fn place_figure(&mut self, a: P, b: P, center: bool) {
        let id = self.tool.id.clone();
        let (mut x0, mut y0) = (a.0.min(b.0), a.1.min(b.1));
        let (mut w, mut h) = ((a.0 - b.0).abs().max(1.0), (a.1 - b.1).abs().max(1.0));
        if center {
            (x0, y0, w, h) = (a.0 - w, a.1 - h, w * 2.0, h * 2.0);
        }
        let (name, figure, at) = match id.as_str() {
            "rect" => ("Rectangle", Figure::Rect { w, h, radius: 0.0 }, (x0, y0)),
            "ellipse" => ("Ellipse", Figure::Ellipse { w, h }, (x0, y0)),
            "polygon" => {
                let r = dist(a, b);
                let inner = 1.0 - self.tool.opt("star") as f64 / 100.0;
                (
                    "Polygon",
                    Figure::Polygon {
                        r,
                        sides: self.tool.opt("points") as u32,
                        inner,
                    },
                    (a.0 - r, a.1 - r),
                )
            }
            _ => (
                "Line",
                Figure::Line {
                    x: b.0 - a.0,
                    y: b.1 - a.1,
                },
                a,
            ),
        };
        let (fill, stroke) = self.shape_style(id == "line");
        self.add_derived(
            name,
            SHAPE,
            &ShapeSpec {
                figure,
                fill,
                stroke,
                evenodd: false,
            },
            Mat3::translate(at.0, at.1),
        );
    }

    /// Nodes of the selected path layer in canvas coordinates.
    fn path_nodes(&self) -> Option<(LayerId, Source, ShapeSpec, Vec<Node>, Mat3)> {
        let l = self.d()?.layer()?;
        let LayerKind::Derived { source, .. } = &l.kind else {
            return None;
        };
        let s: ShapeSpec = serde_json::from_value(source.spec.clone())
            .ok()
            .filter(|_| source.kind == SHAPE)?;
        let Figure::Path { nodes, .. } = &s.figure else {
            return None;
        };
        let m = Mat3::translate(l.offset.0 as f64, l.offset.1 as f64).then_after(&source.xform);
        let at = |p: [f64; 2]| {
            let q = m.apply(p[0], p[1]);
            [q.0, q.1]
        };
        let nodes = nodes
            .iter()
            .map(|n| Node {
                at: at(n.at),
                before: at(n.before),
                after: at(n.after),
            })
            .collect();
        Some((l.id, source.clone(), s, nodes, m))
    }

    /// Where a line from here to there runs along a perspective or isometric guide.
    fn along_guides(&self, from: P, to: P) -> Option<P> {
        if !self.in_vector() || self.tool.opt("follow") < 0.5 {
            return None;
        }
        let list = &self.d()?.doc().assists;
        let mut s = yarumi_document::assist::Snap::new(list, [from.0, from.1], self.reach(12.0))?;
        let (_, q) = s.at([to.0, to.1])?;
        // A line that clearly goes elsewhere is left alone.
        let q = (q[0], q[1]);
        (dist(q, to) < self.reach(10.0)).then_some(q)
    }
    fn pen_down(&mut self, p: P) {
        let p = match self.tool.pen.last().map(|n| (n.at[0], n.at[1])) {
            Some(q) => self.along_guides(q, p).unwrap_or(p),
            None => p,
        };
        let r = self.reach(7.0);
        let near = |q: [f64; 2]| dist((q[0], q[1]), p) < r;
        if self.tool.pen.is_empty()
            && let Some((.., nodes, _)) = self.path_nodes()
        {
            for (i, n) in nodes.iter().enumerate() {
                let part = if near(n.at) {
                    0
                } else if near(n.before) {
                    1
                } else if near(n.after) {
                    2
                } else {
                    continue;
                };
                self.tool.drag = Drag::Node { i, part };
                return;
            }
        }
        if self.tool.pen.len() > 1 && self.tool.pen.first().is_some_and(|n| near(n.at)) {
            self.finish_pen(true);
            return;
        }
        self.tool.pen.push(Node::corner(p.0, p.1));
        self.tool.drag = Drag::Pen;
    }
    fn move_node(&mut self, i: usize, part: u8, p: P, done: bool) {
        let Some((id, source, mut s, _, m)) = self.path_nodes() else {
            return;
        };
        let Some(inv) = m.inverse() else { return };
        let q = inv.apply(p.0, p.1);
        if let Figure::Path { nodes, .. } = &mut s.figure
            && let Some(n) = nodes.get_mut(i)
        {
            match part {
                0 => {
                    let d = [q.0 - n.at[0], q.1 - n.at[1]];
                    for v in [&mut n.at, &mut n.before, &mut n.after] {
                        *v = [v[0] + d[0], v[1] + d[1]];
                    }
                }
                1 => n.before = [q.0, q.1],
                _ => n.after = [q.0, q.1],
            }
        }
        self.set_spec(id, source, &s, done);
    }
    fn finish_pen(&mut self, closed: bool) {
        self.tool.drag = Drag::None;
        let nodes = std::mem::take(&mut self.tool.pen);
        if self.in_vector() {
            return self.draw_path(nodes, closed);
        }
        let (fill, stroke) = self.shape_style(false);
        let (fill, stroke) = if closed || stroke.is_some() {
            (fill.filter(|_| closed), stroke)
        } else {
            self.shape_style(true)
        };
        self.add_derived(
            "Path",
            SHAPE,
            &ShapeSpec {
                figure: Figure::Path { nodes, closed },
                fill,
                stroke,
                evenodd: false,
            },
            Mat3::IDENTITY,
        );
    }

    // ---- Develop ------------------------------------------------------------------------------------------------

    /// Canvas position to a fraction of the photo, as masks are stored.
    fn to_photo(&self, p: P) -> Option<[f32; 2]> {
        let g = self.photo_geometry()?;
        let q = g.to_source(p.0, p.1);
        Some([(q.0 / g.src.0) as f32, (q.1 / g.src.1) as f32])
    }
    fn photo_to_canvas(&self, p: [f32; 2]) -> Option<P> {
        let g = self.photo_geometry()?;
        Some(g.to_output(p[0] as f64 * g.src.0, p[1] as f64 * g.src.1))
    }
    fn pick_white(&mut self, p: P) {
        let (Some(q), Some(s)) = (self.to_photo(p), self.photo_spec()) else {
            return;
        };
        let Ok(o) = crate::develop::open_photo(&self.dev.cache, &s.path) else {
            return;
        };
        let (w, h) = (o.proxy.width as i32, o.proxy.height as i32);
        let (cx, cy) = ((q[0] * w as f32) as i32, (q[1] * h as f32) as i32);
        if cx < 0 || cy < 0 || cx >= w || cy >= h {
            return;
        }
        let mut c = [0.0f32; 3];
        for i in 0..25 {
            let (x, y) = ((cx + i % 5 - 2).clamp(0, w - 1), (cy + i / 5 - 2).clamp(0, h - 1));
            let v = o.proxy.data[(y * w + x) as usize];
            (0..3).for_each(|k| c[k] += v[k] / 25.0);
        }
        match yarumi_develop::neutral(c) {
            Some((t, u)) => {
                self.develop("White balance", true, |s| {
                    s.set("temp", t);
                    s.set("tint", u);
                });
                self.set_tool("hand");
            }
            None => self.say("That spot is too dark to judge its colour"),
        }
    }

    fn local_shape(&self) -> Option<Local> {
        let s = self.photo_spec()?.settings;
        s.locals.get(self.dev.local)?.parts.last().map(|p| p.1.clone())
    }
    /// Points of the current mask that can be dragged, on the canvas.
    fn local_points(&self) -> Vec<P> {
        let v = match self.local_shape() {
            Some(Local::Linear { from, to }) => vec![from, to],
            Some(Local::Radial {
                center, radius, angle, ..
            }) => {
                let Some(g) = self.photo_geometry() else {
                    return Vec::new();
                };
                let e = g.src.0.max(g.src.1) as f32;
                let (s, c) = angle.to_radians().sin_cos();
                let at = |x: f32, y: f32| {
                    let (x, y) = (x * radius[0] * e, y * radius[1] * e);
                    [
                        center[0] + (x * c - y * s) / g.src.0 as f32,
                        center[1] + (x * s + y * c) / g.src.1 as f32,
                    ]
                };
                vec![center, at(1.0, 0.0), at(0.0, 1.0)]
            }
            _ => Vec::new(),
        };
        v.into_iter().filter_map(|p| self.photo_to_canvas(p)).collect()
    }
    fn local_handle(&self, p: P) -> Option<Drag> {
        if !self.tool.id.starts_with("local-") {
            return None;
        }
        let r = self.reach(9.0);
        let i = self.local_points().iter().position(|q| dist(*q, p) < r)?;
        if i == 0 && matches!(self.local_shape(), Some(Local::Radial { .. })) {
            return Some(Drag::MoveShape {
                from: p,
                shape: self.local_shape()?,
            });
        }
        Some(Drag::Handle(i))
    }
    fn move_local_handle(&mut self, h: usize, p: P, done: bool) {
        let (Some(q), Some(mut s), Some(g)) = (self.to_photo(p), self.local_shape(), self.photo_geometry()) else {
            return;
        };
        match &mut s {
            Local::Linear { from, to } => *(if h == 0 { from } else { to }) = q,
            Local::Radial {
                center, radius, angle, ..
            } => {
                let e = g.src.0.max(g.src.1);
                let d = (
                    (q[0] - center[0]) as f64 * g.src.0 / e,
                    (q[1] - center[1]) as f64 * g.src.1 / e,
                );
                radius[h - 1] = (d.0.hypot(d.1) as f32).max(0.005);
                if h == 1 {
                    *angle = d.1.atan2(d.0).to_degrees() as f32;
                }
            }
            _ => return,
        }
        self.place_shape(s, false, done);
    }
    fn move_shape(&mut self, from: P, to: P, mut s: Local, done: bool) {
        let (Some(a), Some(b)) = (self.to_photo(from), self.to_photo(to)) else {
            return;
        };
        if let Local::Radial { center, .. } = &mut s {
            *center = [center[0] + b[0] - a[0], center[1] + b[1] - a[1]];
        }
        self.place_shape(s, false, done);
    }
    fn drag_local(&mut self, from: P, to: P, done: bool) {
        if dist(from, to) < self.reach(3.0) {
            return;
        }
        let (Some(a), Some(b), Some(g)) = (self.to_photo(from), self.to_photo(to), self.photo_geometry()) else {
            return;
        };
        let shape = if self.tool.id == "local-linear" {
            Local::Linear { from: a, to: b }
        } else {
            let e = g.src.0.max(g.src.1) as f32;
            let r = [
                ((b[0] - a[0]).abs() * g.src.0 as f32 / e).max(0.005),
                ((b[1] - a[1]).abs() * g.src.1 as f32 / e).max(0.005),
            ];
            Local::Radial {
                center: a,
                radius: r,
                angle: 0.0,
                feather: 0.5,
            }
        };
        // The first movement creates the mask; the live edit tells whether that has happened.
        let first = self.d().is_some_and(|d| !d.ed.is_live());
        self.place_shape(shape, first, done);
        if done {
            // Give the new mask a visible effect to start from.
            self.dirty.panels = true;
        }
    }
    fn local_dab(&mut self, p: P, start: bool) {
        let b = self.tool.brush();
        let (Some(q), Some(g)) = (self.to_photo(p), self.photo_geometry()) else {
            return;
        };
        let r = b.size / 2.0 / g.src.0.max(g.src.1) as f32;
        let strength = if self.tool.on("erase") { -b.opacity } else { b.opacity };
        let asp = (g.src.0 / g.src.0.max(g.src.1), g.src.1 / g.src.0.max(g.src.1));
        let Drag::Dabs(list) = &mut self.tool.drag else { return };
        if let Some(l) = list.last()
            && (((l[0] - q[0]) as f64 * asp.0).hypot((l[1] - q[1]) as f64 * asp.1) as f32) < r * 0.3
        {
            return;
        }
        let dab = [q[0], q[1], r, strength];
        list.push(dab);
        match self.local_shape() {
            Some(Local::Brush { mut dabs, hardness }) if !start || self.d().is_some() => {
                dabs.push(dab);
                self.place_shape(Local::Brush { dabs, hardness }, false, false);
            }
            _ => self.place_shape(
                Local::Brush {
                    dabs: vec![dab],
                    hardness: b.hardness,
                },
                true,
                false,
            ),
        }
    }

    // ---- Overlay ------------------------------------------------------------------------------------------------

    pub fn draw_overlay(&mut self) {
        let board = if self.studio() { self.board_rows() } else { Vec::new() };
        self.global(|g| crate::panels::sync(&g.get_board(), board));
        let Some(d) = self.d() else {
            self.global(|g| {
                g.set_overlay("".into());
                g.set_overlay_fill("".into());
                g.set_guides("".into());
                g.set_guides_faint("".into());
                crate::panels::sync(&g.get_labels(), Vec::new());
            });
            return;
        };
        let (mut o, mut fill, mut guides, mut faint) = (String::new(), String::new(), String::new(), String::new());
        let mut labels: Vec<Label> = Vec::new();
        let at = |p: P| self.screen(d, p);
        let path = |o: &mut String, pts: &[P], close: bool| {
            for (i, p) in pts.iter().enumerate() {
                let q = self.screen(d, *p);
                let _ = write!(o, "{}{:.1} {:.1} ", if i == 0 { 'M' } else { 'L' }, q.0, q.1);
            }
            if close {
                o.push_str("Z ");
            }
        };
        let circle = |o: &mut String, c: P, r: f64| {
            let _ = write!(
                o,
                "M{:.1} {:.1}a{r:.1} {r:.1} 0 1 0 {:.1} 0a{r:.1} {r:.1} 0 1 0 {:.1} 0Z ",
                c.0 - r,
                c.1,
                2.0 * r,
                -2.0 * r
            );
        };
        let square = |o: &mut String, p: P| {
            let _ = write!(o, "M{:.1} {:.1}h7v7h-7Z ", p.0 - 3.5, p.1 - 3.5);
        };
        let label = |labels: &mut Vec<Label>, p: P, t: String| {
            labels.push(Label {
                x: p.0 as f32 + 14.0,
                y: p.1 as f32 + 14.0,
                text: t.into(),
            });
        };
        let ellipse = |a: P, b: P| -> Vec<P> {
            let (c, r) = (
                ((a.0 + b.0) / 2.0, (a.1 + b.1) / 2.0),
                ((a.0 - b.0) / 2.0, (a.1 - b.1) / 2.0),
            );
            (0..72)
                .map(|i| (i as f64 * PI / 36.0).sin_cos())
                .map(|(s, k)| (c.0 + k * r.0, c.1 + s * r.1))
                .collect()
        };
        let long = 1e5;
        let mut line = |g: &(bool, f64)| {
            let ends = if g.0 {
                [(-long, g.1), (long, g.1)]
            } else {
                [(g.1, -long), (g.1, long)]
            };
            path(&mut guides, &ends, false);
        };
        d.guides.iter().for_each(&mut line);
        if let Drag::Move { snap, .. } = &self.tool.drag {
            snap.iter().for_each(&mut line);
        }
        let (w, h) = d.shown_size();
        for l in crate::guides::composition(self.tool.opt("composition") as usize, w, h) {
            path(&mut faint, &l, false);
        }
        if self.tool.opt("icon-guides") > 0.5 && self.in_vector() {
            let boards: Vec<_> = d.doc().boards.iter().map(|b| [b.x, b.y, b.w, b.h]).collect();
            for r in if boards.is_empty() {
                vec![[0.0, 0.0, w, h]]
            } else {
                boards
            } {
                for l in crate::guides::icon_lines(r) {
                    path(&mut faint, &l, false);
                }
            }
        }
        for l in self.page_lines() {
            path(&mut guides, &l, false);
        }
        if let Some(b) = &self.tool.bend {
            for l in b.mesh.lines() {
                path(&mut o, &l.iter().map(|q| (q[0], q[1])).collect::<Vec<_>>(), false);
            }
            b.mesh.points.iter().for_each(|q| square(&mut o, at((q[0], q[1]))));
        }
        if self.tool.id == "board" {
            for r in d.doc().refs.iter().filter(|r| r.shown) {
                let c = App::board_corners(r);
                path(&mut o, &c, true);
                c.iter().for_each(|q| square(&mut o, at(*q)));
            }
        }
        if self.tool.id == "bubble"
            && let Some(q) = self.tail()
        {
            square(&mut o, at(q));
        }
        // The frame of a moving camera.
        if let Some(k) = self.camera_key() {
            let m = k.matrix(w, h);
            let c = [(0.0, 0.0), (w, 0.0), (w, h), (0.0, h)].map(|q| m.apply(q.0, q.1));
            path(&mut guides, &c, true);
        }
        let seen = self.canvas_view(d);
        for a in d.doc().assists.iter().filter(|a| a.on || self.tool.id == "guide") {
            let (own, grid) = a.drawing(seen);
            let line =
                |o: &mut String, l: &Vec<[f64; 2]>| path(o, &l.iter().map(|q| (q[0], q[1])).collect::<Vec<_>>(), false);
            own.iter().for_each(|l| line(&mut guides, l));
            grid.iter().for_each(|l| line(&mut faint, l));
            if self.tool.id == "guide" {
                a.points.iter().for_each(|q| square(&mut o, at((q[0], q[1]))));
            }
        }
        if self.in_vector() {
            self.object_overlay(d, &mut o, &mut faint);
            self.sheet_overlay(d, &mut o, &mut guides, &mut faint, &mut labels);
        }
        let size = |a: P, b: P| format!("{:.0} × {:.0}", (a.0 - b.0).abs(), (a.1 - b.1).abs());
        let id = self.tool.id.as_str();
        match &self.tool.drag {
            Drag::Area { from: a, to: b } => path(&mut o, &[*a, (b.0, a.1), *b, (a.0, b.1)], true),
            Drag::New { from, to, .. } => label(&mut labels, at(*to), size(*from, *to)),
            Drag::Span { from, to } => {
                let (a, b) = (*from, *to);
                match id {
                    "ellipse-select" | "ellipse" => path(&mut o, &ellipse(a, b), true),
                    "rect-select" | "rect" => path(&mut o, &[a, (b.0, a.1), b, (a.0, b.1)], true),
                    "polygon" => circle(&mut o, at(a), dist(at(a), at(b))),
                    "local-linear" | "local-radial" => {}
                    _ => path(&mut o, &[a, b], false),
                }
                if ["ellipse-select", "ellipse", "rect-select", "rect"].contains(&id) {
                    label(&mut labels, at(b), size(a, b));
                }
            }
            Drag::Path(v) if id == "quick-select" => {
                let r = self.tool.brush().size as f64 / 2.0 * d.view.zoom / self.scale;
                v.iter().step_by(4).for_each(|p| circle(&mut o, at(*p), r));
            }
            Drag::Path(_) if id == "builder" => {}
            Drag::Ink(v) => path(
                &mut o,
                &v.iter().map(|s| (s.x as f64, s.y as f64)).collect::<Vec<_>>(),
                false,
            ),
            Drag::Path(v) => path(&mut o, v, false),
            _ => {}
        }
        if let Some((a, b)) = self.tool.measured.filter(|_| id == "measure") {
            path(&mut o, &[a, b], false);
            square(&mut o, at(a));
            square(&mut o, at(b));
            let v = sub(b, a);
            label(
                &mut labels,
                at(b),
                format!("{:.1} px, {:.1}°", v.0.hypot(v.1), (-v.1).atan2(v.0).to_degrees()),
            );
        }
        if !self.tool.poly.is_empty() {
            path(&mut o, &self.tool.poly, false);
            if let (Some(s), Some(l)) = (self.tool.at, self.tool.poly.last()) {
                let l = at(*l);
                let _ = write!(o, "M{:.1} {:.1}L{:.1} {:.1} ", l.0, l.1, s.0, s.1);
            }
            square(&mut o, at(self.tool.poly[0]));
        }
        let editing;
        let nodes: &[Node] = if id == "pen" && self.tool.pen.is_empty() {
            editing = self.path_nodes().map(|n| n.3).unwrap_or_default();
            &editing
        } else {
            &self.tool.pen
        };
        for (i, n) in nodes.iter().enumerate() {
            let q = |p: [f64; 2]| at((p[0], p[1]));
            if i > 0 {
                let (a, m) = (q(nodes[i - 1].at), &nodes[i - 1]);
                let (b, c, e) = (q(m.after), q(n.before), q(n.at));
                let _ = write!(
                    o,
                    "M{:.1} {:.1}C{:.1} {:.1} {:.1} {:.1} {:.1} {:.1} ",
                    a.0, a.1, b.0, b.1, c.0, c.1, e.0, e.1
                );
            }
            square(&mut o, q(n.at));
            for h in [n.before, n.after].into_iter().filter(|h| *h != n.at) {
                let (a, b) = (q(n.at), q(h));
                let _ = write!(o, "M{:.1} {:.1}L{:.1} {:.1} ", a.0, a.1, b.0, b.1);
                circle(&mut o, b, 3.0);
            }
        }
        if let Some(f) = &self.tool.frame {
            path(&mut o, &f.quad, true);
            let s = f.quad.map(at);
            s.iter().for_each(|p| square(&mut o, *p));
            (0..4).for_each(|i| {
                square(
                    &mut o,
                    ((s[i].0 + s[(i + 1) % 4].0) / 2.0, (s[i].1 + s[(i + 1) % 4].1) / 2.0),
                )
            });
            if f.crop {
                let _ = write!(fill, "M0 0H{:.0}V{:.0}H0Z ", self.size.0, self.size.1);
                path(&mut fill, &f.quad, true);
                // Thirds.
                let l = |a: P, b: P, t: f64| add(a, sub(b, a), t);
                for t in [1.0 / 3.0, 2.0 / 3.0] {
                    let q = f.quad;
                    path(&mut o, &[l(q[0], q[1], t), l(q[3], q[2], t)], false);
                    path(&mut o, &[l(q[0], q[3], t), l(q[1], q[2], t)], false);
                }
            }
            let (w, h) = (dist(f.quad[0], f.quad[1]), dist(f.quad[0], f.quad[3]));
            let a = (f.quad[1].1 - f.quad[0].1)
                .atan2(f.quad[1].0 - f.quad[0].0)
                .to_degrees();
            let turn = if a.abs() > 0.05 {
                format!(", {a:.1}°")
            } else {
                String::new()
            };
            label(&mut labels, s[2], format!("{w:.0} × {h:.0}{turn}"));
        }
        if id.starts_with("local-") && self.workspace() == "develop" {
            let pts = self.local_points();
            match self.local_shape() {
                Some(Local::Linear { .. }) if pts.len() == 2 => {
                    let n = unit((-(pts[1].1 - pts[0].1), pts[1].0 - pts[0].0));
                    for p in &pts {
                        path(&mut o, &[add(*p, n, -long), add(*p, n, long)], false);
                    }
                    path(&mut o, &pts, false);
                }
                Some(Local::Radial { .. }) if pts.len() == 3 => {
                    let (u, v) = (sub(pts[1], pts[0]), sub(pts[2], pts[0]));
                    let ring: Vec<P> = (0..72)
                        .map(|i| (i as f64 * PI / 36.0).sin_cos())
                        .map(|(s, c)| add(add(pts[0], u, c), v, s))
                        .collect();
                    path(&mut o, &ring, true);
                }
                _ => {}
            }
            pts.iter().for_each(|p| square(&mut o, at(*p)));
        }
        if let (true, Some(s)) = (self.tool.uses_brush(), self.tool.at) {
            circle(
                &mut o,
                s,
                (self.tool.brush().size as f64 / 2.0 * d.view.zoom / self.scale).max(1.0),
            );
            if ["clone", "heal"].contains(&id) {
                let from = match (&self.tool.drag, self.tool.clone_off, self.pos(s.0, s.1)) {
                    (Drag::Paint(_), Some(o), Some(p)) => Some(add(p, (o.0 as f64, o.1 as f64), 1.0)),
                    _ => self.tool.clone_from,
                };
                if let Some(c) = from.map(at) {
                    let _ = write!(o, "M{:.1} {:.1}h12m-6 -6v12 ", c.0 - 6.0, c.1);
                }
            }
        }
        for (i, q) in d.samples.iter().enumerate() {
            let c = at((q.0 as f64 + 0.5, q.1 as f64 + 0.5));
            let _ = write!(o, "M{:.1} {:.1}h12m-6 -6v12 ", c.0 - 6.0, c.1);
            labels.push(Label {
                x: c.0 as f32 + 5.0,
                y: c.1 as f32 + 5.0,
                text: (i + 1).to_string().into(),
            });
        }
        let info = self.info_text(d);
        let (rx, ry, rp) = if self.settings.rulers {
            self.ruler(d)
        } else {
            Default::default()
        };
        self.global(|g| {
            g.set_overlay(o.into());
            g.set_overlay_fill(fill.into());
            g.set_guides(guides.into());
            g.set_guides_faint(faint.into());
            g.set_info(info.into());
            g.set_ruler_path(rp.into());
            crate::panels::sync(&g.get_labels(), labels);
            crate::panels::sync(&g.get_ruler_x(), rx);
            crate::panels::sync(&g.get_ruler_y(), ry);
        });
    }

    fn info_text(&self, d: &Doc) -> String {
        let doc = d.doc();
        let mut t = String::new();
        let mut one = |name: &str, p: P| {
            let _ = write!(t, "{name}  x {}  y {}", p.0.floor(), p.1.floor());
            match self.color_at(p, 1) {
                Some(c) if c[3] > 0.0 => {
                    let s = self.doc_to_screen([c[0], c[1], c[2]]);
                    let h = p::to_hsv(s);
                    let b = s.map(|v| (v * 255.0).round());
                    let _ = writeln!(
                        t,
                        "\nRGB {} {} {}   #{}   HSV {:.0}° {:.0} {:.0}",
                        b[0],
                        b[1],
                        b[2],
                        p::to_hex(s),
                        h[0],
                        h[1] * 100.0,
                        h[2] * 100.0
                    );
                    if doc.hdr() {
                        let _ = writeln!(t, "Linear {:.3} {:.3} {:.3}", c[0], c[1], c[2]);
                    }
                }
                Some(_) => t.push_str("\nTransparent\n"),
                None => t.push('\n'),
            }
        };
        if let Some(p) = self
            .tool
            .at
            .and_then(|s| self.pos(s.0, s.1))
            .filter(|_| !self.tool.stroking())
        {
            one("Pointer", p);
        }
        for (i, q) in d.samples.iter().enumerate() {
            one(&format!("Sample {}", i + 1), (q.0 as f64, q.1 as f64));
        }
        let _ = write!(t, "{:.0} dpi", doc.dpi);
        if let Some(s) = &doc.selection {
            let b = s.bounds();
            let _ = write!(t, "\nSelection {} × {}", b.width(), b.height());
        }
        t
    }

    fn ruler(&self, d: &Doc) -> (Vec<Label>, Vec<Label>, String) {
        // Rulers are only meaningful on an unrotated view.
        if d.view.angle != 0.0 || d.view.mirror {
            return Default::default();
        }
        let z = d.view.zoom / self.scale;
        let raw = 70.0 / z;
        let mag = 10f64.powf(raw.log10().floor());
        let step = [1.0, 2.0, 5.0, 10.0]
            .iter()
            .map(|k| k * mag)
            .find(|s| *s >= raw)
            .unwrap_or(raw)
            .max(1.0);
        let o = d.view.to_canvas(0.0, 0.0);
        let mut path = String::new();
        let mut axis = |start: f64, len: f64, across: bool| {
            let mut v = Vec::new();
            let mut i = (start / step).floor();
            while (i * step - start) * z < len {
                let s = (i * step - start) * z;
                let t = Label {
                    text: format!("{}", i * step).into(),
                    ..Default::default()
                };
                if across {
                    let _ = write!(path, "M{:.1} 0v18 ", s + 18.0);
                    v.push(Label { x: s as f32, ..t });
                } else {
                    let _ = write!(path, "M0 {:.1}h18 ", s + 18.0);
                    v.push(Label { y: s as f32, ..t });
                }
                for k in 1..5 {
                    let s = s + step * z * k as f64 / 5.0 + 18.0;
                    let _ = if across {
                        write!(path, "M{s:.1} 13v5 ")
                    } else {
                        write!(path, "M13 {s:.1}h5 ")
                    };
                }
                i += 1.0;
            }
            v
        };
        let x = axis(o.0, self.size.0, true);
        let y = axis(o.1, self.size.1, false);
        (x, y, path)
    }
}

const RETOUCH: &str = "Retouching";

fn put_stroke(d: &mut Doc, pt: &mut Painting) {
    match pt.target {
        Target::Layer(id) => {
            let new = pt.stroke.take();
            d.ed.edit_live(|doc| {
                if let Some(LayerKind::Raster(t) | LayerKind::Derived { tiles: t, .. }) =
                    doc.layer_mut(id).map(|l| &mut l.kind)
                {
                    t.set(new);
                }
            });
        }
        Target::Mask(id) => {
            let new = pt.stroke.take_mask();
            d.ed.edit_live(|doc| {
                if let Some(m) = doc.layer_mut(id).and_then(|l| l.mask.as_mut()) {
                    m.plane.set(new);
                }
            });
        }
        Target::Selection => {
            let new = pt.stroke.take_mask();
            d.ed.edit_live(|doc| doc.selection.get_or_insert_with(Plane::default).set(new));
        }
    }
}

/// Put `patch`, which covers `area`, over `t`.
fn merge(t: &mut TileMap, patch: TileMap, area: Rect, depth: yarumi_document::Depth) {
    let old = t.clone();
    let whole = area.tiles().collect::<Vec<_>>();
    let new = whole
        .into_iter()
        .map(|c| {
            let (mut a, b) = (old.tile_f32(c), patch.tile_f32(c));
            let n = yarumi_document::TILE as i32;
            for (i, v) in a.iter_mut().enumerate() {
                if area.contains(c.0 * n + i as i32 % n, c.1 * n + i as i32 / n) {
                    *v = b[i];
                }
            }
            (
                c,
                yarumi_document::Tile::new(yarumi_document::tile::Pixels::from_f32(depth, &a)),
            )
        })
        .collect();
    t.set(new);
}

#[cfg(test)]
mod tests {
    use super::*;

    const Q: [P; 4] = [(10.0, 10.0), (110.0, 10.0), (110.0, 60.0), (10.0, 60.0)];
    fn near(a: P, b: P) -> bool {
        dist(a, b) < 1e-6
    }

    #[test]
    fn frames_follow_the_pointer() {
        assert_eq!(hit(&Q, (11.0, 11.0), 5.0), 0);
        assert_eq!(hit(&Q, (60.0, 61.0), 5.0), 6);
        assert_eq!(hit(&Q, (60.0, 30.0), 5.0), 8);
        assert_eq!(hit(&Q, (200.0, 30.0), 5.0), 9);
        // The opposite corner stays where it is.
        let r = drag_frame(&Q, 2, (110.0, 60.0), (210.0, 80.0), None, false, false);
        assert!(near(r[0], (10.0, 10.0)) && near(r[2], (210.0, 80.0)));
        let r = drag_frame(&Q, 2, (110.0, 60.0), (210.0, 80.0), Some(2.0), false, false);
        assert!(near(r[0], (10.0, 10.0)) && near(r[2], (210.0, 110.0)));
        // An edge moves one side only, about the centre both.
        let r = drag_frame(&Q, 5, (110.0, 30.0), (130.0, 99.0), None, false, false);
        assert!(near(r[1], (130.0, 10.0)) && near(r[3], (10.0, 60.0)));
        let r = drag_frame(&Q, 5, (110.0, 30.0), (130.0, 99.0), None, true, false);
        assert!(near(r[1], (130.0, 10.0)) && near(r[0], (-10.0, 10.0)));
        let r = drag_frame(&Q, 9, (160.0, 35.0), (60.0, 135.0), None, false, false);
        assert!(near(r[0], (85.0, -15.0)), "{r:?}");
    }

    #[test]
    fn straightening_leaves_no_empty_corners() {
        for (w, h, a) in [(300.0, 200.0, 7.0), (200.0, 300.0, -30.0), (100.0, 100.0, 45.0)] {
            let (x, y) = inscribed(w, h, a);
            assert!((x / y - w / h).abs() < 1e-9);
            let (s, c) = f64::sin_cos(a * PI / 180.0);
            for (sx, sy) in [(1.0, 1.0), (1.0, -1.0)] {
                let (px, py) = (sx * x / 2.0, sy * y / 2.0);
                let (qx, qy) = (px * c + py * s, -px * s + py * c);
                assert!(qx.abs() <= w / 2.0 + 1e-6 && qy.abs() <= h / 2.0 + 1e-6);
            }
        }
    }

    #[test]
    fn every_tool_has_a_name_and_an_icon() {
        let mut ids: Vec<_> = TOOLS.iter().map(|t| t.id).collect();
        ids.sort();
        ids.dedup();
        assert_eq!(ids.len(), TOOLS.len());
        assert!(TOOLS.iter().all(|t| t.icon.starts_with('M') && !t.help.is_empty()));
        for t in PAINTING.iter().filter(|t| **t != "local-brush") {
            assert!(ids.contains(t), "{t}");
        }
    }
}
