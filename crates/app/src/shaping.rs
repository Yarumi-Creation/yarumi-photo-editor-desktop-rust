//! The Vector Studio: warps and colour meshes with points on the canvas, blends, repeats, charts, and the planes of an
//! isometric drawing.

use crate::art::{Board, box_of, change, short};
use crate::dialogs::Dialog;
use crate::nodes::Way;
use crate::params::{self as p, Param, Values};
use crate::state::App;
use crate::tools::{Drag, dist};
use std::path::Path;
use std::sync::Arc;
use yarumi_document::LayerId;
use yarumi_document::art::{
    Art, Chart, ChartKind, Copies, Effect, Kind, Look, MAX_COPIES, MAX_NET, MAX_STEPS, MAX_TABLE, Make, Net, Object,
    ObjectId, Paint, Place, What,
};
use yarumi_document::mesh::Mesh;
use yarumi_vector::kurbo::{Affine, PathEl, Point, Rect, Vec2};
use yarumi_vector::pathfinder::{self, Depth};
use yarumi_vector::{chart, geometry, make, net};

type P = (f64, f64);

/// What a held point belongs to.
#[derive(Clone, Copy, PartialEq, Debug)]
enum Part {
    /// A point of the effect with this number.
    Warp(usize, usize),
    Knot(usize, usize),
    /// A handle of a point: left, up, right, down.
    Arm(usize, usize, usize),
}
pub struct NetGrip {
    layer: LayerId,
    was: Arc<Art>,
    id: ObjectId,
    part: Part,
    from: P,
    moved: bool,
}

// ---- Warps --------------------------------------------------------------------------------------------------------

/// Where a warp moves a place of the box, both in shares of it, at full strength.
type Bend = fn(f64, f64) -> [f64; 2];
const WARPS: [(&str, Bend); 8] = [
    ("Arc", |u, v| {
        [0.0, (4.0 * (u - 0.5).powi(2) - 1.0) * 0.5 * (1.0 - v * 0.5)]
    }),
    ("Arch", |u, _| [0.0, (4.0 * (u - 0.5).powi(2) - 1.0) * 0.5]),
    ("Flag", |u, _| [0.0, -0.3 * (u * std::f64::consts::TAU).sin()]),
    ("Fish", |u, v| {
        [0.0, (v - 0.5) * 0.9 * (u * std::f64::consts::TAU * 0.8).sin()]
    }),
    ("Rise", |u, _| [0.0, 0.5 - u * u * (3.0 - 2.0 * u)]),
    ("Squeeze", |u, v| {
        [(0.5 - u) * 0.8 * (1.0 - 4.0 * (v - 0.5).powi(2)), 0.0]
    }),
    ("Blow up", |u, v| {
        let k = |a: f64| 1.0 - 4.0 * (a - 0.5).powi(2);
        [(u - 0.5) * 0.8 * k(v), (v - 0.5) * 0.8 * k(u)]
    }),
    ("Funnel", |u, v| [(0.5 - u) * 0.8 * v, 0.0]),
];
const PLANES: [(&str, [[f64; 2]; 4]); 5] = [
    ("Straight", [[0.0, 0.0], [1.0, 0.0], [1.0, 1.0], [0.0, 1.0]]),
    ("Leaning back", [[0.2, 0.0], [0.8, 0.0], [1.0, 1.0], [0.0, 1.0]]),
    ("Leaning forward", [[0.0, 0.0], [1.0, 0.0], [0.8, 1.0], [0.2, 1.0]]),
    (
        "Going off to the right",
        [[0.0, 0.0], [1.0, 0.2], [1.0, 0.8], [0.0, 1.0]],
    ),
    (
        "Going off to the left",
        [[0.0, 0.2], [1.0, 0.0], [1.0, 1.0], [0.0, 0.8]],
    ),
];

fn rest(cells: [u32; 2]) -> impl Iterator<Item = [f64; 2]> {
    let [c, r] = cells;
    (0..=r).flat_map(move |j| (0..=c).map(move |i| [i as f64 / c as f64, j as f64 / r as f64]))
}
fn warped(cells: [u32; 2], f: Bend, k: f64) -> Vec<[f64; 2]> {
    rest(cells)
        .map(|[u, v]| {
            let d = f(u, v);
            [u + d[0] * k, v + d[1] * k]
        })
        .collect()
}
/// The furthest any point is from its place.
fn strength(cells: [u32; 2], points: &[[f64; 2]]) -> f64 {
    let far = rest(cells).zip(points);
    far.map(|(a, b)| (a[0] - b[0]).hypot(a[1] - b[1])).fold(0.0, f64::max)
}
/// The same bend with other lines.
fn resampled(cells: [u32; 2], points: &[[f64; 2]], to: [u32; 2]) -> Vec<[f64; 2]> {
    let m = Mesh {
        area: yarumi_document::Rect::new(0, 0, 1, 1),
        cells: (cells[0] as usize, cells[1] as usize),
        points: points.to_vec(),
    };
    rest(to)
        .map(|[u, v]| m.at(u * cells[0] as f64, v * cells[1] as f64))
        .collect()
}

pub fn warps() -> [What; 2] {
    let cells = [4, 4];
    [
        What::Net {
            cells,
            points: warped(cells, WARPS[0].1, 0.5),
        },
        What::Corners(PLANES[1].1),
    ]
}
pub fn set_warp(w: &mut What, what: &str, v: f32) {
    match w {
        What::Net { cells, points } => match what {
            "shape" => {
                if let Some(s) = (v as usize).checked_sub(1).and_then(|i| WARPS.get(i)) {
                    *points = warped(*cells, s.1, 0.5);
                }
            }
            "far" => {
                // At nothing at all the way of the bend would be lost.
                let k = (v as f64 / 100.0).max(0.005) / strength(*cells, points).max(1e-6);
                for (a, b) in rest(*cells).zip(points.iter_mut()) {
                    *b = [a[0] + (b[0] - a[0]) * k, a[1] + (b[1] - a[1]) * k];
                }
            }
            "over" => {
                for (a, b) in rest(*cells).zip(points.iter_mut()) {
                    *b = [2.0 * a[0] - b[0], 2.0 * a[1] - b[1]];
                }
            }
            "columns" | "rows" => {
                let mut to = *cells;
                to[(what == "rows") as usize] = (v as u32).clamp(1, 16);
                *points = resampled(*cells, points, to);
                *cells = to;
            }
            "straight" => *points = rest(*cells).collect(),
            _ => {}
        },
        What::Corners(q) => {
            if let ("shape", Some(s)) = (what, (v as usize).checked_sub(1).and_then(|i| PLANES.get(i))) {
                *q = s.1;
            }
        }
        _ => {}
    }
}
pub fn warp_params(w: &What, group: bool, id: &dyn Fn(&str) -> String, v: &mut Vec<Param>) {
    let names = |first: &'static str, list: &mut dyn Iterator<Item = &'static str>| -> Vec<&'static str> {
        [first].into_iter().chain(list).collect()
    };
    match w {
        What::Net { cells, points } => {
            v.push(p::choice(
                &id("shape"),
                "Start from",
                names("Choose…", &mut WARPS.iter().map(|w| w.0)),
                0,
            ));
            let far = strength(*cells, points) as f32 * 100.0;
            v.push(p::slider(&id("far"), "Strength", far.min(100.0), 0.5, 100.0, 25.0, 0));
            v.push(p::button(&id("over"), "The other way round"));
            v.push(p::slider(&id("columns"), "Columns", cells[0] as f32, 1.0, 16.0, 4.0, 0));
            v.push(p::slider(&id("rows"), "Rows", cells[1] as f32, 1.0, 16.0, 4.0, 0));
            v.push(p::button(&id("straight"), "Take the bend out"));
        }
        What::Corners(q) => {
            let now = PLANES.iter().position(|p| p.1 == *q).map_or(0, |i| i + 1);
            v.push(p::choice(
                &id("shape"),
                "Seen",
                names("As dragged", &mut PLANES.iter().map(|w| w.0)),
                now,
            ));
        }
        _ => return,
    }
    v.push(p::button("net-tool", "Move its points on the canvas"));
    if group {
        v.push(p::note(
            "Pictures in the group are moved and turned with it, but not bent.",
        ));
    }
}

// ---- Colour meshes ------------------------------------------------------------------------------------------------

/// A mesh in the colours that were there.
pub fn first_net(paint: &Paint, frame: Option<Rect>) -> Paint {
    let r = frame.unwrap_or(Rect::new(0.0, 0.0, 1.0, 1.0));
    let r = r.inflate((1e-3 - r.width()).max(0.0), (1e-3 - r.height()).max(0.0));
    let at = |u: f64, v: f64| (r.x0 + r.width() * u, r.y0 + r.height() * v);
    let light = |c: [f32; 4], u: f64, v: f64| {
        // One colour everywhere would look as if nothing had happened.
        let k = (0.6 * (1.0 - (u + v) / 2.0)) as f32;
        [
            c[0] + (1.0 - c[0]) * k,
            c[1] + (1.0 - c[1]) * k,
            c[2] + (1.0 - c[2]) * k,
            c[3],
        ]
    };
    let cells = [3, 3];
    Paint::Net(Arc::new(match paint {
        Paint::Net(n) => return Paint::Net(n.clone()),
        Paint::Flat(c) => net::over(r, cells, |u, v| light(*c, u, v)),
        Paint::Tile(t) => net::over(r, cells, |u, v| light(crate::looks::sample(t), u, v)),
        Paint::Ramp(g) => {
            let back = geometry::affine(&g.xform).inverse();
            net::over(r, cells, |u, v| {
                let q = back * Point::from(at(u, v));
                g.eval(q.x, q.y)
            })
        }
    }))
}

/// The mesh or the warp whose points are shown.
enum Shown<'a> {
    Warp(usize, &'a What, Rect),
    Mesh(usize, &'a Net),
}
fn shown(o: &Object, mesh: bool) -> Option<Shown<'_>> {
    let warp = || {
        let (i, e) = o
            .effects
            .iter()
            .enumerate()
            .rev()
            .find(|(_, e)| e.on && matches!(e.what, What::Net { .. } | What::Corners(_)))?;
        Some(Shown::Warp(i, &e.what, make::before(o, i)?))
    };
    let color = || {
        o.looks.iter().enumerate().rev().find_map(|(i, l)| match &l.paint {
            Paint::Net(n) if l.on => Some(Shown::Mesh(i, n)),
            _ => None,
        })
    };
    if mesh {
        color().or_else(warp)
    } else {
        warp().or_else(color)
    }
}
fn place_in(r: Rect, s: [f64; 2]) -> [f64; 2] {
    [r.x0 + r.width() * s[0], r.y0 + r.height() * s[1]]
}
fn share_of(r: Rect, q: Point) -> [f64; 2] {
    [(q.x - r.x0) / r.width().max(1e-9), (q.y - r.y0) / r.height().max(1e-9)]
}

impl App {
    fn net_grips(&self, b: &Board) -> Option<(ObjectId, Vec<(Part, P)>)> {
        let id = *self.chosen().last()?;
        let w = Way::new(b, id)?;
        let mut v = Vec::new();
        match shown(b.art.get(id)?, self.tool.opt("net-what") > 0.5)? {
            Shown::Warp(i, What::Net { points, .. }, r) => {
                v.extend(
                    points
                        .iter()
                        .enumerate()
                        .map(|(k, q)| (Part::Warp(i, k), w.out(place_in(r, *q)))),
                );
            }
            Shown::Warp(i, What::Corners(q), r) => {
                v.extend(
                    q.iter()
                        .enumerate()
                        .map(|(k, q)| (Part::Warp(i, k), w.out(place_in(r, *q)))),
                );
            }
            Shown::Warp(..) => {}
            Shown::Mesh(l, n) => {
                v.extend(n.knots.iter().enumerate().map(|(k, q)| (Part::Knot(l, k), w.out(q.at))));
                // Handles only where one works, or they would hide the points.
                if let [k] = self.net_chosen(n)[..] {
                    let (i, j) = (k % (n.cells[0] as usize + 1), k / (n.cells[0] as usize + 1));
                    let q = n.knots[k].at;
                    for (a, d) in net::arms(n, i, j).iter().enumerate() {
                        let inside = [i > 0, j > 0, i < n.cells[0] as usize, j < n.cells[1] as usize][a];
                        if inside {
                            v.push((Part::Arm(l, k, a), w.out([q[0] + d[0], q[1] + d[1]])));
                        }
                    }
                }
            }
        }
        Some((id, v))
    }
    /// The chosen points of a mesh, as far as it still has them.
    fn net_chosen(&self, n: &Net) -> Vec<usize> {
        let v = self.files.objects.knots.iter().copied();
        v.filter(|k| *k < n.knots.len()).collect()
    }
    pub fn net_down(&mut self, at: P, shift: bool) {
        let near = self.reach(8.0);
        let Some(b) = self.board_here() else { return };
        let held = self.net_grips(&b).and_then(|(id, v)| {
            let d = |q: &P| dist(*q, at);
            let best = v
                .iter()
                .filter(|(_, q)| d(q) < near)
                .min_by(|a, b| d(&a.1).total_cmp(&d(&b.1)))?;
            Some((id, best.0))
        });
        let Some((id, part)) = held else {
            match self.pick_object(at, false) {
                Some(i) if self.chosen().last() != Some(&i) => {
                    self.files.objects.knots.clear();
                    self.choose_objects(vec![i]);
                }
                _ => self.files.objects.knots.clear(),
            }
            let none = |a: &App| {
                let o = a.chosen().last().and_then(|i| b.art.get(*i).cloned());
                o.is_some_and(|o| shown(&o, false).is_none())
            };
            if none(self) {
                self.say(
                    "This object has no warp and no mesh. Add the effect Warp or Perspective, or choose Gradient mesh as its paint",
                );
            }
            self.dirty.panels = true;
            self.dirty.overlay = true;
            return;
        };
        if let Part::Knot(_, k) = part {
            let v = &mut self.files.objects.knots;
            match (shift, v.iter().position(|i| *i == k)) {
                (true, Some(i)) => {
                    v.remove(i);
                }
                (true, None) => v.push(k),
                (false, Some(_)) => {}
                (false, None) => *v = vec![k],
            }
            self.dirty.panels = true;
            self.dirty.overlay = true;
        }
        let Some(b) = self.board_open() else { return };
        self.tool.drag = Drag::Points(Box::new(NetGrip {
            layer: b.layer,
            was: b.art.clone(),
            id,
            part,
            from: at,
            moved: false,
        }));
    }
    pub fn net_drag(&mut self, at: P) {
        let least = self.reach(2.0);
        let Drag::Points(g) = &mut self.tool.drag else { return };
        if !g.moved && dist(g.from, at) < least {
            return;
        }
        g.moved = true;
        let (layer, id, part, from, was) = (g.layer, g.id, g.part, g.from, g.was.clone());
        let Some(b) = self.board_here() else { return };
        let Some(w) = Way::new(&b, id) else { return };
        let (own, d) = (w.own(at), w.own(at) - w.own(from));
        let mut art = (*was).clone();
        let Some(o) = art.get_mut(id) else { return };
        o.style = None;
        match part {
            Part::Warp(i, k) => {
                let Some(r) = make::before(o, i) else { return };
                let s = share_of(r, own);
                // Far out of the box nothing could be told apart any more.
                let s = s.map(|v| v.clamp(-20.0, 20.0));
                match o.effects.get_mut(i).map(|e| &mut e.what) {
                    Some(What::Net { points, .. }) if k < points.len() => points[k] = s,
                    Some(What::Corners(q)) => {
                        let old = q[k];
                        q[k] = s;
                        // Folded over, a plane has no picture.
                        if !convex(q) {
                            q[k] = old;
                        }
                    }
                    _ => return,
                }
            }
            Part::Knot(l, k) => {
                let Some(Paint::Net(n)) = o.looks.get_mut(l).map(|l| &mut l.paint) else {
                    return;
                };
                let n = Arc::make_mut(n);
                let mut ids: Vec<usize> = self.files.objects.knots.clone();
                if !ids.contains(&k) {
                    ids = vec![k];
                }
                for k in ids {
                    if let Some(k) = n.knots.get_mut(k) {
                        k.at = [k.at[0] + d.x, k.at[1] + d.y];
                    }
                }
            }
            Part::Arm(l, k, a) => {
                let Some(Paint::Net(n)) = o.looks.get_mut(l).map(|l| &mut l.paint) else {
                    return;
                };
                let n = Arc::make_mut(n);
                let wide = n.cells[0] as usize + 1;
                let mut arms = net::arms(n, k % wide, k / wide);
                let q = n.knots[k].at;
                let new = Vec2::new(own.x - q[0], own.y - q[1]);
                arms[a] = [new.x, new.y];
                // The one across keeps its length and stays in line, so that the mesh has no crease.
                let other = &mut arms[(a + 2) % 4];
                let long = other[0].hypot(other[1]);
                if new.hypot() > 1e-9 {
                    *other = [-new.x / new.hypot() * long, -new.y / new.hypot() * long];
                }
                n.knots[k].arms = Some(arms);
            }
        }
        self.put_art(layer, art, "Move point", false);
    }
    pub fn net_drop(&mut self, g: &NetGrip, shift: bool) {
        if g.moved {
            self.finish_art(g.layer, "Move point");
        } else if let Part::Knot(_, k) = g.part
            && self.files.objects.knots.contains(&k)
            && self.files.objects.knots.len() > 1
            && !shift
        {
            self.files.objects.knots = vec![k];
            self.dirty.panels = true;
            self.dirty.overlay = true;
        }
    }
    /// A double click on a mesh adds the lines through that place.
    pub fn net_double(&mut self, at: P) {
        self.tool.drag = Drag::None;
        let Some(b) = self.board_here() else { return };
        let Some(id) = self.chosen().last().copied() else {
            return;
        };
        let (Some(w), Some(o)) = (Way::new(&b, id), b.art.get(id)) else {
            return;
        };
        let Some(Shown::Mesh(l, n)) = shown(o, self.tool.opt("net-what") > 0.5) else {
            return;
        };
        let q = w.own(at);
        let ([i, j], [u, v], _) = net::nearest(n, [q.x, q.y]);
        let mut new = n.clone();
        let (x, y) = (net::split(&mut new, true, i, u), net::split(&mut new, false, j, v));
        if !x && !y {
            return self.say(if n.cells.contains(&MAX_NET) {
                "The mesh has as many lines as it can have"
            } else {
                "There is a point already"
            });
        }
        let k = new.index(i + (x || u > 0.5) as usize, j + (y || v > 0.5) as usize);
        self.files.objects.knots = vec![k];
        self.change_objects("Add mesh lines", |a, ids| {
            if let Some(o) = a.get_mut(id) {
                o.style = None;
                o.looks[l].swatch = None;
                o.looks[l].paint = Paint::Net(Arc::new(new));
            }
            Ok(ids.to_vec())
        });
    }
    /// The delete key: the lines through the chosen point.
    pub fn net_delete(&mut self) {
        let Some(o) = self.net_object() else { return };
        match shown(&o, self.tool.opt("net-what") > 0.5) {
            Some(Shown::Mesh(l, _)) => self.mesh_param(l, "lines-off", 0.0, None, true),
            _ => self.say("The points of a warp stay; the effect in the Object panel can have fewer columns and rows"),
        }
    }
    fn net_object(&self) -> Option<Arc<Object>> {
        let b = self.board_here()?;
        b.art.get(*self.chosen().last()?).cloned()
    }

    pub fn mesh_params(&self, i: usize, n: &Net, v: &mut Vec<Param>) {
        let id = |t: &str| format!("k{i}:n-{t}");
        v.push(p::note(&format!("{} × {} cells", n.cells[0], n.cells[1])));
        let chosen = self.net_chosen(n);
        match (self.tool.id == "net", chosen.last().and_then(|k| n.knots.get(*k))) {
            (true, Some(k)) => {
                let label = match chosen.len() {
                    1 => "Colour of the point".to_string(),
                    c => format!("Colour of {c} points"),
                };
                v.push(p::color(
                    &id("color"),
                    &label,
                    self.doc_to_screen([k.color[0], k.color[1], k.color[2]]),
                ));
                v.push(p::percent(&id("alpha"), "Its strength", k.color[3]));
                if chosen.iter().any(|k| n.knots[*k].arms.is_some()) {
                    v.push(p::button(&id("smooth"), "Automatic handles"));
                }
                v.push(p::button(&id("lines-off"), "Remove the lines through it"));
            }
            (true, None) => v.push(p::note(
                "Click a point to change its colour, with Shift several. Double-click the mesh to add lines.",
            )),
            _ => v.push(p::button("net-tool", "Change its points on the canvas")),
        }
        v.push(p::button(&id("finer"), "Twice as many lines"));
        v.push(p::button(&id("fit"), "Spread over the object again"));
    }
    pub fn mesh_param(&mut self, look: usize, what: &str, v: f32, color: Option<[f32; 3]>, done: bool) {
        let knots = self.files.objects.knots.clone();
        let mut full = false;
        let Some(b) = self.board_open() else { return };
        let mut art = (*b.art).clone();
        for id in self.chosen() {
            let Some(o) = art.get_mut(id) else { continue };
            o.style = None;
            let frame = geometry::path(o).map(|p| yarumi_vector::kurbo::Shape::bounding_box(&p));
            let Some(l) = o.looks.get_mut(look) else { continue };
            let Paint::Net(n) = &mut l.paint else { continue };
            l.swatch = None;
            let n = Arc::make_mut(n);
            let wide = n.cells[0] as usize + 1;
            match what {
                "color" | "alpha" | "smooth" => {
                    for k in &knots {
                        let Some(k) = n.knots.get_mut(*k) else { continue };
                        match (what, color) {
                            ("color", Some(c)) => k.color[..3].copy_from_slice(&c),
                            ("alpha", _) => k.color[3] = (v / 100.0).clamp(0.0, 1.0),
                            ("smooth", _) => k.arms = None,
                            _ => {}
                        }
                    }
                }
                "lines-off" => {
                    let Some(k) = knots.last().filter(|k| **k < n.knots.len()) else {
                        return self.say("Click a point of the mesh first");
                    };
                    let (i, j) = (k % wide, k / wide);
                    let gone = [net::drop_line(n, true, i), net::drop_line(n, false, j)];
                    if gone == [false; 2] {
                        return self.say("The rim of a mesh stays");
                    }
                    self.files.objects.knots.clear();
                }
                "finer" => {
                    if n.cells.iter().any(|c| c * 2 > MAX_NET) {
                        full = true;
                        continue;
                    }
                    for across in [true, false] {
                        for c in (0..n.cells[!across as usize] as usize).rev() {
                            net::split(n, across, c, 0.5);
                        }
                    }
                    self.files.objects.knots.clear();
                }
                "fit" => {
                    let (Some(to), from) = (frame, net::frame(n)) else {
                        continue;
                    };
                    let k = |a: f64, b: f64| if b > 1e-9 { a / b } else { 1.0 };
                    let m = Affine::translate(to.origin().to_vec2())
                        * Affine::scale_non_uniform(k(to.width(), from.width()), k(to.height(), from.height()))
                        * Affine::translate(-from.origin().to_vec2());
                    make::place(&mut l.paint, m);
                }
                _ => {}
            }
        }
        if full {
            return self.say(&format!("A mesh has at most {MAX_NET} cells each way"));
        }
        let name = match what {
            "color" => "Mesh colour",
            "alpha" => "Mesh strength",
            _ => "Change mesh",
        };
        self.put_art(b.layer, art, name, done);
    }

    /// Points and lines of the shown warp or mesh.
    pub fn net_overlay(&self, b: &Board, at: &dyn Fn(P) -> P, out: &mut String, faint: &mut String) {
        use std::fmt::Write;
        let Some((id, grips)) = self.net_grips(b) else { return };
        let (Some(o), Some(w)) = (b.art.get(id), Way::new(b, id)) else {
            return;
        };
        let to = |x: f64, y: f64| at(w.out([x, y]));
        let mut line = |v: &[[f64; 2]]| {
            for (i, q) in v.iter().enumerate() {
                let q = to(q[0], q[1]);
                let _ = write!(faint, "{}{:.1} {:.1} ", if i == 0 { 'M' } else { 'L' }, q.0, q.1);
            }
        };
        match shown(o, self.tool.opt("net-what") > 0.5) {
            Some(Shown::Warp(_, What::Net { cells, points }, r)) => {
                let m = Mesh {
                    area: yarumi_document::Rect::new(0, 0, 1, 1),
                    cells: (cells[0] as usize, cells[1] as usize),
                    points: points.clone(),
                };
                let n = [cells[0] as usize, cells[1] as usize];
                for (axis, other) in [(0, 1), (1, 0)] {
                    for k in 0..=n[other] {
                        let steps = n[axis] * 6;
                        let v: Vec<[f64; 2]> = (0..=steps)
                            .map(|s| {
                                let s = s as f64 / 6.0;
                                let q = if axis == 0 {
                                    m.at(s, k as f64)
                                } else {
                                    m.at(k as f64, s)
                                };
                                place_in(r, q)
                            })
                            .collect();
                        line(&v);
                    }
                }
            }
            Some(Shown::Warp(_, What::Corners(q), r)) => {
                line(&[q[0], q[1], q[2], q[3], q[0]].map(|q| place_in(r, q)));
            }
            Some(Shown::Mesh(_, n)) => {
                for e in net::lines(n).elements() {
                    let _ = match *e {
                        PathEl::MoveTo(q) => {
                            let q = to(q.x, q.y);
                            write!(faint, "M{:.1} {:.1} ", q.0, q.1)
                        }
                        PathEl::CurveTo(a, b, c) => {
                            let (a, b, c) = (to(a.x, a.y), to(b.x, b.y), to(c.x, c.y));
                            write!(
                                faint,
                                "C{:.1} {:.1} {:.1} {:.1} {:.1} {:.1} ",
                                a.0, a.1, b.0, b.1, c.0, c.1
                            )
                        }
                        _ => Ok(()),
                    };
                }
            }
            _ => return,
        }
        let mut dot = |q: P, r: f64| {
            let _ = write!(out, "M{:.1} {:.1}h{2:.1}v{2:.1}h-{2:.1}Z ", q.0 - r, q.1 - r, r * 2.0);
        };
        let mut middle = None;
        for (part, q) in &grips {
            let q = at(*q);
            match part {
                Part::Knot(_, k) if self.files.objects.knots.contains(k) => {
                    middle = Some(q);
                    (1..5).for_each(|i| dot(q, i as f64 * 0.9));
                }
                Part::Arm(..) => {
                    if let Some(m) = middle {
                        let _ = write!(faint, "M{:.1} {:.1}L{:.1} {:.1} ", m.0, m.1, q.0, q.1);
                    }
                    dot(q, 2.5);
                }
                _ => dot(q, 3.5),
            }
        }
    }
}
fn convex(q: &[[f64; 2]; 4]) -> bool {
    (0..4).all(|i| {
        let (a, b, c) = (q[i], q[(i + 1) % 4], q[(i + 2) % 4]);
        (b[0] - a[0]) * (c[1] - b[1]) - (b[1] - a[1]) * (c[0] - b[0]) > 1e-4
    })
}

// ---- Blends and copies --------------------------------------------------------------------------------------------

fn first_copies(id: &str, r: Rect, unit: f64) -> Copies {
    let gap = r.width().max(r.height()) / 5.0 / unit;
    let (w, h) = (r.width() / unit, r.height() / unit);
    match id {
        "vec-repeat-grid" => Copies::Grid {
            columns: 4,
            rows: 3,
            x: w + gap,
            y: h + gap,
            shift: 0.0,
        },
        "vec-repeat-ring" => Copies::Ring {
            n: 8,
            r: w.max(h) * 1.6,
            sweep: 360.0,
            turn: true,
        },
        "vec-repeat-mirror" => Copies::Mirror {
            across: true,
            down: false,
            gap,
        },
        _ => Copies::Line { n: 8, turn: true },
    }
}

const PLACES: [&str; 4] = [
    "In rows and columns",
    "In a ring",
    "Mirrored",
    "Along the topmost object",
];
const KINDS: [(ChartKind, &str); 10] = [
    (ChartKind::Bars, "Bars"),
    (ChartKind::Stacked, "Stacked bars"),
    (ChartKind::Across, "Bars from left to right"),
    (ChartKind::Lines, "Lines"),
    (ChartKind::Area, "Areas"),
    (ChartKind::Pie, "Pie"),
    (ChartKind::Donut, "Donut"),
    (ChartKind::Scatter, "Scattered points"),
    (ChartKind::Flow, "Flowchart"),
    (ChartKind::Tree, "Organisation chart"),
];
fn is_diagram(k: ChartKind) -> bool {
    matches!(k, ChartKind::Flow | ChartKind::Tree)
}
fn is_round(k: ChartKind) -> bool {
    matches!(k, ChartKind::Pie | ChartKind::Donut)
}
/// Told apart by people who see colours differently, on white.
const COLORS: [&str; 8] = [
    "#257de0", "#f47230", "#00b894", "#f2a600", "#ee7fac", "#008a17", "#6a4ce2", "#ec4647",
];
fn help(k: ChartKind) -> &'static str {
    match k {
        ChartKind::Flow => "Each row is an arrow: from, to, words. A box whose name ends with ? becomes a question.",
        ChartKind::Tree => "Each row is a box: name, the name above it, words.",
        ChartKind::Scatter => "Each row is a point: the first number goes across, the others up.",
        ChartKind::Pie | ChartKind::Donut => "Each row is a part: name, number.",
        _ => "The first column names the groups; each other column is a series. The first row may name them.",
    }
}
/// Tables come from files as text, or as JSON.
fn read_table(f: &Path) -> Result<String, String> {
    let size = std::fs::metadata(f).map_err(|e| e.to_string())?.len();
    if size > MAX_TABLE as u64 {
        return Err(format!("{} is larger than 1 MB, too much for one chart", f.display()));
    }
    let data = std::fs::read(f).map_err(|e| e.to_string())?;
    let text = String::from_utf8(data).map_err(|_| "The file is not UTF-8 text".to_string())?;
    let text = text.trim_start_matches('\u{feff}').to_string();
    if f.extension().is_some_and(|e| e.eq_ignore_ascii_case("json")) {
        return chart::from_json(&text);
    }
    Ok(text)
}
const TABLES: (&str, &[&str]) = ("Tables", &["csv", "tsv", "txt", "json"]);

impl App {
    /// Where something new goes: the first artboard, or the canvas.
    fn stage(&self) -> Rect {
        self.d().map_or(Rect::new(0.0, 0.0, 800.0, 600.0), |d| {
            let d = d.doc();
            match d.boards.first() {
                Some(b) => Rect::new(b.x, b.y, b.x + b.w, b.y + b.h),
                None => Rect::new(0.0, 0.0, d.width as f64, d.height as f64),
            }
        })
    }
    fn new_chart(&self, kind: ChartKind, table: String, title: String) -> Chart {
        let r = self.stage();
        let (w, h) = (r.width(), r.height());
        let w = w * 0.7;
        let h = (h * 0.7).min(w * 0.75);
        let color = |h: &str| {
            let c = self.to_doc(p::from_hex(h).unwrap_or_default());
            [c[0], c[1], c[2], 1.0]
        };
        Chart {
            kind,
            table,
            w,
            h,
            colors: COLORS.map(color).to_vec(),
            ink: color("#33363f"),
            font: String::new(),
            size: (h / 26.0).max(4.0),
            title,
            legend: true,
            values: is_round(kind),
            grid: true,
            gap: 0.3,
            low: None,
            high: None,
        }
    }
    fn chart_dialog(&mut self) {
        let controls = |k: usize, table: &str, title: &str| {
            vec![
                p::choice("kind", "Kind", KINDS.map(|k| k.1), k),
                p::text("title", "Title", title),
                p::multiline("table", "Table", table),
                p::note(help(KINDS[k].0)),
                p::note("Cells are parted by commas, semicolons or tabs, so a table copied from a spreadsheet works."),
                p::button("file", "Take a CSV, JSON or text file…"),
            ]
        };
        let first = chart::sample(ChartKind::Bars);
        let mut d = Dialog::new("New chart", "Create", controls(0, first, ""), |a, v| {
            let c = a.new_chart(KINDS[v.index("kind").min(9)].0, v.text("table"), v.text("title"));
            a.add_chart(c)
        })
        .changing(move |a, id, v: &Values| {
            let k = v.index("kind").min(9);
            match id {
                "kind" => {
                    // An example gives way to the one for the new kind, own numbers stay.
                    let table = v.text("table");
                    let own = !KINDS.iter().any(|x| chart::sample(x.0) == table);
                    let table = if own { table } else { chart::sample(KINDS[k].0).into() };
                    Some(controls(k, &table, &v.text("title")))
                }
                "file" => {
                    let title = v.text("title");
                    a.pick_files("Take a table", &[TABLES], false, move |a, f| {
                        match f.first().map(|f| read_table(f)) {
                            Some(Ok(t)) => {
                                if let Some(d) = &mut a.dialog {
                                    d.params = controls(k, &t, &title);
                                }
                                a.sync_dialog();
                            }
                            Some(Err(e)) => a.fail(&format!("The table could not be read: {e}")),
                            None => {}
                        }
                    });
                    None
                }
                _ => None,
            }
        });
        d.width = 560.0;
        self.show(d);
    }
    fn add_chart(&mut self, c: Chart) -> Result<(), String> {
        if chart::objects(&c).is_empty() {
            return Err(chart::problems(&c)
                .into_iter()
                .next()
                .unwrap_or_else(|| "The table has nothing to draw".into()));
        }
        let (w, h) = (c.w, c.h);
        let mut o = Object::new(Kind::Group(Vec::new()));
        o.make = Some(Arc::new(Make::Chart(c)));
        let mid = self.stage().center();
        (o.xform[4], o.xform[5]) = (mid.x - w / 2.0, mid.y - h / 2.0);
        self.add_object(o);
        self.set_tool("arrow");
        Ok(())
    }

    /// True when the command was one of these.
    pub fn shape_command(&mut self, id: &str) -> bool {
        match id {
            "vec-chart" => self.chart_dialog(),
            "export-pdf" => self.export_pdf(),
            "vec-blend" => self.change_objects("Blend objects", |a, ids| {
                if a.outermost(ids).len() < 2 {
                    return Err("Choose at least two objects to blend".into());
                }
                let g = a.group(ids).ok_or("Objects of different groups cannot be blended")?;
                if let Some(o) = a.get_mut(g) {
                    let make = Make::Blend { steps: 5, along: false };
                    o.make = Some(Arc::new(make));
                }
                Ok(vec![g])
            }),
            "vec-repeat-grid" | "vec-repeat-ring" | "vec-repeat-mirror" | "vec-repeat-line" => {
                self.change_objects("Repeat objects", |a, ids| {
                    if id == "vec-repeat-line" && a.outermost(ids).len() < 2 {
                        return Err("Choose what to repeat and, above it, the line to follow".into());
                    }
                    let g = a
                        .group(ids)
                        .ok_or("Objects of different groups cannot be repeated together")?;
                    let m = geometry::placed(a, g);
                    let r = box_of(a, &[g]).ok_or("Nothing to repeat")?;
                    let unit = m.determinant().abs().sqrt().max(1e-9);
                    if let Some(o) = a.get_mut(g) {
                        o.make = Some(Arc::new(Make::Copies(first_copies(id, r, unit))));
                    }
                    Ok(vec![g])
                })
            }
            "vec-make-expand" => self.change_objects("Expand", |a, ids| {
                let made: Vec<ObjectId> = ids
                    .iter()
                    .copied()
                    .filter(|i| a.get(*i).is_some_and(|o| make::is_made(o) || !o.effects.is_empty()))
                    .collect();
                if made.is_empty() {
                    return Err("Choose a blend, a repeat, a chart or an object with effects".into());
                }
                pathfinder::expand(a, &made, Depth::Live)?;
                Ok(ids.to_vec())
            }),
            "vec-warp" | "vec-perspective" => {
                let [warp, plane] = warps();
                let what = if id == "vec-warp" { warp } else { plane };
                self.change_objects("Bend objects", |a, ids| {
                    let v = a.outermost(ids);
                    // Several objects are bent as one.
                    let id = match v[..] {
                        [i] => i,
                        _ => a
                            .group(ids)
                            .ok_or("Objects of different groups cannot be bent together")?,
                    };
                    let o = a.get_mut(id).ok_or("Nothing to bend")?;
                    if matches!(o.kind, Kind::Picture(_)) {
                        return Err("A picture cannot be bent as an object; the Edit workspace bends layers".into());
                    }
                    o.style = None;
                    o.effects.push(Effect { on: true, what });
                    Ok(vec![id])
                });
                let bent = |o: Arc<Object>| o.effects.iter().any(|e| make::is_bend(&e.what));
                if self.net_object().is_some_and(bent) {
                    self.tool.opts.insert("net-what".into(), 0.0);
                    self.set_tool("net");
                }
            }
            "vec-iso-top" | "vec-iso-left" | "vec-iso-right" => {
                let c = 30f64.to_radians().cos();
                let m = Affine::new(match id {
                    "vec-iso-top" => [c, 0.5, -c, 0.5, 0.0, 0.0],
                    "vec-iso-left" => [c, 0.5, 0.0, 1.0, 0.0, 0.0],
                    _ => [c, -0.5, 0.0, 1.0, 0.0, 0.0],
                });
                self.change_objects("Lay on an isometric plane", |a, ids| {
                    let mid = box_of(a, ids).ok_or("Nothing to lay down")?.center().to_vec2();
                    change(a, ids, Affine::translate(mid) * m * Affine::translate(-mid), false);
                    Ok(ids.to_vec())
                });
            }
            "vec-guide-iso" | "vec-guide-one" | "vec-guide-two" | "vec-guide-three" => {
                use yarumi_document::assist::Kind as Guide;
                let k = match id {
                    "vec-guide-iso" => Guide::Isometric,
                    "vec-guide-one" => Guide::Perspective1,
                    "vec-guide-two" => Guide::Perspective2,
                    _ => Guide::Perspective3,
                };
                let i = Guide::ALL.iter().position(|x| *x == k).unwrap_or(0);
                self.guide_param("add", i as f32 + 1.0, true);
            }
            _ => return false,
        }
        true
    }

    // ---- What a group generates, in the Object panel --------------------------------------------------------------

    pub fn make_params(&self, o: &Object, v: &mut Vec<Param>) {
        let Some(m) = o.make.as_deref() else { return };
        let len = |id: &str, label: &str, x: f64| p::number(id, label, short(x));
        match m {
            Make::Blend { steps, along } => {
                v.push(p::slider(
                    "m-steps",
                    "Steps between",
                    *steps as f32,
                    0.0,
                    MAX_STEPS as f32,
                    5.0,
                    0,
                ));
                if o.children().len() > 2 {
                    v.push(p::toggle("m-along", "Follow the topmost object", *along));
                }
            }
            Make::Copies(c) => {
                let kind = match c {
                    Copies::Grid { .. } => 0,
                    Copies::Ring { .. } => 1,
                    Copies::Mirror { .. } => 2,
                    Copies::Line { .. } => 3,
                };
                v.push(p::choice("m-copies", "Repeat", PLACES, kind));
                match c {
                    Copies::Grid {
                        columns,
                        rows,
                        x,
                        y,
                        shift,
                    } => {
                        v.push(p::slider("m-columns", "Columns", *columns as f32, 1.0, 30.0, 4.0, 0));
                        v.push(p::slider("m-rows", "Rows", *rows as f32, 1.0, 30.0, 3.0, 0));
                        v.push(len("m-x", "Step across", *x));
                        v.push(len("m-y", "Step down", *y));
                        v.push(p::percent("m-shift", "Shift every other row", *shift as f32));
                    }
                    Copies::Ring { n, r, sweep, turn } => {
                        v.push(p::slider("m-n", "Copies", *n as f32, 1.0, 100.0, 8.0, 0));
                        v.push(len("m-r", "Radius", *r));
                        v.push(p::slider(
                            "m-sweep",
                            "Part of the ring",
                            *sweep as f32,
                            -360.0,
                            360.0,
                            360.0,
                            0,
                        ));
                        v.push(p::toggle("m-turn", "Turn with the ring", *turn));
                    }
                    Copies::Mirror { across, down, gap } => {
                        v.push(p::toggle("m-across", "Across", *across));
                        v.push(p::toggle("m-down", "Down", *down));
                        v.push(len("m-gap", "Gap", *gap));
                    }
                    Copies::Line { n, turn } => {
                        v.push(p::slider("m-n", "Copies", *n as f32, 1.0, 100.0, 8.0, 0));
                        v.push(p::toggle("m-turn", "Turn with the line", *turn));
                    }
                }
            }
            Make::Chart(c) => self.chart_params(c, v),
        }
        if !matches!(m, Make::Chart(_)) {
            v.push(p::note(
                "Double-click to change the objects it is made from. Ungroup gives them back; Expand makes shapes of everything.",
            ));
        }
        v.push(p::button("m-expand", "Expand to shapes"));
    }
    fn chart_params(&self, c: &Chart, v: &mut Vec<Param>) {
        let (round, diagram) = (is_round(c.kind), is_diagram(c.kind));
        let at = KINDS.iter().position(|k| k.0 == c.kind).unwrap_or(0);
        v.push(p::choice("m-kind", "Kind", KINDS.map(|k| k.1), at));
        v.push(p::text("m-title", "Title", &c.title));
        v.push(p::multiline("m-table", "Table", &c.table));
        v.push(p::note(help(c.kind)));
        for t in chart::problems(c) {
            v.push(p::note(&t));
        }
        v.push(p::button("m-file", "Take a CSV, JSON or text file…"));
        v.push(crate::panels::font_choice("m-font", &c.font));
        v.push(p::number("m-size", "Letters", short(c.size)));
        v.push(p::color(
            "m-ink",
            "Letters and axes",
            self.doc_to_screen([c.ink[0], c.ink[1], c.ink[2]]),
        ));
        if !diagram {
            v.push(p::toggle("m-legend", "Names of the colours", c.legend));
            v.push(p::toggle("m-values", "Numbers on the marks", c.values));
        }
        if !diagram && !round {
            v.push(p::toggle("m-grid", "Lines behind", c.grid));
            let end = |v: Option<f64>| v.map_or(String::new(), chart::text);
            v.push(p::hinted("m-low", "Axis from", &end(c.low), "Fits the numbers"));
            v.push(p::hinted("m-high", "Axis to", &end(c.high), "Fits the numbers"));
        }
        if !round {
            v.push(p::percent(
                "m-gap",
                if diagram { "Room between" } else { "Gaps" },
                c.gap as f32,
            ));
        }
        for (i, k) in c.colors.iter().enumerate() {
            v.push(p::color(
                &format!("m-c{i}"),
                &format!("Colour {}", i + 1),
                self.doc_to_screen([k[0], k[1], k[2]]),
            ));
        }
    }
    pub fn make_param(&mut self, id: &str, v: f32, text: &str, color: Option<[f32; 3]>, done: bool) {
        match id {
            "expand" => {
                self.shape_command("vec-make-expand");
                return;
            }
            "file" => {
                return self.pick_files("Take a table", &[TABLES], false, |a, f| {
                    match f.first().map(|f| read_table(f)) {
                        Some(Ok(t)) => a.make_param("table", 0.0, &t, None, true),
                        Some(Err(e)) => a.fail(&format!("The table could not be read: {e}")),
                        None => {}
                    }
                });
            }
            _ => {}
        }
        let Some(b) = self.board_open() else { return };
        let Some(id_o) = self.chosen().last().copied() else {
            return;
        };
        let mut art = (*b.art).clone();
        let Some(o) = art.get_mut(id_o) else { return };
        let size = make::before(o, 0).unwrap_or_default();
        let Some(m) = o.make.as_mut().map(Arc::make_mut) else {
            return;
        };
        set_make(m, id, v, text, color, size);
        self.put_art(b.layer, art, "Change what is made", done);
    }
}

fn set_make(m: &mut Make, id: &str, v: f32, text: &str, color: Option<[f32; 3]>, size: Rect) {
    let number = || {
        let n = text.trim().replace(',', ".").parse::<f64>().ok();
        n.filter(|n| n.is_finite() && n.abs() < 1e6)
    };
    let on = v > 0.5;
    let count = v.max(1.0) as u32;
    match (m, id) {
        (Make::Blend { steps, .. }, "steps") => *steps = (v.max(0.0) as u32).min(MAX_STEPS),
        (Make::Blend { along, .. }, "along") => *along = on,
        (Make::Copies(c), "copies") => {
            let kind = [
                "vec-repeat-grid",
                "vec-repeat-ring",
                "vec-repeat-mirror",
                "vec-repeat-line",
            ];
            // What is there now is several copies large already.
            let k = size.width().max(size.height()) / 4.0;
            let r = Rect::new(0.0, 0.0, k, k);
            *c = first_copies(kind[(v as usize).min(3)], r, 1.0);
        }
        (Make::Copies(Copies::Grid { columns, rows, .. }), "columns") => {
            *columns = count.min(MAX_COPIES / (*rows).max(1))
        }
        (Make::Copies(Copies::Grid { columns, rows, .. }), "rows") => *rows = count.min(MAX_COPIES / (*columns).max(1)),
        (Make::Copies(Copies::Grid { x, .. }), "x") => *x = number().unwrap_or(*x),
        (Make::Copies(Copies::Grid { y, .. }), "y") => *y = number().unwrap_or(*y),
        (Make::Copies(Copies::Grid { shift, .. }), "shift") => *shift = v as f64 / 100.0,
        (Make::Copies(Copies::Ring { n, .. } | Copies::Line { n, .. }), "n") => *n = count.min(MAX_COPIES),
        (Make::Copies(Copies::Ring { r, .. }), "r") => *r = number().unwrap_or(*r),
        (Make::Copies(Copies::Ring { sweep, .. }), "sweep") => *sweep = v as f64,
        (Make::Copies(Copies::Ring { turn, .. } | Copies::Line { turn, .. }), "turn") => *turn = on,
        (Make::Copies(Copies::Mirror { across, .. }), "across") => *across = on,
        (Make::Copies(Copies::Mirror { down, .. }), "down") => *down = on,
        (Make::Copies(Copies::Mirror { gap, .. }), "gap") => *gap = number().unwrap_or(*gap),
        (Make::Chart(c), _) => set_chart(c, id, v, text, color, number()),
        _ => {}
    }
}
fn set_chart(c: &mut Chart, id: &str, v: f32, text: &str, color: Option<[f32; 3]>, number: Option<f64>) {
    let on = v > 0.5;
    let put = |k: &mut [f32; 4]| {
        if let Some(n) = color {
            k[..3].copy_from_slice(&n);
        }
    };
    match id {
        "kind" => {
            let new = KINDS[(v as usize).min(KINDS.len() - 1)].0;
            // The example goes with its kind; own tables stay whatever they are drawn as.
            if c.table == chart::sample(c.kind) {
                c.table = chart::sample(new).into();
            }
            c.kind = new;
        }
        "title" => c.title = text.into(),
        "table" if text.len() <= MAX_TABLE => c.table = text.into(),
        "font" => c.font = crate::panels::font_at(v),
        "size" => c.size = number.unwrap_or(c.size).clamp(0.1, 1e4),
        "ink" => put(&mut c.ink),
        "legend" => c.legend = on,
        "values" => c.values = on,
        "grid" => c.grid = on,
        "gap" => c.gap = (v as f64 / 100.0).clamp(0.0, 0.95),
        // An empty field fits the numbers again; anything unreadable changes nothing.
        "low" | "high" if number.is_some() || text.trim().is_empty() => {
            *(if id == "low" { &mut c.low } else { &mut c.high }) = number;
        }
        _ => {
            if let Some(k) = id
                .strip_prefix('c')
                .and_then(|i| c.colors.get_mut(i.parse::<usize>().ok()?))
            {
                put(k);
            }
        }
    }
}

/// The box a paint has to fill: strokes reach over the outline.
pub fn paint_frame(l: &Look, r: Option<Rect>) -> Option<Rect> {
    match (&l.place, r) {
        (Place::Stroke(q), Some(r)) => Some(r.inflate(q.width / 2.0, q.width / 2.0)),
        _ => r,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn warps_keep_their_bend() {
        let [mut w, _] = warps();
        let far = |w: &What| match w {
            What::Net { cells, points } => (strength(*cells, points), points.len()),
            _ => panic!(),
        };
        let was = far(&w).0;
        set_warp(&mut w, "columns", 8.0);
        assert!(far(&w).1 == 9 * 5 && (far(&w).0 - was).abs() < 0.02, "{:?}", far(&w));
        set_warp(&mut w, "far", 60.0);
        assert!((far(&w).0 - 0.6).abs() < 1e-9);
        set_warp(&mut w, "straight", 0.0);
        assert_eq!(far(&w).0, 0.0);
    }
    #[test]
    fn settings_of_copies_and_charts_stay_sound() {
        let mut m = Make::Copies(first_copies("vec-repeat-grid", Rect::new(0.0, 0.0, 10.0, 10.0), 1.0));
        for (id, v) in [("columns", 30.0), ("rows", 1e9), ("columns", 1e9)] {
            set_make(&mut m, id, v, "", None, Rect::ZERO);
        }
        let Make::Copies(Copies::Grid { columns, rows, .. }) = m else {
            panic!()
        };
        assert!(columns >= 1 && rows >= 1 && columns * rows <= MAX_COPIES);
        let mut c = Chart {
            kind: ChartKind::Bars,
            table: chart::sample(ChartKind::Bars).into(),
            w: 100.0,
            h: 100.0,
            colors: vec![[0.0; 4]],
            ink: [0.0; 4],
            font: String::new(),
            size: 10.0,
            title: String::new(),
            legend: true,
            values: false,
            grid: true,
            gap: 0.3,
            low: None,
            high: None,
        };
        set_chart(&mut c, "kind", 5.0, "", None, None);
        assert!(c.kind == ChartKind::Pie && c.table == chart::sample(ChartKind::Pie));
        set_chart(&mut c, "table", 0.0, "a,1\nb,2", None, None);
        set_chart(&mut c, "kind", 0.0, "", None, None);
        set_chart(&mut c, "low", 0.0, "x", None, None);
        assert!(c.table == "a,1\nb,2" && c.low.is_none());
    }
}
