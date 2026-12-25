//! Filling line art, and bending a layer with a net.

use crate::state::App;
use crate::tools::{Drag, poly, round};
use std::sync::Arc;
use yarumi_document::fill::{self, Options};
use yarumi_document::mesh::Mesh;
use yarumi_document::select::{self, Combine};
use yarumi_document::{Command, Document, LayerId, LayerKind, Raster, TileMap, edit};

type P = (f64, f64);

pub struct Bend {
    id: LayerId,
    base: Arc<Document>,
    pub mesh: Mesh,
}

pub const FILLS: [&str; 8] = [
    "Colour",
    "Gradient to the second colour",
    "Dots",
    "Stripes",
    "Hatching",
    "Checks",
    "Bricks",
    "Scales",
];
/// How much of the first colour a pattern shows at a place, `u` and `v` counting repeats.
fn pattern(kind: usize, u: f32, v: f32) -> f32 {
    let (a, b) = (u.rem_euclid(1.0), v.rem_euclid(1.0));
    let on = |c: bool| f32::from(c);
    match kind {
        2 => on((a - 0.5).hypot(b - 0.5) < 0.3),
        3 => on(a < 0.5),
        4 => on((u + v).rem_euclid(1.0) < 0.14 || (u - v).rem_euclid(1.0) < 0.14),
        5 => on((a < 0.5) == (b < 0.5)),
        6 => {
            let row = (v * 2.0).floor();
            let x = (u + if row.rem_euclid(2.0) > 0.0 { 0.5 } else { 0.0 }).rem_euclid(1.0);
            on(x > 0.06 && (v * 2.0).rem_euclid(1.0) > 0.12)
        }
        _ => {
            // Overlapping circles, each row hiding the one above.
            let row = (v * 2.0).floor();
            let hit = (0..2).find_map(|k| {
                let r = row + 1.0 - k as f32;
                let x = (u + if r.rem_euclid(2.0) > 0.0 { 0.5 } else { 0.0 }).rem_euclid(1.0) - 0.5;
                let d = x.hypot(v - r / 2.0);
                (d < 0.52).then_some(d)
            });
            on(hit.is_some_and(|d| d < 0.45))
        }
    }
}

/// The pixels of a layer after bending.
fn bent(base: &Document, id: LayerId, mut m: Mesh) -> Option<TileMap> {
    let l = base.layer(id)?;
    let LayerKind::Raster(t) = &l.kind else { return None };
    // The net lives on the canvas, the pixels on their layer.
    let o = l.offset;
    m.area = m.area.offset(-o.0, -o.1);
    m.points
        .iter_mut()
        .for_each(|p| *p = [p[0] - o.0 as f64, p[1] - o.1 as f64]);
    let clip = base.canvas().grow(1024).offset(-o.0, -o.1).union(&t.bounds());
    Some(m.warp(t, base.depth, clip))
}

impl App {
    /// Fill around a point, or everything a loop encloses.
    pub fn bucket(&mut self, p: P, around: Option<Vec<P>>) {
        let Some(pic) = self.source_picture() else { return };
        let Some(id) = self.pixel_layer(true) else { return };
        let Some(d) = self.d() else { return };
        let (doc, uid, (x, y)) = (d.doc().clone(), d.uid, round(p));
        if around.is_none() && !doc.canvas().contains(x, y) {
            return;
        }
        let ((c, c2), kind) = (self.colors(), self.tool.opt("fill-with") as usize);
        let (f, repeat) = (|o: &str| self.tool.opt(o), self.tool.opt("fill-scale").max(2.0));
        let o = Options {
            tolerance: f("tolerance") / 100.0,
            contiguous: self.tool.on("contiguous"),
            gap: f("gap"),
            grow: f("grow"),
        };
        self.job(
            "Filling",
            move |_| {
                let pic = pic();
                let mut area = match around {
                    Some(v) => fill::enclosed(&pic, &poly(&v, doc.canvas()), o),
                    None => fill::region(&pic, x, y, o),
                };
                if doc.selection.is_some() {
                    area = select::combine(doc.selection.as_ref(), area, Combine::Intersect, doc.canvas());
                }
                if area.is_empty() {
                    return Err("Nothing is enclosed there".into());
                }
                let b = area.bounds();
                let mix = |t: f32| std::array::from_fn(|i| c2[i] + (c[i] - c2[i]) * t);
                edit::fill_pixels(&doc, id, &area, |x, y| match kind {
                    0 => c,
                    1 => mix(1.0 - (y - b.y0) as f32 / (b.height() - 1).max(1) as f32),
                    k => mix(pattern(k, x as f32 / repeat, y as f32 / repeat)),
                })
                .ok_or("The layer is gone".into())
            },
            move |a, tiles| {
                if a.d().is_some_and(|d| d.uid == uid) {
                    a.exec(Command::SetPixels {
                        id,
                        name: "Fill",
                        tiles,
                    });
                }
            },
        );
    }

    // ---- Net --------------------------------------------------------------------------------------------------

    pub fn begin_bend(&mut self) {
        let Some(id) = self.pixel_layer(false) else { return };
        let n = self.tool.opt("mesh-cells").round() as usize;
        let Some(d) = self.d() else { return };
        let base = d.ed.committed().clone();
        let Some(l) = base.layer(id) else { return };
        let Some(b) = l.tiles().map(|t| t.bounds()).filter(|b| !b.is_empty()) else {
            return self.say("This layer is empty");
        };
        let area = b.offset(l.offset.0, l.offset.1);
        self.tool.bend = Some(Bend {
            id,
            mesh: Mesh::new(area, n, n),
            base,
        });
        self.dirty.overlay = true;
        self.dirty.panels = true;
    }
    pub fn bend_down(&mut self, p: P) {
        if self.tool.bend.is_none() {
            self.begin_bend();
        }
        let r = self.reach(12.0);
        let Some(b) = &self.tool.bend else { return };
        let near = b.mesh.points.iter().map(|q| (q[0] - p.0).hypot(q[1] - p.1)).enumerate();
        if let Some((i, d)) = near.min_by(|a, b| a.1.total_cmp(&b.1))
            && d < r
        {
            self.tool.drag = Drag::Net(i);
        }
    }
    pub fn bend_drag(&mut self, i: usize, p: P) {
        if let Some(q) = self.tool.bend.as_mut().and_then(|b| b.mesh.points.get_mut(i)) {
            *q = [p.0, p.1];
        }
        self.preview_bend();
    }
    pub fn preview_bend(&mut self) {
        self.dirty.overlay = true;
        let Some(b) = &self.tool.bend else { return };
        let (id, base, mesh) = (b.id, b.base.clone(), b.mesh.clone());
        let Some(uid) = self.d().map(|d| d.uid) else { return };
        self.quiet(
            "mesh",
            move || {
                let t = bent(&base, id, mesh);
                (base, t)
            },
            move |a, (base, t)| {
                // Applied or cancelled in the meantime?
                if a.tool.bend.as_ref().is_none_or(|b| !Arc::ptr_eq(&b.base, &base)) {
                    return;
                }
                if let (Some(t), Some(d)) = (t, a.by_uid(uid)) {
                    d.ed.edit_live(|doc| {
                        if let Some(l) = doc.layer_mut(id) {
                            l.kind = LayerKind::Raster(t);
                        }
                    });
                }
            },
        );
    }
    /// Keep or drop what the net did. The last preview is the result.
    pub fn end_bend(&mut self, keep: bool) {
        let late = keep && self.running.contains("mesh");
        let Some(b) = self.tool.bend.take() else { return };
        if late
            && let Some(t) = bent(&b.base, b.id, b.mesh.clone())
            && let Some(d) = self.dm()
        {
            d.ed.edit_live(|doc| {
                if let Some(l) = doc.layer_mut(b.id) {
                    l.kind = LayerKind::Raster(t);
                }
            });
        }
        self.dirty.overlay = true;
        self.dirty.panels = true;
        if let Some(d) = self.dm() {
            if keep && !b.mesh.is_still() {
                d.ed.commit("Bend with a net");
            } else {
                d.ed.cancel_live();
            }
        }
    }

    /// Pixels to judge by: this layer, everything, or a layer chosen as reference.
    pub fn source_picture(&self) -> Option<impl FnOnce() -> Raster + Send + 'static> {
        let d = self.d()?;
        let look = self.tool.opt("all") as LayerId;
        let doc = d.seen();
        let l = match look {
            0 => d.active(),
            1 => None,
            n => Some(n - 2),
        };
        Some(move || {
            let one = l.and_then(|l| doc.layer(l));
            match one.and_then(|l| Some((l.offset, l.tiles()?))) {
                Some((o, t)) => t.to_raster(doc.canvas().offset(-o.0, -o.1)),
                None => match one {
                    // A group or fill by itself.
                    Some(l) => yarumi_document::composite::flatten(&Document {
                        layers: vec![Arc::new(l.clone())],
                        ..(*doc).clone()
                    }),
                    None => yarumi_document::composite::flatten(&doc),
                },
            }
        })
    }
}

#[test]
fn patterns_repeat_and_show_both_colours() {
    for k in 2..FILLS.len() {
        let n: usize = (0..4096)
            .filter(|i| pattern(k, (i % 64) as f32 / 32.0, (i / 64) as f32 / 32.0) > 0.5)
            .count();
        assert!((400..3700).contains(&n), "{} {n}", FILLS[k]);
        assert_eq!(pattern(k, 0.31, 0.77), pattern(k, 3.31, 5.77), "{}", FILLS[k]);
    }
}
