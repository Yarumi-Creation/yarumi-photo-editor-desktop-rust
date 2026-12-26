//! The Vector Studio's work inside objects: points and handles, corners, gradients, cutting, and building shapes.

use crate::art::Board;
use crate::state::{App, Doc};
use crate::tools::{Drag, dist};
use std::sync::Arc;
use yarumi_document::LayerId;
use yarumi_document::art::{
    Anchor, Art, Combine, Contour, Figure, Joint, Kind, Look, Object, ObjectId, Paint, Ramp, RampKind, Stop,
};
use yarumi_vector::combine::{Cell, cells};
use yarumi_vector::geometry::{self, affine};
use yarumi_vector::kurbo::{Affine, BezPath, PathEl, Point, Shape as _, Vec2};
use yarumi_vector::{nodes, pathfinder};

type P = (f64, f64);
/// An object, one of its parts, and a point of that.
pub type NodeId = (ObjectId, usize, usize);

/// The regions of the chosen objects, for the shape builder.
pub struct Regions {
    of: (Arc<Art>, Vec<ObjectId>),
    cells: Vec<Cell>,
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Ends {
    Start,
    End,
    Side,
    Stop(usize),
    /// A gradient that is being drawn.
    New,
}
#[derive(Clone, Copy, Debug, PartialEq)]
enum What {
    Node(NodeId),
    /// The handle after a point, or the one before it.
    Handle(NodeId, bool),
    /// A place on a line, by its first point.
    Line(NodeId, f64),
    Corner(ObjectId, usize),
    Ramp(ObjectId, usize, Ends),
}
/// An object, which of its looks, and where the handles of that gradient are.
type RampPoints = (ObjectId, usize, Vec<(Ends, P)>);
pub struct NodeGrip {
    layer: LayerId,
    was: Arc<Art>,
    from: P,
    what: What,
    moved: bool,
}

/// From an object's own coordinates to the canvas and back.
pub struct Way<'a> {
    b: &'a Board,
    m: Affine,
    back: Affine,
}
impl<'a> Way<'a> {
    pub fn new(b: &'a Board, id: ObjectId) -> Option<Self> {
        let m = geometry::placed(&b.art, id);
        (m.determinant().abs() > 1e-12).then(|| Self {
            b,
            m,
            back: m.inverse(),
        })
    }
    pub fn out(&self, p: [f64; 2]) -> P {
        let q = self.m * Point::new(p[0], p[1]);
        self.b.to_canvas((q.x, q.y))
    }
    pub fn own(&self, p: P) -> Point {
        self.back * Point::from(self.b.to_art(p))
    }
}

/// Where the round handle of a rectangle's corner is, and the direction into the rectangle.
fn corner_at(f: &Figure, i: usize, least: f64) -> Option<([f64; 2], [f64; 2])> {
    let Figure::Rect { w, h, corners } = f else { return None };
    let (x, y) = [(0.0, 0.0), (*w, 0.0), (*w, *h), (0.0, *h)][i];
    let d = [if x == 0.0 { 1.0 } else { -1.0 }, if y == 0.0 { 1.0 } else { -1.0 }];
    let most = w.min(*h) / 2.0;
    let r = corners[i].size.max(least).min(most);
    Some(([x + d[0] * r, y + d[1] * r], d))
}
/// The gradient that is shown on the canvas: the topmost one of an object.
fn ramp_of(o: &Object) -> Option<(usize, &Ramp)> {
    o.looks.iter().enumerate().rev().find_map(|(i, l)| match &l.paint {
        Paint::Ramp(r) if l.on => Some((i, r)),
        _ => None,
    })
}

impl App {
    /// Chosen paths with their parts.
    fn edited<'a>(&self, b: &'a Board) -> Vec<(ObjectId, &'a [Contour])> {
        let ids = self.chosen();
        ids.iter()
            .filter_map(|id| match &b.art.get(*id)?.kind {
                Kind::Shape(Figure::Path(c)) => Some((*id, &c[..])),
                _ => None,
            })
            .collect()
    }
    fn chosen_nodes(&self) -> Vec<NodeId> {
        self.d().map_or(Vec::new(), |d| d.nodes.clone())
    }
    fn choose_nodes(&mut self, v: Vec<NodeId>) {
        if let Some(d) = self.dm() {
            d.nodes = v;
        }
        self.dirty.panels = true;
        self.dirty.overlay = true;
    }

    /// What of the chosen objects lies at a place, the smallest things first.
    fn node_at(&self, at: P) -> Option<What> {
        let b = self.board_here()?;
        let near = self.reach(7.0);
        let seen = self.shown_handles(&b);
        for (n, after, q) in &seen {
            if dist(*q, at) < near {
                return Some(What::Handle(*n, *after));
            }
        }
        for id in self.chosen() {
            let (Some(o), Some(w)) = (b.art.get(id), Way::new(&b, id)) else {
                continue;
            };
            if let Kind::Shape(f) = &o.kind {
                for i in 0..4 {
                    if corner_at(f, i, self.corner_least(&w)).is_some_and(|c| dist(w.out(c.0), at) < near) {
                        return Some(What::Corner(id, i));
                    }
                }
            }
        }
        let mut best: Option<(f64, What)> = None;
        for (id, parts) in self.edited(&b) {
            let Some(w) = Way::new(&b, id) else { continue };
            for (i, c) in parts.iter().enumerate() {
                for (j, n) in c.nodes.iter().enumerate() {
                    let d = dist(w.out(n.at), at);
                    if d < near && best.as_ref().is_none_or(|b| d < b.0) {
                        best = Some((d, What::Node((id, i, j))));
                    }
                }
            }
        }
        if let Some((_, n)) = best {
            return Some(n);
        }
        for (id, parts) in self.edited(&b) {
            let Some(w) = Way::new(&b, id) else { continue };
            let q = w.own(at);
            if let Some(n) = nodes::nearest(parts, [q.x, q.y])
                && dist(w.out(n.at), at) < near
            {
                return Some(What::Line((id, n.part, n.segment), n.t));
            }
        }
        None
    }
    /// How far a corner's handle stays away from a sharp corner, in the object's units.
    fn corner_least(&self, w: &Way) -> f64 {
        let (a, b) = (w.own((0.0, 0.0)), w.own((self.reach(16.0), 0.0)));
        (a - b).hypot()
    }
    /// Handles are shown at chosen points and on the lines next to them.
    fn shown_handles(&self, b: &Board) -> Vec<(NodeId, bool, P)> {
        let sel = self.chosen_nodes();
        let mut out = Vec::new();
        for (id, parts) in self.edited(b) {
            let Some(w) = Way::new(b, id) else { continue };
            for (i, c) in parts.iter().enumerate() {
                let n = c.nodes.len();
                let is = |j: usize| sel.contains(&(id, i, j));
                for (j, a) in c.nodes.iter().enumerate() {
                    let before = is(j) || (c.closed || j > 0) && is((j + n - 1) % n);
                    let after = is(j) || (c.closed || j + 1 < n) && is((j + 1) % n);
                    if before && a.before != a.at {
                        out.push(((id, i, j), false, w.out(a.before)));
                    }
                    if after && a.after != a.at {
                        out.push(((id, i, j), true, w.out(a.after)));
                    }
                }
            }
        }
        out
    }

    fn grip_node(&mut self, what: What, at: P) {
        if let Some(b) = self.board_open() {
            self.tool.drag = Drag::Nodes(Box::new(NodeGrip {
                layer: b.layer,
                was: b.art,
                from: at,
                what,
                moved: false,
            }));
        }
    }
    pub fn node_down(&mut self, at: P, shift: bool, ctrl: bool) {
        let found = self.node_at(at);
        match found {
            Some(What::Node(n)) => {
                let mut v = self.chosen_nodes();
                match v.iter().position(|x| *x == n) {
                    Some(i) if shift => {
                        v.remove(i);
                        return self.choose_nodes(v);
                    }
                    Some(_) => {}
                    None if shift => v.push(n),
                    None => v = vec![n],
                }
                self.choose_nodes(v);
                self.grip_node(What::Node(n), at);
            }
            Some(What::Line(n, t)) => {
                if ctrl {
                    return self.add_node(n, t);
                }
                let count = self.board_here().and_then(|b| {
                    self.edited(&b)
                        .iter()
                        .find(|p| p.0 == n.0)
                        .map(|p| p.1[n.1].nodes.len())
                });
                let next = (n.0, n.1, (n.2 + 1) % count.unwrap_or(1).max(1));
                let mut v = if shift { self.chosen_nodes() } else { Vec::new() };
                v.extend([n, next].iter().filter(|x| !v.contains(x)).copied().collect::<Vec<_>>());
                self.choose_nodes(v);
                self.grip_node(What::Line(n, t), at);
            }
            Some(w) => self.grip_node(w, at),
            None => {
                match self.pick_object(at, true) {
                    Some(id) if !self.chosen().contains(&id) => {
                        let mut ids = if shift { self.chosen() } else { Vec::new() };
                        ids.push(id);
                        self.choose_objects(ids);
                    }
                    _ => self.tool.drag = Drag::Area { from: at, to: at },
                }
                if !shift {
                    self.choose_nodes(Vec::new());
                }
            }
        }
    }
    fn add_node(&mut self, n: NodeId, t: f64) {
        self.edit_paths("Add a point", |v, id, _| {
            if id == n.0
                && let Some(c) = v.get_mut(n.1)
            {
                let j = nodes::insert(c, n.2, t);
                return vec![(n.1, j)];
            }
            Vec::new()
        });
    }
    /// Change the chosen paths in one step. `f` gets a path, its object and the points chosen in it, and returns
    /// the points to be chosen then.
    fn edit_paths(
        &mut self,
        name: &str,
        mut f: impl FnMut(&mut Vec<Contour>, ObjectId, &[nodes::Spot]) -> Vec<nodes::Spot>,
    ) {
        let Some(b) = self.board_open() else { return };
        let ids: Vec<ObjectId> = self.edited(&b).iter().map(|p| p.0).collect();
        if ids.is_empty() {
            return self.say("Choose a path first. Other shapes become paths with Object → Convert to paths");
        }
        let sel = self.chosen_nodes();
        let mut art = (*b.art).clone();
        let mut next = Vec::new();
        for id in ids {
            let own: Vec<nodes::Spot> = sel.iter().filter(|n| n.0 == id).map(|n| (n.1, n.2)).collect();
            let Some(Kind::Shape(Figure::Path(c))) = art.get_mut(id).map(|o| &mut o.kind) else {
                continue;
            };
            next.extend(f(c, id, &own).into_iter().map(|s| (id, s.0, s.1)));
            if c.is_empty() {
                art.remove(id);
            }
        }
        if art == *b.art {
            return self.say("Nothing to change here");
        }
        self.put_art(b.layer, art, name, true);
        self.choose_nodes(next);
        if let Some(d) = self.dm() {
            d.check_selection();
        }
    }

    pub fn node_drag(&mut self, at: P, shift: bool, alt: bool) {
        let near = self.reach(3.0);
        let sel = self.chosen_nodes();
        let least = self.reach(16.0);
        let kind = [RampKind::Linear, RampKind::Radial, RampKind::Conic][(self.tool.opt("ramp-kind") as usize).min(2)];
        let ends = [self.fg, self.bg].map(|c| {
            let c = self.to_doc(c);
            [c[0], c[1], c[2], 1.0]
        });
        let Drag::Nodes(g) = &mut self.tool.drag else { return };
        if !g.moved && dist(at, g.from) < near {
            return;
        }
        g.moved = true;
        let (layer, was, from, what) = (g.layer, g.was.clone(), g.from, g.what);
        let Some(mut b) = self.board_here().filter(|b| b.layer == layer) else {
            return;
        };
        // The way in does not change while dragging, even if a gradient's object is new.
        b.art = was.clone();
        let mut art = (*was).clone();
        let mut to = at;
        if shift && !matches!(what, What::Ramp(..)) {
            let d = (at.0 - from.0, at.1 - from.1);
            to = if d.0.abs() > d.1.abs() {
                (at.0, from.1)
            } else {
                (from.0, at.1)
            };
        }
        if let What::Node(n) = what
            && !shift
            && let Some(w) = Way::new(&b, n.0)
            && let Some(Kind::Shape(Figure::Path(c))) = b.art.get(n.0).map(|o| &o.kind)
            && let Some(q) = c.get(n.1).and_then(|c| c.nodes.get(n.2)).map(|a| w.out(a.at))
        {
            let q = (q.0 + at.0 - from.0, q.1 + at.1 - from.1);
            let skip: Vec<ObjectId> = sel.iter().map(|n| n.0).collect();
            let s = self.snap_point(q, &skip);
            to = (at.0 + s.0 - q.0, at.1 + s.1 - q.1);
        }
        let path = |art: &mut Art, id: ObjectId, f: &mut dyn FnMut(&mut Vec<Contour>)| {
            if let Some(Kind::Shape(Figure::Path(c))) = art.get_mut(id).map(|o| &mut o.kind) {
                f(c);
            }
        };
        match what {
            What::Node(_) => {
                let mut ids: Vec<ObjectId> = sel.iter().map(|n| n.0).collect();
                ids.dedup();
                for id in ids {
                    let Some(w) = Way::new(&b, id) else { continue };
                    let d = w.own(to) - w.own(from);
                    path(&mut art, id, &mut |c| {
                        for n in sel.iter().filter(|n| n.0 == id) {
                            if let Some(a) = c.get_mut(n.1).and_then(|c| c.nodes.get_mut(n.2)) {
                                *a = a.map(|p| [p[0] + d.x, p[1] + d.y]);
                            }
                        }
                    });
                }
            }
            What::Handle(n, after) => {
                let Some(w) = Way::new(&b, n.0) else { return };
                let q = w.own(to);
                path(&mut art, n.0, &mut |c| {
                    if let Some(a) = c.get_mut(n.1).and_then(|c| c.nodes.get_mut(n.2)) {
                        nodes::move_handle(a, after, [q.x, q.y], alt);
                    }
                });
            }
            What::Line(n, t) => {
                let Some(w) = Way::new(&b, n.0) else { return };
                let d = w.own(to) - w.own(from);
                path(&mut art, n.0, &mut |c| {
                    if let Some(c) = c.get_mut(n.1) {
                        nodes::bend(c, n.2, t, [d.x, d.y]);
                    }
                });
            }
            What::Corner(id, i) => {
                let Some(w) = Way::new(&b, id) else { return };
                let gap = (w.own((0.0, 0.0)) - w.own((least, 0.0))).hypot();
                let q = w.own(at) - w.own(from);
                if let Some(Kind::Shape(f)) = art.get_mut(id).map(|o| &mut o.kind)
                    && let Some((_, d)) = corner_at(f, i, 0.0)
                    && let Figure::Rect { w, h, corners } = f
                {
                    let most = w.min(*h) / 2.0;
                    let start = if corners[i].size > 0.0 {
                        corners[i].size
                    } else {
                        gap.min(most)
                    };
                    let r = (start + (q.x * d[0] + q.y * d[1]) / 2.0).clamp(0.0, most);
                    // Close to the corner means none at all.
                    let r = if r < gap * 0.3 { 0.0 } else { r };
                    if alt {
                        corners[i].size = r;
                    } else {
                        corners.iter_mut().for_each(|c| c.size = r);
                    }
                }
            }
            What::Ramp(id, look, end) => {
                let Some(w) = Way::new(&b, id) else { return };
                let mut q = w.own(at);
                if shift && matches!(end, Ends::New | Ends::End) {
                    let start = match (end, art.get(id).and_then(|o| ramp_of(o))) {
                        (Ends::End, Some((_, r))) => affine(&r.xform) * Point::ZERO,
                        _ => w.own(from),
                    };
                    let d = q - start;
                    let step = std::f64::consts::FRAC_PI_4;
                    q = start + Vec2::from_angle((d.atan2() / step).round() * step) * d.hypot();
                }
                let Some(o) = art.get_mut(id) else { return };
                if end == Ends::New {
                    let a = w.own(from);
                    let stops = vec![
                        Stop {
                            at: 0.0,
                            color: ends[0],
                        },
                        Stop {
                            at: 1.0,
                            color: ends[1],
                        },
                    ];
                    let mut r = Ramp::between([a.x, a.y], [q.x, q.y], stops);
                    r.kind = kind;
                    match o.looks.get_mut(look) {
                        Some(l) => {
                            if let Paint::Ramp(was) = &l.paint {
                                (r.stops, r.spread) = (was.stops.clone(), was.spread);
                            }
                            (l.paint, l.swatch) = (Paint::Ramp(r), None);
                        }
                        None => o.looks.push(Look::fill(Paint::Ramp(r))),
                    }
                } else if let Some(Paint::Ramp(r)) = o.looks.get_mut(look).map(|l| &mut l.paint) {
                    pull(r, end, q);
                }
            }
        }
        self.put_art(layer, art, "", false);
    }
    pub fn node_drop(&mut self, g: &NodeGrip) {
        let name = match g.what {
            What::Node(_) => "Move points",
            What::Handle(..) => "Move a handle",
            What::Line(..) => "Bend a line",
            What::Corner(..) => "Round corners",
            What::Ramp(..) => "Change gradient",
        };
        if g.moved {
            self.finish_art(g.layer, name);
        }
    }
    pub fn node_double(&mut self, at: P) {
        self.tool.drag = Drag::None;
        if let Some(d) = self.dm() {
            d.ed.cancel_live();
        }
        match self.node_at(at) {
            Some(What::Line(n, t)) => self.add_node(n, t),
            Some(What::Node(n)) => {
                let smooth = self.board_here().is_some_and(|b| {
                    let v = self.edited(&b);
                    let c = v.iter().find(|p| p.0 == n.0).map(|p| &p.1[n.1].nodes[n.2]);
                    c.is_some_and(|a| a.joint != Joint::Corner || a.before != a.at || a.after != a.at)
                });
                self.choose_nodes(vec![n]);
                self.path_command(if smooth { "node-sharp" } else { "node-auto" });
            }
            Some(_) => {}
            // Double-clicking a rectangle or a letter opens its points.
            None => {
                let other = self.board_here().is_some_and(|b| {
                    self.chosen().iter().any(|i| {
                        b.art.get(*i).is_some_and(|o| {
                            o.combine.is_some()
                                || matches!(o.kind, Kind::Shape(_) | Kind::Text(_))
                                    && !matches!(o.kind, Kind::Shape(Figure::Path(_)))
                        })
                    })
                });
                if other {
                    self.vector_command("vec-path");
                }
            }
        }
    }
    pub fn choose_nodes_in(&mut self, a: P, c: P, add: bool) {
        let Some(b) = self.board_here() else { return };
        let (x, y) = ((a.0.min(c.0), a.0.max(c.0)), (a.1.min(c.1), a.1.max(c.1)));
        let mut v = if add { self.chosen_nodes() } else { Vec::new() };
        for (id, parts) in self.edited(&b) {
            let Some(w) = Way::new(&b, id) else { continue };
            for (i, c) in parts.iter().enumerate() {
                for (j, n) in c.nodes.iter().enumerate() {
                    let q = w.out(n.at);
                    let n = (id, i, j);
                    if q.0 >= x.0 && q.0 <= x.1 && q.1 >= y.0 && q.1 <= y.1 && !v.contains(&n) {
                        v.push(n);
                    }
                }
            }
        }
        self.choose_nodes(v);
    }
    /// Whether the Delete key and the arrows mean points now.
    pub fn at_nodes(&self) -> bool {
        self.in_vector() && self.tool.id == "node" && self.d().is_some_and(|d| !d.nodes.is_empty())
    }
    pub fn nudge_nodes(&mut self, dx: i32, dy: i32) {
        let Some(b) = self.board_open() else { return };
        let mut art = (*b.art).clone();
        for n in self.chosen_nodes() {
            let Some(w) = Way::new(&b, n.0) else { continue };
            let d = w.own((dx as f64, dy as f64)) - w.own((0.0, 0.0));
            if let Some(Kind::Shape(Figure::Path(c))) = art.get_mut(n.0).map(|o| &mut o.kind)
                && let Some(a) = c.get_mut(n.1).and_then(|c| c.nodes.get_mut(n.2))
            {
                *a = a.map(|p| [p[0] + d.x, p[1] + d.y]);
            }
        }
        self.put_art(b.layer, art, "Move points", true);
    }

    // ---- Commands ---------------------------------------------------------------------------------------------

    pub fn path_command(&mut self, id: &str) {
        let joint = |j: Option<Joint>| {
            move |v: &mut Vec<Contour>, _: ObjectId, sel: &[nodes::Spot]| {
                let all: Vec<nodes::Spot> = if sel.is_empty() { every(v) } else { sel.to_vec() };
                // Automatic handles look only at the points around, so the order does not matter.
                for (p, i) in all {
                    if let Some(c) = v.get_mut(p) {
                        nodes::set_joint(c, i, j);
                    }
                }
                sel.to_vec()
            }
        };
        let scale = self.board_here().map_or(1.0, |b| b.zoom());
        match id {
            "node-corner" => self.edit_paths("Corner points", joint(Some(Joint::Corner))),
            "node-smooth" => self.edit_paths("Smooth points", joint(Some(Joint::Smooth))),
            "node-mirror" => self.edit_paths("Mirrored points", joint(Some(Joint::Mirrored))),
            "node-auto" => self.edit_paths("Automatic points", joint(None)),
            "node-sharp" => self.edit_paths("Remove handles", |v, _, sel| {
                let all = if sel.is_empty() { every(v) } else { sel.to_vec() };
                for (p, i) in all {
                    if let Some(a) = v.get_mut(p).and_then(|c| c.nodes.get_mut(i)) {
                        *a = Anchor::corner(a.at[0], a.at[1]);
                    }
                }
                sel.to_vec()
            }),
            "node-delete" => self.edit_paths("Delete points", |v, _, sel| {
                nodes::remove(v, sel);
                Vec::new()
            }),
            "node-add" => self.edit_paths("Add points", |v, _, sel| {
                let mut out = Vec::new();
                for (p, c) in v.iter_mut().enumerate() {
                    let n = c.nodes.len();
                    let is = |i: usize| sel.contains(&(p, i));
                    let at: Vec<usize> = (0..nodes::segments(c))
                        .filter(|i| sel.is_empty() || is(*i) && is((i + 1) % n))
                        .collect();
                    for i in at.iter().rev() {
                        nodes::insert(c, *i, 0.5);
                    }
                    out.extend(at.iter().enumerate().map(|(k, i)| (p, i + k + 1)));
                }
                out
            }),
            "node-cut" => self.edit_paths("Cut path", |v, _, sel| {
                nodes::cut(v, sel);
                Vec::new()
            }),
            "node-join" => self.join_ends(),
            "node-close" => self.edit_paths("Close or open path", |v, _, sel| {
                for (i, c) in v.iter_mut().enumerate() {
                    if (sel.is_empty() || sel.iter().any(|s| s.0 == i)) && c.nodes.len() > 2 {
                        c.closed = !c.closed;
                    }
                }
                sel.to_vec()
            }),
            "node-reverse" => self.edit_paths("Reverse path", |v, _, sel| {
                for (i, c) in v.iter_mut().enumerate() {
                    if sel.is_empty() || sel.iter().any(|s| s.0 == i) {
                        nodes::reverse(c);
                    }
                }
                Vec::new()
            }),
            "node-simplify" => {
                // Half a pixel of the page cannot be seen at normal size.
                let mut n = (0, 0);
                let count = |v: &[Contour]| v.iter().map(|c| c.nodes.len()).sum::<usize>();
                self.edit_paths("Simplify path", |v, _, _| {
                    n.0 += count(v);
                    *v = nodes::simplify(v, 0.5 / scale);
                    n.1 += count(v);
                    Vec::new()
                });
                if n.1 < n.0 {
                    self.say(&format!("{} points instead of {}", n.1, n.0));
                }
            }
            "vec-unite" => self.change_objects("Unite", |a, i| pathfinder::unite(a, i, Combine::Unite)),
            "vec-subtract" => self.change_objects("Subtract", |a, i| pathfinder::unite(a, i, Combine::Subtract)),
            "vec-intersect" => self.change_objects("Intersect", |a, i| pathfinder::unite(a, i, Combine::Intersect)),
            "vec-exclude" => self.change_objects("Exclude", |a, i| pathfinder::unite(a, i, Combine::Exclude)),
            "vec-live" => self.change_objects("Combine", |a, i| pathfinder::live(a, i, Combine::Unite)),
            "vec-divide" => self.change_objects("Divide", pathfinder::divide),
            "vec-trim" => self.change_objects("Trim", |a, i| pathfinder::trim(a, i, false)),
            "vec-merge" => self.change_objects("Merge", |a, i| pathfinder::trim(a, i, true)),
            "vec-crop" => self.change_objects("Crop objects", pathfinder::crop),
            "vec-compound" => self.change_objects("Join as one path", pathfinder::compound),
            "vec-release" => self.change_objects("Take path apart", pathfinder::release),
            "vec-same-fill" | "vec-same-stroke" | "vec-same-look" | "vec-same-kind" => self.choose_same(id),
            _ if self.look_command(id) => {}
            _ => tracing::error!("command {id} is not connected"),
        }
    }
    /// Ends of two chosen points, or the two ends of the only open part.
    fn join_ends(&mut self) {
        let ids: Vec<ObjectId> = self
            .board_here()
            .map_or(Vec::new(), |b| self.edited(&b).iter().map(|p| p.0).collect());
        if ids.len() > 1 {
            // Ends of different objects: they become one path first.
            let sel = self.chosen_nodes();
            let Some(b) = self.board_open() else { return };
            let (&[x, y], true) = (&sel[..], sel.len() == 2) else {
                return self.say("Choose the two ends to be joined");
            };
            let (Some(o), Some(p), Some(w), Some(v)) =
                (b.art.get(x.0), b.art.get(y.0), Way::new(&b, x.0), Way::new(&b, y.0))
            else {
                return;
            };
            let (Kind::Shape(Figure::Path(c)), Kind::Shape(Figure::Path(e))) = (&o.kind, &p.kind) else {
                return;
            };
            let t = w.back * v.m;
            let mut all = c.clone();
            all.extend(e.iter().map(|c| {
                Contour {
                    nodes: c
                        .nodes
                        .iter()
                        .map(|n| {
                            n.map(|q| {
                                let q = t * Point::new(q[0], q[1]);
                                [q.x, q.y]
                            })
                        })
                        .collect(),
                    closed: c.closed,
                }
            }));
            if !nodes::join(&mut all, (x.1, x.2), (c.len() + y.1, y.2), 0.5 / b.zoom()) {
                return self.say("Only the ends of open paths can be joined");
            }
            let mut art = (*b.art).clone();
            if let Some(o) = art.get_mut(x.0) {
                o.kind = Kind::Shape(Figure::Path(all));
            }
            art.remove(y.0);
            self.put_art(b.layer, art, "Join paths", true);
            self.choose_nodes(Vec::new());
            return self.choose_objects(vec![x.0]);
        }
        let near = 0.5 / self.board_here().map_or(1.0, |b| b.zoom());
        let mut done = false;
        self.edit_paths("Join paths", |v, _, sel| {
            let ends = match sel {
                [a, b] => Some((*a, *b)),
                _ => {
                    let open: Vec<usize> = (0..v.len()).filter(|i| !v[*i].closed).collect();
                    let last = |i: usize| (i, v[i].nodes.len() - 1);
                    match open[..] {
                        [i] => Some(((i, 0), last(i))),
                        _ => None,
                    }
                }
            };
            done = ends.is_some_and(|(a, b)| nodes::join(v, a, b, near));
            Vec::new()
        });
        if !done {
            self.say("Choose two ends of open paths");
        }
    }
    fn choose_same(&mut self, id: &str) {
        let Some(b) = self.board_here() else { return };
        let Some(o) = self.chosen().last().and_then(|i| b.art.get(*i)).cloned() else {
            return;
        };
        let paint = |o: &Object, stroke: bool| -> Vec<Paint> {
            let is = |l: &&Look| l.on && l.pen().is_some() == stroke;
            o.looks.iter().filter(is).map(|l| l.paint.clone()).collect()
        };
        let same = |x: &Object| match id {
            "vec-same-fill" => paint(x, false) == paint(&o, false),
            "vec-same-stroke" => {
                paint(x, true) == paint(&o, true)
                    && x.looks.iter().filter_map(|l| l.pen()).map(|p| p.width).eq(o
                        .looks
                        .iter()
                        .filter_map(|l| l.pen())
                        .map(|p| p.width))
            }
            "vec-same-look" => x.looks == o.looks && x.opacity == o.opacity && x.blend == o.blend,
            _ => x.label() == o.label(),
        };
        let v: Vec<ObjectId> = b
            .art
            .walk()
            .into_iter()
            .filter(|(_, x)| x.visible && !x.locked && x.label() != "Group" && same(x))
            .map(|(_, x)| x.id)
            .collect();
        self.say(&format!("Objects chosen: {}", v.len()));
        self.choose_objects(v);
    }

    // ---- Gradients on the canvas ------------------------------------------------------------------------------

    fn ramp_points(&self, b: &Board) -> Option<RampPoints> {
        let id = *self.chosen().last()?;
        let (look, r) = ramp_of(b.art.get(id)?)?;
        let w = Way::new(b, id)?;
        let at = |x: f64, y: f64| {
            let q = affine(&r.xform) * Point::new(x, y);
            w.out([q.x, q.y])
        };
        let mut v = vec![(Ends::End, at(1.0, 0.0)), (Ends::Start, at(0.0, 0.0))];
        if r.kind == RampKind::Radial {
            v.push((Ends::Side, at(0.0, 1.0)));
        }
        if r.kind != RampKind::Conic {
            for (i, s) in r.stops.iter().enumerate() {
                // Those at the ends lie under the ends.
                if s.at > 0.005 && s.at < 0.995 {
                    v.push((Ends::Stop(i), at(s.at as f64, 0.0)));
                }
            }
        }
        Some((id, look, v))
    }
    pub fn ramp_down(&mut self, at: P) {
        let Some(b) = self.board_here() else { return };
        let near = self.reach(8.0);
        if let Some((id, look, v)) = self.ramp_points(&b)
            && let Some((end, _)) = v.iter().rev().find(|(_, q)| dist(*q, at) < near)
        {
            return self.grip_node(What::Ramp(id, look, *end), at);
        }
        let id = match (self.chosen().last().copied(), self.pick_object(at, true)) {
            (Some(i), Some(j)) if i == j => i,
            // From outside one can still draw across what is chosen.
            (Some(i), None) => i,
            (_, Some(j)) => {
                self.choose_objects(vec![j]);
                j
            }
            _ => return self.say("Click an object first"),
        };
        let Some(o) = b.art.get(id).filter(|o| !matches!(o.kind, Kind::Picture(_))) else {
            return;
        };
        let look = ramp_of(o)
            .map(|r| r.0)
            .or(o.looks.iter().rposition(|l| l.on && l.pen().is_none()))
            .unwrap_or(o.looks.len());
        self.grip_node(What::Ramp(id, look, Ends::New), at);
    }
    /// A double click on the line of a gradient adds a colour there.
    pub fn ramp_double(&mut self, at: P) {
        self.tool.drag = Drag::None;
        let Some(b) = self.board_here() else { return };
        let Some((id, look, v)) = self.ramp_points(&b) else {
            return;
        };
        let (e, s) = (v[0].1, v[1].1);
        let d = (e.0 - s.0, e.1 - s.1);
        let t = ((at.0 - s.0) * d.0 + (at.1 - s.1) * d.1) / (d.0 * d.0 + d.1 * d.1).max(1e-9);
        let off = dist((s.0 + d.0 * t, s.1 + d.1 * t), at);
        if !(0.01..0.99).contains(&t) || off > self.reach(8.0) || self.board_open().is_none() {
            return;
        }
        let mut art = (*b.art).clone();
        if let Some(Paint::Ramp(r)) = art.get_mut(id).and_then(|o| o.looks.get_mut(look)).map(|l| {
            l.swatch = None;
            &mut l.paint
        }) {
            let stop = Stop {
                at: t as f32,
                color: r.color(t),
            };
            let i = r.stops.partition_point(|s| s.at <= stop.at);
            r.stops.insert(i, stop);
        }
        self.put_art(b.layer, art, "Add a colour", true);
    }

    // ---- Drawing, cutting, building ---------------------------------------------------------------------------

    pub fn draw_free(&mut self, v: &[P]) {
        let ends = v.first().zip(v.last());
        let far = v.iter().map(|q| dist(*q, v[0])).fold(0.0, f64::max);
        let closed = ends.is_some_and(|(a, b)| dist(*a, *b) < self.reach(8.0)) && far > self.reach(24.0);
        let line: Vec<[f64; 2]> = v.iter().map(|q| [q.0, q.1]).collect();
        let tolerance = self.reach(self.tool.opt("free-smooth") as f64);
        if let Some(c) = nodes::trace(&line, tolerance, closed) {
            self.draw_contour(c);
        }
    }
    pub fn cut_with(&mut self, v: &[P], straight: bool) {
        let Some(b) = self.board_here() else { return };
        let line: Vec<[f64; 2]> = v
            .iter()
            .enumerate()
            .filter(|(i, _)| !straight || *i == 0 || *i + 1 == v.len())
            .map(|(_, q)| b.to_art(*q).into())
            .collect();
        if v.len() < 2 || dist(v[0], v[v.len() - 1]) < self.reach(3.0) {
            return;
        }
        self.change_objects("Cut objects", |a, ids| {
            let free = |a: &Art| -> Vec<ObjectId> {
                let l = a.objects.iter().filter(|o| o.visible && !o.locked);
                l.map(|o| o.id).collect()
            };
            let ids = if ids.is_empty() { free(a) } else { ids.to_vec() };
            pathfinder::knife(a, &ids, &line)
        });
    }
    pub fn snip(&mut self, at: P) {
        let Some(id) = self.pick_object(at, true) else {
            return self.say("Click the outline of an object to cut it there");
        };
        let near = self.reach(8.0);
        let Some(b) = self.board_open() else { return };
        let mut art = (*b.art).clone();
        let Some(w) = Way::new(&b, id) else { return };
        let Some(o) = art.get_mut(id) else { return };
        geometry::to_path(o);
        let Kind::Shape(Figure::Path(c)) = &mut o.kind else {
            return self.say("This object has no outline to cut");
        };
        let q = w.own(at);
        let Some(n) = nodes::nearest(c, [q.x, q.y]).filter(|n| dist(w.out(n.at), at) < near) else {
            return self.say("Click nearer to the outline");
        };
        // On a point it is cut there; beside it a new one is made.
        let count = c[n.part].nodes.len();
        let ends = [n.segment, (n.segment + 1) % count];
        let i = ends
            .into_iter()
            .find(|i| dist(w.out(c[n.part].nodes[*i].at), at) < near / 2.0)
            .unwrap_or_else(|| nodes::insert(&mut c[n.part], n.segment, n.t));
        if nodes::cut(c, &[(n.part, i)]) == 0 {
            return self.say("The path already ends here");
        }
        self.put_art(b.layer, art, "Cut path", true);
        self.choose_objects(vec![id]);
    }

    /// Work out the regions of the chosen objects unless they are known. False when there are none.
    pub fn find_regions(&mut self) -> bool {
        let Some(b) = self.board_here() else { return false };
        let ids = self.chosen();
        let known = &self.files.objects.regions;
        if known
            .as_ref()
            .is_some_and(|r| Arc::ptr_eq(&r.of.0, &b.art) && r.of.1 == ids)
        {
            return !ids.is_empty();
        }
        // shortcut: computed while the window waits, move it to a job if hundreds of objects are built from.
        let made = pathfinder::areas(&b.art, &ids).and_then(|v| cells(&v));
        self.files.objects.regions = Some(Regions {
            of: (b.art, ids),
            cells: made.unwrap_or_default(),
        });
        self.dirty.overlay = true;
        !self.chosen().is_empty()
    }
    pub fn build_down(&mut self, at: P, shift: bool) {
        let b = self.board_here();
        let inside = self.find_regions()
            && b.is_some_and(|b| !regions_at(self.files.objects.regions.as_ref(), &[b.to_art(at)]).is_empty());
        if inside && !shift {
            self.tool.drag = Drag::Path(vec![at]);
            return;
        }
        // Elsewhere a click chooses what to build from.
        match self.pick_object(at, false) {
            Some(id) => {
                let mut ids = self.chosen();
                match ids.iter().position(|i| *i == id) {
                    Some(i) => drop(ids.remove(i)),
                    None => ids.push(id),
                }
                self.choose_objects(ids);
                self.find_regions();
            }
            None => self.tool.drag = Drag::Area { from: at, to: at },
        }
    }
    pub fn build(&mut self, v: &[P], erase: bool) {
        let Some(b) = self.board_here() else { return };
        let line = close_points(v, self.reach(2.0));
        let line: Vec<P> = line.into_iter().map(|q| b.to_art(q)).collect();
        let Some(r) = &self.files.objects.regions else { return };
        let hit = regions_at(Some(r), &line);
        if hit.is_empty() {
            return;
        }
        let all = r.cells.clone();
        let name = if erase { "Remove areas" } else { "Build a shape" };
        self.change_objects(name, |a, ids| pathfinder::build(a, ids, &all, &hit, erase));
        self.find_regions();
    }

    // ---- Overlay ----------------------------------------------------------------------------------------------

    pub fn node_overlay(&self, d: &Doc, b: &Board, out: &mut String, faint: &mut String) {
        use std::fmt::Write;
        let at = |q: P| self.screen(d, q);
        let square = |out: &mut String, q: P, r: f64| {
            let _ = write!(out, "M{:.1} {:.1}h{2:.1}v{2:.1}h-{2:.1}Z ", q.0 - r, q.1 - r, r * 2.0);
        };
        let ring = |out: &mut String, q: P, r: f64| {
            let _ = write!(
                out,
                "M{:.1} {:.1}a{r} {r} 0 1 0 {:.1} 0a{r} {r} 0 1 0 -{:.1} 0Z ",
                q.0 - r,
                q.1,
                r * 2.0,
                r * 2.0
            );
        };
        match self.tool.id.as_str() {
            "width" => {
                for (_, _, _, a, e) in self.rims() {
                    let (a, e) = (at(a), at(e));
                    let _ = write!(faint, "M{:.1} {:.1}L{:.1} {:.1} ", a.0, a.1, e.0, e.1);
                    ring(out, a, 4.0);
                    ring(out, e, 4.0);
                }
            }
            "node" => {
                for id in self.chosen() {
                    let (Some(o), Some(w)) = (b.art.get(id), Way::new(b, id)) else {
                        continue;
                    };
                    if let Kind::Shape(f) = &o.kind {
                        let least = self.corner_least(&w);
                        for c in (0..4).filter_map(|i| corner_at(f, i, least)) {
                            ring(out, at(w.out(c.0)), 4.0);
                        }
                    }
                }
                let sel: std::collections::HashSet<NodeId> = d.nodes.iter().copied().collect();
                // More than this cannot be told apart; the outline is still shown.
                let mut left = 4000;
                for (id, parts) in self.edited(b) {
                    let Some(w) = Way::new(b, id) else { continue };
                    for (i, c) in parts.iter().enumerate() {
                        for (j, n) in c.nodes.iter().enumerate() {
                            if left == 0 {
                                break;
                            }
                            left -= 1;
                            let q = at(w.out(n.at));
                            if n.joint == Joint::Corner {
                                square(out, q, 3.5);
                            } else {
                                ring(out, q, 4.0);
                            }
                            if sel.contains(&(id, i, j)) {
                                // The overlay only has lines, so narrow ones fill the point.
                                (1..4).for_each(|k| square(out, q, k as f64 * 0.8));
                            }
                        }
                    }
                }
                for (n, _, q) in self.shown_handles(b) {
                    if let Some(w) = Way::new(b, n.0)
                        && let Some((_, parts)) = self.edited(b).iter().find(|p| p.0 == n.0)
                    {
                        let (a, q) = (at(w.out(parts[n.1].nodes[n.2].at)), at(q));
                        let _ = write!(faint, "M{:.1} {:.1}L{:.1} {:.1} ", a.0, a.1, q.0, q.1);
                        ring(out, q, 3.0);
                    }
                }
            }
            "net" => self.net_overlay(b, &at, out, faint),
            "gradient" => {
                if let Some((_, _, v)) = self.ramp_points(b) {
                    let q: Vec<(Ends, P)> = v.iter().map(|(e, q)| (*e, at(*q))).collect();
                    let (e, s) = (q[0].1, q[1].1);
                    let _ = write!(out, "M{:.1} {:.1}L{:.1} {:.1} ", s.0, s.1, e.0, e.1);
                    for (w, q) in &q {
                        match w {
                            Ends::Start => square(out, *q, 4.0),
                            Ends::Side => {
                                let _ = write!(faint, "M{:.1} {:.1}L{:.1} {:.1} ", s.0, s.1, q.0, q.1);
                                ring(out, *q, 4.0);
                            }
                            Ends::Stop(_) => square(out, *q, 3.0),
                            _ => ring(out, *q, 5.0),
                        }
                    }
                }
            }
            "builder" => {
                let Some(r) = &self.files.objects.regions else { return };
                if !Arc::ptr_eq(&r.of.0, &b.art) || r.of.1 != d.objects {
                    return;
                }
                let line = match (&self.tool.drag, self.tool.at) {
                    (Drag::Path(v), _) => close_points(v, self.reach(4.0)),
                    (_, Some(s)) => self.pos(s.0, s.1).into_iter().collect(),
                    _ => Vec::new(),
                };
                let line: Vec<P> = line.into_iter().map(|q| b.to_art(q)).collect();
                for i in regions_at(Some(r), &line) {
                    hatch(&r.cells[i].path, b, &|q| at(q), out);
                }
            }
            _ => {}
        }
    }
}

fn every(v: &[Contour]) -> Vec<nodes::Spot> {
    v.iter()
        .enumerate()
        .flat_map(|(p, c)| (0..c.nodes.len()).map(move |i| (p, i)))
        .collect()
}

/// A dragged line with points so close together that nothing is stepped over.
fn close_points(v: &[P], step: f64) -> Vec<P> {
    let mut out: Vec<P> = v.first().into_iter().copied().collect();
    for w in v.windows(2) {
        let n = (dist(w[0], w[1]) / step.max(1e-6)).ceil().clamp(1.0, 2000.0) as usize;
        out.extend((1..=n).map(|i| {
            let t = i as f64 / n as f64;
            (w[0].0 + (w[1].0 - w[0].0) * t, w[0].1 + (w[1].1 - w[0].1) * t)
        }));
    }
    out
}
/// Regions a line goes through, in the order it meets them.
fn regions_at(r: Option<&Regions>, line: &[P]) -> Vec<usize> {
    let mut out: Vec<usize> = Vec::new();
    let Some(r) = r else { return out };
    for q in line {
        let q = Point::from(*q);
        // Mostly the line stays where it was.
        if out.last().is_some_and(|i| r.cells[*i].path.contains(q)) {
            continue;
        }
        if let Some(i) = r.cells.iter().position(|c| c.path.contains(q))
            && !out.contains(&i)
        {
            out.push(i);
        }
    }
    out
}
/// The outline of a region and slanted lines across it.
fn hatch(p: &BezPath, b: &Board, at: &dyn Fn(P) -> P, out: &mut String) {
    use std::fmt::Write;
    let mut seen = BezPath::new();
    let size = p.bounding_box().width().max(p.bounding_box().height());
    yarumi_vector::kurbo::flatten(p, size * 1e-3, |e| {
        let put = |q: Point| Point::from(at(b.to_canvas((q.x, q.y))));
        seen.push(match e {
            PathEl::MoveTo(q) => PathEl::MoveTo(put(q)),
            PathEl::LineTo(q) => PathEl::LineTo(put(q)),
            e => e,
        });
    });
    let _ = write!(out, "{} ", seen.to_svg());
    let r = seen.bounding_box();
    let mut k = ((r.x0 + r.y0) / 7.0).floor() * 7.0;
    let mut left = 400;
    while k < r.x1 + r.y1 && left > 0 {
        (k, left) = (k + 7.0, left - 1);
        // All crossings of the line x + y = k, in order.
        let mut x: Vec<f64> = seen
            .segments()
            .filter_map(|s| match s {
                yarumi_vector::kurbo::PathSeg::Line(l) => {
                    let (a, b) = (l.p0.x + l.p0.y - k, l.p1.x + l.p1.y - k);
                    ((a < 0.0) != (b < 0.0)).then(|| l.p0.x + (l.p1.x - l.p0.x) * a / (a - b))
                }
                _ => None,
            })
            .collect();
        x.sort_by(f64::total_cmp);
        for w in x.as_chunks::<2>().0 {
            let _ = write!(out, "M{:.1} {:.1}L{:.1} {:.1} ", w[0], k - w[0], w[1], k - w[1]);
        }
    }
}

/// Move one end or a stop of a gradient to a place in the object.
fn pull(r: &mut Ramp, end: Ends, q: Point) {
    let [ux, uy, vx, vy, x, y] = r.xform;
    let (u, v, at) = (Vec2::new(ux, uy), Vec2::new(vx, vy), Point::new(x, y));
    match end {
        Ends::Start if r.kind == RampKind::Linear => {
            let e = at + u;
            r.xform = Ramp::between([q.x, q.y], [e.x, e.y], Vec::new()).xform;
        }
        Ends::Start => (r.xform[4], r.xform[5]) = (q.x, q.y),
        Ends::End => {
            let d = q - at;
            if d.hypot() < 1e-9 {
                return;
            }
            // The other half axis keeps its share.
            let k = v.hypot() / u.hypot().max(1e-12) * if u.cross(v) < 0.0 { -1.0 } else { 1.0 };
            let k = if r.kind == RampKind::Linear { 1.0 } else { k };
            r.xform = [d.x, d.y, -d.y * k, d.x * k, x, y];
        }
        Ends::Side => {
            let n = Vec2::new(-u.y, u.x) / u.hypot().max(1e-12);
            let k = (q - at).dot(n).abs().max(u.hypot() * 0.01);
            (r.xform[2], r.xform[3]) = (n.x * k, n.y * k);
        }
        Ends::Stop(i) => {
            let t = ((q - at).dot(u) / u.hypot2().max(1e-12)) as f32;
            let low = i.checked_sub(1).map_or(0.0, |j| r.stops[j].at);
            let high = r.stops.get(i + 1).map_or(1.0, |s| s.at);
            if let Some(s) = r.stops.get_mut(i) {
                s.at = t.clamp(low, high);
            }
        }
        Ends::New => {}
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn gradients_follow_their_ends() {
        let stops = [0.0, 0.5, 1.0].map(|at| Stop { at, color: [at; 4] }).to_vec();
        let mut r = Ramp::between([0.0, 0.0], [10.0, 0.0], stops);
        pull(&mut r, Ends::Start, Point::new(0.0, 10.0));
        assert_eq!(
            (r.xform[4], r.xform[5], r.xform[0], r.xform[1]),
            (0.0, 10.0, 10.0, -10.0)
        );
        pull(&mut r, Ends::Stop(1), Point::new(100.0, 0.0));
        assert_eq!(r.stops[1].at, 1.0);
        r.kind = RampKind::Radial;
        r.xform = [10.0, 0.0, 0.0, 5.0, 0.0, 0.0];
        pull(&mut r, Ends::End, Point::new(0.0, 20.0));
        assert!((Vec2::new(r.xform[2], r.xform[3]).hypot() - 10.0).abs() < 1e-9);
        pull(&mut r, Ends::Side, Point::new(4.0, 7.0));
        assert!((Vec2::new(r.xform[2], r.xform[3]).hypot() - 4.0).abs() < 1e-9);
    }
    #[test]
    fn a_quick_line_misses_no_region() {
        let sq = |x: f64| {
            let p = yarumi_vector::kurbo::Rect::new(x, 0.0, x + 10.0, 10.0).to_path(0.1);
            Cell {
                within: vec![0],
                path: p,
            }
        };
        let r = Regions {
            of: (Arc::default(), vec![]),
            cells: vec![sq(20.0), sq(0.0), sq(10.0), sq(50.0)],
        };
        let line = close_points(&[(5.0, 5.0), (25.0, 5.0)], 1.0);
        assert_eq!(regions_at(Some(&r), &line), [1, 2, 0]);
    }
}
