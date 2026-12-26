//! The Vector Studio: artboards, aligning and snapping. Everything here is in the coordinates of the canvas, so that
//! objects of drawings with different transforms line up as they are seen.

use crate::art::{Board, change, duplicate};
use crate::params::{self as p, Param};
use crate::state::{App, Doc};
use crate::tools::{Drag, dist, drag_frame, hit};
use std::fmt::Write;
use std::sync::Arc;
use yarumi_document::art::{Figure, Kind, Look, Object, ObjectId, Paint};
use yarumi_document::kit::Artboard;
use yarumi_document::{Command, Document, LayerId, LayerKind, edit};
use yarumi_formats::{ExportOptions, FormatError};
use yarumi_ui::Label;
use yarumi_vector::align::{self, Edge, Hint, Of, Spread, Targets};
use yarumi_vector::geometry;
use yarumi_vector::kurbo::{Affine, Point, Rect, Vec2};

type P = (f64, f64);

/// What a drag snaps to, and what it is lying on right now.
pub struct Aim {
    to: Targets,
    hints: Vec<Hint>,
}

/// Which parts of a box snap: all of it, or only its first corner, for points.
pub const WHOLE: [[bool; 3]; 2] = [[true; 3]; 2];
const POINT: [[bool; 3]; 2] = [[true, false, false]; 2];

/// Sizes to start from: name, width, height and whether they are millimetres.
const SIZES: &[(&str, f64, f64, bool)] = &[
    ("Icon 24", 24.0, 24.0, false),
    ("Icon 48", 48.0, 48.0, false),
    ("App icon 512", 512.0, 512.0, false),
    ("App icon 1024", 1024.0, 1024.0, false),
    ("Logo", 1000.0, 1000.0, false),
    ("Social post", 1080.0, 1080.0, false),
    ("Social story", 1080.0, 1920.0, false),
    ("Social banner", 1500.0, 500.0, false),
    ("Web page", 1440.0, 900.0, false),
    ("Phone screen", 390.0, 844.0, false),
    ("Wallpaper Full HD", 1920.0, 1080.0, false),
    ("Wallpaper 4K", 3840.0, 2160.0, false),
    ("Business card 85 × 55 mm", 85.0, 55.0, true),
    ("A6 flyer", 105.0, 148.0, true),
    ("A5 flyer", 148.0, 210.0, true),
    ("A4 page", 210.0, 297.0, true),
    ("A4 certificate", 297.0, 210.0, true),
    ("A3 poster", 297.0, 420.0, true),
    ("A2 poster", 420.0, 594.0, true),
    ("US letter", 215.9, 279.4, true),
];
/// Space between new artboards.
const GAP: f64 = 80.0;

type Lying = Vec<(LayerId, Vec<ObjectId>)>;

pub struct SheetGrip {
    from: P,
    i: usize,
    handle: usize,
    /// The list before the drag, with the new artboard in it.
    was: Vec<Artboard>,
    new: bool,
    lying: Lying,
    moved: bool,
}

fn frame(b: &Artboard, more: f64) -> Rect {
    Rect::new(b.x, b.y, b.x + b.w, b.y + b.h).inflate(more, more)
}
fn corners(r: Rect) -> [P; 4] {
    [(r.x0, r.y0), (r.x1, r.y0), (r.x1, r.y1), (r.x0, r.y1)]
}
/// The box of an object as seen on the canvas.
fn seen(b: &Board, id: ObjectId) -> Option<Rect> {
    let m = b.to_canvas_affine();
    geometry::bounds(b.art.get(id)?, m * geometry::around(&b.art, id))
}

/// The objects lying on each artboard, by their middle. One lying on several goes with the first.
fn lying(doc: &Document, boards: &[Artboard]) -> Vec<Lying> {
    let mut out: Vec<Lying> = vec![Vec::new(); boards.len()];
    for (_, l) in doc.walk() {
        let Some(b) = Board::of(l).filter(|_| !l.locked) else {
            continue;
        };
        for o in &b.art.objects {
            let Some(c) = seen(&b, o.id).map(|r| r.center()) else {
                continue;
            };
            let Some(i) = boards.iter().position(|b| frame(b, 0.0).contains(c)) else {
                continue;
            };
            match out[i].last_mut().filter(|x| x.0 == l.id) {
                Some(x) => x.1.push(o.id),
                None => out[i].push((l.id, vec![o.id])),
            }
        }
    }
    out
}
/// Move objects of several drawings, or copies of them.
fn shift(doc: &mut Document, list: &Lying, d: Vec2, copy: bool) {
    for (id, objects) in list {
        let Some(b) = doc.layer(*id).and_then(Board::of) else {
            continue;
        };
        let (o, q) = (b.to_art((0.0, 0.0)), b.to_art((d.x, d.y)));
        let mut art = (*b.art).clone();
        let ids = if copy {
            duplicate(&mut art, objects)
        } else {
            objects.clone()
        };
        change(&mut art, &ids, Affine::translate((q.0 - o.0, q.1 - o.1)), false);
        put(doc, *id, art);
    }
}
fn put(doc: &mut Document, id: LayerId, art: yarumi_document::art::Art) {
    if let Some(LayerKind::Derived { source, .. }) = doc.layer_mut(id).map(|l| &mut l.kind) {
        source.art = Some(Arc::new(art));
        source.stale = true;
    }
}
/// Make the canvas large enough for every artboard with its bleed. Nothing outside the canvas is ever shown.
fn room(doc: &mut Document) -> Result<(), String> {
    let canvas = Rect::new(0.0, 0.0, doc.width as f64, doc.height as f64);
    let all = doc.boards.iter().fold(canvas, |r, b| r.union(frame(b, b.bleed)));
    if all != canvas {
        let r = yarumi_document::Rect::new(
            all.x0.floor() as i32,
            all.y0.floor() as i32,
            all.x1.ceil() as i32,
            all.y1.ceil() as i32,
        );
        edit::apply(doc, Command::Crop(r)).map_err(|e| e.to_string())?;
    }
    Ok(())
}
/// The right of everything there is.
fn next_place(doc: &Document) -> P {
    let last = doc.boards.iter().max_by(|a, b| (a.x + a.w).total_cmp(&(b.x + b.w)));
    last.map_or((0.0, 0.0), |b| (b.x + b.w + GAP, b.y))
}
fn free_title(boards: &[Artboard], from: &str) -> String {
    let taken = |n: &str| boards.iter().any(|b| b.name == n);
    if !from.is_empty() && !taken(from) {
        return from.into();
    }
    // "Artboard 1" goes on with "Artboard 2".
    let stem = from.trim_end_matches(|c: char| c.is_ascii_digit()).trim_end();
    let stem = if stem.is_empty() { "Artboard" } else { stem };
    let start = if from.is_empty() { 1 } else { 2 };
    (start..)
        .map(|i| format!("{stem} {i}"))
        .find(|n| !taken(n))
        .unwrap_or_default()
}
/// A name that every system takes as a file.
pub fn file_stem(name: &str) -> String {
    let t: String = name
        .chars()
        .map(|c| {
            if c.is_control() || "<>:\"/\\|?*".contains(c) {
                '-'
            } else {
                c
            }
        })
        .take(100)
        .collect();
    match t.trim().trim_end_matches('.') {
        "" => "Artboard".into(),
        t => t.into(),
    }
}

impl App {
    // ---- Snapping -----------------------------------------------------------------------------------------------

    fn targets(&self, skip: &[ObjectId], own: Option<usize>) -> Targets {
        let mut t = Targets::default();
        let Some(d) = self.d() else { return t };
        let doc = d.doc();
        let (w, h) = (doc.width as f64, doc.height as f64);
        for (level, at) in &d.guides {
            let far = if *level { w } else { h };
            t.lines[*level as usize].push(align::Mark {
                at: *at,
                from: 0.0,
                to: far,
                of: Of::Guide,
            });
        }
        t.add(Rect::new(0.0, 0.0, w, h), Of::Board);
        for (_, b) in doc.boards.iter().enumerate().filter(|b| Some(b.0) != own) {
            t.add(frame(b, 0.0), Of::Board);
            if b.safe > 0.0 && b.safe * 2.0 < b.w.min(b.h) {
                t.add(frame(b, -b.safe), Of::Board);
            }
        }
        let skip: std::collections::HashSet<ObjectId> = skip.iter().copied().collect();
        // Points beyond this would snap everywhere and slow the drag down.
        let mut points = 2000usize;
        for (_, l) in doc.walk().into_iter().filter(|(_, l)| l.visible) {
            let Some(b) = Board::of(l) else { continue };
            let own = d.layer().is_some_and(|a| a.id == l.id);
            let inside = d.inside.filter(|_| own).and_then(|g| b.art.get(g));
            let list = inside.map_or(&b.art.objects[..], |g| g.children());
            for o in list.iter().filter(|o| o.visible && !(own && skip.contains(&o.id))) {
                if let Some(r) = seen(&b, o.id) {
                    t.add(r, Of::Object);
                }
                if let Kind::Shape(Figure::Path(c)) = &o.kind {
                    let m = b.to_canvas_affine() * geometry::placed(&b.art, o.id);
                    for n in c.iter().flat_map(|c| &c.nodes).take(points) {
                        let q = m * Point::new(n.at[0], n.at[1]);
                        t.point([q.x, q.y]);
                        points -= 1;
                    }
                }
            }
        }
        t.grid = self.tool.grid.then_some(self.settings.grid.max(1.0) as f64);
        t
    }
    /// How far to move a box so that it lies on something near.
    pub fn snap_box(&mut self, r: Rect, edges: [[bool; 3]; 2], skip: &[ObjectId], own: Option<usize>) -> Vec2 {
        if !self.in_vector() || !self.settings.snapping || self.files.objects.loose {
            self.files.objects.aim = None;
            return Vec2::ZERO;
        }
        let aim = self.files.objects.aim.take();
        let to = aim.map_or_else(|| self.targets(skip, own), |a| a.to);
        let (d, hints) = align::snap(&to, r, edges, self.reach(self.settings.snap_reach as f64));
        self.files.objects.aim = Some(Aim { to, hints });
        d
    }
    pub fn snap_point(&mut self, p: P, skip: &[ObjectId]) -> P {
        let d = self.snap_box(Rect::new(p.0, p.1, p.0, p.1), POINT, skip, None);
        (p.0 + d.x, p.1 + d.y)
    }
    /// Which sides of an upright box move with a handle of its frame.
    pub fn snap_handle(&mut self, handle: usize, p: P, skip: &[ObjectId], own: Option<usize>) -> P {
        let (x, y) = (![4, 6].contains(&handle), ![5, 7].contains(&handle));
        let d = self.snap_box(
            Rect::new(p.0, p.1, p.0, p.1),
            [[x, false, false], [y, false, false]],
            skip,
            own,
        );
        (p.0 + d.x, p.1 + d.y)
    }

    // ---- Aligning -----------------------------------------------------------------------------------------------

    pub fn align_rows(&self) -> Param {
        let to = ["The chosen objects", "The artboard", "The object chosen last"];
        p::choice("align-to", "Align to", to, self.tool.opt("align-to") as usize)
    }
    pub fn align_command(&mut self, id: &str) {
        if id == "vec-spread" {
            let v = vec![
                p::choice("way", "Direction", ["Across", "Down"], 0),
                p::choice(
                    "how",
                    "Equal distances of",
                    [
                        "Gaps",
                        "Left or upper edges",
                        "Middles",
                        "Right or lower edges",
                        "Gaps of a size",
                    ],
                    0,
                ),
                p::hinted("gap", "Gap in pixels", "20", "Only for gaps of a size"),
            ];
            return self.ask("Space out objects", "Space out", v, |a, v| {
                let gap: f64 = v.text("gap").trim().replace(',', ".").parse().unwrap_or(f64::NAN);
                let how = match v.index("how") {
                    0 => Spread::Gaps,
                    1 => Spread::Starts,
                    2 => Spread::Centers,
                    3 => Spread::Ends,
                    _ if gap.is_finite() && gap.abs() < 1e6 => Spread::Fixed(gap),
                    _ => return Err("Give the gap as a number".into()),
                };
                a.spread_objects(v.index("way") == 1, how);
                Ok(())
            });
        }
        let edge = match id {
            "vec-align-left" => Edge::Left,
            "vec-align-middle" => Edge::Middle,
            "vec-align-right" => Edge::Right,
            "vec-align-top" => Edge::Top,
            "vec-align-center" => Edge::Center,
            "vec-align-bottom" => Edge::Bottom,
            "vec-spread-across" => return self.spread_objects(false, Spread::Gaps),
            _ => return self.spread_objects(true, Spread::Gaps),
        };
        let to = self.tool.opt("align-to") as usize;
        let (boards, canvas) = match self.d() {
            Some(d) => (d.doc().boards.clone(), d.doc().canvas()),
            None => return,
        };
        self.line_up("Align objects", |boxes, last| {
            let all = boxes.iter().copied().reduce(|a, b| a.union(b))?;
            // One object cannot be aligned to itself.
            let to = match to {
                2 if boxes.len() > 1 => boxes[last],
                0 if boxes.len() > 1 => all,
                _ => boards
                    .iter()
                    .map(|b| frame(b, 0.0))
                    .find(|r| r.contains(all.center()))
                    .unwrap_or(Rect::new(0.0, 0.0, canvas.x1 as f64, canvas.y1 as f64)),
            };
            Some(align::align(boxes, edge, to))
        });
    }
    fn spread_objects(&mut self, down: bool, how: Spread) {
        let least = if matches!(how, Spread::Fixed(_)) { 2 } else { 3 };
        self.line_up("Space out objects", |boxes, _| {
            (boxes.len() >= least).then(|| align::distribute(boxes, down, how))
        });
    }
    /// Move the chosen objects by what `f` finds for their boxes; it also learns which was chosen last.
    fn line_up(&mut self, name: &str, f: impl FnOnce(&[Rect], usize) -> Option<Vec<Vec2>>) {
        let Some(b) = self.board_open() else { return };
        self.change_objects(name, |art, ids| {
            let list: Vec<(ObjectId, Rect)> = art
                .outermost(ids)
                .into_iter()
                .filter_map(|i| Some((i, seen(&b, i)?)))
                .collect();
            let last = ids
                .last()
                .and_then(|l| list.iter().position(|x| x.0 == *l))
                .unwrap_or(0);
            let boxes: Vec<Rect> = list.iter().map(|x| x.1).collect();
            let by = f(&boxes, last).ok_or("Choose more objects first")?;
            let o = b.to_art((0.0, 0.0));
            for ((id, _), d) in list.iter().zip(by) {
                let q = b.to_art((d.x, d.y));
                change(art, &[*id], Affine::translate((q.0 - o.0, q.1 - o.1)), false);
            }
            Ok(ids.to_vec())
        });
    }

    // ---- Artboards ----------------------------------------------------------------------------------------------

    fn chosen_sheet(&self) -> Option<(usize, &Artboard)> {
        let d = self.d()?;
        let i = d.sheet?;
        Some((i, d.doc().boards.get(i)?))
    }
    /// Change the document as a whole; nothing happens if that fails.
    fn try_doc(&mut self, name: &str, f: impl FnOnce(&mut Document) -> Result<(), String>) -> bool {
        let Some(d) = self.d() else { return false };
        let mut doc = (**d.doc()).clone();
        match f(&mut doc) {
            Ok(()) => {
                self.edit_doc(name, |d| *d = doc);
                true
            }
            Err(e) => {
                self.fail(&e);
                false
            }
        }
    }
    fn choose_sheet(&mut self, i: Option<usize>) {
        if let Some(d) = self.dm() {
            d.sheet = i;
        }
        self.dirty.panels = true;
        self.dirty.overlay = true;
    }

    pub fn sheet_down(&mut self, at: P) {
        let near = self.reach(7.0);
        let chosen = self.chosen_sheet().map(|(i, b)| (i, corners(frame(b, 0.0))));
        let Some(d) = self.d() else { return };
        let doc = d.doc().clone();
        let mut g = SheetGrip {
            from: at,
            i: doc.boards.len(),
            handle: 2,
            was: doc.boards.clone(),
            new: false,
            lying: Vec::new(),
            moved: false,
        };
        let handle = chosen.map(|(i, q)| (i, hit(&q, at, near))).filter(|x| x.1 < 8);
        if let Some((i, h)) = handle {
            (g.i, g.handle) = (i, h);
        } else if let Some(i) = doc.boards.iter().rposition(|b| frame(b, 0.0).contains(Point::from(at))) {
            (g.i, g.handle) = (i, 8);
            if self.tool.on("sheet-with") {
                g.lying = lying(&doc, &doc.boards).swap_remove(i);
            }
            self.choose_sheet(Some(i));
        } else {
            g.new = true;
            let from = self.snap_point(at, &[]);
            g.from = from;
            g.was.push(Artboard {
                name: free_title(&doc.boards, ""),
                x: from.0,
                y: from.1,
                w: 0.0,
                h: 0.0,
                bleed: 0.0,
                safe: 0.0,
                outputs: Vec::new(),
            });
            self.choose_sheet(None);
        }
        self.tool.drag = Drag::Sheet(Box::new(g));
    }
    pub fn sheet_drag(&mut self, at: P, shift_key: bool, alt: bool) {
        let near = self.reach(3.0);
        let Drag::Sheet(g) = std::mem::replace(&mut self.tool.drag, Drag::None) else {
            return;
        };
        let mut g = g;
        if !g.moved && dist(at, g.from) < near {
            self.tool.drag = Drag::Sheet(g);
            return;
        }
        g.moved = true;
        let old = g.was[g.i].clone();
        let r = frame(&old, 0.0);
        let own = (!g.new).then_some(g.i);
        let new = if g.handle == 8 {
            let mut d = Vec2::new(at.0 - g.from.0, at.1 - g.from.1);
            if shift_key {
                if d.x.abs() > d.y.abs() { d.y = 0.0 } else { d.x = 0.0 }
            } else {
                d += self.snap_box(r + d, WHOLE, &[], own);
            }
            r + d
        } else {
            let to = self.snap_handle(g.handle, at, &[], own);
            let ratio = shift_key.then_some(if g.new { 1.0 } else { old.w / old.h });
            if g.new {
                let mut q = to;
                if shift_key {
                    let m = (to.0 - g.from.0).abs().max((to.1 - g.from.1).abs());
                    q = (
                        g.from.0 + m * (to.0 - g.from.0).signum(),
                        g.from.1 + m * (to.1 - g.from.1).signum(),
                    );
                }
                Rect::from_points(Point::from(g.from), Point::from(q))
            } else {
                let q = drag_frame(&corners(r), g.handle, g.from, to, ratio, alt, false);
                Rect::from_points(Point::from(q[0]), Point::from(q[2]))
            }
        };
        let new = new.round();
        let mut list = g.was.clone();
        let b = &mut list[g.i];
        (b.x, b.y) = (new.x0, new.y0);
        (b.w, b.h) = (new.width().max(1.0), new.height().max(1.0));
        let d = new.origin() - r.origin();
        if let Some(x) = self.dm() {
            x.ed.cancel_live();
            x.ed.edit_live(|doc| {
                doc.boards = list;
                shift(doc, &g.lying, d, false);
            });
        }
        self.choose_sheet(Some(g.i));
        self.tool.drag = Drag::Sheet(g);
    }
    pub fn sheet_drop(&mut self, g: &SheetGrip) {
        if !g.moved {
            return;
        }
        let name = match g.handle {
            8 => "Move artboard",
            _ if g.new => "Draw artboard",
            _ => "Change artboard",
        };
        if let Some(d) = self.dm() {
            d.ed.commit(name);
        }
        self.dirty.panels = true;
        self.outside_note();
    }
    fn outside_note(&mut self) {
        let Some((_, b)) = self.chosen_sheet() else { return };
        let r = frame(b, 0.0);
        let Some(c) = self.d().map(|d| d.doc().canvas()) else {
            return;
        };
        if r.x0 < 0.0 || r.y0 < 0.0 || r.x1 > c.x1 as f64 || r.y1 > c.y1 as f64 {
            self.say("Part of this artboard lies outside the canvas and stays empty; \"Fit the canvas\" makes room");
        }
    }

    pub fn sheet_params(&self) -> (String, Vec<Param>) {
        let list = self.d().map_or(&[][..], |d| &d.doc().boards[..]);
        let sizes = ["New from a size…"].into_iter().chain(SIZES.iter().map(|s| s.0));
        let mut v = vec![p::choice("s-add", "", sizes, 0)];
        if list.is_empty() {
            v.push(p::note(
                "Draw an artboard on the canvas. Each one can be exported as a file of its own, with everything lying in it.",
            ));
            v.push(p::button("sheet-canvas", "Artboard as large as the canvas"));
            return ("Artboards".into(), v);
        }
        let names = ["None chosen".to_string()]
            .into_iter()
            .chain(list.iter().enumerate().map(|(i, b)| format!("{}. {}", i + 1, b.name)));
        let now = self.chosen_sheet();
        v.push(p::choice("s-choose", "Artboard", names, now.map_or(0, |n| n.0 + 1)));
        if let Some((i, b)) = now {
            v.push(p::text("s-name", "Name", &b.name));
            for (id, label, n) in [
                ("s-x", "X", b.x),
                ("s-y", "Y", b.y),
                ("s-w", "Width", b.w),
                ("s-h", "Height", b.h),
            ] {
                v.push(p::number(id, label, crate::art::short(n)));
            }
            v.push(p::button("sheet-turn", "Swap width and height"));
            let dpi = self.d().map_or(72.0, |d| d.doc().dpi) as f64;
            v.push(p::number("s-bleed", "Bleed", crate::art::short(b.bleed)));
            v.push(p::number("s-safe", "Safe margin", crate::art::short(b.safe)));
            v.push(p::note(&format!(
                "{:.1} × {:.1} mm at {dpi:.0} dpi. Sizes are in pixels; 3 mm are {:.0}.",
                b.w / dpi * 25.4,
                b.h / dpi * 25.4,
                3.0 / 25.4 * dpi
            )));
            crate::deliver::params(&b.outputs, &self.open_groups, &mut v);
            v.push(p::button("sheet-back", "Add a background"));
            v.push(p::button("sheet-duplicate", "Duplicate with its objects"));
            if i > 0 {
                v.push(p::button("sheet-earlier", "Earlier in the order"));
            }
            if i + 1 < list.len() {
                v.push(p::button("sheet-later", "Later in the order"));
            }
            v.push(p::button("sheet-delete", "Delete the artboard only"));
        }
        self.icon_params(&mut v);
        v.push(p::title("All artboards"));
        v.push(p::button("sheet-arrange", "Arrange in rows…"));
        v.push(p::button("sheet-room", "Fit the canvas"));
        v.push(p::button("sheet-export", "Export artboards…"));
        ("Artboards".into(), v)
    }
    pub fn sheet_param(&mut self, id: &str, v: f32, text: &str) {
        self.dirty.panels = true;
        if id.starts_with("sheet-") {
            return self.sheet_command(id);
        }
        if self.icon_param(id, v) {
            return;
        }
        if id.starts_with("out") {
            let Some((i, b)) = self.chosen_sheet() else { return };
            let mut list = b.outputs.clone();
            if self.change_outputs(&mut list, id, v, text) {
                self.edit_doc("Change what is exported", |d| d.boards[i].outputs = list);
            }
            return;
        }
        match id {
            "s-add" => {
                let Some(s) = (v as usize).checked_sub(1).and_then(|i| SIZES.get(i)) else {
                    return;
                };
                let dpi = self.d().map_or(72.0, |d| d.doc().dpi) as f64;
                let k = if s.3 { dpi / 25.4 } else { 1.0 };
                self.new_sheet(s.0, (s.1 * k).round(), (s.2 * k).round());
            }
            "s-choose" => self.choose_sheet((v as usize).checked_sub(1)),
            _ => {
                let Some((i, b)) = self.chosen_sheet() else { return };
                let mut b = b.clone();
                let n = text.trim().replace(',', ".").parse::<f64>().unwrap_or(f64::NAN);
                match id {
                    "s-name" if !text.trim().is_empty() => b.name = text.trim().into(),
                    "s-x" => b.x = n.round(),
                    "s-y" => b.y = n.round(),
                    "s-w" => b.w = n.round(),
                    "s-h" => b.h = n.round(),
                    "s-bleed" => b.bleed = n.round(),
                    "s-safe" => b.safe = n.round(),
                    _ => return,
                }
                if !b.is_sound() {
                    return self.say("That size cannot be used");
                }
                self.edit_doc("Change artboard", |d| d.boards[i] = b);
                self.outside_note();
            }
        }
    }
    fn new_sheet(&mut self, name: &str, w: f64, h: f64) {
        let done = self.try_doc("New artboard", |d| {
            let (x, y) = next_place(d);
            let name = free_title(&d.boards, name);
            d.boards.push(Artboard {
                name,
                x,
                y,
                w,
                h,
                bleed: 0.0,
                safe: 0.0,
                outputs: Vec::new(),
            });
            room(d)
        });
        if done {
            let n = self.d().map(|d| d.doc().boards.len() - 1);
            self.choose_sheet(n);
            self.fit_view();
        }
    }
    pub fn sheet_command(&mut self, id: &str) {
        let count = self.d().map_or(0, |d| d.doc().boards.len());
        match id {
            "sheet-tool" => return self.set_tool("artboard"),
            "sheet-canvas" => {
                let Some((w, h)) = self.d().map(|d| (d.doc().width as f64, d.doc().height as f64)) else {
                    return;
                };
                return self.new_sheet("", w, h);
            }
            "sheet-room" => {
                self.try_doc("Fit the canvas", room);
                return self.fit_view();
            }
            "sheet-arrange" => return self.arrange_sheets(),
            "sheet-export" => return self.export_sheets(),
            _ => {}
        }
        let Some((i, b)) = self.chosen_sheet().map(|(i, b)| (i, b.clone())) else {
            return self.say("Choose an artboard with the artboard tool first");
        };
        match id {
            "sheet-turn" => self.edit_doc("Turn artboard", |d| {
                (d.boards[i].w, d.boards[i].h) = (b.h, b.w);
            }),
            "sheet-delete" => {
                self.edit_doc("Delete artboard", |d| drop(d.boards.remove(i)));
                self.choose_sheet(None);
            }
            "sheet-earlier" | "sheet-later" => {
                let to = if id == "sheet-earlier" {
                    i.wrapping_sub(1)
                } else {
                    i + 1
                };
                if to < count {
                    self.edit_doc("Reorder artboards", |d| d.boards.swap(i, to));
                    self.choose_sheet(Some(to));
                }
            }
            "sheet-duplicate" => {
                let done = self.try_doc("Duplicate artboard", |d| {
                    let on = lying(d, &d.boards).swap_remove(i);
                    let (x, y) = next_place(d);
                    let mut new = b.clone();
                    new.name = free_title(&d.boards, &b.name);
                    (new.x, new.y) = (x, y);
                    d.boards.push(new);
                    shift(d, &on, Vec2::new(x - b.x, y - b.y), true);
                    room(d)
                });
                if done {
                    self.choose_sheet(Some(count));
                    self.fit_view();
                }
            }
            "sheet-back" => {
                let r = frame(&b, b.bleed);
                let mut o = Object::new(Kind::Shape(Figure::Rect {
                    w: r.width(),
                    h: r.height(),
                    corners: Default::default(),
                }));
                (o.xform[4], o.xform[5]) = (r.x0, r.y0);
                o.name = format!("{} background", b.name);
                o.looks = vec![Look::fill(Paint::Flat([1.0; 4]))];
                // Backgrounds go below everything else and stay put; `add_object` knows them by this.
                o.locked = true;
                if let Some(d) = self.dm() {
                    d.inside = None;
                }
                self.add_object(o);
                self.say(
                    "The background is a locked object at the bottom of the drawing; its colour is in the Object panel",
                );
            }
            _ => {}
        }
    }
    fn arrange_sheets(&mut self) {
        let n = self.d().map_or(0, |d| d.doc().boards.len());
        if n == 0 {
            return self.say("There are no artboards yet");
        }
        let across = (n as f64).sqrt().ceil();
        let v = vec![
            p::slider("across", "In one row", across as f32, 1.0, 20.0, across as f32, 0),
            p::slider("gap", "Space between", GAP as f32, 0.0, 500.0, GAP as f32, 0),
            p::toggle("with", "Move what lies on them", true),
        ];
        self.ask("Arrange artboards", "Arrange", v, |a, v| {
            let (across, gap, with) = (v.num("across").max(1.0) as usize, v.num("gap") as f64, v.on("with"));
            a.try_doc("Arrange artboards", |d| {
                let on = lying(d, &d.boards);
                let bleed = d.boards.iter().map(|b| b.bleed).fold(0.0, f64::max);
                let (mut x, mut y, mut tall) = (bleed, bleed, 0.0f64);
                let mut by = Vec::new();
                for (i, b) in d.boards.iter_mut().enumerate() {
                    if i % across == 0 && i > 0 {
                        (x, y, tall) = (bleed, y + tall + gap, 0.0);
                    }
                    by.push(Vec2::new(x - b.x, y - b.y));
                    (b.x, b.y) = (x, y);
                    x += b.w + gap;
                    tall = tall.max(b.h);
                }
                if with {
                    on.iter().zip(by).for_each(|(l, by)| shift(d, l, by, false));
                }
                room(d)
            });
            a.fit_view();
            Ok(())
        });
    }
    fn export_sheets(&mut self) {
        let Some(d) = self.d() else { return };
        let (doc, now) = (d.doc().clone(), d.sheet);
        if doc.boards.is_empty() {
            return self.say("There are no artboards yet");
        }
        let presets = crate::files::preset_list(self);
        let which = ["All artboards".to_string()]
            .into_iter()
            .chain(doc.boards.iter().map(|b| b.name.clone()));
        let kinds = ["SVG".to_string()]
            .into_iter()
            .chain(presets.iter().map(|x| x.0.clone()));
        let mut v = vec![
            p::choice("which", "Export", which, now.map_or(0, |i| i + 1)),
            p::choice("as", "As", kinds, 1),
        ];
        if doc.boards.iter().any(|b| b.bleed > 0.0) {
            v.push(p::toggle("bleed", "With the bleed", true));
        }
        v.push(p::note(
            "One file for each artboard, named like it, with everything that lies in it. Existing files are kept; new ones get a number.",
        ));
        self.ask("Export artboards", "Choose a folder…", v, move |a, v| {
            let which = v.index("which").checked_sub(1);
            let bleed = v.0.iter().any(|p| p.id == "bleed") && v.on("bleed");
            let how = v
                .index("as")
                .checked_sub(1)
                .and_then(|i| presets.get(i))
                .map(|x| x.1.clone());
            let (doc, cache) = (doc.clone(), a.dev.cache.clone());
            a.pick_folder("Export artboards to", move |a, dir| {
                a.job(
                    "Exporting artboards",
                    move |w| {
                        let mut doc = (*doc).clone();
                        let mut notes = crate::develop::finish(&mut doc, &cache);
                        let list: Vec<Artboard> = match which {
                            Some(i) => doc.boards[i..=i].to_vec(),
                            None => doc.boards.clone(),
                        };
                        for (i, b) in list.iter().enumerate() {
                            if w.stopped() {
                                return Err(format!("Stopped after {i} artboards"));
                            }
                            w.set(i as f32 / list.len() as f32);
                            let (data, ext, more) = sheet_file(&doc, &cache, b, bleed, how.as_ref())?;
                            let f =
                                yarumi_library::ingest::free_name(dir.join(format!("{}.{ext}", file_stem(&b.name))));
                            yarumi_formats::write_file(&f, &data, false).map_err(|e| e.to_string())?;
                            notes.extend(more.iter().map(|n| format!("{}: {n}", b.name)));
                        }
                        Ok((list.len(), dir, notes))
                    },
                    |a, (n, dir, notes)| {
                        a.say(&format!("Exported {n} artboards to {}", dir.display()));
                        if !notes.is_empty() {
                            a.list_notes("Exported, with these differences", &notes);
                        }
                    },
                );
            });
            Ok(())
        });
    }

    pub fn sheet_overlay(
        &self,
        d: &Doc,
        out: &mut String,
        guides: &mut String,
        faint: &mut String,
        labels: &mut Vec<Label>,
    ) {
        let quad = |o: &mut String, r: Rect| {
            for (i, q) in corners(r).iter().enumerate() {
                let s = self.screen(d, *q);
                let _ = write!(o, "{}{:.1} {:.1} ", if i == 0 { 'M' } else { 'L' }, s.0, s.1);
            }
            o.push_str("Z ");
        };
        let tool = self.tool.id == "artboard";
        for (i, b) in d.doc().boards.iter().enumerate() {
            let r = frame(b, 0.0);
            let on = tool && d.sheet == Some(i);
            quad(if on { &mut *out } else { &mut *faint }, r);
            if b.bleed > 0.0 {
                quad(faint, frame(b, b.bleed));
            }
            if b.safe > 0.0 && b.safe * 2.0 < b.w.min(b.h) {
                quad(faint, frame(b, -b.safe));
            }
            if on {
                for q in corners(r) {
                    let s = self.screen(d, q);
                    let _ = write!(out, "M{:.1} {:.1}h7v7h-7Z ", s.0 - 3.5, s.1 - 3.5);
                }
            }
            let s = self.screen(d, (b.x, b.y));
            let size = if tool {
                format!("  {} × {}", b.w, b.h)
            } else {
                String::new()
            };
            labels.push(Label {
                x: s.0 as f32,
                y: s.1 as f32 - 22.0,
                text: format!("{}{size}", b.name).into(),
            });
        }
        if matches!(self.tool.drag, Drag::None) {
            return;
        }
        for h in self.files.objects.aim.iter().flat_map(|a| &a.hints) {
            let m = h.mark;
            let q = if h.level {
                [(m.from, m.at), (m.to, m.at)]
            } else {
                [(m.at, m.from), (m.at, m.to)]
            };
            let [a, b] = q.map(|q| self.screen(d, q));
            let _ = write!(guides, "M{:.1} {:.1}L{:.1} {:.1} ", a.0, a.1, b.0, b.1);
            if m.of == Of::Spacing {
                labels.push(Label {
                    x: b.0 as f32 + 6.0,
                    y: b.1 as f32 + 6.0,
                    text: "equal gaps".into(),
                });
            }
        }
    }
}

/// One artboard as a finished file: its data, the extension, and what could not be kept.
fn sheet_file(
    doc: &Document,
    cache: &crate::develop::Cache,
    b: &Artboard,
    bleed: bool,
    how: Option<&ExportOptions>,
) -> Result<(Vec<u8>, &'static str, Vec<String>), String> {
    let r = frame(b, if bleed { b.bleed } else { 0.0 }).round();
    let mut doc = doc.clone();
    let r = yarumi_document::Rect::new(r.x0 as i32, r.y0 as i32, r.x1 as i32, r.y1 as i32);
    edit::apply(&mut doc, Command::Crop(r)).map_err(|e| e.to_string())?;
    // The canvas may be larger now than what was drawn.
    crate::develop::finish(&mut doc, cache);
    let e = |e: FormatError| e.to_string();
    let Some(o) = how else {
        let (text, notes) = crate::files::svg_text(&doc, 3, true, false, true, None)?;
        return Ok((text.into_bytes(), "svg", notes));
    };
    let ext = o.info().map_err(e)?.ext[0];
    let (r, space) = yarumi_formats::render(&doc, o).map_err(e)?;
    let data = yarumi_formats::encode(&r, &space, doc.exif.as_ref().map(|e| e.as_slice()), doc.dpi, o).map_err(e)?;
    Ok((data, ext, Vec::new()))
}

#[cfg(test)]
mod tests {
    use super::*;
    use yarumi_document::Depth;
    use yarumi_document::art::Art;
    use yarumi_document::transform::Mat3;

    fn board(name: &str, x: f64, y: f64) -> Artboard {
        Artboard {
            name: name.into(),
            x,
            y,
            w: 40.0,
            h: 40.0,
            bleed: 0.0,
            safe: 0.0,
            outputs: Vec::new(),
        }
    }

    #[test]
    fn an_artboard_takes_its_objects_along_and_is_exported_by_itself() {
        let mut art = Art::default();
        let mut o = Object::new(Kind::Shape(Figure::Rect {
            w: 20.0,
            h: 20.0,
            corners: Default::default(),
        }));
        (o.xform[4], o.xform[5]) = (10.0, 10.0);
        o.looks = vec![Look::fill(Paint::Flat([1.0, 0.0, 0.0, 1.0]))];
        art.add(o, None);
        let mut d = Document::new(40, 40, Depth::U8);
        let l = yarumi_vector::svg::layer("Drawing", art, Mat3::IDENTITY);
        edit::apply(
            &mut d,
            Command::Add {
                layer: Box::new(l),
                above: None,
            },
        )
        .unwrap();
        d.boards = vec![board("A", 0.0, 0.0), board("B/2", 60.0, -10.0)];
        let on = lying(&d, &d.boards);
        assert_eq!((on[0].len(), on[1].len()), (1, 0));
        shift(&mut d, &on[0], Vec2::new(60.0, -10.0), true);
        room(&mut d).unwrap();
        let cache = Default::default();
        assert_eq!((d.width, d.height, d.boards[1].y), (100, 50, 0.0));
        let (svg, ext, _) = sheet_file(&d, &cache, &d.boards[1].clone(), false, None).unwrap();
        assert_eq!(ext, "svg");
        assert!(String::from_utf8(svg).unwrap().contains("viewBox=\"0 0 40 40\""));
        for b in d.boards.clone() {
            let (png, ext, _) = sheet_file(&d, &cache, &b, false, Some(&ExportOptions::presets()[0].1)).unwrap();
            let r = yarumi_formats::load_bytes(&png).unwrap().raster;
            assert_eq!((r.width, r.height), (40, 40), "{ext}");
            assert!(
                r.data[20 * 40 + 20][0] > 0.9 && r.data[20 * 40 + 20][1] < 0.1,
                "{}",
                b.name
            );
        }
        assert_eq!(file_stem("B/2: x."), "B-2- x");
        assert_eq!(free_title(&d.boards, "A"), "A 2");
    }
}
