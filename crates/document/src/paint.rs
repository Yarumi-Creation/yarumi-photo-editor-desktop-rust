//! Brush engine. A stroke gathers coverage in a buffer of its own, then combines it with the untouched pixels it
//! started from, so overlapping dabs never exceed the stroke's opacity. Only tiles under new dabs are recomputed.

use crate::blend::{lum, over};
use crate::composite::unpremultiply;
use crate::tile::{Pixels, TILE, TILE_AREA, Tile, TileCoord};
use crate::{BlendMode, Depth, Plane, Rect, Rgba, TileMap};
use rayon::prelude::*;
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::sync::Arc;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Brush {
    /// Diameter in pixels.
    pub size: f32,
    pub hardness: f32,
    pub opacity: f32,
    /// How much of the opacity one dab lays down.
    pub flow: f32,
    /// Distance between dabs as a fraction of the size.
    pub spacing: f32,
    /// 0 follows the pointer exactly, 1 trails far behind it.
    pub smoothing: f32,
    /// Height divided by width of the tip.
    pub roundness: f32,
    pub angle: f32,
    pub scatter: f32,
    pub size_jitter: f32,
    pub angle_jitter: f32,
    pub opacity_jitter: f32,
    pub hue_jitter: f32,
    /// Breaks up the tip with repeatable noise.
    pub texture: f32,
    pub pressure_size: bool,
    pub pressure_opacity: bool,
    /// Hard, aliased edges.
    pub pencil: bool,
    pub symmetry: Symmetry,
    pub blend: BlendMode,
}

impl Default for Brush {
    fn default() -> Self {
        Self {
            size: 40.0,
            hardness: 0.8,
            opacity: 1.0,
            flow: 1.0,
            spacing: 0.1,
            smoothing: 0.0,
            roundness: 1.0,
            angle: 0.0,
            scatter: 0.0,
            size_jitter: 0.0,
            angle_jitter: 0.0,
            opacity_jitter: 0.0,
            hue_jitter: 0.0,
            texture: 0.0,
            pressure_size: false,
            pressure_opacity: false,
            pencil: false,
            symmetry: Symmetry::None,
            blend: BlendMode::Normal,
        }
    }
}

/// Mirroring about the canvas centre.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum Symmetry {
    None,
    Vertical,
    Horizontal,
    Both,
    /// Rotated copies.
    Radial(u8),
}

#[derive(Debug, Clone)]
pub enum Mode {
    Paint([f32; 3]),
    Erase,
    /// Copy from `source` at an offset (layer coordinates).
    Clone {
        source: TileMap,
        dx: i32,
        dy: i32,
    },
    Dodge,
    Burn,
    Saturate,
    Desaturate,
    Blur,
    Sharpen,
    RedEye,
    /// Drags colour along. `paint` mixes in a colour of its own (mixer brush).
    Smudge {
        paint: Option<[f32; 3]>,
    },
}

#[derive(Debug, Clone, Copy)]
struct Dab {
    x: f32,
    y: f32,
    r: f32,
    angle: f32,
    alpha: f32,
    hue: f32,
}

impl Dab {
    fn bounds(&self) -> Rect {
        let r = self.r + 1.0;
        Rect::new(
            (self.x - r).floor() as i32,
            (self.y - r).floor() as i32,
            (self.x + r).ceil() as i32 + 1,
            (self.y + r).ceil() as i32 + 1,
        )
    }
}

/// A stroke in progress on one layer (or its mask). Coordinates given to it are canvas coordinates.
pub struct Stroke {
    brush: Brush,
    mode: Mode,
    base: TileMap,
    base_mask: Option<Plane>,
    depth: Depth,
    offset: (i32, i32),
    canvas: Rect,
    selection: Option<Plane>,
    lock_alpha: bool,
    cover: HashMap<TileCoord, Vec<f32>>,
    hues: HashMap<TileCoord, Vec<f32>>,
    /// Smudging works on pixels directly because each dab depends on the last.
    live: HashMap<TileCoord, Vec<Rgba>>,
    carry: Vec<Rgba>,
    changed: Vec<TileCoord>,
    points: Vec<[f32; 3]>,
    smooth: Option<[f32; 3]>,
    left: f32,
    rng: u32,
}

impl Stroke {
    #[allow(clippy::too_many_arguments)]
    pub fn new(
        brush: Brush,
        mode: Mode,
        base: TileMap,
        depth: Depth,
        offset: (i32, i32),
        canvas: Rect,
        selection: Option<Plane>,
        lock_alpha: bool,
    ) -> Self {
        Self {
            brush,
            mode,
            base,
            base_mask: None,
            depth,
            offset,
            canvas,
            selection,
            lock_alpha,
            cover: HashMap::new(),
            hues: HashMap::new(),
            live: HashMap::new(),
            carry: Vec::new(),
            changed: Vec::new(),
            points: Vec::new(),
            smooth: None,
            left: 0.0,
            rng: 0x9E37_79B9,
        }
    }
    /// Paint on a mask instead: colours count by their brightness.
    pub fn on_mask(
        brush: Brush,
        mode: Mode,
        mask: Plane,
        offset: (i32, i32),
        canvas: Rect,
        sel: Option<Plane>,
    ) -> Self {
        let mut s = Self::new(brush, mode, TileMap::default(), Depth::U16, offset, canvas, sel, false);
        s.base_mask = Some(mask);
        s
    }

    fn random(&mut self) -> f32 {
        self.rng ^= self.rng << 13;
        self.rng ^= self.rng >> 17;
        self.rng ^= self.rng << 5;
        self.rng as f32 / u32::MAX as f32 * 2.0 - 1.0
    }

    /// Feed one pointer position. `pressure` is 1 for devices that do not report it.
    pub fn add(&mut self, x: f32, y: f32, pressure: f32) {
        let p = [x, y, pressure.clamp(0.0, 1.0)];
        let q = match self.smooth {
            Some(s) => {
                let k = 1.0 - self.brush.smoothing.clamp(0.0, 1.0) * 0.93;
                std::array::from_fn(|i| s[i] + (p[i] - s[i]) * k)
            }
            None => p,
        };
        self.smooth = Some(q);
        self.points.push(q);
        let n = self.points.len();
        let mid = |a: [f32; 3], b: [f32; 3]| std::array::from_fn(|i| (a[i] + b[i]) / 2.0);
        let mut dabs = Vec::new();
        match n {
            1 => self.dab(q, &mut dabs),
            2 => self.line(self.points[0], mid(self.points[0], q), &mut dabs),
            _ => {
                // A quadratic through the midpoints with the middle point as control: smooth joins at any speed.
                let (a, c, b) = (self.points[n - 3], self.points[n - 2], self.points[n - 1]);
                let (p0, p2) = (mid(a, c), mid(c, b));
                let len = (p2[0] - p0[0]).hypot(p2[1] - p0[1]) + (c[0] - p0[0]).hypot(c[1] - p0[1]);
                let steps = (len / 4.0).ceil().clamp(1.0, 256.0) as i32;
                let mut last = p0;
                for i in 1..=steps {
                    let t = i as f32 / steps as f32;
                    let e = std::array::from_fn(|k| {
                        (1.0 - t) * (1.0 - t) * p0[k] + 2.0 * t * (1.0 - t) * c[k] + t * t * p2[k]
                    });
                    self.line(last, e, &mut dabs);
                    last = e;
                }
            }
        }
        self.stamp(dabs);
    }

    /// Draw the last stretch up to where the pointer was released.
    pub fn finish(&mut self) {
        let n = self.points.len();
        if n >= 2 {
            let (a, b) = (self.points[n - 2], self.points[n - 1]);
            let mut dabs = Vec::new();
            self.line(std::array::from_fn(|i| (a[i] + b[i]) / 2.0), b, &mut dabs);
            self.stamp(dabs);
        }
    }

    fn line(&mut self, a: [f32; 3], b: [f32; 3], out: &mut Vec<Dab>) {
        let len = (b[0] - a[0]).hypot(b[1] - a[1]);
        if len <= 0.0 {
            return;
        }
        let step = (self.brush.size * self.brush.spacing.clamp(0.01, 10.0)).max(0.5);
        let mut at = step - self.left;
        while at <= len {
            let t = at / len;
            self.dab(std::array::from_fn(|i| a[i] + (b[i] - a[i]) * t), out);
            at += step;
        }
        self.left = len - (at - step);
    }

    fn dab(&mut self, p: [f32; 3], out: &mut Vec<Dab>) {
        let b = self.brush.clone();
        let mut size = b.size.max(0.5);
        if b.pressure_size {
            size *= p[2];
        }
        size *= 1.0 - b.size_jitter * (self.random() * 0.5 + 0.5);
        let mut alpha = b.flow;
        if b.pressure_opacity {
            alpha *= p[2];
        }
        alpha *= 1.0 - b.opacity_jitter * (self.random() * 0.5 + 0.5);
        let angle = b.angle + b.angle_jitter * self.random() * 180.0;
        let (sx, sy) = (self.random() * b.scatter * b.size, self.random() * b.scatter * b.size);
        let hue = self.random() * b.hue_jitter * 0.5;
        let d = Dab {
            x: p[0] + sx,
            y: p[1] + sy,
            r: (size / 2.0).max(0.5),
            angle,
            alpha,
            hue,
        };
        let (w, h) = (self.canvas.width() as f32, self.canvas.height() as f32);
        let mirror_x = |d: Dab| Dab {
            x: w - d.x,
            angle: -d.angle,
            ..d
        };
        let mirror_y = |d: Dab| Dab {
            y: h - d.y,
            angle: -d.angle,
            ..d
        };
        match b.symmetry {
            Symmetry::None => out.push(d),
            Symmetry::Vertical => out.extend([d, mirror_x(d)]),
            Symmetry::Horizontal => out.extend([d, mirror_y(d)]),
            Symmetry::Both => out.extend([d, mirror_x(d), mirror_y(d), mirror_x(mirror_y(d))]),
            Symmetry::Radial(n) => {
                let n = n.clamp(1, 32);
                for i in 0..n {
                    let deg = i as f32 * 360.0 / n as f32;
                    let (s, c) = deg.to_radians().sin_cos();
                    let (x, y) = (d.x - w / 2.0, d.y - h / 2.0);
                    out.push(Dab {
                        x: w / 2.0 + x * c - y * s,
                        y: h / 2.0 + x * s + y * c,
                        angle: d.angle + deg,
                        ..d
                    });
                }
            }
        }
    }

    /// Tip coverage at an offset from the dab's centre.
    fn tip(b: &Brush, d: &Dab, x: f32, y: f32) -> f32 {
        let (dx, dy) = (x - d.x, y - d.y);
        let dist = if b.roundness < 0.999 || d.angle != 0.0 {
            let (s, c) = d.angle.to_radians().sin_cos();
            (dx * c + dy * s).hypot((-dx * s + dy * c) / b.roundness.max(0.02))
        } else {
            dx.hypot(dy)
        };
        if b.pencil {
            return if dist <= d.r { 1.0 } else { 0.0 };
        }
        let edge = (d.r - dist + 0.5).clamp(0.0, 1.0);
        let inner = d.r * b.hardness.clamp(0.0, 1.0);
        let mut v = if dist > inner && d.r > inner {
            let t = ((dist - inner) / (d.r - inner)).min(1.0);
            edge * (1.0 - t * t * (3.0 - 2.0 * t))
        } else {
            edge
        };
        if b.texture > 0.0 {
            let mut h = (x as i32 as u32).wrapping_mul(0x9E37_79B1) ^ (y as i32 as u32).wrapping_mul(0x85EB_CA77);
            h = (h ^ (h >> 15)).wrapping_mul(0x2C1B_3C6D);
            v *= 1.0 - b.texture * ((h ^ (h >> 13)) as f32 / u32::MAX as f32);
        }
        v
    }

    fn stamp(&mut self, mut dabs: Vec<Dab>) {
        if dabs.is_empty() {
            return;
        }
        for d in &mut dabs {
            d.x -= self.offset.0 as f32;
            d.y -= self.offset.1 as f32;
        }
        if let Mode::Smudge { paint } = self.mode {
            for d in &dabs {
                self.smudge(d, paint);
            }
            return;
        }
        let mut per_tile: HashMap<TileCoord, Vec<Dab>> = HashMap::new();
        let canvas = self.canvas.offset(-self.offset.0, -self.offset.1);
        for d in &dabs {
            for c in d.bounds().intersect(&canvas).tiles() {
                per_tile.entry(c).or_default().push(*d);
            }
        }
        let hue = self.brush.hue_jitter > 0.0;
        let work: Vec<_> = per_tile
            .into_iter()
            .map(|(c, d)| {
                let cover = self.cover.remove(&c).unwrap_or_else(|| vec![0.0; TILE_AREA]);
                let hues = if hue {
                    self.hues.remove(&c).unwrap_or_else(|| vec![0.0; TILE_AREA])
                } else {
                    Vec::new()
                };
                (c, d, cover, hues)
            })
            .collect();
        let b = &self.brush;
        let done: Vec<_> = work
            .into_par_iter()
            .map(|(c, dabs, mut cover, mut hues)| {
                let (ox, oy) = (c.0 * TILE as i32, c.1 * TILE as i32);
                let here = Rect::new(ox, oy, ox + TILE as i32, oy + TILE as i32);
                for d in &dabs {
                    let r = d.bounds().intersect(&here);
                    for y in r.y0..r.y1 {
                        for x in r.x0..r.x1 {
                            let a = Self::tip(b, d, x as f32 + 0.5, y as f32 + 0.5) * d.alpha;
                            if a > 0.0 {
                                let i = (y - oy) as usize * TILE + (x - ox) as usize;
                                cover[i] += (1.0 - cover[i]) * a;
                                if let Some(h) = hues.get_mut(i) {
                                    *h += (d.hue - *h) * a;
                                }
                            }
                        }
                    }
                }
                (c, cover, hues)
            })
            .collect();
        for (c, cover, hues) in done {
            self.cover.insert(c, cover);
            if hue {
                self.hues.insert(c, hues);
            }
            if !self.changed.contains(&c) {
                self.changed.push(c);
            }
        }
    }

    fn smudge(&mut self, d: &Dab, paint: Option<[f32; 3]>) {
        let r = d.bounds();
        let (w, h) = (r.width(), r.height());
        let strength = (self.brush.opacity * 0.98).clamp(0.0, 0.98);
        let canvas = self.canvas.offset(-self.offset.0, -self.offset.1);
        for c in r.intersect(&canvas).tiles() {
            if !self.live.contains_key(&c) {
                let t = self
                    .base
                    .tile_f32(c)
                    .into_iter()
                    .map(|p| [p[0] * p[3], p[1] * p[3], p[2] * p[3], p[3]]);
                self.live.insert(c, t.collect());
            }
        }
        let fresh = self.carry.len() != (w * h) as usize;
        if fresh {
            self.carry = vec![[0.0; 4]; (w * h) as usize];
        }
        for y in 0..h {
            for x in 0..w {
                let (px, py) = (r.x0 + x, r.y0 + y);
                if !canvas.contains(px, py) {
                    continue;
                }
                let ((tx, ix), (ty, iy)) = (crate::tile::split(px), crate::tile::split(py));
                let Some(t) = self.live.get_mut(&(tx, ty)) else {
                    continue;
                };
                let p = &mut t[iy * TILE + ix];
                let q = &mut self.carry[(y * w + x) as usize];
                if fresh {
                    *q = *p;
                    if let Some(c) = paint {
                        *q = [c[0], c[1], c[2], 1.0];
                    }
                }
                let sel = self
                    .selection
                    .as_ref()
                    .map_or(1.0, |s| s.get(px + self.offset.0, py + self.offset.1));
                let k = Self::tip(&self.brush, d, px as f32 + 0.5, py as f32 + 0.5) * d.alpha * sel;
                let mixed: Rgba = std::array::from_fn(|i| p[i] + (q[i] - p[i]) * strength);
                *p = std::array::from_fn(|i| p[i] + (mixed[i] - p[i]) * k);
                let keep = if paint.is_some() { 0.97 } else { strength };
                *q = std::array::from_fn(|i| p[i] + (q[i] - p[i]) * keep);
            }
        }
        for c in r.intersect(&canvas).tiles() {
            if !self.changed.contains(&c) {
                self.changed.push(c);
            }
        }
    }

    /// Tiles changed since the last call, combined with the original pixels.
    pub fn take(&mut self) -> Vec<(TileCoord, Arc<Tile>)> {
        let changed = std::mem::take(&mut self.changed);
        changed
            .into_par_iter()
            .map(|c| (c, Tile::new(Pixels::from_f32(self.depth, &self.combine(c)))))
            .collect()
    }
    /// The same for a stroke on a mask.
    pub fn take_mask(&mut self) -> Vec<(TileCoord, Vec<f32>)> {
        let Some(mask) = &self.base_mask else { return Vec::new() };
        let target = match &self.mode {
            Mode::Paint(c) => lum(*c),
            _ => 0.0,
        };
        std::mem::take(&mut self.changed)
            .into_iter()
            .map(|c| {
                let mut v = mask.tile_f32(c);
                if let Some(cover) = self.cover.get(&c) {
                    for (i, v) in v.iter_mut().enumerate() {
                        *v += (target - *v) * cover[i] * self.brush.opacity * self.sel(c, i);
                    }
                }
                (c, v)
            })
            .collect()
    }
    /// Coverage of the whole stroke in layer coordinates, for healing after the pointer is released.
    pub fn coverage(&self) -> Plane {
        let mut p = Plane::default();
        p.set(
            self.cover
                .iter()
                .map(|(&c, v)| (c, v.iter().enumerate().map(|(i, v)| v * self.sel(c, i)).collect()))
                .collect(),
        );
        p
    }
    fn sel(&self, c: TileCoord, i: usize) -> f32 {
        self.selection.as_ref().map_or(1.0, |s| {
            s.get(
                c.0 * TILE as i32 + (i % TILE) as i32 + self.offset.0,
                c.1 * TILE as i32 + (i / TILE) as i32 + self.offset.1,
            )
        })
    }

    fn combine(&self, c: TileCoord) -> Vec<Rgba> {
        if let Some(l) = self.live.get(&c) {
            return l.iter().map(|&p| unpremultiply(p)).collect();
        }
        let mut px = self.base.tile_f32(c);
        let Some(cover) = self.cover.get(&c) else { return px };
        let hues = self.hues.get(&c);
        let (ox, oy) = (c.0 * TILE as i32, c.1 * TILE as i32);
        let hdr = self.depth == Depth::F32;
        let near = matches!(self.mode, Mode::Blur | Mode::Sharpen).then(|| {
            self.base
                .to_raster(Rect::new(ox, oy, ox + TILE as i32, oy + TILE as i32).grow(2))
        });
        for (i, p) in px.iter_mut().enumerate() {
            if cover[i] <= 0.0 {
                continue;
            }
            let k = cover[i] * self.brush.opacity * self.sel(c, i);
            let (x, y) = (ox + (i % TILE) as i32, oy + (i / TILE) as i32);
            let rgb = [p[0], p[1], p[2]];
            let put = |p: &mut Rgba, s: [f32; 3], a: f32| {
                let back = [p[0] * p[3], p[1] * p[3], p[2] * p[3], p[3]];
                *p = unpremultiply(over(back, s, a, self.brush.blend, self.lock_alpha, hdr));
            };
            let mut tone = |f: &dyn Fn(f32) -> f32| {
                (0..3).for_each(|j| p[j] += (f(rgb[j]) - rgb[j]) * k);
            };
            let l = lum(rgb);
            match &self.mode {
                Mode::Paint(col) => {
                    let mut col = *col;
                    if let Some(h) = hues {
                        let mut q = crate::adjust::rgb_to_hsl(col);
                        q[0] = (q[0] + h[i]).rem_euclid(1.0);
                        col = crate::adjust::hsl_to_rgb(q);
                    }
                    put(p, col, k);
                }
                Mode::Erase if self.lock_alpha => {}
                Mode::Erase => p[3] *= 1.0 - k,
                Mode::Clone { source, dx, dy } => {
                    let s = source.get(x + dx, y + dy);
                    put(p, [s[0], s[1], s[2]], s[3] * k);
                }
                Mode::Dodge => tone(&|v| v.max(0.0).powf(0.6)),
                Mode::Burn => tone(&|v| v.max(0.0).powf(1.6)),
                Mode::Saturate => tone(&|v| (l + (v - l) * 1.6).clamp(0.0, if hdr { f32::MAX } else { 1.0 })),
                Mode::Desaturate => tone(&|_| l),
                Mode::RedEye => {
                    let other = rgb[1].max(rgb[2]);
                    if rgb[0] > other * 1.4 {
                        p[0] += ((rgb[1] + rgb[2]) / 2.0 - rgb[0]) * k;
                    }
                }
                Mode::Blur | Mode::Sharpen => {
                    let Some(n) = &near else { continue };
                    let (cx, cy) = ((i % TILE) as i32 + 2, (i / TILE) as i32 + 2);
                    let (mut a, mut sum) = ([0.0; 4], 0.0);
                    for dy in -2..=2 {
                        for dx in -2..=2 {
                            let q = n.clamped(cx + dx, cy + dy);
                            let w = [6.0, 4.0, 1.0][dx.unsigned_abs() as usize]
                                * [6.0, 4.0, 1.0][dy.unsigned_abs() as usize];
                            (0..3).for_each(|j| a[j] += q[j] * q[3] * w);
                            a[3] += q[3] * w;
                            sum += w;
                        }
                    }
                    let s = if matches!(self.mode, Mode::Blur) { k } else { -k };
                    let b = unpremultiply(a);
                    (0..3).for_each(|j| p[j] = (p[j] + (b[j] - p[j]) * s).max(0.0));
                    if s > 0.0 && !self.lock_alpha {
                        p[3] += (a[3] / sum - p[3]) * s;
                    }
                }
                Mode::Smudge { .. } => {}
            }
        }
        px
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn stroke(b: Brush, mode: Mode, base: TileMap, pts: &[(f32, f32)]) -> TileMap {
        let mut s = Stroke::new(
            b,
            mode,
            base.clone(),
            Depth::U16,
            (0, 0),
            Rect::new(0, 0, 600, 400),
            None,
            false,
        );
        let mut out = base;
        for &(x, y) in pts {
            s.add(x, y, 1.0);
            out.set(s.take());
        }
        s.finish();
        out.set(s.take());
        out
    }
    fn white() -> TileMap {
        TileMap::generate(Depth::U16, Rect::new(0, 0, 600, 400), |_, _| [1.0; 4])
    }

    #[test]
    fn fast_strokes_have_no_gaps_and_reach_both_ends() {
        let b = Brush {
            size: 20.0,
            hardness: 1.0,
            ..Default::default()
        };
        // Four widely spaced events, as from a quick flick.
        let m = stroke(
            b,
            Mode::Paint([1.0, 0.0, 0.0]),
            TileMap::default(),
            &[(20.0, 50.0), (220.0, 50.0), (400.0, 50.0), (580.0, 50.0)],
        );
        for x in 20..=580 {
            assert!(m.get(x, 50)[3] > 0.99, "gap at {x}");
        }
        assert_eq!(m.get(300, 70)[3], 0.0);
    }

    #[test]
    fn overlapping_dabs_stay_within_stroke_opacity() {
        let b = Brush {
            size: 30.0,
            opacity: 0.5,
            ..Default::default()
        };
        let m = stroke(
            b,
            Mode::Paint([0.0; 3]),
            TileMap::default(),
            &[(50.0, 50.0), (90.0, 50.0), (50.0, 50.0), (90.0, 50.0)],
        );
        assert!((m.get(70, 50)[3] - 0.5).abs() < 0.001, "{:?}", m.get(70, 50));
    }

    #[test]
    fn erase_clone_and_symmetry() {
        let b = Brush {
            size: 20.0,
            hardness: 1.0,
            ..Default::default()
        };
        assert_eq!(
            stroke(b.clone(), Mode::Erase, white(), &[(50.0, 50.0)]).get(50, 50)[3],
            0.0
        );
        let src = TileMap::generate(Depth::U16, Rect::new(0, 0, 100, 400), |_, _| [0.0, 1.0, 0.0, 1.0]);
        let m = stroke(
            b.clone(),
            Mode::Clone {
                source: src,
                dx: -300,
                dy: 0,
            },
            white(),
            &[(350.0, 50.0)],
        );
        assert_eq!(m.get(350, 50), [0.0, 1.0, 0.0, 1.0]);
        let m = stroke(
            Brush {
                symmetry: Symmetry::Both,
                ..b
            },
            Mode::Paint([0.0; 3]),
            TileMap::default(),
            &[(50.0, 50.0)],
        );
        for (x, y) in [(50, 50), (549, 50), (50, 349), (549, 349)] {
            assert_eq!(m.get(x, y)[3], 1.0);
        }
    }

    #[test]
    fn selection_limits_paint_and_masks_take_brightness() {
        let sel = Plane::generate(Rect::new(0, 0, 50, 400), |_, _| 1.0);
        let b = Brush {
            size: 20.0,
            hardness: 1.0,
            ..Default::default()
        };
        let c = Rect::new(0, 0, 600, 400);
        let mut s = Stroke::new(
            b.clone(),
            Mode::Paint([0.0; 3]),
            white(),
            Depth::U16,
            (0, 0),
            c,
            Some(sel),
            false,
        );
        s.add(50.0, 50.0, 1.0);
        let mut m = white();
        m.set(s.take());
        assert_eq!((m.get(45, 50)[0], m.get(55, 50)[0]), (0.0, 1.0));
        let mut s = Stroke::on_mask(b, Mode::Paint([0.0; 3]), Plane::solid(1.0), (0, 0), c, None);
        s.add(50.0, 50.0, 1.0);
        let mut p = Plane::solid(1.0);
        p.set(s.take_mask());
        assert_eq!((p.get(50, 50), p.get(80, 50)), (0.0, 1.0));
    }

    #[test]
    fn smudge_drags_colour() {
        let half = TileMap::generate(Depth::U16, Rect::new(0, 0, 600, 400), |x, _| {
            [if x < 100 { 1.0 } else { 0.0 }, 0.0, 0.0, 1.0]
        });
        let b = Brush {
            size: 20.0,
            ..Default::default()
        };
        let m = stroke(
            b,
            Mode::Smudge { paint: None },
            half,
            &[(80.0, 50.0), (90.0, 50.0), (100.0, 50.0), (110.0, 50.0), (120.0, 50.0)],
        );
        assert!(m.get(108, 50)[0] > 0.3, "{:?}", m.get(108, 50));
        assert_eq!(m.get(300, 50)[0], 0.0);
    }
}
