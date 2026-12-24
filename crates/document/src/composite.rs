//! The compositing plan shared by both compositors, and the CPU reference implementation.

use crate::adjust::Prepared;
use crate::blend::over;
use crate::layer::Mask;
use crate::tile::{TILE, TILE_AREA, TileCoord};
use crate::{BlendMode, Document, Layer, LayerKind, Raster, Rgba};
use rayon::prelude::*;
use std::sync::Arc;

/// One step for a compositor working on a stack of buffers.
#[derive(Debug, Clone)]
pub enum Op<'a> {
    /// Start a new transparent buffer.
    Push,
    /// Blend a layer's own content into the top buffer. The layer's mask is always applied.
    Draw {
        layer: &'a Layer,
        blend: BlendMode,
        opacity: f32,
        atop: bool,
    },
    /// Take the top buffer and blend it into the one below.
    Pop {
        blend: BlendMode,
        opacity: f32,
        atop: bool,
        mask: Option<(&'a Mask, (i32, i32))>,
    },
}

/// Flatten the layer tree into steps, bottom to top. Hidden layers produce nothing.
pub fn plan(layers: &[Arc<Layer>]) -> Vec<Op<'_>> {
    fn emit<'a>(l: &'a Layer, blend: BlendMode, opacity: f32, atop: bool, out: &mut Vec<Op<'a>>) {
        if let LayerKind::Group(c) = &l.kind {
            out.push(Op::Push);
            list(c, out);
            out.push(Op::Pop {
                blend,
                opacity,
                atop,
                mask: l.active_mask().map(|m| (m, l.offset)),
            });
        } else {
            out.push(Op::Draw {
                layer: l,
                blend,
                opacity,
                atop: atop || l.is_adjustment(),
            });
        }
    }
    fn list<'a>(layers: &'a [Arc<Layer>], out: &mut Vec<Op<'a>>) {
        let mut i = 0;
        while i < layers.len() {
            let base = &layers[i];
            let end = i + 1 + layers[i + 1..].iter().take_while(|l| l.clip).count();
            let clipped = &layers[i + 1..end];
            i = end;
            // There is nothing to clip to on an adjustment, so layers above one draw normally.
            if base.is_adjustment() {
                for l in std::iter::once(base).chain(clipped).filter(|l| l.visible) {
                    emit(l, l.blend, l.opacity, false, out);
                }
            } else if base.visible {
                if clipped.iter().any(|l| l.visible) {
                    out.push(Op::Push);
                    emit(base, BlendMode::Normal, 1.0, false, out);
                    for l in clipped.iter().filter(|l| l.visible) {
                        emit(l, l.blend, l.opacity, true, out);
                    }
                    out.push(Op::Pop {
                        blend: base.blend,
                        opacity: base.opacity,
                        atop: false,
                        mask: None,
                    });
                } else {
                    emit(base, base.blend, base.opacity, false, out);
                }
            }
        }
    }
    let mut out = Vec::new();
    list(layers, &mut out);
    out
}

/// A plan with adjustment tables worked out once.
pub struct Compositor<'a> {
    ops: Vec<(Op<'a>, Option<Prepared>)>,
    hdr: bool,
}

impl<'a> Compositor<'a> {
    pub fn new(layers: &'a [Arc<Layer>], hdr: bool) -> Self {
        let ops = plan(layers)
            .into_iter()
            .map(|op| {
                let prep = match &op {
                    Op::Draw {
                        layer:
                            Layer {
                                kind: LayerKind::Adjustment(a),
                                ..
                            },
                        ..
                    } => Some(a.prepare()),
                    _ => None,
                };
                (op, prep)
            })
            .collect();
        Self { ops, hdr }
    }

    /// Premultiplied result for one canvas tile.
    pub fn tile(&self, (tx, ty): TileCoord) -> Vec<Rgba> {
        let (ox, oy) = (tx * TILE as i32, ty * TILE as i32);
        let xy = |i: usize| (ox + (i % TILE) as i32, oy + (i / TILE) as i32);
        let mask_at = |m: Option<(&Mask, (i32, i32))>, x: i32, y: i32| {
            m.map_or(1.0, |(m, o)| m.effective(m.plane.get(x - o.0, y - o.1)))
        };
        let mut stack = vec![vec![[0.0f32; 4]; TILE_AREA]];
        for (op, prep) in &self.ops {
            match op {
                Op::Push => stack.push(vec![[0.0; 4]; TILE_AREA]),
                Op::Pop {
                    blend,
                    opacity,
                    atop,
                    mask,
                } => {
                    let top = stack.pop().unwrap_or_default();
                    let Some(dst) = stack.last_mut() else { continue };
                    for (i, (d, s)) in dst.iter_mut().zip(&top).enumerate() {
                        if s[3] > 0.0 {
                            let (x, y) = xy(i);
                            let c = [s[0] / s[3], s[1] / s[3], s[2] / s[3]];
                            *d = over(*d, c, s[3] * opacity * mask_at(*mask, x, y), *blend, *atop, self.hdr);
                        }
                    }
                }
                Op::Draw {
                    layer,
                    blend,
                    opacity,
                    atop,
                } => {
                    let Some(dst) = stack.last_mut() else { continue };
                    let mask = layer.active_mask().map(|m| (m, layer.offset));
                    let mut put = |i: usize, s: Rgba| {
                        let (x, y) = xy(i);
                        dst[i] = over(
                            dst[i],
                            [s[0], s[1], s[2]],
                            s[3] * opacity * mask_at(mask, x, y),
                            *blend,
                            *atop,
                            self.hdr,
                        );
                    };
                    match &layer.kind {
                        LayerKind::Raster(_) | LayerKind::Derived { .. } => {
                            let Some(tiles) = layer.tiles() else { continue };
                            let (dx, dy) = layer.offset;
                            let area = crate::Rect::new(ox, oy, ox + TILE as i32, oy + TILE as i32).offset(-dx, -dy);
                            if !area.tiles().any(|c| tiles.tiles.contains_key(&c)) {
                                continue;
                            }
                            for (i, s) in tiles.to_tile_buffer(area).into_iter().enumerate() {
                                if s[3] > 0.0 {
                                    put(i, s);
                                }
                            }
                        }
                        LayerKind::Fill(c) => (0..TILE_AREA).for_each(|i| put(i, *c)),
                        LayerKind::Gradient(g) => (0..TILE_AREA).for_each(|i| {
                            let (x, y) = xy(i);
                            put(
                                i,
                                g.eval((x - layer.offset.0) as f32 + 0.5, (y - layer.offset.1) as f32 + 0.5),
                            );
                        }),
                        LayerKind::Adjustment(_) => {
                            let Some(prep) = prep else { continue };
                            for (i, d) in dst.iter_mut().enumerate().filter(|(_, d)| d[3] > 0.0) {
                                let (x, y) = xy(i);
                                let c = prep.apply([d[0] / d[3], d[1] / d[3], d[2] / d[3]], self.hdr);
                                *d = over(*d, c, opacity * mask_at(mask, x, y), *blend, true, self.hdr);
                            }
                        }
                        LayerKind::Group(_) => {}
                    }
                }
            }
        }
        stack.swap_remove(0)
    }
}

impl crate::TileMap {
    fn to_tile_buffer(&self, area: crate::Rect) -> Vec<Rgba> {
        if area.x0.rem_euclid(TILE as i32) == 0 && area.y0.rem_euclid(TILE as i32) == 0 {
            return self.tile_f32((area.x0.div_euclid(TILE as i32), area.y0.div_euclid(TILE as i32)));
        }
        let mut out = Vec::with_capacity(TILE_AREA);
        for y in area.y0..area.y1 {
            out.extend((area.x0..area.x1).map(|x| self.get(x, y)));
        }
        out
    }
}

/// Straight colour from premultiplied.
pub fn unpremultiply(p: Rgba) -> Rgba {
    if p[3] > 0.0 {
        [p[0] / p[3], p[1] / p[3], p[2] / p[3], p[3]]
    } else {
        [0.0; 4]
    }
}

/// The whole canvas at full precision, straight alpha. This is what gets exported.
pub fn flatten(doc: &Document) -> Raster {
    flatten_area(doc, doc.canvas())
}

pub fn flatten_area(doc: &Document, area: crate::Rect) -> Raster {
    let c = Compositor::new(&doc.layers, doc.hdr());
    let tiles: Vec<_> = area
        .tiles()
        .collect::<Vec<_>>()
        .into_par_iter()
        .map(|t| (t, c.tile(t)))
        .collect();
    let mut out = Raster::new(area.width() as u32, area.height() as u32);
    let (w, t) = (area.width() as usize, TILE as i32);
    for ((tx, ty), px) in tiles {
        let r = crate::Rect::new(tx * t, ty * t, (tx + 1) * t, (ty + 1) * t).intersect(&area);
        for y in r.y0..r.y1 {
            for x in r.x0..r.x1 {
                out.data[(y - area.y0) as usize * w + (x - area.x0) as usize] =
                    unpremultiply(px[((y - ty * t) * t + (x - tx * t)) as usize]);
            }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{AdjustKind, Adjustment, Depth, Plane, Rect, TileMap};

    fn solid(c: Rgba, r: Rect) -> LayerKind {
        LayerKind::Raster(TileMap::generate(Depth::F32, r, move |_, _| c))
    }
    fn at(d: &Document, x: i32, y: i32) -> Rgba {
        let r = flatten_area(d, Rect::new(x, y, x + 1, y + 1));
        r.data[0].map(|v| (v * 1000.0).round() / 1000.0)
    }

    #[test]
    fn offsets_masks_groups_and_clipping() {
        let mut d = Document::new(600, 600, Depth::F32);
        d.push(Layer::new("bg", LayerKind::Fill([0.0, 0.0, 1.0, 1.0])));
        let mut red = Layer::new("red", solid([1.0, 0.0, 0.0, 1.0], Rect::new(0, 0, 100, 100)));
        red.offset = (250, 250);
        red.mask = Some(Mask::new(Plane::generate(Rect::new(0, 0, 50, 100), |_, _| 1.0)));
        d.push(red);
        let mut green = Layer::new("green", LayerKind::Fill([0.0, 1.0, 0.0, 1.0]));
        green.clip = true;
        green.opacity = 0.5;
        d.push(green);
        assert_eq!(at(&d, 249, 260), [0.0, 0.0, 1.0, 1.0]);
        assert_eq!(
            at(&d, 260, 260),
            [0.5, 0.5, 0.0, 1.0],
            "clipped green only shows on red"
        );
        assert_eq!(at(&d, 320, 260), [0.0, 0.0, 1.0, 1.0], "masked half");
        d.layer_mut(2).unwrap().visible = false;
        assert_eq!(
            at(&d, 260, 260),
            [0.0, 0.0, 1.0, 1.0],
            "hiding the base hides what is clipped to it"
        );

        // The same three layers in a half-opaque group.
        d.layer_mut(2).unwrap().visible = true;
        let inner: Vec<_> = d.layers.drain(1..).collect();
        let mut g = Layer::new("group", LayerKind::Group(inner));
        g.opacity = 0.5;
        d.push(g);
        assert_eq!(at(&d, 260, 260), [0.25, 0.25, 0.5, 1.0]);
    }

    #[test]
    fn adjustments_act_on_what_is_below_and_keep_alpha() {
        let mut d = Document::new(64, 64, Depth::F32);
        d.push(Layer::new("half", solid([0.2, 0.4, 0.6, 0.5], Rect::new(0, 0, 32, 64))));
        d.push(Layer::new(
            "invert",
            LayerKind::Adjustment(Adjustment::new(AdjustKind::Invert)),
        ));
        assert_eq!(at(&d, 5, 5), [0.8, 0.6, 0.4, 0.5]);
        assert_eq!(at(&d, 40, 5), [0.0; 4]);
    }

    #[test]
    fn mask_density() {
        let mut d = Document::new(8, 8, Depth::F32);
        let mut l = Layer::new("a", LayerKind::Fill([1.0, 1.0, 1.0, 1.0]));
        l.mask = Some(Mask {
            plane: Plane::solid(0.0),
            enabled: true,
            density: 0.25,
        });
        d.push(l);
        assert_eq!(at(&d, 0, 0)[3], 0.75);
        d.layer_mut(1).unwrap().mask.as_mut().unwrap().enabled = false;
        assert_eq!(at(&d, 0, 0)[3], 1.0);
    }
}
