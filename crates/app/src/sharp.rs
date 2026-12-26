//! Drawings zoomed in without pixels. The part that can be seen is drawn once more at the size it is looked at, while
//! the document keeps its own size. Photos stay as they are, because their pixels are what is being worked on.

use crate::develop::Cache;
use crate::state::{App, Preview};
use std::sync::{Arc, Weak};
use yarumi_document::transform::Mat3;
use yarumi_document::{Document, Layer, LayerKind, Rect, TileMap};

/// More pixels on a side than any window shows with the spare edge around it.
const MOST: f64 = 6000.0;

pub struct Sharp {
    doc: u64,
    of: Weak<Document>,
    /// The part of the canvas it shows.
    pub area: Rect,
    zoom: f64,
    pub view: Preview,
}

/// Move a layer to the part and size being shown; false if it can only be shown as it is.
fn place(l: &mut Layer, m: &Mat3, out: Rect, depth: yarumi_document::Depth) -> bool {
    // shortcut: masks and layer effects are measured in pixels of the canvas, so such documents zoom as before.
    if l.mask.is_some() || l.effects.iter().any(|e| e.enabled) {
        return false;
    }
    l.fx = None;
    let to = m.then_after(&Mat3::translate(l.offset.0 as f64, l.offset.1 as f64));
    let off = std::mem::take(&mut l.offset);
    match &mut l.kind {
        LayerKind::Derived { source, tiles } => {
            if source.art.is_none() && ![yarumi_vector::TEXT, yarumi_vector::SHAPE].contains(&source.kind.as_str()) {
                return false;
            }
            *tiles = TileMap::default();
            source.xform = to.then_after(&source.xform);
            source.stale = true;
        }
        LayerKind::Raster(t) => {
            let all = t.bounds();
            if all.is_empty() {
                return true;
            }
            let Some(back) = to.inverse() else { return false };
            let need = back.bounds(out).intersect(&all);
            if need.is_empty() {
                *t = TileMap::default();
                return true;
            }
            let (r, w) = (t.to_raster(need), need.width() as usize);
            *t = TileMap::generate(depth, out, |x, y| {
                let q = back.apply(x as f64 + 0.5, y as f64 + 0.5);
                let (x, y) = (q.0.floor() as i32, q.1.floor() as i32);
                match x >= need.x0 && x < need.x1 && y >= need.y0 && y < need.y1 {
                    true => r.data[(y - need.y0) as usize * w + (x - need.x0) as usize],
                    false => [0.0; 4],
                }
            });
        }
        LayerKind::Gradient(g) => {
            for p in [&mut g.from, &mut g.to] {
                let q = m.apply((p[0] + off.0 as f32) as f64, (p[1] + off.1 as f32) as f64);
                *p = [q.0 as f32, q.1 as f32];
            }
        }
        LayerKind::Group(v) => {
            // Where a group lies is already in the places of its layers.
            return v.iter_mut().all(|l| place(Arc::make_mut(l), m, out, depth));
        }
        LayerKind::Fill(_) | LayerKind::Adjustment(_) => {}
    }
    true
}

/// A part of a document as a document of its own, `zoom` times as large.
fn part(doc: &Document, area: Rect, zoom: f64, cache: &Cache) -> Option<Document> {
    let size = |v: i32| ((v as f64 * zoom).round() as u32).max(1);
    let (w, h) = (size(area.width()), size(area.height()));
    let m = Mat3::scale(w as f64 / area.width() as f64, h as f64 / area.height() as f64)
        .then_after(&Mat3::translate(-area.x0 as f64, -area.y0 as f64));
    let mut d = Document::new(w, h, doc.depth);
    (d.color, d.kit, d.dpi) = (doc.color.clone(), doc.kit.clone(), doc.dpi);
    d.layers = doc.layers.clone();
    let out = d.canvas();
    for l in &mut d.layers {
        if !place(Arc::make_mut(l), &m, out, doc.depth) {
            return None;
        }
    }
    crate::develop::finish(&mut d, cache);
    Some(d)
}

impl App {
    /// What to show instead of the document's own pixels, if anything; what is missing is drawn in the background.
    pub fn sharp(&mut self) -> Option<(Preview, Rect)> {
        let vector = self.in_vector();
        let d = self.docs.get(self.cur)?;
        let doc = d.doc().clone();
        let plain = doc.anim.is_none() && doc.book.is_none() && doc.selection.is_none();
        if !vector || d.preview.is_some() || !plain || d.view.zoom < 1.2 {
            self.sharp = None;
            return None;
        }
        let v = &d.view;
        let c = [(0.0, 0.0), (1.0, 0.0), (1.0, 1.0), (0.0, 1.0)];
        let c = c.map(|(x, y)| v.to_canvas(x * v.width as f64, y * v.height as f64));
        let low = |f: fn(&(f64, f64)) -> f64| c.iter().map(f).fold(f64::MAX, f64::min);
        let high = |f: fn(&(f64, f64)) -> f64| c.iter().map(f).fold(f64::MIN, f64::max);
        let seen = Rect::new(
            low(|p| p.0).floor() as i32,
            low(|p| p.1).floor() as i32,
            high(|p| p.0).ceil() as i32,
            high(|p| p.1).ceil() as i32,
        );
        let need = seen.intersect(&doc.canvas());
        if need.is_empty() {
            return None;
        }
        let (uid, zoom) = (d.uid, v.zoom);
        let covers = |a: &Rect| a.intersect(&need) == need;
        let old = self.sharp.as_ref().filter(|s| s.doc == uid && covers(&s.area));
        let right = old.is_some_and(|s| {
            s.of.upgrade().is_some_and(|o| Arc::ptr_eq(&o, &doc)) && (0.5..=1.01).contains(&(zoom / s.zoom))
        });
        let show = old.map(|s| (s.view.clone(), s.area));
        if !right
            && self
                .sharp_never
                .as_ref()
                .is_none_or(|n| !std::ptr::eq(n.as_ptr(), Arc::as_ptr(&doc)))
        {
            // Some more around it, so that small moves need nothing new. The edge follows the grid.
            let step = (self.settings.grid.round() as i32).max(1);
            let (mx, my) = (seen.width() / 6 + 1, seen.height() / 6 + 1);
            let down = |v: i32| v.div_euclid(step) * step;
            let area =
                Rect::new(down(need.x0 - mx), down(need.y0 - my), need.x1 + mx, need.y1 + my).intersect(&doc.canvas());
            let zoom = zoom.min(MOST / area.width().max(area.height()) as f64);
            let cache = self.dev.cache.clone();
            self.quiet(
                "sharp",
                move || {
                    let p = part(&doc, area, zoom, &cache);
                    (Arc::downgrade(&doc), p)
                },
                move |a, (of, p)| {
                    a.dirty.canvas = true;
                    let Some(p) = p else {
                        a.sharp_never = Some(of);
                        a.sharp = None;
                        return;
                    };
                    a.sharp = Some(Sharp {
                        doc: uid,
                        of,
                        area,
                        zoom,
                        view: Preview {
                            doc: Arc::new(p),
                            size: (area.width() as f64, area.height() as f64),
                        },
                    });
                },
            );
        }
        show
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use yarumi_document::Depth;
    use yarumi_document::art::{Art, Figure, Kind, Look, Object, Paint};
    use yarumi_document::composite::flatten;

    #[test]
    fn a_part_is_drawn_larger_and_not_blown_up() {
        let mut d = Document::new(40, 20, Depth::U8);
        d.push(Layer::new(
            "Pixels",
            LayerKind::Raster(TileMap::generate(Depth::U8, d.canvas(), |x, _| {
                [0.0, 0.0, if x < 20 { 1.0 } else { 0.0 }, 1.0]
            })),
        ));
        let mut a = Art::default();
        let mut o = Object::new(Kind::Shape(Figure::Rect {
            w: 5.25,
            h: 5.0,
            corners: Default::default(),
        }));
        o.xform = [1.0, 0.0, 0.0, 1.0, 12.0, 10.0];
        o.looks = vec![Look::fill(Paint::Flat([1.0, 0.0, 0.0, 1.0]))];
        a.add(o, None);
        let mut l = yarumi_vector::svg::layer("", a, Mat3::translate(-3.0, 0.0));
        l.offset = (3, 0);
        d.push(l);
        let p = part(&d, Rect::new(10, 5, 30, 15), 4.0, &Cache::default()).unwrap();
        assert_eq!((p.width, p.height), (80, 40));
        let r = flatten(&p);
        let at = |x: usize, y: usize| r.data[y * 80 + x].map(|v| (v * 9.0).round() as i32);
        // The quarter of a pixel is a pixel of its own here.
        assert_eq!([7, 8, 28, 29].map(|x| at(x, 30)[0]), [0, 9, 9, 0]);
        // Pixels stay squares.
        assert_eq!([39, 40].map(|x| at(x, 0)[2]), [9, 0]);
        let fx = yarumi_document::effects::Effect::new(yarumi_document::effects::EffectKind::STYLES[0]);
        Arc::make_mut(&mut d.layers[0]).effects.push(fx);
        assert!(part(&d, Rect::new(10, 5, 30, 15), 4.0, &Cache::default()).is_none());
    }
}
