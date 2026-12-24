//! The canvas without a graphics card. Slower, but shows the same picture.

use crate::view::{DisplayLut, LUT_SIZE, View};
use rayon::prelude::*;
use std::collections::HashMap;
use std::sync::Arc;
use std::time::{Duration, Instant};
use yarumi_document::composite::Compositor;
use yarumi_document::edit::linear_to_srgb;
use yarumi_document::layer::{Dirty, diff};
use yarumi_document::{Document, Rect, Rgba, TILE, TileCoord};

type Key = (u32, i32, i32);

/// Reduced copies of finished tiles by level and position.
#[derive(Default)]
pub struct SoftwareCanvas {
    doc: Option<Arc<Document>>,
    tiles: HashMap<Key, (Vec<Rgba>, u64)>,
    frame: u64,
}

/// Memory limit for cached tiles.
const MAX_TILES: usize = 1024;

impl SoftwareCanvas {
    pub fn set_document(&mut self, doc: &Arc<Document>) {
        let dirty = self.doc.as_ref().map_or(Dirty::All, |old| {
            if Arc::ptr_eq(old, doc) {
                Dirty::Tiles(Default::default())
            } else {
                diff(old, doc)
            }
        });
        match dirty {
            Dirty::All => self.tiles.clear(),
            Dirty::Tiles(t) => self
                .tiles
                .retain(|k, _| !t.iter().any(|c| (c.0 >> k.0, c.1 >> k.0) == (k.1, k.2))),
        }
        self.doc = Some(doc.clone());
    }

    /// RGBA pixels of the view, and whether every visible tile was ready in time.
    pub fn render(&mut self, v: &View, lut: &DisplayLut, budget: Option<Duration>) -> (Vec<u8>, bool) {
        let mut out = vec![0u8; v.width as usize * v.height as usize * 4];
        let Some(doc) = self.doc.clone() else {
            return (out, true);
        };
        self.frame += 1;
        let level = v.level();
        let vis = v.visible(doc.width, doc.height);
        let mut missing: Vec<Key> = Vec::new();
        let span = (TILE as i32) << level;
        if !vis.is_empty() {
            for y in vis.y0 / span..=(vis.y1 - 1) / span {
                for x in vis.x0 / span..=(vis.x1 - 1) / span {
                    match self.tiles.get_mut(&(level, x, y)) {
                        Some(t) => t.1 = self.frame,
                        None => missing.push((level, x, y)),
                    }
                }
            }
        }
        let start = Instant::now();
        let comp = Compositor::new(&doc.layers, doc.hdr());
        let mut complete = true;
        for batch in missing.chunks(rayon::current_num_threads().max(1)) {
            if budget.is_some_and(|b| start.elapsed() > b) {
                complete = false;
                break;
            }
            let made: Vec<_> = batch.par_iter().map(|&k| (k, reduced(&comp, &doc, k))).collect();
            self.tiles.extend(made.into_iter().map(|(k, t)| (k, (t, self.frame))));
        }
        if self.tiles.len() > MAX_TILES {
            let frame = self.frame;
            self.tiles.retain(|_, t| t.1 + 30 > frame);
        }

        let (mx, my, t) = v.matrix();
        let (cw, ch) = (doc.width as f32, doc.height as f32);
        let f = 1.0 / (1u32 << level) as f32;
        let edge = (((cw * f).ceil() as i32) - 1, ((ch * f).ceil() as i32) - 1);
        let texel = |x: i32, y: i32| -> Rgba {
            let (x, y) = (x.clamp(0, edge.0), y.clamp(0, edge.1));
            self.tiles
                .get(&(level, x >> 8, y >> 8))
                .map_or([0.0; 4], |t| t.0[(y & 255) as usize * TILE + (x & 255) as usize])
        };
        let sel = doc.selection.as_ref();
        let selected = |x: f32, y: f32| {
            if x < 0.0 || y < 0.0 || x >= cw || y >= ch {
                0.0
            } else {
                sel.map_or(0.0, |s| s.get(x as i32, y as i32))
            }
        };
        let px = mx[0].hypot(mx[1]);
        out.par_chunks_mut(v.width as usize * 4)
            .enumerate()
            .for_each(|(row, line)| {
                for (col, o) in line.as_chunks_mut::<4>().0.iter_mut().enumerate() {
                    let (sx, sy) = (col as f32 + 0.5, row as f32 + 0.5);
                    let c = [mx[0] * sx + my[0] * sy + t[0], mx[1] * sx + my[1] * sy + t[1]];
                    let mut rgb = v.background;
                    let inside = c[0] >= 0.0 && c[1] >= 0.0 && c[0] < cw && c[1] < ch;
                    if inside {
                        let l = [c[0] * f, c[1] * f];
                        let s = if v.nearest() {
                            texel(l[0].floor() as i32, l[1].floor() as i32)
                        } else {
                            let q = [l[0] - 0.5, l[1] - 0.5];
                            let i = [q[0].floor(), q[1].floor()];
                            let w = [q[0] - i[0], q[1] - i[1]];
                            let (x, y) = (i[0] as i32, i[1] as i32);
                            let (a, b, c, d) = (texel(x, y), texel(x + 1, y), texel(x, y + 1), texel(x + 1, y + 1));
                            std::array::from_fn(|k| {
                                (a[k] * (1.0 - w[0]) + b[k] * w[0]) * (1.0 - w[1])
                                    + (c[k] * (1.0 - w[0]) + d[k] * w[0]) * w[1]
                            })
                        };
                        let raw = [s[0], s[1], s[2]].map(|x| x / s[3].max(1e-6));
                        let shown = show(lut, raw);
                        let check = v.checks[((col / 8 + row / 8) % 2 != 0) as usize];
                        let a = s[3].clamp(0.0, 1.0);
                        rgb = std::array::from_fn(|k| check[k] * (1.0 - a) + shown[k] * a);
                        if v.clipping && s[3] > 0.0 {
                            if raw.iter().any(|x| *x > 1.0001) || raw.iter().all(|x| *x >= 0.9995) {
                                rgb = [1.0, 0.1, 0.1];
                            }
                            if raw.iter().all(|x| *x <= 0.0005) {
                                rgb = [0.1, 0.3, 1.0];
                            }
                        }
                        if let Some(step) = v.grid {
                            let g = |x: f32| ((x / step + 0.5).rem_euclid(1.0) - 0.5).abs() * step;
                            if g(c[0]).min(g(c[1])) < px * 0.5 {
                                rgb = std::array::from_fn(|k| rgb[k] * 0.55 + [0.55, 0.36, 0.96][k] * 0.45);
                            }
                        }
                    }
                    if sel.is_some() {
                        if v.quick_mask {
                            if inside {
                                let k = v.overlay[3] * (1.0 - selected(c[0], c[1]));
                                rgb = std::array::from_fn(|i| rgb[i] * (1.0 - k) + v.overlay[i] * k);
                            }
                        } else {
                            let at = |d: [f32; 2], k: f32| selected(c[0] + d[0] * k, c[1] + d[1] * k) >= 0.5;
                            let n = [at(mx, 0.75), at(mx, -0.75), at(my, 0.75), at(my, -0.75)];
                            if n.contains(&true) && n.contains(&false) {
                                let k = ((sx + sy) / 8.0 - v.phase).rem_euclid(1.0);
                                rgb = [if k < 0.5 { 1.0 } else { 0.0 }; 3];
                            }
                        }
                    }
                    for k in 0..3 {
                        o[k] = (rgb[k].clamp(0.0, 1.0) * 255.0 + 0.5) as u8;
                    }
                    o[3] = 255;
                }
            });
        (out, complete)
    }
}

/// Document colour to screen colour through the display table.
pub fn show(lut: &DisplayLut, c: [f32; 3]) -> [f32; 3] {
    let n = LUT_SIZE;
    let c = c.map(|x| {
        if lut.linear_input {
            linear_to_srgb(x.max(0.0))
        } else {
            x
        }
        .clamp(0.0, 1.0)
            * (n - 1) as f32
    });
    let i = c.map(|x| (x as usize).min(n - 2));
    let w: [f32; 3] = std::array::from_fn(|k| c[k] - i[k] as f32);
    let mut o = [0.0; 3];
    for corner in 0..8 {
        let b = [corner & 1, corner >> 1 & 1, corner >> 2 & 1];
        let k: f32 = (0..3).map(|a| if b[a] == 1 { w[a] } else { 1.0 - w[a] }).product();
        let e = lut.table[(i[0] + b[0]) + n * ((i[1] + b[1]) + n * (i[2] + b[2]))];
        (0..3).for_each(|a| o[a] += e[a] * k);
    }
    o
}

/// One display tile: the finished canvas averaged over blocks of `2^level` pixels.
fn reduced(comp: &Compositor, doc: &Document, (level, x, y): Key) -> Vec<Rgba> {
    if level == 0 {
        return comp.tile((x, y));
    }
    let mut out = vec![[0.0f32; 4]; TILE * TILE];
    let (n, f) = (1i32 << level, 1usize << level);
    let part = TILE / f;
    let tiles: Vec<TileCoord> = (0..n * n).map(|i| (x * n + i % n, y * n + i / n)).collect();
    for c in tiles {
        let o = (c.0 * TILE as i32, c.1 * TILE as i32);
        let area = Rect::new(o.0, o.1, o.0 + TILE as i32, o.1 + TILE as i32).intersect(&doc.canvas());
        if area.is_empty() {
            continue;
        }
        let px = comp.tile(c);
        let (iw, ih) = (area.width() as usize, area.height() as usize);
        let at = ((c.0 - x * n) as usize * part, (c.1 - y * n) as usize * part);
        for qy in 0..part {
            for qx in 0..part {
                let (x1, y1) = ((qx * f + f).min(iw), (qy * f + f).min(ih));
                let (mut a, mut k) = ([0.0f32; 4], 0.0f32);
                for yy in qy * f..y1 {
                    for p in &px[(yy * TILE + (qx * f).min(x1))..(yy * TILE + x1)] {
                        (0..4).for_each(|i| a[i] += p[i]);
                        k += 1.0;
                    }
                }
                out[(at.1 + qy) * TILE + at.0 + qx] = a.map(|v| v / k.max(1.0));
            }
        }
    }
    out
}
