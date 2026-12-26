//! Drawing the objects of a vector layer into tiles at the document's own bit depth.
//!
//! A [`Scene`] keeps the flattened outlines of the last drawing. Objects that are still the same allocation keep
//! theirs, and only tiles under objects that changed are drawn again.

use crate::{flatten, geometry};
use kurbo::BezPath;
use rayon::prelude::*;
use std::collections::{BTreeSet, HashMap};
use std::sync::Arc;
use yarumi_document::art::{Affine, Art, Kind, Look, Object, ObjectId, Paint, Pen, Place, Side, Tile as Pattern, What};
use yarumi_document::effects;
use yarumi_document::layer::{Drawn, Source};
use yarumi_document::tile::{Pixels, Tile};
use yarumi_document::transform::Mat3;
use yarumi_document::{BlendMode, Depth, Raster, Rect, Rgba, TILE, TileMap, blend};

/// Turns the sRGB pixels of embedded pictures into the document's colours.
pub type Tint<'a> = &'a (dyn Fn(&mut [Rgba]) + Sync);

pub struct Scene {
    nodes: Vec<Arc<Node>>,
    xform: Mat3,
    clip: Rect,
    depth: Depth,
}

struct Node {
    of: Arc<Object>,
    /// From the object's own coordinates to pixels.
    m: Mat3,
    area: Rect,
    body: Body,
    clip: Option<Arc<Node>>,
    mask: Option<Arc<Node>>,
}
enum Body {
    Group(Vec<Arc<Node>>),
    Parts(Vec<Part>),
    Picture {
        image: Arc<Raster>,
        back: Mat3,
        step: i32,
        frame: Lines,
    },
    /// Drawn already, for effects that need all pixels at once.
    Done(TileMap),
}
#[derive(Clone)]
struct Part {
    lines: Lines,
    evenodd: bool,
    /// Only inside (or outside) of these; for strokes on one side of an outline.
    limit: Option<(Lines, bool, bool)>,
    ink: Ink,
    opacity: f32,
}
#[derive(Clone)]
enum Ink {
    Flat(Rgba),
    /// With the way from pixels to the gradient's own space.
    Ramp(yarumi_document::art::Ramp, Mat3),
    /// One copy of a pattern, the way from pixels to its pixels, how far each row is moved, and samples per side.
    Tile(Arc<Raster>, Mat3, i32, i32),
    /// A gradient net drawn already.
    Net(Arc<crate::net::Sheet>),
}
#[derive(Clone)]
struct Lines {
    edges: Vec<[f32; 4]>,
    area: Rect,
}

pub fn mat(a: &Affine) -> Mat3 {
    Mat3([a[0], a[2], a[4], a[1], a[3], a[5], 0.0, 0.0, 1.0])
}

impl Lines {
    fn new(p: &BezPath, m: &Mat3) -> Option<Self> {
        let mut b = [f32::MAX, f32::MAX, f32::MIN, f32::MIN];
        let mut edges = Vec::new();
        for l in flatten(p, m) {
            for (i, a) in l.iter().enumerate() {
                if !(a[0].is_finite() && a[1].is_finite()) {
                    return None;
                }
                b = [b[0].min(a[0]), b[1].min(a[1]), b[2].max(a[0]), b[3].max(a[1])];
                let n = l[(i + 1) % l.len()];
                if a[1] != n[1] {
                    edges.push([a[0], a[1], n[0], n[1]]);
                }
            }
        }
        // Beyond this a pixel position no longer fits a number.
        let far = 1e8f32;
        if edges.is_empty() || b.iter().any(|v| v.abs() > far) {
            return None;
        }
        let area = Rect::new(
            b[0].floor() as i32,
            b[1].floor() as i32,
            b[2].ceil() as i32,
            b[3].ceil() as i32,
        );
        Some(Self { edges, area })
    }
}

/// Lengths grow by about this much.
fn scale_of(m: &Mat3) -> f64 {
    let a = &m.0;
    (a[0] * a[4] - a[1] * a[3]).abs().sqrt()
}

fn part(
    o: &Object,
    l: &Look,
    p: &BezPath,
    m: &Mat3,
    tile: &dyn Fn(&Pattern, &Mat3) -> Option<Ink>,
    clip: Rect,
) -> Option<Part> {
    let closed = p.elements().iter().any(|e| matches!(e, kurbo::PathEl::ClosePath));
    let mut limit = None;
    let (lines, evenodd) = match &l.place {
        Place::Fill { evenodd } => (Lines::new(p, m)?, *evenodd),
        Place::Stroke(pen) => {
            if pen.width <= 0.0 {
                return None;
            }
            let side = if closed { pen.side } else { Side::Center };
            if side != Side::Center {
                limit = Some((Lines::new(p, m)?, geometry::evenodd(o), side == Side::Outside));
            }
            let width = pen.width * if side == Side::Center { 1.0 } else { 2.0 };
            let lines = if pen.fixed {
                // Outlined where it is seen, so the transform cannot change the width.
                let k = |v: f64| v * scale_of(m).max(1e-9);
                let pen = Pen {
                    dash: pen.dash.iter().map(|d| k(*d)).collect(),
                    dash_offset: k(pen.dash_offset),
                    ..pen.clone()
                };
                Lines::new(&geometry::stroke(&crate::moved(p, m), &pen, width), &Mat3::IDENTITY)?
            } else {
                Lines::new(&geometry::stroke(p, pen, width), m)?
            };
            (lines, false)
        }
    };
    let ink = match &l.paint {
        Paint::Flat(c) => Ink::Flat(*c),
        Paint::Ramp(r) => match m.then_after(&mat(&r.xform)).inverse() {
            Some(back) => Ink::Ramp(r.clone(), back),
            // A gradient without extent shows its last colour.
            None => Ink::Flat(r.stops.last()?.color),
        },
        Paint::Tile(t) => tile(t, m)?,
        Paint::Net(n) => Ink::Net(Arc::new(crate::net::draw(n, m, lines.area.intersect(&clip))?)),
    };
    Some(Part {
        lines,
        evenodd,
        limit,
        ink,
        opacity: l.opacity.clamp(0.0, 1.0),
    })
}

pub fn decode(data: &[u8]) -> Option<Raster> {
    let mut r = image::ImageReader::new(std::io::Cursor::new(data))
        .with_guessed_format()
        .ok()?;
    let mut l = image::Limits::default();
    l.max_alloc = Some(1 << 30);
    r.limits(l);
    let i = r.decode().ok()?.into_rgba32f();
    let mut out = Raster::new(i.width(), i.height());
    for (o, p) in out.data.iter_mut().zip(i.pixels()) {
        *o = p.0;
    }
    Some(out)
}

struct Maker<'a> {
    tint: Tint<'a>,
    clip: Rect,
    depth: Depth,
}
/// One copy of a pattern at most this large, in pixels per side.
const MOST_TILE: f64 = 2048.0;
type Cell = (Arc<Pattern>, [u32; 2], Arc<Raster>);
/// The last patterns drawn: moving what they fill does not change them.
static CELLS: std::sync::Mutex<Vec<Cell>> = std::sync::Mutex::new(Vec::new());

impl Maker<'_> {
    fn tile(&self, t: &Pattern, m: &Mat3) -> Option<Ink> {
        let place = m.then_after(&mat(&t.xform));
        let step = t.step();
        let a = &place.0;
        // As many pixels as it has on the canvas, twice as many unless they fall together with the canvas's own.
        let (kx, ky) = (a[0].hypot(a[3]), a[1].hypot(a[4]));
        let whole = |v: f64| (v - v.round()).abs() < 1e-3 && v >= 1.0;
        let fits = a[1] == 0.0 && a[3] == 0.0 && whole(step[0] * kx) && whole(step[1] * ky);
        let k = if fits { 1.0 } else { 2.0 };
        let size = [step[0] * kx, step[1] * ky].map(|v| (v * k).round().clamp(1.0, MOST_TILE) as u32);
        let scale = [size[0] as f64 / step[0], size[1] as f64 / step[1]];
        let shift = (t.shift * size[0] as f64).round() as i32;
        let back = Mat3::scale(scale[0], scale[1]).then_after(&place.inverse()?);
        let samples = (scale_of(&back).ceil() as i32).clamp(1, 8);
        let lock = || CELLS.lock().unwrap_or_else(|e| e.into_inner());
        let known = lock()
            .iter()
            .find(|c| {
                c.1 == size && (c.0.w, c.0.h, c.0.gap, c.0.shift) == (t.w, t.h, t.gap, t.shift) && c.0.parts == t.parts
            })
            .map(|c| c.2.clone());
        let raster = known.unwrap_or_else(|| {
            let area = Rect::new(0, 0, size[0] as i32, size[1] as i32);
            let own = Maker { clip: area, ..*self };
            // Parts that reach over an edge come in again on the other side.
            let mut nodes = Vec::new();
            for y in -1..=1 {
                for x in -1..=1 {
                    let at = Mat3([
                        scale[0],
                        0.0,
                        (x * area.width() + y * shift) as f64,
                        0.0,
                        scale[1],
                        (y * area.height()) as f64,
                        0.0,
                        0.0,
                        1.0,
                    ]);
                    nodes.extend(own.list(&t.parts, &at, &[], false));
                    if shift != 0 && y != 0 {
                        // A row far to one side leaves room on the other.
                        let far = if y * shift > 0 { -2 } else { 2 };
                        let mut more = at;
                        more.0[2] = (far * area.width() + y * shift) as f64;
                        if x == 0 {
                            nodes.extend(own.list(&t.parts, &more, &[], false));
                        }
                    }
                }
            }
            let r = Arc::new(sheet(&nodes, area, self.depth == Depth::F32));
            let mut c = lock();
            c.insert(0, (Arc::new(t.clone()), size, r.clone()));
            c.truncate(24);
            r
        });
        Some(Ink::Tile(raster, back, shift, samples))
    }
    /// The parts one look is drawn with.
    fn parts(&self, o: &Object, l: &Look, p: &BezPath, m: &Mat3) -> Vec<Part> {
        let tile = |t: &Pattern, m: &Mat3| self.tile(t, m);
        match l.pen() {
            Some(pen) if pen.brush.is_some() => {
                let width = if pen.fixed {
                    pen.width / scale_of(m).max(1e-9)
                } else {
                    pen.width
                };
                crate::ink::filled(l, p, pen, width)
                    .iter()
                    .filter_map(|(p, l)| part(o, l, p, m, &tile, self.clip))
                    .collect()
            }
            _ => part(o, l, p, m, &tile, self.clip).into_iter().collect(),
        }
    }
    /// Draw a finished node and run the filters over all of it.
    fn filter(&self, n: &mut Node) {
        let mut list: Vec<effects::Effect> = Vec::new();
        for e in n.of.effects.iter().filter(|e| e.on) {
            if let What::Pixels(e) = &e.what {
                let mut e = e.clone();
                e.enabled = true;
                e.validate();
                list.push(e);
            }
        }
        if list.is_empty() || n.area.is_empty() {
            return;
        }
        // What lies outside the clip can still throw its shadow into it.
        let reach: i32 = list.iter().map(effects::Effect::reach).sum();
        let area = n.area.intersect(&self.clip.grow(reach));
        if area.is_empty() {
            n.area = area;
            return;
        }
        let hdr = self.depth == Depth::F32;
        let whole = Node {
            of: n.of.clone(),
            m: n.m,
            area: n.area,
            body: std::mem::replace(&mut n.body, Body::Parts(Vec::new())),
            clip: None,
            mask: None,
        };
        let r = sheet_of(area, |px, x0, y0, pen| paint(&whole, px, 1.0, x0, y0, pen, hdr));
        let map = TileMap::generate(self.depth, area, |x, y| {
            yarumi_document::composite::unpremultiply(r.data[((y - area.y0) * area.width() + x - area.x0) as usize])
        });
        let done = effects::render(&map, &list, self.clip.grow(reach), self.depth);
        n.area = done.bounds();
        n.body = Body::Done(done);
    }
    /// `solid` objects count by their outlines alone, as clips.
    fn make(&self, o: &Arc<Object>, around: &Mat3, old: Option<&Arc<Node>>, solid: bool) -> Arc<Node> {
        let m = around.then_after(&mat(&o.xform));
        if let Some(n) = old.filter(|n| Arc::ptr_eq(&n.of, o) && n.m == m) {
            return n.clone();
        }
        let none = Rect::new(0, 0, 0, 0);
        let mut area = none;
        let body = match &o.kind {
            Kind::Group(_) if o.combine.is_none() => {
                let c = crate::make::held(o);
                let before = match old.map(|n| &n.body) {
                    Some(Body::Group(v)) => &v[..],
                    _ => &[],
                };
                let v: Vec<_> = match &geometry::copies(o)[..] {
                    [one] if *one == kurbo::Affine::IDENTITY => self.list(&c, &m, before, solid),
                    many => many
                        .iter()
                        .flat_map(|k| self.list(&c, &m.then_after(&mat(&k.as_coeffs())), &[], solid))
                        .collect(),
                };
                area = v.iter().fold(none, |a, n| a.union(&n.area));
                Body::Group(v)
            }
            Kind::Picture(p) if !solid => {
                let image = match old.map(|n| (&n.of.kind, &n.body)) {
                    Some((Kind::Picture(q), Body::Picture { image, .. })) if Arc::ptr_eq(&q.data, &p.data) => {
                        Some(image.clone())
                    }
                    _ => decode(&p.data).map(|mut r| {
                        (self.tint)(&mut r.data);
                        // Premultiplied, so that mixing neighbours is right.
                        r.data
                            .iter_mut()
                            .for_each(|p| *p = [p[0] * p[3], p[1] * p[3], p[2] * p[3], p[3]]);
                        Arc::new(r)
                    }),
                };
                let to = image
                    .as_ref()
                    .map(|i| m.then_after(&Mat3::scale(p.w / i.width as f64, p.h / i.height as f64)));
                let frame = Lines::new(&geometry::path(o).unwrap_or_default(), &m);
                match (image, to.and_then(|t| t.inverse()), frame) {
                    (Some(image), Some(back), Some(frame)) => {
                        area = frame.area;
                        // Shrunk pictures need several samples per pixel.
                        let step = (scale_of(&back).ceil() as i32).clamp(1, 16);
                        Body::Picture {
                            image,
                            back,
                            step,
                            frame,
                        }
                    }
                    _ => Body::Parts(Vec::new()),
                }
            }
            _ => {
                let p = geometry::path(o).unwrap_or_default();
                let look = [Look {
                    place: Place::Fill {
                        evenodd: geometry::evenodd(o),
                    },
                    ..Look::fill(Paint::Flat([1.0; 4]))
                }];
                let looks = if solid { &look[..] } else { &o.looks[..] };
                let v: Vec<Part> = looks
                    .iter()
                    .filter(|l| l.on && l.opacity > 0.0)
                    .flat_map(|l| self.parts(o, l, &p, &m))
                    .collect();
                area = v.iter().fold(none, |a, p| a.union(&p.lines.area));
                Body::Parts(v)
            }
        };
        let clip = o
            .clip
            .as_ref()
            .map(|c| self.make(c, &m, old.and_then(|n| n.clip.as_ref()), true));
        let mask = o
            .mask
            .as_ref()
            .map(|c| self.make(c, &m, old.and_then(|n| n.mask.as_ref()), false));
        if !o.visible || o.opacity <= 0.0 {
            area = none;
        }
        let mut n = Node {
            of: o.clone(),
            m,
            area,
            body,
            clip,
            mask,
        };
        if !solid {
            self.filter(&mut n);
        }
        for c in n.clip.iter().chain(&n.mask) {
            n.area = n.area.intersect(&c.area);
        }
        Arc::new(n)
    }
    fn list(&self, new: &[Arc<Object>], m: &Mat3, old: &[Arc<Node>], solid: bool) -> Vec<Arc<Node>> {
        let by: HashMap<ObjectId, &Arc<Node>> = old.iter().map(|n| (n.of.id, n)).collect();
        new.par_iter()
            .map(|o| self.make(o, m, by.get(&o.id).copied(), solid))
            .collect()
    }
}

/// Collect the areas in which two versions can look different.
fn changed(a: &[Arc<Node>], b: &[Arc<Node>], out: &mut Vec<Rect>) {
    let same = |(x, y): &(&Arc<Node>, &Arc<Node>)| Arc::ptr_eq(x, y);
    let head = a.iter().zip(b).take_while(same).count();
    let (a, b) = (&a[head..], &b[head..]);
    let tail = a.iter().rev().zip(b.iter().rev()).take_while(same).count();
    let (a, b) = (&a[..a.len() - tail], &b[..b.len() - tail]);
    if a.len() != b.len() {
        out.extend(a.iter().chain(b).map(|n| n.area));
        return;
    }
    for (x, y) in a.iter().zip(b).filter(|p| !same(p)) {
        if let (Body::Group(p), Body::Group(q)) = (&x.body, &y.body)
            && x.m == y.m
            && (x.of.visible, x.of.opacity, x.of.blend) == (y.of.visible, y.of.opacity, y.of.blend)
            && x.of.effects.is_empty()
            && y.of.effects.is_empty()
            && x.of.clip == y.of.clip
            && x.of.mask == y.of.mask
        {
            changed(p, q, out);
        } else {
            out.extend([x.area, y.area]);
        }
    }
}

/// Coverage of one tile, with room for the running sums.
struct Cover {
    sum: Vec<f32>,
    /// Rows and columns in use, as half-open ranges.
    rows: (usize, usize),
    cols: (usize, usize),
}
const W: usize = TILE + 2;

impl Cover {
    fn new() -> Self {
        Self {
            sum: vec![0.0; W * TILE],
            rows: (0, 0),
            cols: (0, 0),
        }
    }
    /// Exact covered areas, turned into 0..1; returns false when nothing is covered.
    fn fill(&mut self, l: &Lines, evenodd: bool, x0: i32, y0: i32) -> bool {
        let t = TILE as i32;
        let r = l.area.intersect(&Rect::new(x0, y0, x0 + t, y0 + t));
        if r.is_empty() {
            return false;
        }
        self.rows = ((r.y0 - y0) as usize, (r.y1 - y0) as usize);
        self.cols = ((r.x0 - x0) as usize, (r.x1 - x0) as usize);
        for y in self.rows.0..self.rows.1 {
            self.sum[y * W..(y + 1) * W].fill(0.0);
        }
        let (ox, oy) = (x0 as f32, y0 as f32);
        for e in &l.edges {
            self.edge(e[0] - ox, e[1] - oy, e[2] - ox, e[3] - oy);
        }
        for y in self.rows.0..self.rows.1 {
            let row = &mut self.sum[y * W..(y + 1) * W];
            let mut acc = 0.0f32;
            for v in &mut row[..self.cols.1] {
                acc += *v;
                *v = if evenodd {
                    let r = acc.abs() % 2.0;
                    if r > 1.0 { 2.0 - r } else { r }
                } else {
                    acc.abs().min(1.0)
                };
            }
        }
        true
    }
    fn edge(&mut self, xa: f32, ya: f32, xb: f32, yb: f32) {
        let (dir, xa, ya, xb, yb) = if ya < yb {
            (1.0, xa, ya, xb, yb)
        } else {
            (-1.0, xb, yb, xa, ya)
        };
        let (top, bottom) = (self.rows.0 as f32, self.rows.1 as f32);
        if yb <= top || ya >= bottom {
            return;
        }
        let slope = (xb - xa) / (yb - ya);
        let right = TILE as f32;
        let at = |y: f32| {
            if y <= ya {
                xa
            } else if y >= yb {
                xb
            } else {
                xa + (y - ya) * slope
            }
        };
        // Split where the edge crosses the tile's sides; what is left of it still covers everything to its right.
        let (from, to) = (ya.max(top), yb.min(bottom));
        let mut cuts = [from, to, to, to];
        if slope != 0.0 {
            let c = [0.0, right].map(|x| (ya + (x - xa) / slope).clamp(from, to));
            cuts = [from, c[0].min(c[1]), c[0].max(c[1]), to];
        }
        for w in cuts.windows(2).filter(|w| w[1] > w[0]) {
            let (x0, x1) = (at(w[0]), at(w[1]));
            let mid = (x0 + x1) / 2.0;
            if mid >= right {
                continue;
            }
            if mid <= 0.0 {
                self.inside(0.0, w[0], 0.0, w[1], dir);
            } else {
                self.inside(x0.clamp(0.0, right), w[0], x1.clamp(0.0, right), w[1], dir);
            }
        }
    }
    /// An edge within the tile, going down.
    fn inside(&mut self, xa: f32, ya: f32, xb: f32, yb: f32, dir: f32) {
        let slope = (xb - xa) / (yb - ya);
        let mut x = xa;
        for y in ya as usize..(yb.ceil() as usize).min(TILE) {
            let row = &mut self.sum[y * W..(y + 1) * W];
            let dy = ((y + 1) as f32).min(yb) - (y as f32).max(ya);
            if dy <= 0.0 {
                continue;
            }
            let next = (x + slope * dy).clamp(0.0, TILE as f32);
            let d = dy * dir;
            let (l, r) = if x < next { (x, next) } else { (next, x) };
            let first = l.floor();
            let i = first as usize;
            let last = r.ceil();
            if last <= first + 1.0 {
                let mid = (l + r) / 2.0 - first;
                row[i] += d - d * mid;
                row[i + 1] += d * mid;
            } else {
                // Spread over the pixels it crosses, by the area left of the edge in each.
                let s = 1.0 / (r - l);
                let a = first + 1.0 - l;
                let a0 = 0.5 * s * a * a;
                let b = r - last + 1.0;
                let am = 0.5 * s * b * b;
                row[i] += d * a0;
                let n = (last - first) as usize;
                if n == 2 {
                    row[i + 1] += d * (1.0 - a0 - am);
                } else {
                    let a1 = s * (1.5 - (l - first));
                    row[i + 1] += d * (a1 - a0);
                    for v in &mut row[i + 2..i + n - 1] {
                        *v += d * s;
                    }
                    let a2 = a1 + (n as f32 - 3.0) * s;
                    row[i + n - 1] += d * (1.0 - a2 - am);
                }
                row[i + n] += d * am;
            }
            x = next;
        }
    }
}

struct Sheets {
    cover: Cover,
    limit: Cover,
}
impl Sheets {
    fn new() -> Self {
        Self {
            cover: Cover::new(),
            limit: Cover::new(),
        }
    }
}

/// Draw something tile by tile into one premultiplied picture of an area.
fn sheet_of(area: Rect, f: impl Fn(&mut [Rgba], i32, i32, &mut Sheets) + Sync) -> Raster {
    let t = TILE as i32;
    let mut out = Raster::new(area.width() as u32, area.height() as u32);
    let done: Vec<_> = area
        .tiles()
        .collect::<Vec<_>>()
        .into_par_iter()
        .map_init(Sheets::new, |pen, c| {
            let mut px = vec![[0.0f32; 4]; TILE * TILE];
            f(&mut px, c.0 * t, c.1 * t, pen);
            (c, px)
        })
        .collect();
    for (c, px) in done {
        let (x0, y0) = (c.0 * t, c.1 * t);
        let r = area.intersect(&Rect::new(x0, y0, x0 + t, y0 + t));
        for y in r.y0..r.y1 {
            let from = ((y - y0) * t + r.x0 - x0) as usize;
            let to = ((y - area.y0) * area.width() + r.x0 - area.x0) as usize;
            let n = r.width() as usize;
            out.data[to..to + n].copy_from_slice(&px[from..from + n]);
        }
    }
    out
}
fn sheet(nodes: &[Arc<Node>], area: Rect, hdr: bool) -> Raster {
    sheet_of(area, |px, x0, y0, pen| {
        nodes.iter().for_each(|n| draw(n, px, x0, y0, pen, hdr))
    })
}
/// A straight colour out of a pattern that repeats without end.
fn tiled(r: &Raster, shift: i32, samples: i32, back: &Mat3, x: i32, y: i32) -> Rgba {
    let (w, h) = (r.width as i32, r.height as i32);
    let mut c = [0.0f32; 4];
    for i in 0..samples * samples {
        let sub = |v: i32| (v as f64 + 0.5) / samples as f64;
        let q = back.apply(x as f64 + sub(i % samples), y as f64 + sub(i / samples));
        let (fx, fy) = (q.0 - 0.5, q.1 - 0.5);
        // Sampling exactly on a pixel must not take a trace of its neighbour.
        let snap = |v: f64| if (v - v.round()).abs() < 1e-6 { v.round() } else { v };
        let (fx, fy) = (snap(fx), snap(fy));
        let (kx, ky) = ((fx - fx.floor()) as f32, (fy - fy.floor()) as f32);
        for (dx, dy, k) in [
            (0, 0, (1.0 - kx) * (1.0 - ky)),
            (1, 0, kx * (1.0 - ky)),
            (0, 1, (1.0 - kx) * ky),
            (1, 1, kx * ky),
        ] {
            if k <= 0.0 {
                continue;
            }
            let (px, py) = (fx.floor() as i64 + dx, fy.floor() as i64 + dy);
            let row = py.div_euclid(h as i64);
            let px = (px - row * shift as i64).rem_euclid(w as i64);
            let s = r.data[(py.rem_euclid(h as i64) * w as i64 + px) as usize];
            (0..4).for_each(|n| c[n] += s[n] * k);
        }
    }
    let n = (samples * samples) as f32;
    yarumi_document::composite::unpremultiply(c.map(|v| v / n))
}

/// Mix one tile-sized sheet onto another.
fn lay(to: &mut [Rgba], from: &[Rgba], opacity: f32, mode: BlendMode, hdr: bool) {
    for (o, s) in to.iter_mut().zip(from).filter(|(_, s)| s[3] > 0.0) {
        let c = [s[0] / s[3], s[1] / s[3], s[2] / s[3]];
        *o = blend::over(*o, c, s[3] * opacity, mode, false, hdr);
    }
}

fn draw(n: &Node, out: &mut [Rgba], x0: i32, y0: i32, pen: &mut Sheets, hdr: bool) {
    let t = TILE as i32;
    if n.area.intersect(&Rect::new(x0, y0, x0 + t, y0 + t)).is_empty() {
        return;
    }
    let o = &n.of;
    let several = !matches!(&n.body, Body::Parts(p) if p.len() == 1) && !matches!(n.body, Body::Done(_));
    let alone = n.clip.is_some() || n.mask.is_some() || o.blend != BlendMode::Normal || (o.opacity < 1.0 && several);
    if !alone {
        return paint(n, out, o.opacity, x0, y0, pen, hdr);
    }
    let clear = || vec![[0.0f32; 4]; TILE * TILE];
    let mut own = clear();
    paint(n, &mut own, 1.0, x0, y0, pen, hdr);
    for (by, bright) in [(&n.clip, false), (&n.mask, true)] {
        let Some(c) = by else { continue };
        let mut m = clear();
        draw(c, &mut m, x0, y0, pen, hdr);
        for (p, m) in own.iter_mut().zip(m) {
            // The weights the SVG standard names; `m` is premultiplied already.
            let k = if bright {
                0.2125 * m[0] + 0.7154 * m[1] + 0.0721 * m[2]
            } else {
                m[3]
            };
            *p = p.map(|v| v * k.clamp(0.0, 1.0));
        }
    }
    lay(out, &own, o.opacity.clamp(0.0, 1.0), o.blend, hdr);
}

fn paint(n: &Node, out: &mut [Rgba], opacity: f32, x0: i32, y0: i32, pen: &mut Sheets, hdr: bool) {
    match &n.body {
        Body::Group(c) => c.iter().for_each(|n| draw(n, out, x0, y0, pen, hdr)),
        Body::Done(t) => {
            let at = (x0.div_euclid(TILE as i32), y0.div_euclid(TILE as i32));
            let Some(t) = t.tiles.get(&at) else { return };
            for (i, o) in out.iter_mut().enumerate() {
                let s = t.pixels.get(i);
                let a = s[3] * opacity;
                if a > 0.0 {
                    let k = 1.0 - a;
                    *o = [
                        s[0] * a + o[0] * k,
                        s[1] * a + o[1] * k,
                        s[2] * a + o[2] * k,
                        a + o[3] * k,
                    ];
                }
            }
        }
        Body::Parts(parts) => {
            for p in parts {
                if !pen.cover.fill(&p.lines, p.evenodd, x0, y0) {
                    continue;
                }
                let limit = p
                    .limit
                    .as_ref()
                    .map(|(l, evenodd, outside)| (pen.limit.fill(l, *evenodd, x0, y0).then_some(&pen.limit), *outside));
                let c = &pen.cover;
                for y in c.rows.0..c.rows.1 {
                    for x in c.cols.0..c.cols.1 {
                        let mut a = c.sum[y * W + x];
                        if a < 1.0 / 512.0 {
                            continue;
                        }
                        if let Some((l, outside)) = &limit {
                            let k = l.map_or(0.0, |l| {
                                let r = (l.rows.0..l.rows.1).contains(&y) && (l.cols.0..l.cols.1).contains(&x);
                                if r { l.sum[y * W + x] } else { 0.0 }
                            });
                            a *= if *outside { 1.0 - k } else { k };
                        }
                        let s = match &p.ink {
                            Ink::Flat(c) => *c,
                            Ink::Ramp(r, back) => {
                                let q = back.apply((x0 + x as i32) as f64 + 0.5, (y0 + y as i32) as f64 + 0.5);
                                r.eval(q.0, q.1)
                            }
                            Ink::Net(n) => n.at(x0 + x as i32, y0 + y as i32),
                            Ink::Tile(r, back, shift, n) => tiled(r, *shift, *n, back, x0 + x as i32, y0 + y as i32),
                        };
                        let a = a * s[3] * p.opacity * opacity;
                        let o = &mut out[y * TILE + x];
                        let k = 1.0 - a;
                        *o = [
                            s[0] * a + o[0] * k,
                            s[1] * a + o[1] * k,
                            s[2] * a + o[2] * k,
                            a + o[3] * k,
                        ];
                    }
                }
            }
        }
        Body::Picture {
            image,
            back,
            step,
            frame,
        } => {
            if !pen.cover.fill(frame, false, x0, y0) {
                return;
            }
            let r = n.area.intersect(&Rect::new(x0, y0, x0 + TILE as i32, y0 + TILE as i32));
            let (w, h) = (image.width as i32, image.height as i32);
            let part = 1.0 / (step * step) as f32;
            for y in r.y0..r.y1 {
                for x in r.x0..r.x1 {
                    let mut c = [0.0f32; 4];
                    for i in 0..step * step {
                        let sub = |v: i32| (v as f64 + 0.5) / *step as f64;
                        let q = back.apply(x as f64 + sub(i % step), y as f64 + sub(i / step));
                        let (fx, fy) = (q.0 - 0.5, q.1 - 0.5);
                        let (ix, iy) = (fx.floor() as i32, fy.floor() as i32);
                        let (kx, ky) = ((fx - fx.floor()) as f32, (fy - fy.floor()) as f32);
                        for (dx, dy, k) in [
                            (0, 0, (1.0 - kx) * (1.0 - ky)),
                            (1, 0, kx * (1.0 - ky)),
                            (0, 1, (1.0 - kx) * ky),
                            (1, 1, kx * ky),
                        ] {
                            let (px, py) = (ix + dx, iy + dy);
                            // The edge itself is cut by the frame, not faded.
                            let s = image.data[(py.clamp(0, h - 1) * w + px.clamp(0, w - 1)) as usize];
                            (0..4).for_each(|n| c[n] += s[n] * k * part);
                        }
                    }
                    let cover = pen.cover.sum[(y - y0) as usize * W + (x - x0) as usize] * opacity;
                    if c[3] > 0.0 {
                        let o = &mut out[((y - y0) * TILE as i32 + x - x0) as usize];
                        let k = 1.0 - c[3] * cover;
                        *o = std::array::from_fn(|n| c[n] * cover + o[n] * k);
                    }
                }
            }
        }
    }
}

/// Draw a vector layer. `tiles` are the pixels made with `source.drawn`; what did not change is taken from there.
pub fn render(source: &Source, art: &Art, tiles: &TileMap, clip: Rect, depth: Depth, tint: Tint) -> (TileMap, Drawn) {
    let old = source
        .drawn
        .0
        .clone()
        .and_then(|d| d.downcast::<Scene>().ok())
        .filter(|s| s.depth == depth && s.clip == clip && s.xform == source.xform);
    let before = old.as_ref().map_or(&[][..], |s| &s.nodes[..]);
    let nodes = Maker { tint, clip, depth }.list(&art.objects, &source.xform, before, false);
    let mut areas = Vec::new();
    changed(before, &nodes, &mut areas);
    let dirty: BTreeSet<_> = areas.iter().flat_map(|a| a.intersect(&clip).tiles()).collect();
    let hdr = depth == Depth::F32;
    let new: Vec<_> = dirty
        .into_par_iter()
        .map_init(
            || (Sheets::new(), vec![[0.0f32; 4]; TILE * TILE]),
            |(pen, px), c| {
                let (x0, y0) = (c.0 * TILE as i32, c.1 * TILE as i32);
                px.fill([0.0; 4]);
                nodes.iter().for_each(|n| draw(n, px, x0, y0, pen, hdr));
                px.iter_mut()
                    .for_each(|p| *p = yarumi_document::composite::unpremultiply(*p));
                (c, Tile::new(Pixels::from_f32(depth, px)))
            },
        )
        .collect();
    let mut out = if old.is_some() {
        tiles.clone()
    } else {
        TileMap::default()
    };
    out.set(new);
    let scene = Scene {
        nodes,
        xform: source.xform,
        clip,
        depth,
    };
    (out, Drawn(Some(Arc::new(scene))))
}

#[cfg(test)]
mod tests {
    use super::*;
    use yarumi_document::art::{Figure, Picture, Ramp, Stop};

    const CLIP: Rect = Rect {
        x0: 0,
        y0: 0,
        x1: 600,
        y1: 600,
    };

    fn source(xform: Mat3) -> Source {
        Source {
            kind: crate::ART.into(),
            spec: Default::default(),
            xform,
            stale: false,
            art: None,
            drawn: Default::default(),
        }
    }
    fn show(a: &Art) -> TileMap {
        render(
            &source(Mat3::IDENTITY),
            a,
            &TileMap::default(),
            CLIP,
            Depth::F32,
            &|_| {},
        )
        .0
    }
    fn sq(x: f64, y: f64, w: f64, c: Rgba) -> Object {
        let mut o = Object::new(Kind::Shape(Figure::Rect {
            w,
            h: w,
            corners: Default::default(),
        }));
        o.xform[4] = x;
        o.xform[5] = y;
        o.looks.push(Look::fill(Paint::Flat(c)));
        o
    }
    fn total(t: &TileMap) -> f64 {
        t.to_raster(CLIP).data.iter().map(|p| p[3] as f64).sum()
    }
    const RED: Rgba = [1.0, 0.0, 0.0, 1.0];
    const BLUE: Rgba = [0.0, 0.0, 1.0, 1.0];

    /// Across tile borders and at any slope, the coverage adds up to the exact area.
    #[test]
    fn coverage_is_the_exact_area() {
        for (figure, area) in [
            (
                Figure::Rect {
                    w: 300.25,
                    h: 301.5,
                    corners: Default::default(),
                },
                300.25 * 301.5,
            ),
            (
                Figure::Polygon {
                    r: 200.0,
                    sides: 3,
                    inner: 1.0,
                },
                3.0 * 3f64.sqrt() / 4.0 * 200.0 * 200.0,
            ),
            (
                Figure::Polygon {
                    r: 150.0,
                    sides: 7,
                    inner: 0.4,
                },
                7.0 * 150.0 * 60.0 * (std::f64::consts::PI / 7.0).sin(),
            ),
        ] {
            let mut o = Object::new(Kind::Shape(figure));
            o.looks.push(Look::fill(Paint::Flat(RED)));
            (o.xform[4], o.xform[5]) = (100.3, 90.7);
            let mut a = Art::default();
            a.add(o, None);
            let got = total(&show(&a));
            assert!((got - area).abs() < area * 2e-4, "{got} {area}");
        }
    }

    #[test]
    fn looks_clips_masks_and_opacity() {
        let mut a = Art::default();
        let mut o = sq(100.0, 100.0, 100.0, RED);
        // An inside stroke does not grow the shape; an outside one leaves the inside alone.
        o.looks.push(Look::stroke(
            Paint::Flat(BLUE),
            Pen {
                width: 10.0,
                side: Side::Inside,
                ..Default::default()
            },
        ));
        let id = a.add(o, None);
        let t = show(&a);
        assert_eq!(total(&t), 10000.0);
        assert_eq!((t.get(105, 150), t.get(111, 150)), (BLUE, RED));
        if let Place::Stroke(p) = &mut a.get_mut(id).unwrap().looks[1].place {
            p.side = Side::Outside;
        }
        let t = show(&a);
        assert_eq!((t.get(95, 150), t.get(101, 150)), (BLUE, RED));
        assert!((total(&t) - 14400.0).abs() < 1.0);
        // Fill and stroke fade together, not one through the other.
        a.get_mut(id).unwrap().opacity = 0.5;
        assert_eq!(show(&a).get(95, 150), [0.0, 0.0, 1.0, 0.5]);
        let o = a.get_mut(id).unwrap();
        o.opacity = 1.0;
        o.looks.truncate(1);
        // In the object's own coordinates.
        o.clip = Some(Arc::new(sq(50.0, 0.0, 100.0, BLUE)));
        assert_eq!(total(&show(&a)), 5000.0);
        a.get_mut(id).unwrap().mask = Some(Arc::new(sq(0.0, 0.0, 100.0, [0.5, 0.5, 0.5, 1.0])));
        assert!((total(&show(&a)) - 2500.0).abs() < 1.0);
    }

    #[test]
    fn gradients_and_pictures_land_in_place() {
        let stop = |at, color| Stop { at, color };
        let mut o = sq(100.0, 0.0, 200.0, RED);
        o.looks[0].paint = Paint::Ramp(Ramp::between(
            [0.0, 0.0],
            [200.0, 0.0],
            vec![stop(0.0, RED), stop(1.0, BLUE)],
        ));
        let mut a = Art::default();
        a.add(o, None);
        let t = show(&a);
        assert!((t.get(100, 9)[0] - 0.9975).abs() < 1e-4 && (t.get(200, 9)[0] - 0.4975).abs() < 1e-4);
        let mut png = Vec::new();
        let px = image::RgbaImage::from_fn(2, 1, |x, _| image::Rgba([if x == 0 { 255 } else { 0 }, 255, 0, 255]));
        px.write_to(&mut std::io::Cursor::new(&mut png), image::ImageFormat::Png)
            .unwrap();
        let mut a = Art::default();
        a.add(
            Object::new(Kind::Picture(Picture {
                w: 40.0,
                h: 20.0,
                data: Arc::new(png),
            })),
            None,
        );
        let t = show(&a);
        assert_eq!(
            (t.get(5, 10), t.get(35, 10)),
            ([1.0, 1.0, 0.0, 1.0], [0.0, 1.0, 0.0, 1.0])
        );
        assert_eq!(t.get(45, 10)[3], 0.0);
    }

    /// Drawing only what changed gives the same pixels as drawing everything, and leaves other tiles alone.
    #[test]
    fn small_changes_redraw_little() {
        let mut a = Art::default();
        for i in 0..40 {
            let (x, y) = (i as f64 * 37.0 % 500.0, i as f64 * 91.0 % 500.0);
            let c = [i as f32 / 40.0, 0.5, 1.0, 0.7];
            a.add(sq(x + 0.3, y, 60.0, c), None);
        }
        let g = a.group(&[3, 4, 5]).unwrap();
        let mut s = source(Mat3::IDENTITY);
        let draw = |s: &Source, a: &Art, t: &TileMap| render(s, a, t, CLIP, Depth::U16, &|_| {});
        let (mut t, d) = draw(&s, &a, &TileMap::default());
        s.drawn = d;
        type Change = fn(&mut Art, ObjectId);
        let steps: [Change; 5] = [
            |a, _| a.get_mut(4).unwrap().xform[4] += 20.0,
            |a, _| drop(a.remove(20)),
            |a, g| a.get_mut(g).unwrap().opacity = 0.4,
            |a, _| a.objects.swap(2, 9),
            |a, g| a.get_mut(g).unwrap().visible = false,
        ];
        for (i, f) in steps.iter().enumerate() {
            f(&mut a, g);
            let (new, d) = draw(&s, &a, &t);
            s.drawn = d;
            let whole = draw(&source(Mat3::IDENTITY), &a, &TileMap::default()).0;
            assert_eq!(new.to_raster(CLIP).data, whole.to_raster(CLIP).data, "step {i}");
            let kept = new
                .tiles
                .iter()
                .filter(|(c, n)| t.tiles.get(c).is_some_and(|o| Arc::ptr_eq(o, n)));
            assert!(kept.count() > 0 || i > 1, "step {i} drew everything");
            t = new;
        }
    }

    #[test]
    fn patterns_repeat_exactly() {
        use yarumi_document::art::Tile as Pattern;
        // Red left half, 10 × 10, over a square at an odd place.
        let mut half = sq(0.0, 0.0, 10.0, RED);
        half.kind = Kind::Shape(Figure::Rect {
            w: 5.0,
            h: 10.0,
            corners: Default::default(),
        });
        let mut o = sq(103.0, 7.0, 300.0, BLUE);
        let mut p = Pattern {
            w: 10.0,
            h: 10.0,
            gap: [0.0; 2],
            shift: 0.0,
            parts: vec![Arc::new(half)],
            xform: yarumi_document::art::STILL,
        };
        let draw = |o: &mut Object, p: &Pattern| {
            o.looks[0].paint = Paint::Tile(Arc::new(p.clone()));
            let mut a = Art::default();
            a.add(o.clone(), None);
            show(&a)
        };
        let t = draw(&mut o, &p);
        assert_eq!(
            (t.get(103, 8), t.get(107, 8), t.get(108, 8)[3], t.get(273, 200)),
            (RED, RED, 0.0, RED)
        );
        assert_eq!(total(&t), 45000.0);
        // Every other row half a step to the right, and room between.
        p.shift = 0.5;
        let t = draw(&mut o, &p);
        assert_eq!((t.get(103, 8), t.get(103, 18)[3], t.get(108, 18)), (RED, 0.0, RED));
        assert_eq!(total(&t), 45000.0);
        (p.shift, p.gap) = (0.0, [10.0, 10.0]);
        assert_eq!(total(&draw(&mut o, &p)), 300.0 / 20.0 * 300.0 / 20.0 * 50.0);
        // A part over the edge comes in on the other side.
        p.gap = [0.0; 2];
        Arc::make_mut(&mut p.parts[0]).xform[4] = 8.0;
        let t = draw(&mut o, &p);
        assert_eq!((t.get(103, 8), t.get(106, 8)[3], t.get(111, 8)), (RED, 0.0, RED));
        // Turned it still covers half.
        p.xform = [0.8, 0.6, -0.6, 0.8, 3.0, 4.0];
        assert!((total(&draw(&mut o, &p)) - 45000.0).abs() < 400.0);
    }

    #[test]
    fn effects_reach_beyond_and_change_with_the_object() {
        use yarumi_document::art::Effect;
        use yarumi_document::effects::{Effect as Fx, EffectKind};
        let mut fx = Fx::new(EffectKind::DropShadow);
        fx.params = vec![180.0, 40.0, 0.0, 100.0];
        fx.colors[0] = [0.0, 0.0, 1.0];
        let mut o = sq(200.0, 200.0, 100.0, RED);
        o.effects.push(Effect {
            on: true,
            what: What::Pixels(fx),
        });
        let mut a = Art::default();
        let id = a.add(o, None);
        a.add(sq(10.0, 10.0, 20.0, BLUE), None);
        let mut s = source(Mat3::IDENTITY);
        let (t, d) = render(&s, &a, &TileMap::default(), CLIP, Depth::F32, &|_| {});
        // Light from the left, so the shadow lies to the right.
        assert_eq!((t.get(250, 250), t.get(330, 250), t.get(190, 250)[3]), (RED, BLUE, 0.0));
        s.drawn = d;
        a.get_mut(id).unwrap().xform[4] = 100.0;
        let (new, _) = render(&s, &a, &t, CLIP, Depth::F32, &|_| {});
        let whole = render(
            &source(Mat3::IDENTITY),
            &a,
            &TileMap::default(),
            CLIP,
            Depth::F32,
            &|_| {},
        )
        .0;
        assert_eq!(new.to_raster(CLIP).data, whole.to_raster(CLIP).data);
        // A clip cuts the shadow too.
        a.get_mut(id).unwrap().clip = Some(Arc::new(sq(0.0, 0.0, 120.0, RED)));
        assert_eq!(show(&a).get(230, 250)[3], 0.0);
        // A repeated group.
        let g = a.group(&[id]).unwrap();
        let x = a.get_mut(g).unwrap();
        x.effects.push(Effect {
            on: true,
            what: What::Repeat {
                x: 0.0,
                y: 150.0,
                angle: 0.0,
                scale: 1.0,
                copies: 2,
            },
        });
        let t = show(&a);
        assert_eq!((t.get(150, 250), t.get(150, 400), t.get(150, 550)), (RED, RED, RED));
    }
}
