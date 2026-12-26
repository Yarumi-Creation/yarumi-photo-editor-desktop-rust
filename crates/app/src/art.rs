//! The Vector Studio: choosing, changing and arranging the objects of a drawing.
//!
//! The chosen objects belong to the active layer. All geometry here is in the drawing's own coordinates; a [`Board`]
//! knows the way to the canvas.

use crate::params::{self as p, Param};
use crate::state::{App, Doc};
use crate::tools::{self, Drag, dist, drag_frame, hit};
use std::sync::Arc;
use yarumi_document::art::{
    Anchor, ArcEnds, Art, Cap, Combine, Contour, Corner, CornerKind, Figure, Join, Joint, Kind, Look, Object, ObjectId,
    Paint, Pen, Place, Ramp, RampKind, Side, Stop,
};
use yarumi_document::kit::Kit;
use yarumi_document::transform::Mat3;
use yarumi_document::{BlendMode, ColorSpace, Command, Layer, LayerId, LayerKind};
use yarumi_formats::color::{Converter, Rendering};
use yarumi_ui::ObjectRow;
use yarumi_vector::geometry::{self, Spot, affine};
use yarumi_vector::kurbo::{Affine, PathEl, Point, Rect, Shape as _};
use yarumi_vector::{TextSpec, svg};

type P = (f64, f64);

#[derive(Default)]
pub struct State {
    /// Copied objects, and the same as the SVG text that is on the clipboard.
    clip: Option<(Vec<Arc<Object>>, ColorSpace, String, Kit)>,
    pub assets: crate::assets::Assets,
    pub aim: Option<crate::sheets::Aim>,
    /// Ctrl is held: nothing snaps.
    pub loose: bool,
    pub regions: Option<crate::nodes::Regions>,
    pub looks: crate::looks::State,
    /// Chosen points of a colour mesh.
    pub knots: Vec<usize>,
}

/// A drawing that can be worked on.
pub struct Board {
    pub layer: LayerId,
    pub art: Arc<Art>,
    /// From the drawing to the canvas.
    pub m: Mat3,
    pub back: Mat3,
}

impl Board {
    pub fn of(l: &Layer) -> Option<Self> {
        let LayerKind::Derived { source, .. } = &l.kind else {
            return None;
        };
        let m = Mat3::translate(l.offset.0 as f64, l.offset.1 as f64).then_after(&source.xform);
        Some(Self {
            layer: l.id,
            art: source.art.clone()?,
            back: m.inverse()?,
            m,
        })
    }
    pub fn to_art(&self, q: P) -> P {
        self.back.apply(q.0, q.1)
    }
    pub fn to_canvas(&self, q: P) -> P {
        self.m.apply(q.0, q.1)
    }
    /// The same without perspective.
    pub fn to_canvas_affine(&self) -> Affine {
        let m = self.m.0;
        Affine::new([m[0], m[3], m[1], m[4], m[2], m[5]].map(|v| v / m[8]))
    }
    /// Pixels to one unit of the drawing.
    pub fn zoom(&self) -> f64 {
        let m = &self.m.0;
        (m[0] * m[4] - m[1] * m[3]).abs().sqrt().max(1e-9)
    }
}

/// The uppermost drawing that can be seen.
pub fn topmost(doc: &yarumi_document::Document) -> Option<LayerId> {
    let list = doc.walk();
    let is = |l: &Layer| l.visible && Board::of(l).is_some();
    list.iter().find(|(_, l)| is(l)).map(|(_, l)| l.id)
}

/// Objects being moved, scaled or turned.
pub struct Grip {
    layer: LayerId,
    from: P,
    was: Arc<Art>,
    ids: Vec<ObjectId>,
    handle: usize,
    quad: [P; 4],
    moved: bool,
}

/// The frame around objects: turned with a single one, upright for several.
fn frame_of(a: &Art, ids: &[ObjectId]) -> Option<[P; 4]> {
    let corners = |r: Rect, m: Affine| {
        [(r.x0, r.y0), (r.x1, r.y0), (r.x1, r.y1), (r.x0, r.y1)].map(|q| {
            let q = m * Point::from(q);
            (q.x, q.y)
        })
    };
    if let [id] = ids {
        let o = a.get(*id)?;
        let own = affine(&o.xform);
        if own.determinant().abs() > 1e-12 {
            let m = geometry::placed(a, *id);
            let [x, y, u, v, ..] = m.as_coeffs();
            if (x * u + y * v).abs() < 1e-6 * x.hypot(y) * u.hypot(v) {
                return Some(corners(geometry::bounds(o, own.inverse())?, m));
            }
        }
    }
    Some(corners(box_of(a, ids)?, Affine::IDENTITY))
}
pub fn box_of(a: &Art, ids: &[ObjectId]) -> Option<Rect> {
    ids.iter()
        .filter_map(|id| geometry::bounds(a.get(*id)?, geometry::around(a, *id)))
        .reduce(|a, b| a.union(b))
}

/// The change that takes one frame to another, where neither may be flat.
fn between(a: &[P; 4], b: &[P; 4]) -> Option<Affine> {
    let of = |q: &[P; 4]| {
        let (u, v) = ((q[1].0 - q[0].0, q[1].1 - q[0].1), (q[3].0 - q[0].0, q[3].1 - q[0].1));
        Affine::new([u.0, u.1, v.0, v.1, q[0].0, q[0].1])
    };
    let m = of(a);
    (m.determinant().abs() > 1e-18).then(|| of(b) * m.inverse())
}
/// Lines have no height; give their frame a little, so that it can be worked with.
fn thick(mut q: [P; 4], least: f64) -> [P; 4] {
    let (w, h) = (dist(q[0], q[1]), dist(q[0], q[3]));
    if w < least {
        let n = if h > 0.0 {
            ((q[3].1 - q[0].1) / h, -(q[3].0 - q[0].0) / h)
        } else {
            (1.0, 0.0)
        };
        for i in [1, 2] {
            q[i] = (q[i].0 + n.0 * least, q[i].1 + n.1 * least);
        }
    }
    if h < least {
        let w = dist(q[0], q[1]);
        let n = (-(q[1].1 - q[0].1) / w, (q[1].0 - q[0].0) / w);
        for i in [2, 3] {
            q[i] = (q[i].0 + n.0 * least, q[i].1 + n.1 * least);
        }
    }
    q
}

/// Change objects by `t`, given in the drawing's coordinates.
pub fn change(a: &mut Art, ids: &[ObjectId], t: Affine, strokes: bool) {
    for id in a.outermost(ids) {
        let m = geometry::around(a, id);
        if m.determinant().abs() < 1e-12 {
            continue;
        }
        if let Some(o) = a.get_mut(id) {
            geometry::transform(o, m.inverse() * t * m, strokes);
        }
    }
}

/// Put a copy of each object right above it.
pub fn duplicate(a: &mut Art, ids: &[ObjectId]) -> Vec<ObjectId> {
    let mut new = Vec::new();
    for id in a.outermost(ids) {
        let Some(o) = a.get(id) else { continue };
        let mut o = (**o).clone();
        a.number(&mut o);
        new.push(o.id);
        if let Some((list, i)) = a.siblings_mut(id) {
            list.insert(i + 1, Arc::new(o));
        }
    }
    new
}

/// Whether anything of an object that can be seen lies in an area of the canvas.
fn in_area(o: &Object, m: &Mat3, r: &Rect) -> bool {
    if !o.visible || o.locked {
        return false;
    }
    let m = m.then_after(&yarumi_vector::scene::mat(&o.xform));
    // What is combined is seen as one shape.
    if let Kind::Group(c) = &o.kind
        && o.combine.is_none()
    {
        return c.iter().any(|c| in_area(c, &m, r));
    }
    let Some(path) = geometry::path(o) else { return false };
    let lines = yarumi_vector::flatten(&path, &m);
    let point = |q: &[f32; 2]| Point::new(q[0] as f64, q[1] as f64);
    let crosses = |a: Point, b: Point| {
        // Cut the line by each side of the area in turn.
        let (mut t0, mut t1) = (0.0f64, 1.0f64);
        for (at, d, lo, hi) in [(a.x, b.x - a.x, r.x0, r.x1), (a.y, b.y - a.y, r.y0, r.y1)] {
            if d == 0.0 {
                if at < lo || at > hi {
                    return false;
                }
                continue;
            }
            let (u, v) = ((lo - at) / d, (hi - at) / d);
            t0 = t0.max(u.min(v));
            t1 = t1.min(u.max(v));
        }
        t0 <= t1
    };
    if lines
        .iter()
        .any(|l| l.windows(2).any(|w| crosses(point(&w[0]), point(&w[1]))))
    {
        return true;
    }
    // The area may lie wholly inside something filled.
    let filled =
        !matches!(o.kind, Kind::Shape(_) | Kind::Group(_)) || o.looks.iter().any(|l| l.on && l.pen().is_none());
    filled
        && m.inverse()
            .is_some_and(|b| path.contains(Point::from(b.apply(r.x0, r.y0))))
}

/// The figure a tool draws between two points, and where its origin goes.
fn figure(t: &tools::State, id: &str, a: P, b: P, center: bool) -> Option<(Figure, P)> {
    let (mut x, mut y) = (a.0.min(b.0), a.1.min(b.1));
    let (mut w, mut h) = ((a.0 - b.0).abs(), (a.1 - b.1).abs());
    if center {
        (x, y, w, h) = (a.0 - w, a.1 - h, w * 2.0, h * 2.0);
    }
    let r = dist(a, b);
    let round = (a.0 - r, a.1 - r);
    Some(match id {
        "rect" => {
            let c = Corner {
                size: t.opt("corner") as f64,
                kind: CornerKind::Round,
            };
            (Figure::Rect { w, h, corners: [c; 4] }, (x, y))
        }
        "ellipse" => (Figure::Ellipse { w, h }, (x, y)),
        "arc" => (
            Figure::Arc {
                w,
                h,
                start: t.opt("arc-start") as f64,
                sweep: t.opt("arc-sweep") as f64,
                ends: ENDS[(t.opt("arc-ends") as usize).min(2)].1,
            },
            (x, y),
        ),
        "grid" => (
            Figure::Grid {
                w,
                h,
                columns: t.opt("columns") as u32,
                rows: t.opt("rows") as u32,
            },
            (x, y),
        ),
        "polygon" => {
            let inner = 1.0 - t.opt("star") as f64 / 100.0;
            let sides = t.opt("points") as u32;
            (Figure::Polygon { r, sides, inner }, round)
        }
        "spiral" => (
            Figure::Spiral {
                r,
                inner: 0.0,
                turns: t.opt("turns") as f64,
            },
            round,
        ),
        "line" => (
            Figure::Line {
                x: b.0 - a.0,
                y: b.1 - a.1,
            },
            a,
        ),
        _ => return None,
    })
}

pub const ENDS: [(&str, ArcEnds); 3] = [
    ("Open", ArcEnds::Open),
    ("Joined straight", ArcEnds::Chord),
    ("Slice", ArcEnds::Pie),
];
const CORNERS: [(&str, CornerKind); 3] = [
    ("Round", CornerKind::Round),
    ("Cut off", CornerKind::Chamfer),
    ("Rounded inwards", CornerKind::Inverted),
];
const COMBINE: [(&str, Combine); 4] = [
    ("United", Combine::Unite),
    ("Only where all overlap", Combine::Intersect),
    ("Lowest without the others", Combine::Subtract),
    ("Without overlaps", Combine::Exclude),
];
const CAPS: [(&str, Cap); 3] = [("Flat", Cap::Butt), ("Round", Cap::Round), ("Square", Cap::Square)];
const JOINS: [(&str, Join); 3] = [
    ("Pointed", Join::Miter),
    ("Round", Join::Round),
    ("Cut off", Join::Bevel),
];
const SIDES: [(&str, Side); 3] = [
    ("Centred", Side::Center),
    ("Inside", Side::Inside),
    ("Outside", Side::Outside),
];
const PAINTS: [&str; 6] = [
    "One colour",
    "Linear gradient",
    "Radial gradient",
    "Conic gradient",
    "Pattern",
    "Gradient mesh",
];

fn choose<T: PartialEq + Copy>(id: &str, label: &str, list: &[(&str, T)], now: T) -> Param {
    let at = list.iter().position(|x| x.1 == now).unwrap_or(0);
    p::choice(id, label, list.iter().map(|x| x.0), at)
}
fn chosen<T: Copy>(list: &[(&str, T)], v: f32) -> T {
    list[(v as usize).min(list.len() - 1)].1
}
pub fn short(v: f64) -> String {
    let s = format!("{v:.3}");
    s.trim_end_matches('0').trim_end_matches('.').to_string()
}

pub fn name_of(o: &Object) -> String {
    if !o.name.is_empty() {
        return o.name.clone();
    }
    if let Some(t) = geometry::text_of(o)
        && !t.text.trim().is_empty()
    {
        return t.text.lines().next().unwrap_or("").chars().take(40).collect();
    }
    o.label().into()
}

/// The objects of a file that was read, in pixels of the canvas.
pub fn on_canvas(d: svg::Drawing) -> Vec<Arc<Object>> {
    let m = d.xform.0;
    let m = Affine::new([m[0], m[3], m[1], m[4], m[2], m[5]].map(|v| v / m[8]));
    let list = d.art.objects.into_iter().map(|mut o| {
        geometry::transform(Arc::make_mut(&mut o), m, true);
        o
    });
    list.collect()
}

impl App {
    pub fn in_vector(&self) -> bool {
        self.workspace() == "vector"
    }
    /// The drawing of the active layer.
    pub fn board_here(&self) -> Option<Board> {
        Board::of(self.d()?.layer()?)
    }
    /// The same if it may be changed; says why not.
    pub fn board_open(&mut self) -> Option<Board> {
        let l = self.d()?.layer()?;
        if l.locked && Board::of(l).is_some() {
            let t = format!("The layer \"{}\" is locked", l.name);
            self.say(&t);
            return None;
        }
        self.board_here()
    }
    pub fn chosen(&self) -> Vec<ObjectId> {
        self.d().map_or(Vec::new(), |d| d.objects.clone())
    }
    pub fn choose_objects(&mut self, ids: Vec<ObjectId>) {
        if let Some(d) = self.dm() {
            d.nodes.retain(|n| ids.contains(&n.0));
            let same = std::mem::replace(&mut d.objects, ids) == d.objects;
            if !same {
                self.files.objects.knots.clear();
                self.letters.range = None;
            }
        }
        self.dirty.panels = true;
        self.dirty.overlay = true;
    }

    /// Show a changed drawing; `done` makes it one undo step.
    pub fn put_art(&mut self, id: LayerId, art: Art, name: &str, done: bool) {
        let Some(d) = self.dm() else { return };
        d.ed.edit_live(|doc| {
            if let Some(LayerKind::Derived { source, .. }) = doc.layer_mut(id).map(|l| &mut l.kind) {
                source.art = Some(Arc::new(art));
                source.stale = true;
            }
        });
        if done {
            self.finish_art(id, name);
        }
        self.dirty.panels = true;
        self.dirty.overlay = true;
    }
    /// Complete a step. If it changed a copy of a symbol, the other copies follow.
    pub fn finish_art(&mut self, id: LayerId, name: &str) {
        if let Some(d) = self.dm() {
            if !d.doc().kit.symbols.is_empty() {
                d.ed.edit_live(|x| yarumi_vector::kit::spread(x, id));
            }
            d.ed.commit(name);
        }
    }
    /// Change the chosen objects in one step. `f` returns what is chosen afterwards.
    pub fn change_objects(
        &mut self,
        name: &str,
        f: impl FnOnce(&mut Art, &[ObjectId]) -> Result<Vec<ObjectId>, String>,
    ) {
        let Some(b) = self.board_open() else { return };
        let mut art = (*b.art).clone();
        match f(&mut art, &self.chosen()) {
            Ok(ids) => {
                self.put_art(b.layer, art, name, true);
                self.choose_objects(ids);
            }
            Err(e) => self.say(&e),
        }
    }

    /// Put a new object, given in the coordinates of the canvas, into the active drawing or a new one.
    pub fn add_object(&mut self, mut o: Object) {
        let name = format!("Draw {}", o.label().to_lowercase());
        let Some(b) = self.board_here() else {
            let mut art = Art::default();
            let id = art.add(o, None);
            self.add_drawing(art);
            return self.choose_objects(vec![id]);
        };
        if self.board_open().is_none() {
            return;
        }
        let m = b.back.0;
        // On a drawing seen in perspective the object starts where it was drawn, without the slant.
        let back = Affine::new([m[0], m[3], m[1], m[4], m[2], m[5]].map(|v| v / m[8]));
        let into = self.d().and_then(|d| d.inside).filter(|g| b.art.get(*g).is_some());
        let around = into.map_or(Affine::IDENTITY, |g| geometry::placed(&b.art, g));
        if around.determinant().abs() < 1e-12 {
            return;
        }
        let t = around.inverse() * back;
        geometry::transform(&mut o, t, false);
        // The width of strokes was given in pixels of the canvas.
        for l in &mut o.looks {
            if let Place::Stroke(q) = &mut l.place {
                q.width *= t.determinant().abs().sqrt();
            }
        }
        let mut art = (*b.art).clone();
        let below = o.locked;
        let id = art.add(o, into);
        if below && let Some(o) = art.objects.pop() {
            art.objects.insert(0, o);
        }
        self.put_art(b.layer, art, &name, true);
        self.choose_objects(vec![id]);
    }
    pub fn add_drawing(&mut self, art: Art) {
        let above = self.d().and_then(Doc::active);
        let n = self.d().map_or(0, |d| {
            d.doc().walk().iter().filter(|(_, l)| Board::of(l).is_some()).count()
        });
        let name = if n == 0 {
            "Drawing".into()
        } else {
            format!("Drawing {}", n + 1)
        };
        self.exec(Command::Add {
            layer: Box::new(svg::layer(&name, art, Mat3::IDENTITY)),
            above,
        });
    }

    /// Fill and outline for new objects, from the two colours and the tool's options.
    pub fn new_looks(&self, open: bool) -> Vec<Look> {
        let paint = |c: [f32; 3]| {
            let c = self.to_doc(c);
            Paint::Flat([c[0], c[1], c[2], 1.0])
        };
        let w = self.tool.opt("shape-stroke") as f64;
        let filled = !open && (self.tool.on("shape-fill") || w <= 0.0);
        let mut v = Vec::new();
        if filled {
            v.push(Look::fill(paint(self.fg)));
        }
        if open || w > 0.0 {
            let pen = Pen {
                width: if w > 0.0 { w } else { 4.0 },
                ..Default::default()
            };
            v.push(Look::stroke(paint(if filled { self.bg } else { self.fg }), pen));
        }
        v
    }

    // ---- Pointer ----------------------------------------------------------------------------------------------

    /// The topmost drawing with something at a place of the canvas, and what is there, outermost group first.
    fn trail_at(&self, at: P) -> Option<(LayerId, Vec<ObjectId>)> {
        let near = self.reach(4.0);
        self.d()?.doc().walk().into_iter().find_map(|(_, l)| {
            let b = Board::of(l).filter(|_| l.visible && !l.locked)?;
            let v = geometry::hit(&b.art, Point::from(b.to_art(at)), near / b.zoom());
            (!v.is_empty()).then_some((l.id, v))
        })
    }
    /// What a click means: the group as a whole, or a part of it once it was entered.
    pub fn pick_object(&mut self, at: P, deep: bool) -> Option<ObjectId> {
        let found = self.trail_at(at);
        let d = self.dm()?;
        let Some((layer, trail)) = found else {
            d.inside = None;
            return None;
        };
        if d.active() != Some(layer) {
            d.selected = vec![layer];
            d.objects.clear();
            d.inside = None;
        }
        if deep {
            return trail.last().copied();
        }
        let level = d.inside.and_then(|g| trail.iter().position(|i| *i == g));
        if level.is_none() {
            d.inside = None;
        }
        trail.get(level.map_or(0, |i| i + 1)).or(trail.last()).copied()
    }
    /// The frame of what is chosen, with the units per pixel of the drawing.
    fn object_frame(&self) -> Option<(Board, [P; 4])> {
        let b = self.board_here()?;
        let q = frame_of(&b.art, &self.d()?.objects)?;
        let least = 0.01 / b.zoom();
        Some((b, thick(q, least)))
    }

    pub fn object_down(&mut self, at: P, shift: bool, ctrl: bool) {
        let (near, far) = (self.reach(7.0), self.reach(24.0));
        if let Some((b, quad)) = self.object_frame()
            && !shift
            && !ctrl
        {
            let c = quad.map(|q| b.to_canvas(q));
            let small = dist(c[0], c[1]).max(dist(c[0], c[3])) < near * 3.0;
            let h = hit(&c, at, near);
            let turn = h == 9 && c.iter().any(|q| dist(*q, at) < far) && self.trail_at(at).is_none();
            if (h < 8 || turn) && !small {
                self.grip(b, quad, h, at);
                return;
            }
        }
        let Some(id) = self.pick_object(at, ctrl) else {
            if !shift {
                self.choose_objects(Vec::new());
            }
            self.tool.drag = Drag::Area { from: at, to: at };
            return;
        };
        let mut ids = self.chosen();
        match ids.iter().position(|i| *i == id) {
            Some(i) if shift => drop(ids.remove(i)),
            Some(_) => {}
            None if shift => ids.push(id),
            None => ids = vec![id],
        }
        let on = ids.contains(&id);
        self.choose_objects(ids);
        if on && let Some((b, quad)) = self.object_frame() {
            self.grip(b, quad, 8, at);
        }
    }
    fn grip(&mut self, b: Board, quad: [P; 4], handle: usize, at: P) {
        if self.board_open().is_none() {
            return;
        }
        self.tool.drag = Drag::Objects(Box::new(Grip {
            layer: b.layer,
            from: b.to_art(at),
            ids: self.chosen(),
            was: b.art,
            handle,
            quad,
            moved: false,
        }));
    }
    pub fn object_drag(&mut self, at: P, shift: bool, alt: bool) {
        let (near, strokes) = (self.reach(3.0), self.tool.on("scale-strokes"));
        let Some(b) = self.board_here() else { return };
        let Drag::Objects(g) = &self.tool.drag else {
            return;
        };
        let at = if g.moved {
            self.snapped(&b, g.from, g.handle, g.quad, g.ids.clone(), at, shift)
        } else {
            at
        };
        let Drag::Objects(g) = &mut self.tool.drag else {
            return;
        };
        let (to, z) = (b.to_art(at), b.zoom());
        if !g.moved && dist(to, g.from) < near / z {
            return;
        }
        g.moved = true;
        // The frame is worked with in pixels, whatever the drawing's units are.
        let (up, down) = (|q: P| (q.0 * z, q.1 * z), |q: P| (q.0 / z, q.1 / z));
        let copy = alt && g.handle == 8;
        let quad = if g.handle == 8 {
            let mut d = (to.0 - g.from.0, to.1 - g.from.1);
            if shift {
                let a = (d.1.atan2(d.0) / std::f64::consts::FRAC_PI_4).round() * std::f64::consts::FRAC_PI_4;
                let l = d.0 * a.cos() + d.1 * a.sin();
                d = (a.cos() * l, a.sin() * l);
            }
            g.quad.map(|q| (q.0 + d.0, q.1 + d.1))
        } else {
            let q = g.quad.map(up);
            let own = dist(q[0], q[1]) / dist(q[0], q[3]).max(1e-9);
            let ratio = (shift && g.handle < 4).then_some(own);
            drag_frame(&q, g.handle, up(g.from), up(to), ratio, alt && g.handle < 8, shift).map(down)
        };
        let Some(t) = between(&g.quad, &quad) else { return };
        let mut art = (*g.was).clone();
        let mut ids = g.ids.clone();
        if copy {
            ids = duplicate(&mut art, &ids);
        }
        // The area of a text changes without stretching its letters.
        let area = match ids[..] {
            [i] if g.handle < 8 => {
                let m = geometry::around(&art, i);
                let t = m.inverse() * t * m;
                (m.determinant().abs() > 1e-12) && art.get_mut(i).is_some_and(|o| geometry::reshape(o, t))
            }
            _ => false,
        };
        if !area {
            change(&mut art, &ids, t, strokes);
        }
        let layer = g.layer;
        self.put_art(layer, art, "", false);
        self.choose_objects(ids);
    }
    /// Where the pointer would have to be for the dragged frame to lie on something near.
    #[allow(clippy::too_many_arguments)]
    fn snapped(
        &mut self,
        b: &Board,
        from: P,
        handle: usize,
        quad: [P; 4],
        ids: Vec<ObjectId>,
        at: P,
        shift: bool,
    ) -> P {
        let (c, from) = (quad.map(|q| b.to_canvas(q)), b.to_canvas(from));
        let upright = (c[0].1 - c[1].1).abs() < 0.01 && (c[0].0 - c[3].0).abs() < 0.01;
        let d = (at.0 - from.0, at.1 - from.1);
        let by = |q: P, to: P| (at.0 + to.0 - q.0, at.1 + to.1 - q.1);
        match handle {
            8 if !shift => {
                let r = c.iter().fold(Rect::from_points(c[0], c[2]), |r, q| r.union_pt(*q));
                let s = self.snap_box(
                    r + yarumi_vector::kurbo::Vec2::from(d),
                    crate::sheets::WHOLE,
                    &ids,
                    None,
                );
                (at.0 + s.x, at.1 + s.y)
            }
            0..8 if upright && !(shift && handle < 4) => {
                let corner = if handle < 4 {
                    c[handle]
                } else {
                    let (a, b) = (c[handle - 4], c[(handle - 3) % 4]);
                    ((a.0 + b.0) / 2.0, (a.1 + b.1) / 2.0)
                };
                let q = (corner.0 + d.0, corner.1 + d.1);
                let to = self.snap_handle(handle, q, &ids, None);
                by(q, to)
            }
            _ => {
                self.files.objects.aim = None;
                at
            }
        }
    }
    pub fn object_drop(&mut self, g: &Grip) {
        let name = match g.handle {
            8 if self.chosen() != g.ids => "Duplicate objects",
            8 => "Move objects",
            9 => "Turn objects",
            _ => "Scale objects",
        };
        if g.moved {
            self.finish_art(g.layer, name);
        }
    }
    pub fn object_double(&mut self, at: P) {
        let Some(b) = self.board_here() else { return };
        let Some(id) = self.pick_object(at, false) else { return };
        let Some(o) = b.art.get(id) else { return };
        if o.children().is_empty() && o.make.is_some() {
            return self.say("Change the table in the Object panel; Ungroup turns the chart into shapes");
        }
        // A plain object may still be dragged with the second click.
        if matches!(o.kind, Kind::Group(_) | Kind::Text(_)) {
            self.tool.drag = Drag::None;
        }
        match &o.kind {
            Kind::Group(_) => {
                if let Some(d) = self.dm() {
                    d.inside = Some(id);
                }
                let part = self.pick_object(at, false);
                self.choose_objects(part.into_iter().collect());
                self.say("Inside the group; Escape leaves it");
            }
            Kind::Text(_) => {
                self.choose_objects(vec![id]);
                self.say("Type the text in the Object panel");
            }
            _ => {}
        }
    }
    /// Escape: let go of a drag, then of the group, then of what is chosen. False when there was nothing of it.
    pub fn object_escape(&mut self) -> bool {
        let busy = !matches!(self.tool.drag, Drag::None) || !self.tool.pen.is_empty();
        let Some(d) = self.dm().filter(|_| !busy) else {
            return false;
        };
        if !d.nodes.is_empty() {
            d.nodes.clear();
        } else if let Some(g) = d.inside.take() {
            d.inside = Board::of(d.layer().unwrap_or(&d.doc().layers[0]))
                .and_then(|b| b.art.trail(g).iter().rev().nth(1).map(|o| o.id));
            d.objects = vec![g];
        } else if !d.objects.is_empty() {
            d.objects.clear();
        } else {
            return false;
        }
        self.dirty.panels = true;
        self.dirty.overlay = true;
        true
    }
    pub fn choose_area(&mut self, a: P, b: P, add: bool) {
        let r = Rect::from_points(a, b);
        let Some(board) = self.board_here() else { return };
        let inside = self.d().and_then(|d| d.inside);
        let group = inside.and_then(|g| board.art.get(g));
        let list = group.map_or(&board.art.objects[..], |g| g.children());
        let m = inside.map_or(board.m, |g| {
            board
                .m
                .then_after(&yarumi_vector::scene::mat(&geometry::placed(&board.art, g).as_coeffs()))
        });
        let mut ids = if add { self.chosen() } else { Vec::new() };
        for o in list.iter().filter(|o| in_area(o, &m, &r)) {
            if !ids.contains(&o.id) {
                ids.push(o.id);
            }
        }
        self.choose_objects(ids);
    }

    /// A shape dragged with one of the figure tools.
    pub fn draw_figure(&mut self, a: P, b: P, center: bool) {
        let id = self.tool.id.clone();
        let Some((f, at)) = figure(&self.tool, &id, a, b, center) else {
            return;
        };
        let open = matches!(
            f,
            Figure::Line { .. }
                | Figure::Spiral { .. }
                | Figure::Grid { .. }
                | Figure::Arc {
                    ends: ArcEnds::Open,
                    ..
                }
        );
        let mut o = Object::new(Kind::Shape(f));
        (o.xform[4], o.xform[5]) = at;
        o.looks = self.new_looks(open);
        self.add_object(o);
    }
    pub fn draw_path(&mut self, nodes: Vec<yarumi_vector::shape::Node>, closed: bool) {
        let nodes = nodes
            .into_iter()
            .map(|n| Anchor {
                at: n.at,
                before: n.before,
                after: n.after,
                joint: if n.before == n.at || n.after == n.at {
                    Joint::Corner
                } else {
                    Joint::Mirrored
                },
            })
            .collect();
        self.draw_contour(Contour { nodes, closed });
    }
    pub fn draw_contour(&mut self, c: Contour) {
        let closed = c.closed;
        let mut o = Object::new(Kind::Shape(Figure::Path(vec![c])));
        o.looks = self.new_looks(!closed);
        self.add_object(o);
    }
    /// A click starts a line of text, dragging an area that text flows in.
    pub fn draw_text(&mut self, at: P, to: P) {
        let area = (dist(at, to) >= self.reach(6.0)).then(|| Rect::from_points(at, to));
        if area.is_none()
            && let Some((_, trail)) = self.trail_at(at)
            && let Some(b) = self.board_here()
            && let Some(id) = trail
                .last()
                .filter(|i| b.art.get(**i).is_some_and(|o| matches!(o.kind, Kind::Text(_))))
        {
            return self.choose_objects(vec![*id]);
        }
        let size = self.tool.opt("text-size");
        let spec = TextSpec {
            text: "Text".into(),
            size,
            width: area.map(|r| r.width() as f32),
            height: area.map(|r| r.height() as f32),
            ..Default::default()
        };
        let mut o = Object::new(Kind::Text(serde_json::to_value(spec).unwrap_or_default()));
        (o.xform[4], o.xform[5]) = area.map_or((at.0, at.1 - size as f64), |r| (r.x0, r.y0));
        let c = self.to_doc(self.fg);
        o.looks.push(Look::fill(Paint::Flat([c[0], c[1], c[2], 1.0])));
        self.add_object(o);
        self.say("Type the text in the Object panel");
    }

    // ---- Overlay ----------------------------------------------------------------------------------------------

    /// Outlines of what is chosen and the frame around it, in window units.
    pub fn object_overlay(&self, d: &Doc, out: &mut String, faint: &mut String) {
        use std::fmt::Write;
        let trace = |out: &mut String, o: &Object, m: &Mat3, budget: &mut usize| {
            fn go(o: &Object, m: &Mat3, budget: &mut usize, put: &mut dyn FnMut(&Mat3, PathEl)) {
                let m = m.then_after(&yarumi_vector::scene::mat(&o.xform));
                for c in o.children().iter().filter(|c| c.visible) {
                    if *budget == 0 {
                        return;
                    }
                    go(c, &m, budget, put);
                }
                for e in geometry::path(o).iter().flat_map(|p| p.elements()) {
                    // Outlines beyond this only fill the screen; the frame still shows what is chosen.
                    if *budget == 0 {
                        return;
                    }
                    *budget -= 1;
                    put(&m, *e);
                }
            }
            go(o, m, budget, &mut |m, e| {
                let at = |q: Point| {
                    let q = m.apply(q.x, q.y);
                    let q = self.screen(d, q);
                    format!("{:.1} {:.1} ", q.0, q.1)
                };
                let _ = match e {
                    PathEl::MoveTo(a) => write!(out, "M{}", at(a)),
                    PathEl::LineTo(a) => write!(out, "L{}", at(a)),
                    PathEl::QuadTo(a, b) => write!(out, "Q{}{}", at(a), at(b)),
                    PathEl::CurveTo(a, b, c) => write!(out, "C{}{}{}", at(a), at(b), at(c)),
                    PathEl::ClosePath => write!(out, "Z "),
                };
            });
        };
        let mut budget = 6000;
        if let Drag::New { from, to, center } = &self.tool.drag
            && let Some((f, at)) = figure(&self.tool, &self.tool.id, *from, *to, *center)
        {
            let o = Object::new(Kind::Shape(f));
            trace(out, &o, &Mat3::translate(at.0, at.1), &mut budget);
        }
        if let Drag::New { from, to, .. } = &self.tool.drag
            && self.tool.id == "text"
        {
            for (i, q) in [*from, (to.0, from.1), *to, (from.0, to.1)].iter().enumerate() {
                let s = self.screen(d, *q);
                let _ = write!(out, "{}{:.1} {:.1} ", if i == 0 { 'M' } else { 'L' }, s.0, s.1);
            }
            out.push_str("Z ");
        }
        let Some(b) = self.board_here() else { return };
        let around = |id| {
            b.m.then_after(&yarumi_vector::scene::mat(&geometry::around(&b.art, id).as_coeffs()))
        };
        let quad = |out: &mut String, q: &[P; 4]| {
            for (i, c) in q.iter().enumerate() {
                let s = self.screen(d, b.to_canvas(*c));
                let _ = write!(out, "{}{:.1} {:.1} ", if i == 0 { 'M' } else { 'L' }, s.0, s.1);
            }
            out.push_str("Z ");
        };
        if let Some(q) = d.inside.and_then(|g| frame_of(&b.art, &[g])) {
            quad(faint, &q);
        }
        for id in &d.objects {
            if let Some(o) = b.art.get(*id) {
                trace(out, o, &around(*id), &mut budget);
            }
        }
        self.node_overlay(d, &b, out, faint);
        if self.tool.id == "arrow"
            && let Some((b, q)) = self.object_frame()
        {
            quad(out, &q);
            let q = q.map(|c| self.screen(d, b.to_canvas(c)));
            for i in 0..8 {
                let c = if i < 4 {
                    q[i]
                } else {
                    let n = q[(i - 3) % 4];
                    ((q[i - 4].0 + n.0) / 2.0, (q[i - 4].1 + n.1) / 2.0)
                };
                let _ = write!(out, "M{:.1} {:.1}h7v7h-7Z ", c.0 - 3.5, c.1 - 3.5);
            }
        }
    }

    // ---- Objects panel ----------------------------------------------------------------------------------------

    pub fn object_rows(&self) -> Vec<ObjectRow> {
        let (Some(b), Some(d)) = (self.board_here(), self.d()) else {
            return Vec::new();
        };
        // Groups show what is chosen in them, even if they are closed.
        let mut open = d.unfolded.clone();
        open.extend(d.inside);
        for id in &d.objects {
            let t = b.art.trail(*id);
            open.extend(t.iter().rev().skip(1).map(|o| o.id));
        }
        fn go(
            list: &[Arc<Object>],
            level: i32,
            open: &std::collections::HashSet<ObjectId>,
            chosen: &std::collections::HashSet<ObjectId>,
            out: &mut Vec<ObjectRow>,
        ) {
            for o in list.iter().rev() {
                let group = matches!(o.kind, Kind::Group(_));
                let is_open = group && open.contains(&o.id);
                out.push(ObjectRow {
                    id: o.id as i32,
                    name: name_of(o).into(),
                    kind: match &o.kind {
                        Kind::Group(c) if c.is_empty() => "shape",
                        Kind::Group(_) => "group",
                        Kind::Text(_) => "text",
                        Kind::Picture(_) => "picture",
                        Kind::Shape(Figure::Path(_)) => "path",
                        Kind::Shape(_) => "shape",
                    }
                    .into(),
                    info: match &o.kind {
                        Kind::Group(_) if o.make.is_some() => "made".into(),
                        Kind::Group(c) => format!("{}", c.len()),
                        _ if o.clip.is_some() => "clipped".into(),
                        _ if o.mask.is_some() => "masked".into(),
                        _ => String::new(),
                    }
                    .into(),
                    level,
                    open: is_open,
                    visible: o.visible,
                    locked: o.locked,
                    selected: chosen.contains(&o.id),
                });
                if is_open {
                    go(o.children(), level + 1, open, chosen, out);
                }
            }
        }
        let mut out = Vec::new();
        go(&b.art.objects, 0, &open, &d.objects.iter().copied().collect(), &mut out);
        out
    }

    pub fn object_action(&mut self, what: &str, id: i32, extra: i32) {
        let (id, rows) = (id as ObjectId, self.object_rows());
        self.dirty.panels = true;
        self.dirty.overlay = true;
        let at = |i: ObjectId| rows.iter().position(|r| r.id as ObjectId == i);
        match what {
            "select" => {
                if let Some(d) = self.dm() {
                    d.inside = None;
                }
                self.choose_objects(vec![id]);
            }
            "select-add" => {
                let mut ids = self.chosen();
                match ids.iter().position(|i| *i == id) {
                    Some(i) => drop(ids.remove(i)),
                    None => ids.push(id),
                }
                self.choose_objects(ids);
            }
            "select-range" => {
                let from = self.chosen().last().and_then(|i| at(*i)).unwrap_or(0);
                let to = at(id).unwrap_or(0);
                let v = &rows[from.min(to)..=from.max(to).min(rows.len().saturating_sub(1))];
                self.choose_objects(
                    v.iter()
                        .map(|r| r.id as ObjectId)
                        .filter(|i| *i != id)
                        .chain([id])
                        .collect(),
                );
            }
            "fold" => {
                let open = rows.iter().any(|r| r.id as ObjectId == id && r.open);
                if let Some(d) = self.dm() {
                    if open {
                        d.unfolded.remove(&id);
                        // What is chosen inside would keep it open.
                        let b = d.layer().and_then(Board::of);
                        d.objects.retain(|i| {
                            !b.as_ref()
                                .is_some_and(|b| b.art.trail(*i).iter().any(|o| o.id == id && o.id != *i))
                        });
                        d.inside = d.inside.filter(|i| *i != id);
                    } else {
                        d.unfolded.insert(id);
                    }
                }
            }
            "visible" | "lock" => {
                let Some(b) = self.board_open() else { return };
                let mut art = (*b.art).clone();
                let Some(o) = art.get_mut(id) else { return };
                let name = if what == "visible" {
                    o.visible = !o.visible;
                    "Show or hide object"
                } else {
                    o.locked = !o.locked;
                    "Lock or unlock object"
                };
                self.put_art(b.layer, art, name, true);
            }
            "drop" => {
                let Some(b) = self.board_open() else { return };
                let to = extra.clamp(0, rows.len() as i32) as usize;
                let from = at(id).unwrap_or(0);
                let (target, spot) = match rows.get(to) {
                    Some(r) if r.kind == "group" && to != from => (r.id as ObjectId, Spot::Inside),
                    Some(r) => (r.id as ObjectId, if to < from { Spot::Above } else { Spot::Below }),
                    None => match b.art.objects.first() {
                        Some(o) => (o.id, Spot::Below),
                        None => return,
                    },
                };
                let mut art = (*b.art).clone();
                if target != id && geometry::reorder(&mut art, id, target, spot) {
                    self.put_art(b.layer, art, "Reorder objects", true);
                }
            }
            _ => {}
        }
    }
    pub fn rename_object(&mut self, id: i32, name: &str) {
        let Some(b) = self.board_open() else { return };
        let mut art = (*b.art).clone();
        if let Some(o) = art.get_mut(id as ObjectId) {
            o.name = name.trim().into();
            self.put_art(b.layer, art, "Rename object", true);
        }
    }

    // ---- Properties -------------------------------------------------------------------------------------------

    pub fn object_params(&self) -> (String, Vec<Param>) {
        if self.tool.id == "artboard" {
            return self.sheet_params();
        }
        if self.tool.id == "guide" {
            return ("Drawing guides".into(), self.guide_params());
        }
        let Some(b) = self.board_here() else {
            return (
                "Object".into(),
                vec![p::note(
                    "Draw a shape to start a drawing, or choose a drawing in the Layers panel. Text and shape layers become objects with Object → Turn layers into objects.",
                )],
            );
        };
        let ids = self.chosen();
        let Some(o) = ids.last().and_then(|i| b.art.get(*i)) else {
            return ("Object".into(), {
                let mut v = vec![p::note(&format!(
                    "{} objects in this drawing. Click one to change it.",
                    b.art.walk().len()
                ))];
                self.icon_params(&mut v);
                v
            });
        };
        let title = match ids.len() {
            1 => o.label().to_string(),
            n => format!("{n} objects"),
        };
        let mut v = Vec::new();
        if let (Some(r), Some(q)) = (box_of(&b.art, &ids), frame_of(&b.art, &ids)) {
            v.push(p::number("x", "X", short(r.x0)));
            v.push(p::number("y", "Y", short(r.y0)));
            v.push(p::number("w", "Width", short(dist(q[0], q[1]))));
            v.push(p::number("h", "Height", short(dist(q[0], q[3]))));
            v.push(p::number(
                "angle",
                "Angle",
                short((q[1].1 - q[0].1).atan2(q[1].0 - q[0].0).to_degrees()),
            ));
        }
        v.push(self.align_rows());
        if let [i, j] = ids[..]
            && let (Some(x), Some(y)) = (b.art.get(i), b.art.get(j))
        {
            v.extend(self.contrast_note(x, y));
        }
        if let Some(s) = o.symbol.and_then(|s| self.d()?.doc().kit.symbol(s)) {
            v.push(p::note(&format!(
                "A copy of the symbol \"{}\". Double-click it to change all copies.",
                s.name
            )));
        }
        if let Some(s) = o.style.and_then(|s| self.d()?.doc().kit.style(s)) {
            v.push(p::note(&format!(
                "Style: {}. Changing the look here lets go of it.",
                s.name
            )));
        }
        if ids.len() == 1 {
            self.make_params(o, &mut v);
            self.figure_params(o, &mut v);
        }
        v.push(p::percent("opacity", "Opacity", o.opacity));
        v.push(p::choice(
            "blend",
            "Blend",
            BlendMode::ALL.iter().map(|m| m.label()),
            BlendMode::ALL.iter().position(|m| *m == o.blend).unwrap_or(0),
        ));
        if let Some(c) = o.combine {
            v.insert(0, choose("combine", "Combine", &COMBINE, c));
            v.push(p::note(
                "Double-click the shape to change its parts. Ungroup sets them free; Convert to paths makes one path.",
            ));
        }
        if o.combine.is_some() || !matches!(o.kind, Kind::Group(_) | Kind::Picture(_)) {
            for (i, l) in o.looks.iter().enumerate().rev() {
                self.look_params(i, l, o.looks.len(), &mut v);
            }
            v.push(p::button("add-fill", "Add a fill"));
            v.push(p::button("add-stroke", "Add a stroke"));
        }
        self.effect_params(o, &mut v);
        crate::deliver::params(&o.outputs, &self.open_groups, &mut v);
        self.icon_params(&mut v);
        for (k, t) in o.attrs.iter().filter(|(k, _)| k.starts_with('<')) {
            v.push(p::note(&format!("{}: {t}", k.trim_matches(['<', '>']))));
        }
        (title, v)
    }

    fn figure_params(&self, o: &Object, v: &mut Vec<Param>) {
        match &o.kind {
            Kind::Shape(Figure::Rect { corners, w, h }) => {
                let c = corners[0];
                let most = (w.min(*h) / 2.0).max(1.0) as f32;
                let same = corners.iter().all(|x| *x == c);
                v.push(choose("corner-kind", "Corners", &CORNERS, c.kind));
                if same && !self.open_groups.contains("own corners") {
                    v.push(p::slider("corner", "Size", c.size as f32, 0.0, most, 0.0, 1));
                    v.push(p::button("corner-own", "Each corner by itself"));
                } else {
                    for (i, t) in ["Top left", "Top right", "Bottom right", "Bottom left"]
                        .iter()
                        .enumerate()
                    {
                        let id = format!("corner{i}");
                        v.push(p::slider(&id, t, corners[i].size as f32, 0.0, most, 0.0, 1));
                    }
                    v.push(p::button("corner-same", "All corners alike"));
                }
            }
            Kind::Shape(Figure::Arc { start, sweep, ends, .. }) => {
                v.push(p::slider("start", "Start", *start as f32, -360.0, 360.0, 0.0, 0));
                v.push(p::slider("sweep", "Length", *sweep as f32, -360.0, 360.0, 270.0, 0));
                v.push(choose("ends", "Ends", &ENDS, *ends));
            }
            Kind::Shape(Figure::Polygon { sides, inner, .. }) => {
                v.push(p::slider("sides", "Points", *sides as f32, 3.0, 60.0, 5.0, 0));
                let depth = ((1.0 - inner) * 100.0) as f32;
                v.push(p::slider("inner", "Star depth", depth, 0.0, 95.0, 0.0, 0));
            }
            Kind::Shape(Figure::Spiral { inner, turns, .. }) => {
                v.push(p::slider("turns", "Turns", *turns as f32, -20.0, 20.0, 4.0, 1));
                v.push(p::percent("inner-r", "Inner size", *inner as f32));
            }
            Kind::Shape(Figure::Grid { columns, rows, .. }) => {
                v.push(p::slider("columns", "Columns", *columns as f32, 1.0, 100.0, 4.0, 0));
                v.push(p::slider("rows", "Rows", *rows as f32, 1.0, 100.0, 4.0, 0));
            }
            Kind::Shape(Figure::Path(c)) => {
                let n: usize = c.iter().map(|c| c.nodes.len()).sum();
                v.push(p::note(&if c.len() == 1 {
                    format!("{n} points")
                } else {
                    format!("{} parts with {n} points", c.len())
                }));
            }
            Kind::Text(_) => {
                if let Some(t) = geometry::text_of(o) {
                    self.text_params(&t, v);
                }
            }
            _ => {}
        }
    }

    fn look_params(&self, i: usize, l: &Look, n: usize, v: &mut Vec<Param>) {
        let id = |t: &str| format!("k{i}:{t}");
        let color = |c: &[f32; 4]| self.doc_to_screen([c[0], c[1], c[2]]);
        v.push(p::title(if l.pen().is_some() { "Stroke" } else { "Fill" }));
        if let Some(s) = l.swatch.and_then(|s| self.d()?.doc().kit.swatch(s)) {
            v.push(p::note(&format!(
                "Swatch: {}",
                if s.name.is_empty() { "without a name" } else { &s.name }
            )));
        }
        v.push(p::toggle(&id("on"), "Shown", l.on));
        match &l.paint {
            Paint::Flat(c) => {
                v.push(p::choice(&id("paint"), "Paint", PAINTS, 0));
                v.push(p::color(&id("color"), "Colour", color(c)));
                v.push(p::percent(&id("alpha"), "Strength", c[3] * l.opacity));
            }
            Paint::Ramp(r) => {
                let kind = match r.kind {
                    RampKind::Linear => 1,
                    RampKind::Radial => 2,
                    RampKind::Conic => 3,
                };
                v.push(p::choice(&id("paint"), "Paint", PAINTS, kind));
                for (n, s) in r.stops.iter().enumerate() {
                    v.push(p::color(
                        &id(&format!("s{n}:color")),
                        &format!("Stop {}", n + 1),
                        color(&s.color),
                    ));
                    v.push(p::percent(&id(&format!("s{n}:at")), "Place", s.at));
                    v.push(p::percent(&id(&format!("s{n}:alpha")), "Strength", s.color[3]));
                    if r.stops.len() > 2 {
                        v.push(p::button(&id(&format!("s{n}:drop")), "Remove this stop"));
                    }
                }
                v.push(p::button(&id("stop"), "Add a stop"));
                v.push(p::button(&id("turn-round"), "Turn the gradient round"));
                v.push(p::percent(&id("alpha"), "Strength", l.opacity));
            }
            Paint::Net(n) => {
                v.push(p::choice(&id("paint"), "Paint", PAINTS, 5));
                self.mesh_params(i, n, v);
                v.push(p::percent(&id("alpha"), "Strength", l.opacity));
            }
            Paint::Tile(_) => {}
        }
        if let Paint::Tile(t) = &l.paint {
            v.push(p::choice(&id("paint"), "Paint", PAINTS, 4));
            self.tile_look_params(i, t, v);
            v.push(p::percent(&id("alpha"), "Strength", l.opacity));
        }
        match &l.place {
            Place::Fill { evenodd } => v.push(p::tip(
                p::toggle(&id("evenodd"), "Holes where it overlaps itself", *evenodd),
                "The even-odd rule of SVG",
            )),
            Place::Stroke(q) => {
                v.push(p::number(&id("width"), "Width", short(q.width)));
                v.push(choose(&id("side"), "Position", &SIDES, q.side));
                v.push(choose(&id("cap"), "Ends", &CAPS, q.cap));
                v.push(choose(&id("join"), "Corners", &JOINS, q.join));
                if q.join == Join::Miter {
                    v.push(p::slider(
                        &id("miter"),
                        "Point limit",
                        q.miter as f32,
                        1.0,
                        40.0,
                        4.0,
                        1,
                    ));
                }
                let dash: Vec<String> = q.dash.iter().map(|d| short(*d)).collect();
                v.push(p::hinted(&id("dash"), "Dashes", &dash.join(" "), "Dash gap dash gap"));
                if !q.dash.is_empty() {
                    v.push(p::number(&id("offset"), "Dash start", short(q.dash_offset)));
                }
                v.push(p::toggle(&id("fixed"), "Same width at any scale", q.fixed));
                self.line_params(i, q, v);
            }
        }
        if i + 1 < n {
            v.push(p::button(&id("up"), "Move up"));
        }
        v.push(p::button(&id("remove"), "Remove"));
    }

    pub fn object_param(&mut self, id: &str, v: f32, text: &str, done: bool) {
        if self.tool.id == "artboard" {
            return self.sheet_param(id, v, text);
        }
        if self.tool.id == "guide" {
            return self.guide_param(id, v, done);
        }
        if id == "align-to" {
            self.tool.opts.insert(id.into(), v);
            return;
        }
        if text == "pick" {
            let start = self.global(|g| {
                let list = g.get_object_params();
                slint::Model::iter(&list)
                    .find(|p| p.id == id)
                    .map(|p| [p.color.red(), p.color.green(), p.color.blue()].map(|v| v as f32 / 255.0))
            });
            let id = id.to_string();
            self.pick_color("Colour", start.flatten().unwrap_or([0.0; 3]), move |a, c, done| {
                a.object_param(&id, 0.0, &format!("#{}", p::to_hex(c)), done);
            });
            return;
        }
        let color = text
            .starts_with('#')
            .then(|| p::from_hex(text))
            .flatten()
            .map(|c| self.to_doc(c));
        if id == "net-tool" {
            return self.set_tool("net");
        }
        if let Some(what) = id.strip_prefix("m-") {
            return self.make_param(what, v, text, color, done);
        }
        if let Some((i, what)) = id.strip_prefix('k').and_then(|s| s.split_once(":n-"))
            && let Ok(i) = i.parse::<usize>()
        {
            return self.mesh_param(i, what, v, color, done);
        }
        if self.icon_param(id, v) {
            return;
        }
        if id.starts_with("out") {
            let Some(b) = self.board_open() else { return };
            let Some(o) = self.chosen().last().and_then(|i| b.art.get(*i)) else {
                return;
            };
            let mut list = o.outputs.clone();
            if self.change_outputs(&mut list, id, v, text) {
                self.put_outputs(list);
            }
            return;
        }
        let Some(b) = self.board_open() else { return };
        let ids = self.chosen();
        let mut art = (*b.art).clone();
        let number = text.trim().replace(',', ".").parse::<f64>().ok();
        let number = number.filter(|n| n.is_finite() && n.abs() < 1e6);
        match id {
            "corner-own" | "corner-same" => {
                if id == "corner-own" {
                    self.open_groups.insert("own corners".into());
                    self.dirty.panels = true;
                    return;
                }
                self.open_groups.remove("own corners");
            }
            "x" | "y" | "w" | "h" | "angle" => {
                let (Some(n), Some(q), Some(r)) = (number, frame_of(&art, &ids), box_of(&art, &ids)) else {
                    self.dirty.panels = true;
                    return;
                };
                let least = 0.01 / b.zoom();
                let t = match id {
                    "x" => Affine::translate((n - r.x0, 0.0)),
                    "y" => Affine::translate((0.0, n - r.y0)),
                    "angle" => {
                        let now = (q[1].1 - q[0].1).atan2(q[1].0 - q[0].0);
                        let c = Point::new((q[0].0 + q[2].0) / 2.0, (q[0].1 + q[2].1) / 2.0);
                        Affine::rotate_about(n.to_radians() - now, c)
                    }
                    _ => {
                        let q = thick(q, least);
                        let side = if id == "w" { 1 } else { 3 };
                        let k = n / dist(q[0], q[side]);
                        if n <= 0.0 {
                            return;
                        }
                        let d = ((q[side].0 - q[0].0) * (k - 1.0), (q[side].1 - q[0].1) * (k - 1.0));
                        let mut to = q;
                        for i in [side, 2] {
                            to[i] = (to[i].0 + d.0, to[i].1 + d.1);
                        }
                        let Some(t) = between(&q, &to) else { return };
                        t
                    }
                };
                change(&mut art, &ids, t, self.tool.on("scale-strokes"));
                return self.put_art(b.layer, art, "Change size and place", true);
            }
            _ => {}
        }
        if let Some(i) = id
            .strip_suffix(":brush")
            .and_then(|k| k.strip_prefix('k')?.parse::<usize>().ok())
        {
            let brush = self.brush_at(v);
            // The entry after the last brush is the one it has.
            if v > 0.5 && brush.is_none() {
                return;
            }
            for id in ids {
                let Some(o) = art.get_mut(id) else { continue };
                if let Some(Place::Stroke(q)) = o.looks.get_mut(i).map(|l| &mut l.place) {
                    q.brush.clone_from(&brush);
                    o.style = None;
                }
            }
            return self.put_art(b.layer, art, "Change brush", true);
        }
        let (looks, range) = (self.new_looks(false), self.letters.range);
        for i in ids {
            let Some(o) = art.get_mut(i) else { continue };
            set_object(o, id, v, text, number, color, &looks, range);
        }
        self.put_art(b.layer, art, "Change object", done);
    }

    // ---- Commands ---------------------------------------------------------------------------------------------

    /// Whether a command of the Edit menu works on objects now.
    pub fn takes(&self, id: &str) -> bool {
        self.in_vector()
            && match id {
                "copy" | "cut" | "clear" => self.d().is_some_and(|d| !d.objects.is_empty()),
                "select-all" => self.board_here().is_some(),
                "deselect" => self
                    .d()
                    .is_some_and(|d| !d.objects.is_empty() && d.doc().selection.is_none()),
                "paste" => self.d().is_some(),
                _ => false,
            }
    }
    pub fn edit_objects(&mut self, id: &str) {
        match id {
            "copy" => self.copy_objects(),
            "cut" => {
                self.copy_objects();
                self.vector_command("vec-delete");
            }
            "clear" if self.at_nodes() => self.path_command("node-delete"),
            // One press too many must not take the whole object.
            "clear" if self.tool.id == "node" => {
                self.say("No points are chosen. The Select tool deletes whole objects")
            }
            "clear" if self.tool.id == "net" => self.net_delete(),
            "clear" => self.vector_command("vec-delete"),
            "deselect" => self.choose_objects(Vec::new()),
            "paste" => self.paste_objects(),
            _ => {
                let inside = self.d().and_then(|d| d.inside);
                let Some(b) = self.board_here() else { return };
                let group = inside.and_then(|g| b.art.get(g));
                let list = group.map_or(&b.art.objects[..], |g| g.children());
                let free = list.iter().filter(|o| o.visible && !o.locked);
                self.choose_objects(free.map(|o| o.id).collect());
            }
        }
    }

    /// The chosen objects where they are in the drawing, and as SVG in pixels of the canvas.
    pub fn chosen_svg(&self) -> Option<(Vec<Arc<Object>>, String)> {
        let (b, d) = (self.board_here()?, self.d()?);
        let (doc, ids) = (d.doc().clone(), b.art.outermost(&d.objects));
        let list: Vec<Arc<Object>> = ids
            .iter()
            .filter_map(|id| {
                let mut o = (**b.art.get(*id)?).clone();
                o.xform = geometry::placed(&b.art, *id).as_coeffs();
                Some(Arc::new(o))
            })
            .collect();
        let mut art = Art {
            objects: list.clone(),
            ..Default::default()
        };
        if let Ok(c) = Converter::new(&doc.color, &ColorSpace::Srgb, Rendering::RelativeColorimetric) {
            for o in &mut art.objects {
                Arc::make_mut(o).recolor(&|v| c.color(v));
            }
        }
        let (text, _) = svg::write_art(&art, doc.width, doc.height, b.m, &svg::Options::default());
        Some((list, text))
    }
    fn copy_objects(&mut self) {
        let (Some((list, text)), Some(doc)) = (self.chosen_svg(), self.d().map(|d| d.doc().clone())) else {
            return;
        };
        let n = list.len();
        self.files.objects.clip = Some((list, doc.color.clone(), text.clone(), doc.kit.clone()));
        let put = self
            .clipboard()
            .and_then(|c| c.set_text(text).map_err(|e| e.to_string()));
        match put {
            Ok(()) => self.say(&format!("Copied {n} objects, also as SVG for other programs")),
            // Copying inside the program still works.
            Err(e) => self.say(&format!("Copied inside this program only: {e}")),
        }
    }
    fn paste_objects(&mut self) {
        let text = self.clipboard().and_then(|c| c.get_text().map_err(|e| e.to_string()));
        let own = self.files.objects.clip.clone();
        let Some(color) = self.d().map(|d| d.doc().color.clone()) else {
            return;
        };
        // Some systems change the line ends.
        let same = |a: &str, b: &str| a.split_whitespace().eq(b.split_whitespace());
        let (mut list, from, kit) = match (text, own) {
            (Ok(t), Some((list, c, was, k))) if same(&t, &was) => (list, c, k),
            (Err(_), Some((list, c, _, k))) => (list, c, k),
            (Ok(t), _) if t.contains("<svg") => match svg::read(t.as_bytes()) {
                Ok(d) => {
                    if !d.notes.is_empty() {
                        self.list_notes("Pasted SVG", &d.notes.iter().map(|n| n.to_string()).collect::<Vec<_>>());
                    }
                    (on_canvas(d), ColorSpace::Srgb, Kit::default())
                }
                Err(e) => return self.fail(&format!("The SVG on the clipboard cannot be read: {e}")),
            },
            // A picture goes the usual way.
            _ => return self.paste(false),
        };
        let mut kit = kit;
        if from != color
            && let Ok(c) = Converter::new(&from, &color, Rendering::RelativeColorimetric)
        {
            kit.recolor(&|v| c.color(v));
            for o in &mut list {
                Arc::make_mut(o).recolor(&|v| c.color(v));
            }
        }
        // Belongs to the step that follows.
        if let Some(d) = self.dm() {
            let mut own = d.doc().kit.clone();
            yarumi_vector::kit::adopt(&mut own, &kit, &mut list);
            if own != d.doc().kit {
                d.ed.edit_live(|x| x.kit = own);
            }
        }
        let put = |art: &mut Art, list: Vec<Arc<Object>>| -> Vec<ObjectId> {
            list.into_iter()
                .map(|o| art.add(Arc::unwrap_or_clone(o), None))
                .collect()
        };
        if self.board_here().is_none() {
            let mut art = Art::default();
            let ids = put(&mut art, list);
            self.add_drawing(art);
            return self.choose_objects(ids);
        }
        self.change_objects("Paste objects", |art, _| Ok(put(art, list)));
        if let Some(d) = self.dm() {
            d.inside = None;
        }
    }

    pub fn nudge_objects(&mut self, dx: i32, dy: i32) -> bool {
        if self.at_nodes() {
            self.nudge_nodes(dx, dy);
            return true;
        }
        let Some(b) = self
            .board_here()
            .filter(|_| self.in_vector() && !self.chosen().is_empty())
        else {
            return false;
        };
        if self.board_open().is_none() {
            return true;
        }
        let (o, q) = (b.to_art((0.0, 0.0)), b.to_art((dx as f64, dy as f64)));
        let ids = self.chosen();
        let mut art = (*b.art).clone();
        change(&mut art, &ids, Affine::translate((q.0 - o.0, q.1 - o.1)), false);
        self.put_art(b.layer, art, "Move objects", true);
        true
    }

    pub fn vector_command(&mut self, id: &str) {
        let turn = |a: &mut Art, ids: &[ObjectId], t: Affine| -> Result<Vec<ObjectId>, String> {
            let c = box_of(a, ids).ok_or("Nothing to turn")?.center().to_vec2();
            change(a, ids, Affine::translate(c) * t * Affine::translate(-c), false);
            Ok(ids.to_vec())
        };
        match id {
            _ if id.starts_with("vec-align-") || id.starts_with("vec-spread") => self.align_command(id),
            "vec-symbol" => self.asset_param("y-add", 0.0, "", true),
            "vec-detach" => self.asset_param("y-detach", 0.0, "", true),
            "vec-style" => self.asset_param("t-add", 0.0, "", true),
            "vec-swatches" => self.asset_param("w-add-object", 0.0, "", true),
            "vec-assets" => self.asset_param("take", 0.0, "", true),
            "vec-text-path" => self.text_on_path(),
            "vec-text-free" => self.text_off_path(),
            "vec-layer" => {
                self.add_drawing(Art::default());
                self.choose_objects(Vec::new());
            }
            "vec-adopt" => self.adopt_layers(),
            "vec-delete" => self.change_objects("Delete objects", |a, ids| {
                for i in a.outermost(ids) {
                    a.remove(i);
                }
                Ok(Vec::new())
            }),
            "vec-duplicate" => self.change_objects("Duplicate objects", |a, ids| Ok(duplicate(a, ids))),
            "vec-group" => self.change_objects("Group objects", |a, ids| {
                let deep = ids.iter().filter_map(|i| a.get(*i)).map(|o| geometry::depth(o)).max();
                let at = ids.first().map_or(0, |i| a.trail(*i).len());
                if deep.unwrap_or(0) + at >= yarumi_document::art::MAX_DEPTH {
                    return Err("Groups cannot be nested any deeper".into());
                }
                a.group(ids)
                    .map(|g| vec![g])
                    .ok_or("Objects of different groups cannot be grouped".into())
            }),
            "vec-ungroup" => self.change_objects("Ungroup objects", |a, ids| {
                let mut out = Vec::new();
                let mut kept = 0;
                for i in a.outermost(ids) {
                    match geometry::ungroup(a, i) {
                        Some(v) => out.extend(v),
                        None => {
                            kept += 1;
                            out.push(i);
                        }
                    }
                }
                if kept == ids.len() {
                    return Err(
                        "Only groups without a mask, clipping, blending or opacity of their own can be taken apart"
                            .into(),
                    );
                }
                Ok(out)
            }),
            "vec-path" => self.change_objects("Convert to paths", |a, ids| {
                let mut n = 0;
                let all: Vec<ObjectId> = a
                    .walk()
                    .iter()
                    .filter(|(_, o)| a.trail(o.id).iter().any(|o| ids.contains(&o.id)))
                    .map(|(_, o)| o.id)
                    .collect();
                for i in all {
                    if let Some(o) = a.get_mut(i) {
                        n += geometry::to_path(o) as usize;
                    }
                }
                if n == 0 {
                    return Err("These are paths already".into());
                }
                Ok(ids.to_vec())
            }),
            "vec-front" | "vec-back" | "vec-forward" | "vec-backward" => {
                self.change_objects("Reorder objects", |a, ids| {
                    let mut v = a.outermost(ids);
                    let up = matches!(id, "vec-front" | "vec-forward");
                    if matches!(id, "vec-forward" | "vec-back") {
                        v.reverse();
                    }
                    for i in &v {
                        let Some((list, at)) = a.siblings_mut(*i) else {
                            continue;
                        };
                        let to = match id {
                            "vec-front" => list.len() - 1,
                            "vec-back" => 0,
                            _ if up => at + 1,
                            _ => at.wrapping_sub(1),
                        };
                        // Chosen neighbours move as one and stop at the end together.
                        if to < list.len() && (id == "vec-front" || id == "vec-back" || !v.contains(&list[to].id)) {
                            let o = list.remove(at);
                            list.insert(to, o);
                        }
                    }
                    Ok(ids.to_vec())
                })
            }
            "vec-lock" | "vec-hide" => self.change_objects("Lock or hide objects", |a, ids| {
                for i in ids {
                    if let Some(o) = a.get_mut(*i) {
                        if id == "vec-lock" {
                            o.locked = true;
                        } else {
                            o.visible = false;
                        }
                    }
                }
                Ok(Vec::new())
            }),
            "vec-unlock" | "vec-show" => self.change_objects("Unlock or show objects", |a, _| {
                let is = |o: &Object| if id == "vec-unlock" { o.locked } else { !o.visible };
                let all: Vec<ObjectId> = a.walk().iter().filter(|(_, o)| is(o)).map(|(_, o)| o.id).collect();
                if all.is_empty() {
                    return Err("There are none".into());
                }
                for i in &all {
                    if let Some(o) = a.get_mut(*i) {
                        (o.locked, o.visible) = if id == "vec-unlock" {
                            (false, o.visible)
                        } else {
                            (o.locked, true)
                        };
                    }
                }
                Ok(all)
            }),
            "vec-flip-h" => self.change_objects("Mirror objects", |a, ids| {
                turn(a, ids, Affine::scale_non_uniform(-1.0, 1.0))
            }),
            "vec-flip-v" => self.change_objects("Mirror objects", |a, ids| {
                turn(a, ids, Affine::scale_non_uniform(1.0, -1.0))
            }),
            "vec-turn-right" | "vec-turn-left" => self.change_objects("Turn objects", |a, ids| {
                let k = if id == "vec-turn-right" { 1.0 } else { -1.0 };
                turn(a, ids, Affine::rotate(k * std::f64::consts::FRAC_PI_2))
            }),
            "vec-clip" => self.change_objects("Clip objects", |a, ids| {
                let g = match a.outermost(ids).len() {
                    0 | 1 => return Err("Choose the objects and, above them, the shape that cuts them".into()),
                    _ => a
                        .group(ids)
                        .ok_or("Objects of different groups cannot be clipped together")?,
                };
                let Some(o) = a.get_mut(g) else { return Ok(Vec::new()) };
                if let Kind::Group(c) = &mut o.kind {
                    o.clip = c.pop();
                }
                Ok(vec![g])
            }),
            "vec-unclip" => self.change_objects("Release clipping", |a, ids| {
                let mut n = 0;
                for i in ids {
                    let Some(o) = a.get_mut(*i) else { continue };
                    let Some(c) = o.clip.take() else { continue };
                    n += 1;
                    let mut c = Arc::unwrap_or_clone(c);
                    if let Kind::Group(_) = &o.kind {
                        a.add(c, Some(*i));
                    } else {
                        c.xform = (geometry::placed(a, *i) * affine(&c.xform)).as_coeffs();
                        a.add(c, None);
                    }
                }
                if n == 0 {
                    return Err("Nothing chosen is clipped".into());
                }
                Ok(ids.to_vec())
            }),
            _ => self.path_command(id),
        }
    }

    /// Text and shape layers that are chosen become objects of one drawing. Nothing is drawn as pixels.
    fn adopt_layers(&mut self) {
        let Some(d) = self.d() else { return };
        let doc = d.doc().clone();
        let mut left = Vec::new();
        let mut objects = Vec::new();
        let mut gone = Vec::new();
        for (_, l) in doc.walk().into_iter().rev().filter(|(_, l)| d.selected.contains(&l.id)) {
            let LayerKind::Derived { source, .. } = &l.kind else {
                left.push(l.name.clone());
                continue;
            };
            let m = source.xform.0;
            let plain = l.mask.is_none() && !l.clip && l.effects.is_empty() && m[6] == 0.0 && m[7] == 0.0;
            let o = match &source.art {
                Some(a) => Some(Object::new(Kind::Group(a.objects.clone()))),
                None => geometry::adopt(source),
            };
            let Some(mut o) = o.filter(|_| plain) else {
                left.push(l.name.clone());
                continue;
            };
            let m = Affine::new([m[0], m[3], m[1], m[4], m[2], m[5]].map(|v| v / m[8]));
            o.xform = (Affine::translate((l.offset.0 as f64, l.offset.1 as f64)) * m * affine(&o.xform)).as_coeffs();
            o.name = l.name.clone();
            o.opacity *= l.opacity;
            o.blend = l.blend;
            o.visible = l.visible;
            o.locked = l.locked;
            objects.push(o);
            gone.push(l.id);
        }
        let Some(top) = gone.last().copied() else {
            return self.say("Choose text or shape layers without masks, effects or perspective");
        };
        let mut art = Art::default();
        let ids: Vec<ObjectId> = objects.into_iter().map(|o| art.add(o, None)).collect();
        let mut new = None;
        if let Some(d) = self.dm() {
            d.ed.edit_live(|doc| {
                let layer = Box::new(svg::layer("Drawing", art, Mat3::IDENTITY));
                new = yarumi_document::edit::apply(
                    doc,
                    Command::Add {
                        layer,
                        above: Some(top),
                    },
                )
                .ok()
                .flatten();
                let _ = yarumi_document::edit::apply(doc, Command::Delete(gone));
            });
            d.ed.commit("Turn layers into objects");
            d.selected = new.into_iter().collect();
        }
        self.set_workspace("vector");
        self.choose_objects(ids);
        if !left.is_empty() {
            self.say(&format!(
                "Left as they are (pixels, masks, effects or perspective): {}",
                left.join(", ")
            ));
        }
    }

    /// What an import or export could not take over.
    pub fn list_notes(&mut self, title: &str, notes: &[String]) {
        const MOST: usize = 40;
        let mut v: Vec<Param> = notes.iter().take(MOST).map(|n| p::note(n)).collect();
        if notes.len() > MOST {
            v.push(p::note(&format!("… and {} more", notes.len() - MOST)));
        }
        let mut d = crate::dialogs::Dialog::new(title, "Close", v, |_, _| Ok(()));
        d.cancel.clear();
        self.show(d);
    }
}

/// Set one property of an object. Unknown ones and those it does not have are left.
#[allow(clippy::too_many_arguments)]
fn set_object(
    o: &mut Object,
    id: &str,
    v: f32,
    text: &str,
    number: Option<f64>,
    color: Option<[f32; 3]>,
    new: &[Look],
    range: Option<(usize, usize)>,
) {
    match id {
        // What a style sets is changed by hand here, so the object no longer follows it.
        "opacity" | "blend" | "add-fill" | "add-stroke" | "add-effect" => o.style = None,
        _ if id.starts_with('k') => o.style = None,
        _ => {}
    }
    if let Some((i, what)) = id.strip_prefix('e').and_then(|s| s.split_once(':'))
        && let Ok(i) = i.parse::<usize>()
    {
        o.style = None;
        return crate::looks::set_effect(o, i, what, v, number, color);
    }
    match id {
        "add-effect" => crate::looks::add_effect(o, v),
        "opacity" => o.opacity = v / 100.0,
        "blend" => o.blend = BlendMode::ALL[(v as usize).min(BlendMode::ALL.len() - 1)],
        "combine" if o.combine.is_some() => o.combine = Some(chosen(&COMBINE, v)),
        "add-fill" => {
            let paint = new
                .first()
                .map_or(Paint::Flat([0.0, 0.0, 0.0, 1.0]), |l| l.paint.clone());
            o.looks.push(Look::fill(paint));
        }
        "add-stroke" => {
            let pen = Pen {
                width: 4.0,
                ..Default::default()
            };
            o.looks.push(Look::stroke(Paint::Flat([0.0, 0.0, 0.0, 1.0]), pen));
        }
        _ => {}
    }
    if let Some((i, what)) = id.strip_prefix('k').and_then(|s| s.split_once(':'))
        && let Ok(i) = i.parse::<usize>()
    {
        let frame = geometry::path(o).map(|p| p.bounding_box());
        match what {
            "remove" if i < o.looks.len() => drop(o.looks.remove(i)),
            "up" if i + 1 < o.looks.len() => o.looks.swap(i, i + 1),
            _ => {
                if let Some(l) = o.looks.get_mut(i) {
                    let frame = crate::shaping::paint_frame(l, frame);
                    set_look(l, what, v, text, number, color, frame);
                }
            }
        }
        return;
    }
    if let Kind::Text(spec) = &mut o.kind
        && let Ok(mut t) = serde_json::from_value::<TextSpec>(spec.clone())
        && crate::letters::set_text(&mut t, id, v, text, range)
    {
        *spec = serde_json::to_value(t).unwrap_or_default();
        return;
    }
    let Kind::Shape(f) = &mut o.kind else { return };
    match (f, id) {
        (Figure::Rect { corners, .. }, "corner") => corners.iter_mut().for_each(|c| c.size = v as f64),
        (Figure::Rect { corners, .. }, "corner-same") => *corners = [corners[0]; 4],
        (Figure::Rect { corners, .. }, "corner-kind") => corners.iter_mut().for_each(|c| c.kind = chosen(&CORNERS, v)),
        (Figure::Rect { corners, .. }, _) => {
            if let Some(c) = id
                .strip_prefix("corner")
                .and_then(|i| corners.get_mut(i.parse::<usize>().ok()?))
            {
                c.size = v as f64;
            }
        }
        (Figure::Arc { start, .. }, "start") => *start = v as f64,
        (Figure::Arc { sweep, .. }, "sweep") => *sweep = v as f64,
        (Figure::Arc { ends, .. }, "ends") => *ends = chosen(&ENDS, v),
        (Figure::Polygon { sides, .. }, "sides") => *sides = v as u32,
        (Figure::Polygon { inner, .. }, "inner") => *inner = 1.0 - v as f64 / 100.0,
        (Figure::Spiral { turns, .. }, "turns") => *turns = v as f64,
        (Figure::Spiral { inner, .. }, "inner-r") => *inner = v as f64 / 100.0,
        (Figure::Grid { columns, .. }, "columns") => *columns = v as u32,
        (Figure::Grid { rows, .. }, "rows") => *rows = v as u32,
        _ => {}
    }
}

#[allow(clippy::too_many_arguments)]
fn set_look(
    l: &mut Look,
    what: &str,
    v: f32,
    text: &str,
    number: Option<f64>,
    color: Option<[f32; 3]>,
    frame: Option<Rect>,
) {
    let put = |c: &mut [f32; 4]| {
        if let Some(n) = color {
            c[..3].copy_from_slice(&n);
        }
    };
    if what == "color"
        || what == "alpha"
        || what == "paint"
        || what.starts_with("t-")
        || what.starts_with('s') && what.contains(':')
    {
        l.swatch = None;
    }
    if let Some((n, what)) = what.strip_prefix('s').and_then(|s| s.split_once(':')) {
        let (Paint::Ramp(r), Ok(n)) = (&mut l.paint, n.parse::<usize>()) else {
            return;
        };
        if n >= r.stops.len() {
            return;
        }
        match what {
            "color" => put(&mut r.stops[n].color),
            "alpha" => r.stops[n].color[3] = v / 100.0,
            // Stops keep their order, so that the panel still means the same one.
            "at" => {
                let lo = if n > 0 { r.stops[n - 1].at } else { 0.0 };
                let hi = r.stops.get(n + 1).map_or(1.0, |s| s.at);
                r.stops[n].at = (v / 100.0).clamp(lo, hi.max(lo));
            }
            "drop" if r.stops.len() > 2 => drop(r.stops.remove(n)),
            _ => {}
        }
        return;
    }
    if let (Paint::Tile(t), true) = (&mut l.paint, what.starts_with("t-")) {
        return crate::looks::set_tile(t, what, v, number, color);
    }
    match (what, &mut l.paint) {
        ("on", _) => l.on = v > 0.5,
        ("color", Paint::Flat(c)) => put(c),
        ("alpha", Paint::Flat(c)) => (c[3], l.opacity) = (v / 100.0, 1.0),
        ("alpha", _) => l.opacity = v / 100.0,
        ("paint", paint) => {
            let kind = match v as usize {
                0 => {
                    match paint {
                        Paint::Ramp(r) => *paint = Paint::Flat(r.color(0.0)),
                        Paint::Tile(t) => *paint = Paint::Flat(crate::looks::sample(t)),
                        Paint::Net(n) => *paint = Paint::Flat(n.sample()),
                        Paint::Flat(_) => {}
                    }
                    return;
                }
                4 => {
                    let size = frame.map_or(0.0, |r| r.width().max(r.height()));
                    *paint = crate::looks::first_pattern(paint, size);
                    return;
                }
                5 => {
                    *paint = crate::shaping::first_net(paint, frame);
                    return;
                }
                1 => RampKind::Linear,
                2 => RampKind::Radial,
                _ => RampKind::Conic,
            };
            let stops = match &*paint {
                Paint::Flat(c) => vec![
                    Stop { at: 0.0, color: *c },
                    Stop {
                        at: 1.0,
                        color: [1.0; 4],
                    },
                ],
                Paint::Ramp(r) => r.stops.clone(),
                Paint::Tile(_) | Paint::Net(_) => vec![
                    Stop {
                        at: 0.0,
                        color: crate::looks::paint_color(paint),
                    },
                    Stop {
                        at: 1.0,
                        color: [1.0; 4],
                    },
                ],
            };
            let r = frame.unwrap_or(Rect::new(0.0, 0.0, 1.0, 1.0));
            let c = r.center();
            let mut new = Ramp::between([r.x0, c.y], [r.x1, c.y], stops);
            new.kind = kind;
            if kind != RampKind::Linear {
                let (rx, ry) = ((r.width() / 2.0).max(1e-3), (r.height() / 2.0).max(1e-3));
                new.xform = if kind == RampKind::Radial {
                    [rx, 0.0, 0.0, ry, c.x, c.y]
                } else {
                    [rx, 0.0, 0.0, rx, c.x, c.y]
                };
            }
            *paint = Paint::Ramp(new);
        }
        ("stop", Paint::Ramp(r)) => {
            // In the middle of the widest gap, looking like what is there.
            let gap = |i: &usize| r.stops[*i + 1].at - r.stops[*i].at;
            if let Some(i) = (0..r.stops.len() - 1).max_by(|a, b| gap(a).total_cmp(&gap(b))) {
                let at = (r.stops[i].at + r.stops[i + 1].at) / 2.0;
                let color = r.color(at as f64);
                r.stops.insert(i + 1, Stop { at, color });
            }
        }
        ("turn-round", Paint::Ramp(r)) => {
            r.stops.reverse();
            r.stops.iter_mut().for_each(|s| s.at = 1.0 - s.at);
        }
        _ => {}
    }
    match (&mut l.place, what) {
        (Place::Fill { evenodd }, "evenodd") => *evenodd = v > 0.5,
        (Place::Stroke(q), "width") => q.width = number.unwrap_or(q.width).clamp(0.0, 1e5),
        (Place::Stroke(q), "side") => q.side = chosen(&SIDES, v),
        (Place::Stroke(q), "cap") => q.cap = chosen(&CAPS, v),
        (Place::Stroke(q), "join") => q.join = chosen(&JOINS, v),
        (Place::Stroke(q), "miter") => q.miter = v as f64,
        (Place::Stroke(q), "offset") => q.dash_offset = number.unwrap_or(q.dash_offset),
        (Place::Stroke(q), "fixed") => q.fixed = v > 0.5,
        (Place::Stroke(q), "dash") => {
            let list: Result<Vec<f64>, _> = text
                .split([' ', ',', ';'])
                .filter(|t| !t.is_empty())
                .map(str::parse)
                .collect();
            if let Ok(list) = list
                && list.iter().all(|d| d.is_finite() && (0.0..1e6).contains(d))
                && list.len() <= 32
            {
                // Only zeros would be no line at all.
                q.dash = if list.iter().sum::<f64>() > 0.0 {
                    list
                } else {
                    Vec::new()
                };
            }
        }
        (Place::Stroke(q), _) => crate::looks::set_pen(q, what, v),
        _ => {}
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rect(x: f64, y: f64, w: f64, h: f64) -> Object {
        let mut o = Object::new(Kind::Shape(Figure::Rect {
            w,
            h,
            corners: Default::default(),
        }));
        (o.xform[4], o.xform[5]) = (x, y);
        o
    }

    #[test]
    fn frames_follow_one_object_and_enclose_several() {
        let mut a = Art::default();
        let mut o = rect(0.0, 0.0, 40.0, 10.0);
        o.xform = Affine::rotate(std::f64::consts::FRAC_PI_2).as_coeffs();
        let one = a.add(o, None);
        let two = a.add(rect(100.0, 50.0, 10.0, 10.0), None);
        let q = frame_of(&a, &[one]).unwrap();
        assert!((dist(q[0], q[1]) - 40.0).abs() < 1e-9 && (q[1].1 - 40.0).abs() < 1e-9);
        let all = frame_of(&a, &[one, two]).unwrap();
        assert!((all[0].0 + 10.0).abs() < 1e-9 && (all[2].0 - 110.0).abs() < 1e-9);
        // Doubling the frame doubles the figure of the turned object along its own side.
        let big = drag_frame(&q, 5, q[1], (q[1].0, 80.0), None, false, false);
        change(&mut a, &[one], between(&q, &big).unwrap(), false);
        let Kind::Shape(Figure::Rect { w, h, .. }) = a.get(one).unwrap().kind else {
            panic!()
        };
        assert!((w - 80.0).abs() < 1e-6 && (h - 10.0).abs() < 1e-6, "{w} {h}");
        // A line has no height, but its frame can still be scaled.
        let l = a.add(Object::new(Kind::Shape(Figure::Line { x: 50.0, y: 0.0 })), None);
        let q = thick(frame_of(&a, &[l]).unwrap(), 0.01);
        assert!(between(&q, &q).is_some());
    }

    #[test]
    fn an_area_takes_what_it_touches() {
        let m = Mat3::IDENTITY;
        let o = rect(10.0, 10.0, 100.0, 100.0);
        assert!(!in_area(&o, &m, &Rect::new(50.0, 50.0, 60.0, 60.0)), "no fill: hollow");
        let mut f = o.clone();
        f.looks.push(Look::fill(Paint::Flat([0.0; 4])));
        assert!(in_area(&f, &m, &Rect::new(50.0, 50.0, 60.0, 60.0)));
        assert!(in_area(&o, &m, &Rect::new(0.0, 20.0, 20.0, 30.0)));
        assert!(!in_area(&f, &m, &Rect::new(0.0, 0.0, 5.0, 200.0)));
    }

    #[test]
    fn looks_are_set_by_name() {
        let mut o = rect(0.0, 0.0, 20.0, 10.0);
        let set = |o: &mut Object, id: &str, v: f32, t: &str| {
            set_object(o, id, v, t, t.parse().ok(), p::from_hex(t), &[], None);
        };
        set(&mut o, "add-stroke", 0.0, "");
        set(&mut o, "k0:width", 0.0, "2.5");
        set(&mut o, "k0:dash", 0.0, "6, 3");
        assert_eq!(
            o.looks[0].pen().map(|p| (p.width, p.dash.clone())),
            Some((2.5, vec![6.0, 3.0]))
        );
        set(&mut o, "k0:dash", 0.0, "0 0");
        assert!(o.looks[0].pen().unwrap().dash.is_empty());
        set(&mut o, "k0:paint", 1.0, "");
        set(&mut o, "k0:stop", 0.0, "");
        let Paint::Ramp(r) = &o.looks[0].paint else { panic!() };
        assert_eq!(r.stops.len(), 3);
        set(&mut o, "k0:s0:at", 90.0, "");
        let Paint::Ramp(r) = &o.looks[0].paint else { panic!() };
        assert_eq!(r.stops[0].at, 0.5, "cannot pass the next stop");
        set(&mut o, "k0:paint", 0.0, "");
        assert!(matches!(o.looks[0].paint, Paint::Flat(_)));
        set(&mut o, "k0:remove", 0.0, "");
        assert!(o.looks.is_empty());
    }
}
