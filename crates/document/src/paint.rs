//! Strokes. A dry stroke gathers coverage in a buffer of its own, then combines it with the untouched pixels it
//! started from, so overlapping dabs never exceed the stroke's opacity. Mixing brushes work on the pixels themselves,
//! because every dab depends on the last. Only tiles under new dabs are recomputed.

use crate::blend::{lum, over};
pub use crate::brush::{Brush, Symmetry};
use crate::brush::{Dab, Engine, Grain, Look, Reading, Sensor, Steady};
use crate::composite::unpremultiply;
use crate::pigment;
use crate::steady::{Sample, Steadier};
use crate::tile::{Pixels, TILE, TILE_AREA, Tile, TileCoord, split};
use crate::{BlendMode, Depth, Plane, Rect, Rgba, TileMap};
use rayon::prelude::*;
use std::collections::HashMap;
use std::sync::Arc;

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
    /// Gives pixels resembling `from` another hue and keeps their brightness.
    Recolor {
        color: [f32; 3],
        from: [f32; 3],
        tolerance: f32,
    },
    /// Drags colour along. `paint` mixes in a colour of its own (mixer brush).
    Smudge {
        paint: Option<[f32; 3]>,
    },
    /// Bends the picture under the brush.
    Warp(Warp),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Warp {
    Push,
    Grow,
    Shrink,
    Twist,
}

impl Dab {
    fn bounds(&self) -> Rect {
        // Turned squares and pictures reach out to their corners.
        let r = self.r * 1.42 + 1.0;
        Rect::new(
            (self.x - r).floor() as i32,
            (self.y - r).floor() as i32,
            (self.x + r).ceil() as i32 + 1,
            (self.y + r).ceil() as i32 + 1,
        )
    }
}

/// What one brush holds while mixing: colours over its tip, and how much of its paint is left.
#[derive(Default)]
struct Held {
    n: i32,
    px: Vec<Rgba>,
    left: f32,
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
    /// Centre and angle in degrees of the mirror axes.
    axis: (f32, f32, f32),
    /// Paint leaving one side of the picture comes back in on the other.
    wrap: bool,
    unit: f32,
    cover: HashMap<TileCoord, Vec<f32>>,
    /// Hue and lightness offsets, only for brushes that vary them.
    tints: HashMap<TileCoord, Vec<[f32; 2]>>,
    live: HashMap<TileCoord, Vec<Rgba>>,
    held: HashMap<usize, Held>,
    /// How far from each pixel its colour is taken when warping, so a stroke resamples the picture only once.
    field: HashMap<TileCoord, Vec<[f32; 2]>>,
    at: HashMap<usize, (f32, f32)>,
    changed: Vec<TileCoord>,
    steady: Steadier,
    input: Vec<Sample>,
    points: Vec<Sample>,
    left: f32,
    /// Diameter of the last dab, which spaces the next.
    width: f32,
    travel: f32,
    /// Length of the whole stroke, known only when it is drawn again at its end.
    total: Option<f32>,
    speed: f32,
    last_time: Option<(f64, f32, f32)>,
    cells: Vec<(i32, i32)>,
    dabs: usize,
    rng: u32,
}

const SEED: u32 = 0x9E37_79B9;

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
            steady: Steadier::new(brush.steady, brush.smoothing, brush.corners, 1.0),
            axis: (canvas.width() as f32 / 2.0, canvas.height() as f32 / 2.0, 0.0),
            width: brush.size,
            brush,
            mode,
            base,
            base_mask: None,
            depth,
            offset,
            canvas,
            selection,
            lock_alpha,
            wrap: false,
            unit: 1.0,
            cover: HashMap::new(),
            tints: HashMap::new(),
            live: HashMap::new(),
            held: HashMap::new(),
            field: HashMap::new(),
            at: HashMap::new(),
            changed: Vec::new(),
            input: Vec::new(),
            points: Vec::new(),
            left: 0.0,
            travel: 0.0,
            total: None,
            speed: 0.0,
            last_time: None,
            cells: Vec::new(),
            dabs: 0,
            rng: SEED,
        }
    }
    /// Paint on a mask instead: colours count by their brightness.
    pub fn on_mask(
        mut brush: Brush,
        mode: Mode,
        mask: Plane,
        offset: (i32, i32),
        canvas: Rect,
        sel: Option<Plane>,
    ) -> Self {
        // A mask has no colours to mix.
        if brush.engine != Engine::Pixel {
            brush.engine = Engine::Stamp;
        }
        let mut s = Self::new(brush, mode, TileMap::default(), Depth::U16, offset, canvas, sel, false);
        s.base_mask = Some(mask);
        s
    }
    pub fn set_axis(&mut self, x: f32, y: f32, degrees: f32) {
        self.axis = (x, y, degrees);
    }
    pub fn set_wrap(&mut self, on: bool) {
        self.wrap = on;
    }
    /// Canvas pixels per screen pixel, so steadying and speed feel the same at every zoom.
    pub fn set_unit(&mut self, unit: f32) {
        self.unit = unit.max(0.01);
        self.steady = Steadier::new(self.brush.steady, self.brush.smoothing, self.brush.corners, self.unit);
    }
    pub fn brush(&self) -> &Brush {
        &self.brush
    }
    /// Dabs laid down so far.
    pub fn dabs(&self) -> usize {
        self.dabs
    }

    fn random(&mut self) -> f32 {
        self.rng ^= self.rng << 13;
        self.rng ^= self.rng >> 17;
        self.rng ^= self.rng << 5;
        self.rng as f32 / u32::MAX as f32 * 2.0 - 1.0
    }

    /// Feed one pointer position without other sensors. `pressure` is 1 for devices that do not report it.
    pub fn add(&mut self, x: f32, y: f32, pressure: f32) {
        let time = self.input.last().map_or(0.0, |s| s.time + 0.008);
        self.push(Sample {
            x,
            y,
            pressure,
            time,
            ..Default::default()
        });
    }
    pub fn push(&mut self, mut s: Sample) {
        s.pressure = s.pressure.clamp(0.0, 1.0);
        self.input.push(s);
        let mut out = Vec::new();
        self.steady.push(s, &mut out);
        self.draw(&out);
    }
    /// The pointer rests for `seconds`: an airbrush goes on spraying.
    pub fn hold(&mut self, seconds: f32) {
        if !self.brush.airbrush || self.brush.engine != Engine::Stamp {
            return;
        }
        let Some(p) = self.points.last().copied() else { return };
        let mut dabs = Vec::new();
        for _ in 0..(seconds * 60.0).round().clamp(0.0, 30.0) as usize {
            self.dab(&p, 0.0, 0.0, &mut dabs);
        }
        self.stamp(dabs);
    }

    fn draw(&mut self, samples: &[Sample]) {
        let mut dabs = Vec::new();
        for s in samples {
            if self.brush.engine == Engine::Pixel {
                self.cell_to(s, &mut dabs);
            } else {
                self.point(*s, &mut dabs);
            }
        }
        self.stamp(dabs);
    }

    fn point(&mut self, q: Sample, dabs: &mut Vec<Dab>) {
        self.points.push(q);
        let p = &self.points;
        match p.len() {
            // A tip that follows the stroke has to wait until it goes somewhere.
            1 if self.follows() => {}
            1 => self.dab(&q, 0.0, 0.0, dabs),
            2 => {
                let (a, b) = (p[0], p[0].lerp(&q, 0.5));
                self.line(&a, &b, dabs);
            }
            n => {
                // A quadratic through the midpoints with the middle point as control: smooth joins at any speed.
                let (a, c, b) = (p[n - 3], p[n - 2], p[n - 1]);
                let (p0, p2) = (a.lerp(&c, 0.5), c.lerp(&b, 0.5));
                let len = p0.far(&p2) + p0.far(&c);
                let steps = (len / 4.0).ceil().clamp(1.0, 256.0) as i32;
                let mut last = p0;
                for i in 1..=steps {
                    let t = i as f32 / steps as f32;
                    let e = p0.lerp(&c, t).lerp(&c.lerp(&p2, t), t);
                    self.line(&last, &e, dabs);
                    last = e;
                }
            }
        }
        if q.corner {
            self.rest(dabs);
            self.points = vec![q];
        }
        // Only the last three matter; a long stroke must not keep them all.
        if self.points.len() > 8 {
            self.points.drain(..5);
        }
    }
    fn follows(&self) -> bool {
        self.brush.links.iter().any(|l| l.sensor == Sensor::Direction)
    }
    /// From the last midpoint to the last point.
    fn rest(&mut self, dabs: &mut Vec<Dab>) {
        if let [.., a, b] = self.points[..] {
            self.line(&a.lerp(&b, 0.5), &b, dabs);
        }
    }

    /// Draw the last stretch up to where the pointer was released.
    pub fn finish(&mut self) {
        let mut out = Vec::new();
        self.steady.finish(&mut out);
        self.draw(&out);
        self.end();
        let fitted = self.brush.steady == Steady::Bezier && self.brush.smoothing > 0.0 && self.input.len() > 3;
        let pixels = self.brush.engine == Engine::Pixel;
        if (fitted || self.brush.taper_out > 0.0) && !pixels && !matches!(self.mode, Mode::Warp(_)) {
            // The end is known only now, so the stroke is drawn once more from its beginning.
            let total = self.travel;
            self.restart();
            let input = std::mem::take(&mut self.input);
            let mut path = Vec::new();
            if fitted {
                path = self.steady.fitted();
                self.total = Some(path.windows(2).map(|w| w[0].far(&w[1])).sum());
            } else {
                self.total = Some(total);
                let mut again = Steadier::new(self.brush.steady, self.brush.smoothing, self.brush.corners, self.unit);
                input.iter().for_each(|s| again.push(*s, &mut path));
                again.finish(&mut path);
            }
            self.draw(&path);
            self.end();
        }
        if self.brush.engine == Engine::Wash && matches!(self.mode, Mode::Paint(_)) && self.base_mask.is_none() {
            self.settle();
        }
    }
    fn end(&mut self) {
        let mut dabs = Vec::new();
        self.rest(&mut dabs);
        if self.dabs == 0
            && let Some(p) = self.points.last().copied()
        {
            self.dab(&p, 0.0, 0.0, &mut dabs);
        }
        if let Some(c) = self.cells.last().copied().filter(|_| self.cells.len() > 1) {
            self.cell(c, &mut dabs);
            self.cells.clear();
        }
        self.stamp(dabs);
    }
    fn restart(&mut self) {
        let old = self.cover.keys().chain(self.live.keys()).copied().collect::<Vec<_>>();
        old.into_iter().for_each(|c| self.touch(c));
        self.cover.clear();
        self.tints.clear();
        self.live.clear();
        self.held.clear();
        self.points.clear();
        (self.left, self.travel, self.speed, self.rng) = (0.0, 0.0, 0.0, SEED);
        (self.width, self.last_time) = (self.brush.size, None);
    }
    fn touch(&mut self, c: TileCoord) {
        if !self.changed.contains(&c) {
            self.changed.push(c);
        }
    }

    fn line(&mut self, a: &Sample, b: &Sample, out: &mut Vec<Dab>) {
        let len = a.far(b);
        if len <= 0.0 {
            return;
        }
        let direction = (b.y - a.y).atan2(b.x - a.x).to_degrees();
        let step = |w: f32| (w * self.brush.spacing.clamp(0.01, 10.0)).max(0.5);
        let mut step_now = step(self.width);
        let start = self.travel;
        let mut at = (step_now - self.left).max(0.0);
        let mut gone = -self.left;
        while at <= len {
            self.travel = start + at;
            self.dab(&a.lerp(b, at / len), direction, at - gone, out);
            gone = at;
            step_now = (self.width * self.brush.spacing.clamp(0.01, 10.0)).max(0.5);
            at += step_now;
        }
        self.travel = start + len;
        self.left = len - gone;
    }

    /// Thin ends: 0 at the very tip, 1 where the stroke has its full width.
    fn taper(&self) -> f32 {
        let part = |len: f32, at: f32| {
            if len <= 0.0 {
                return 1.0;
            }
            let t = (at / len).clamp(0.0, 1.0);
            (t * (2.0 - t)).max(0.03)
        };
        part(self.brush.taper_in, self.travel)
            * self
                .total
                .map_or(1.0, |t| part(self.brush.taper_out, (t - self.travel).max(0.0)))
    }

    fn dab(&mut self, p: &Sample, direction: f32, moved: f32, out: &mut Vec<Dab>) {
        if let Some((t, x, y)) = self.last_time
            && p.time > t
        {
            // 2500 screen pixels a second count as full speed.
            let v = (p.x - x).hypot(p.y - y) / self.unit / (p.time - t) as f32 / 2500.0;
            self.speed += (v.min(1.0) - self.speed) * 0.15;
        }
        self.last_time = Some((p.time, p.x, p.y));
        let reading = Reading {
            pressure: p.pressure,
            tilt: p.tilt,
            tilt_direction: p.tilt_direction,
            rotation: p.rotation,
            direction,
            speed: self.speed,
            distance: (self.travel / self.unit / 1500.0).min(1.0),
            random: self.random() * 0.5 + 0.5,
        };
        let b = self.brush.clone();
        let v = b.drive(&reading);
        let size = b.size.max(0.5) * v.size * self.taper();
        self.width = size;
        let size = size * (1.0 - b.size_jitter * (self.random() * 0.5 + 0.5));
        let alpha = b.flow * v.flow * v.opacity * (1.0 - b.opacity_jitter * (self.random() * 0.5 + 0.5));
        let angle = b.angle + v.angle + b.angle_jitter * self.random() * 180.0;
        let throw = b.scatter + v.scatter;
        let (sx, sy) = (self.random() * throw * b.size, self.random() * throw * b.size);
        let hue = self.random() * b.hue_jitter * 0.5 + v.hue;
        let light = self.random() * b.light_jitter * 0.5 + v.light;
        let d = Dab {
            x: p.x + sx,
            y: p.y + sy,
            r: (size / 2.0).max(0.5),
            angle,
            // A tip thinner than a pixel leaves less paint instead of a line that does not get thinner.
            alpha: alpha * size.min(1.0),
            hue,
            light,
            hardness: (b.hardness * v.hardness).clamp(0.0, 1.0),
            roundness: b.roundness * v.roundness,
            texture: (b.texture * v.texture).clamp(0.0, 1.0),
            wetness: (b.wetness * v.wetness).clamp(0.0, 1.0),
            load: (b.load * v.load).clamp(0.0, 1.0),
            flip: false,
            moved,
        };
        if b.particles == 0 {
            self.copies(d, out);
            return;
        }
        for _ in 0..b.particles.min(500) {
            let a = self.random() * std::f32::consts::PI;
            // Denser in the middle, as from a nozzle; hardness spreads them evenly.
            let far = (self.random() * 0.5 + 0.5).powf(1.0 - 0.5 * d.hardness);
            let grow = 0.4 + 0.6 * (self.random() * 0.5 + 0.5);
            let one = Dab {
                x: d.x + a.cos() * far * d.r,
                y: d.y + a.sin() * far * d.r * d.roundness,
                r: (d.r * b.particle_size.clamp(0.001, 1.0) * grow).max(0.5),
                angle: d.angle + self.random() * 180.0,
                hue: d.hue + self.random() * b.hue_jitter * 0.5,
                light: d.light + self.random() * b.light_jitter * 0.5,
                roundness: 1.0,
                ..d
            };
            self.copies(one, out);
        }
    }

    /// The dab and its mirror images.
    fn copies(&mut self, d: Dab, out: &mut Vec<Dab>) {
        let (cx, cy, deg) = self.axis;
        let (s, c) = deg.to_radians().sin_cos();
        // Into the frame of the axes and back.
        let (dx, dy) = (d.x - cx, d.y - cy);
        let (u, v) = (dx * c + dy * s, -dx * s + dy * c);
        let from = out.len();
        let mut put = |u: f32, v: f32, angle: f32, flip: bool| {
            out.push(Dab {
                x: cx + u * c - v * s,
                y: cy + u * s + v * c,
                angle,
                flip,
                ..d
            });
        };
        let mirrored = 2.0 * deg - d.angle;
        match self.brush.symmetry {
            Symmetry::None => out.push(d),
            Symmetry::Vertical => {
                put(u, v, d.angle, false);
                put(-u, v, mirrored + 180.0, true);
            }
            Symmetry::Horizontal => {
                put(u, v, d.angle, false);
                put(u, -v, mirrored, true);
            }
            Symmetry::Both => {
                put(u, v, d.angle, false);
                put(-u, v, mirrored + 180.0, true);
                put(u, -v, mirrored, true);
                put(-u, -v, d.angle + 180.0, false);
            }
            Symmetry::Radial(n) | Symmetry::Kaleidoscope(n) => {
                let n = n.clamp(1, 32);
                for i in 0..n {
                    let by = i as f32 * 360.0 / n as f32;
                    let (s, c) = by.to_radians().sin_cos();
                    put(u * c - v * s, u * s + v * c, d.angle + by, false);
                    if matches!(self.brush.symmetry, Symmetry::Kaleidoscope(_)) {
                        put(u * c + v * s, u * s - v * c, mirrored + by, true);
                    }
                }
            }
        }
        if self.wrap {
            let (w, h) = (self.canvas.width() as f32, self.canvas.height() as f32);
            for i in from..out.len() {
                let d = Dab {
                    x: out[i].x.rem_euclid(w),
                    y: out[i].y.rem_euclid(h),
                    ..out[i]
                };
                out[i] = d;
                let r = d.r * 1.42 + 2.0;
                for (ox, oy) in [(-1, -1), (0, -1), (1, -1), (-1, 0), (1, 0), (-1, 1), (0, 1), (1, 1)] {
                    let (x, y) = (d.x + ox as f32 * w, d.y + oy as f32 * h);
                    if x > -r && y > -r && x < w + r && y < h + r {
                        out.push(Dab { x, y, ..d });
                    }
                }
            }
        }
    }

    // ---- Pixels ------------------------------------------------------------------------------------------------

    /// Walk to the pixel under a sample one pixel at a time.
    fn cell_to(&mut self, s: &Sample, dabs: &mut Vec<Dab>) {
        let to = (s.x.floor() as i32, s.y.floor() as i32);
        let Some(&(mut x, mut y)) = self.cells.last() else {
            self.cells.push(to);
            self.cell(to, dabs);
            return;
        };
        let (dx, dy) = ((to.0 - x).abs(), -(to.1 - y).abs());
        let (sx, sy) = ((to.0 - x).signum(), (to.1 - y).signum());
        let mut e = dx + dy;
        while (x, y) != to {
            let e2 = 2 * e;
            if e2 >= dy {
                e += dy;
                x += sx;
            }
            if e2 <= dx {
                e += dx;
                y += sy;
            }
            self.cells.push((x, y));
            let n = self.cells.len();
            if n < 3 {
                continue;
            }
            let (a, b, c) = (self.cells[n - 3], self.cells[n - 2], self.cells[n - 1]);
            // The elbow of an L is what makes a one-pixel line look lumpy: leave it out.
            let elbow = (a.0 - c.0).abs() == 1 && (a.1 - c.1).abs() == 1 && (b.0 == a.0 || b.1 == a.1);
            if elbow && self.brush.corners && self.brush.size < 1.5 {
                self.cells.remove(n - 2);
            } else {
                self.cell(b, dabs);
            }
            if self.cells.len() > 4 {
                self.cells.remove(0);
            }
        }
    }
    fn cell(&mut self, (x, y): (i32, i32), dabs: &mut Vec<Dab>) {
        let n = self.brush.size.round().max(1.0);
        // Even sizes sit on the grid lines, odd ones on pixel centres.
        let mid = if n as i32 % 2 == 0 { 0.0 } else { 0.5 };
        let d = Dab {
            x: x as f32 + mid,
            y: y as f32 + mid,
            r: n / 2.0,
            angle: 0.0,
            alpha: 1.0,
            hue: 0.0,
            light: 0.0,
            hardness: 1.0,
            roundness: 1.0,
            texture: self.brush.texture,
            wetness: 0.0,
            load: 1.0,
            flip: false,
            moved: 1.0,
        };
        self.copies(d, dabs);
    }

    // ---- Laying down paint -------------------------------------------------------------------------------------

    fn stamp(&mut self, mut dabs: Vec<Dab>) {
        if dabs.is_empty() {
            return;
        }
        self.dabs += dabs.len();
        for d in &mut dabs {
            d.x -= self.offset.0 as f32;
            d.y -= self.offset.1 as f32;
        }
        // Mirrored brushes each hold their own paint and go their own way.
        let same = match self.brush.symmetry {
            Symmetry::None => 1,
            Symmetry::Vertical | Symmetry::Horizontal => 2,
            Symmetry::Both => 4,
            Symmetry::Radial(n) => n.clamp(1, 32) as usize,
            Symmetry::Kaleidoscope(n) => n.clamp(1, 32) as usize * 2,
        };
        let oil = self.brush.engine == Engine::Oil;
        let paint = match self.mode {
            Mode::Smudge { paint } => Some(paint),
            Mode::Paint(c) if oil && self.base_mask.is_none() => Some(Some(c)),
            _ => None,
        };
        if let Some(paint) = paint {
            for (i, d) in dabs.iter().enumerate() {
                self.smudge(d, if self.wrap { 0 } else { i % same }, paint, oil);
            }
            return;
        }
        if let Mode::Warp(kind) = self.mode {
            for (i, d) in dabs.iter().enumerate() {
                self.bend(d, if self.wrap { 0 } else { i % same }, kind);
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
        let b = &self.brush;
        let varies = |t| b.links.iter().any(|l| l.target == t);
        let tinted = b.hue_jitter > 0.0
            || b.light_jitter > 0.0
            || varies(crate::brush::Target::Hue)
            || varies(crate::brush::Target::Light);
        let work: Vec<_> = per_tile
            .into_iter()
            .map(|(c, d)| {
                let cover = self.cover.remove(&c).unwrap_or_else(|| vec![0.0; TILE_AREA]);
                let tints = if tinted {
                    self.tints.remove(&c).unwrap_or_else(|| vec![[0.0; 2]; TILE_AREA])
                } else {
                    Vec::new()
                };
                (c, d, cover, tints)
            })
            .collect();
        let look = Look::new(&self.brush);
        let done: Vec<_> = work
            .into_par_iter()
            .map(|(c, dabs, mut cover, mut tints)| {
                let (ox, oy) = (c.0 * TILE as i32, c.1 * TILE as i32);
                let here = Rect::new(ox, oy, ox + TILE as i32, oy + TILE as i32);
                for d in &dabs {
                    let r = d.bounds().intersect(&here);
                    for y in r.y0..r.y1 {
                        for x in r.x0..r.x1 {
                            let a = look.at(d, x as f32 + 0.5, y as f32 + 0.5) * d.alpha;
                            if a > 0.0 {
                                let i = (y - oy) as usize * TILE + (x - ox) as usize;
                                cover[i] += (1.0 - cover[i]) * a;
                                if let Some(t) = tints.get_mut(i) {
                                    t[0] += (d.hue - t[0]) * a;
                                    t[1] += (d.light - t[1]) * a;
                                }
                            }
                        }
                    }
                }
                (c, cover, tints)
            })
            .collect();
        for (c, cover, tints) in done {
            self.cover.insert(c, cover);
            if tinted {
                self.tints.insert(c, tints);
            }
            self.touch(c);
        }
    }

    /// One dab that takes colour up and puts colour down.
    fn smudge(&mut self, d: &Dab, copy: usize, paint: Option<[f32; 3]>, oil: bool) {
        let canvas = self.canvas.offset(-self.offset.0, -self.offset.1);
        // Always the same number of pixels for one size, or what the brush holds would be lost on every step.
        let reach = (d.r * 1.42).ceil() as i32 + 1;
        let n = reach * 2 + 1;
        let (x0, y0) = (d.x.floor() as i32 - reach, d.y.floor() as i32 - reach);
        let r = Rect::new(x0, y0, x0 + n, y0 + n);
        let inside = r.intersect(&canvas);
        if inside.is_empty() {
            return;
        }
        for c in inside.tiles() {
            if !self.live.contains_key(&c) {
                let t = self
                    .base
                    .tile_f32(c)
                    .into_iter()
                    .map(|p| [p[0] * p[3], p[1] * p[3], p[2] * p[3], p[3]]);
                self.live.insert(c, t.collect());
            }
        }
        let w = n as usize;
        let mut area = vec![[0.0f32; 4]; w * w];
        self.each_row(inside, |live, tile, i, len, row, col| {
            let at = (row - y0) as usize * w + (col - x0) as usize;
            area[at..at + len].copy_from_slice(&live[&tile][i..i + len]);
        });
        let own = paint.map(|c| [c[0], c[1], c[2], 1.0]);
        let mut held = self.held.remove(&copy).unwrap_or_default();
        if held.px.is_empty() {
            held = Held {
                n,
                px: own.map_or_else(|| area.clone(), |c| vec![c; w * w]),
                left: 1.0,
            };
        } else if held.n != n {
            // The tip changed its size: what it holds stretches along.
            let old = held.n;
            held.px = (0..w * w)
                .map(|i| {
                    let at = |v: i32| (v * old + old / 2) / n;
                    held.px[(at(i as i32 / n) * old + at(i as i32 % n)) as usize]
                })
                .collect();
            held.n = n;
        }
        let look = Look::new(&self.brush);
        let strength = (self.brush.opacity * 0.98).clamp(0.0, 0.98);
        let (pigment, linear) = (self.brush.pigment, self.depth == Depth::F32);
        // Per pixel of way rather than per dab, so spacing does not change how fast colours mix.
        let way = (d.moved / (d.r * 2.0)).clamp(0.0, 1.0);
        let take = 1.0 - (1.0 - d.wetness * 0.9).powf(way * 6.0);
        if oil && d.load < 1.0 {
            held.left *= (-way * 0.45 * (1.0 - d.load) / (d.load + 0.08)).exp();
        }
        let left = held.left;
        let light = d.light;
        let (sel, offset, locked) = (&self.selection, self.offset, self.lock_alpha);
        area.par_chunks_mut(w)
            .zip(held.px.par_chunks_mut(w))
            .enumerate()
            .with_min_len(24)
            .for_each(|(row, (line, hold))| {
                let y = y0 + row as i32;
                for col in 0..w {
                    let x = x0 + col as i32;
                    let (fx, fy) = (x as f32 + 0.5, y as f32 + 0.5);
                    let tip = look.at(d, fx, fy) * d.alpha;
                    if tip <= 0.0 || !canvas.contains(x, y) {
                        continue;
                    }
                    let s = sel.as_ref().map_or(1.0, |s| s.get(x + offset.0, y + offset.1));
                    let (p, q) = (&mut line[col], &mut hold[col]);
                    let was = p[3];
                    if oil {
                        // A brush running dry only catches the high spots of the surface.
                        let wet = if left > 0.98 {
                            1.0
                        } else {
                            ((look.height(fx, fy) - 1.0 + left * 1.3) * 4.0).clamp(0.0, 1.0)
                        };
                        let mut c = *q;
                        if light != 0.0 {
                            (0..3).for_each(|i| c[i] = (c[i] + light * c[3]).clamp(0.0, c[3].max(1.0)));
                        }
                        let old = *p;
                        *p = blend_paint(*p, c, tip * strength * wet * s, pigment, linear);
                        // Paint is taken up, not transparency.
                        if old[3] > 0.01 {
                            let solid = old.map(|v| v / old[3]);
                            *q = blend_paint(*q, solid, take * tip.min(1.0) * old[3], pigment, linear);
                        }
                    } else {
                        let mixed = blend_paint(*p, *q, strength, pigment, linear);
                        *p = blend_paint(*p, mixed, tip * s, false, linear);
                        let keep = if paint.is_some() { 0.97 } else { strength };
                        *q = blend_paint(*p, *q, keep, pigment, linear);
                    }
                    if locked && p[3] > 0.0 {
                        let k = was / p[3];
                        p.iter_mut().for_each(|v| *v *= k);
                    } else if locked {
                        *p = [0.0; 4];
                    }
                }
            });
        self.held.insert(copy, held);
        self.each_row(inside, |live, tile, i, len, row, col| {
            let at = (row - y0) as usize * w + (col - x0) as usize;
            if let Some(t) = live.get_mut(&tile) {
                t[i..i + len].copy_from_slice(&area[at..at + len]);
            }
        });
        inside.tiles().for_each(|c| self.touch(c));
    }
    /// Calls `f(tiles, tile, first pixel in it, count, y, x)` for every stretch of `r` that lies in one tile.
    fn each_row(
        &mut self,
        r: Rect,
        mut f: impl FnMut(&mut HashMap<TileCoord, Vec<Rgba>>, TileCoord, usize, usize, i32, i32),
    ) {
        for y in r.y0..r.y1 {
            let (ty, iy) = split(y);
            let mut x = r.x0;
            while x < r.x1 {
                let (tx, ix) = split(x);
                let len = (TILE - ix).min((r.x1 - x) as usize);
                f(&mut self.live, (tx, ty), iy * TILE + ix, len, y, x);
                x += len as i32;
            }
        }
    }

    fn bend(&mut self, d: &Dab, copy: usize, kind: Warp) {
        let (px, py) = self.at.insert(copy, (d.x, d.y)).unwrap_or((d.x, d.y));
        let (mx, my) = (d.x - px, d.y - py);
        let r = d
            .bounds()
            .intersect(&self.canvas.offset(-self.offset.0, -self.offset.1));
        if r.is_empty() || (kind == Warp::Push && mx == 0.0 && my == 0.0) {
            return;
        }
        let look = Look::new(&self.brush);
        let field = |x: i32, y: i32| {
            let ((tx, ix), (ty, iy)) = (crate::tile::split(x), crate::tile::split(y));
            self.field.get(&(tx, ty)).map_or([0.0; 2], |t| t[iy * TILE + ix])
        };
        let new: Vec<[f32; 2]> = (0..(r.width() * r.height()) as usize)
            .into_par_iter()
            .map(|i| {
                let (x, y) = (r.x0 + i as i32 % r.width(), r.y0 + i as i32 / r.width());
                let (fx, fy) = (x as f32 + 0.5, y as f32 + 0.5);
                let sel = self
                    .selection
                    .as_ref()
                    .map_or(1.0, |s| s.get(x + self.offset.0, y + self.offset.1));
                let k = look.at(d, fx, fy) * d.alpha * self.brush.opacity * sel;
                if k <= 0.0 {
                    return field(x, y);
                }
                let (cx, cy) = (fx - d.x, fy - d.y);
                let step = match kind {
                    Warp::Push => [-mx * k, -my * k],
                    Warp::Grow => [-cx * k * 0.05, -cy * k * 0.05],
                    Warp::Shrink => [cx * k * 0.05, cy * k * 0.05],
                    Warp::Twist => {
                        let (s, c) = (-0.05 * k).sin_cos();
                        [cx * c - cy * s - cx, cx * s + cy * c - cy]
                    }
                };
                // This step first, then whatever the stroke did before at the place it leads to.
                let (sx, sy) = (fx + step[0] - 0.5, fy + step[1] - 0.5);
                let (ix, iy) = (sx.floor(), sy.floor());
                let (tx, ty) = (sx - ix, sy - iy);
                let (ix, iy) = (ix as i32, iy as i32);
                let (a, b) = (field(ix, iy), field(ix + 1, iy));
                let (c, e) = (field(ix, iy + 1), field(ix + 1, iy + 1));
                std::array::from_fn(|j| {
                    let (top, low) = (a[j] + (b[j] - a[j]) * tx, c[j] + (e[j] - c[j]) * tx);
                    step[j] + top + (low - top) * ty
                })
            })
            .collect();
        for (i, v) in new.into_iter().enumerate() {
            let (x, y) = (r.x0 + i as i32 % r.width(), r.y0 + i as i32 / r.width());
            let ((tx, ix), (ty, iy)) = (crate::tile::split(x), crate::tile::split(y));
            self.field.entry((tx, ty)).or_insert_with(|| vec![[0.0; 2]; TILE_AREA])[iy * TILE + ix] = v;
        }
        r.tiles().for_each(|c| self.touch(c));
    }

    fn bent(&self, c: TileCoord, field: &[[f32; 2]]) -> Vec<Rgba> {
        let far = field.iter().flatten().fold(0.0f32, |a, v| a.max(v.abs())).ceil() as i32 + 2;
        let (ox, oy) = (c.0 * TILE as i32, c.1 * TILE as i32);
        let here = Rect::new(ox, oy, ox + TILE as i32, oy + TILE as i32);
        let area = here.grow(far);
        let src = crate::transform::premultiply(&self.base.to_raster(area));
        let edge = self.canvas.offset(-self.offset.0, -self.offset.1);
        let mut px = self.base.tile_f32(c);
        for (i, p) in px.iter_mut().enumerate().filter(|(i, _)| field[*i] != [0.0; 2]) {
            // Beyond the picture's edge its border is repeated, so no gaps are pulled in.
            let x =
                (ox as f32 + (i % TILE) as f32 + 0.5 + field[i][0]).clamp(edge.x0 as f32 + 0.5, edge.x1 as f32 - 0.5);
            let y =
                (oy as f32 + (i / TILE) as f32 + 0.5 + field[i][1]).clamp(edge.y0 as f32 + 0.5, edge.y1 as f32 - 0.5);
            *p = unpremultiply(crate::transform::bicubic(
                area.width(),
                area.height(),
                &src,
                x - area.x0 as f32,
                y - area.y0 as f32,
                self.depth == Depth::F32,
            ));
        }
        px
    }

    /// The wash dries: water carries pigment to its edges and into the hollows of the paper.
    ///
    /// shortcut: every stroke dries on its own, washes laid beside each other do not run together; upgrade by keeping
    /// a wetness map per layer.
    fn settle(&mut self) {
        let t = TILE as i32;
        let bounds = self.cover.keys().fold(Rect::new(0, 0, 0, 0), |r, &(x, y)| {
            r.union(&Rect::new(x * t, y * t, (x + 1) * t, (y + 1) * t))
        });
        let wet = self.brush.wetness.clamp(0.0, 1.0);
        if bounds.is_empty() || wet <= 0.0 {
            return;
        }
        // A coarser grid for large washes: how water moves needs no more detail, the shape itself keeps all of it.
        let mut cell = 1;
        while (bounds.width() / cell) as i64 * (bounds.height() / cell) as i64 > 400_000 {
            cell += 1;
        }
        let (w, h) = (
            (bounds.width() / cell) as usize + 1,
            (bounds.height() / cell) as usize + 1,
        );
        let look = Look::new(&self.brush);
        let old = std::mem::take(&mut self.cover);
        let read = |x: i32, y: i32| {
            let ((tx, ix), (ty, iy)) = (split(x), split(y));
            old.get(&(tx, ty)).map_or(0.0, |t| t[iy * TILE + ix])
        };
        let start: Vec<f32> = (0..w * h)
            .into_par_iter()
            .map(|i| {
                read(
                    bounds.x0 + (i % w) as i32 * cell + cell / 2,
                    bounds.y0 + (i / w) as i32 * cell + cell / 2,
                )
            })
            .collect();
        let after = flow(
            &start,
            w,
            h,
            wet,
            (self.brush.size / cell as f32 * 0.12).clamp(1.5, 24.0),
        );
        // How much richer or thinner the wash became at each place, applied to the full detail.
        let change: Vec<f32> = after
            .iter()
            .zip(&start)
            .map(|(a, b)| if *b > 0.004 { (a / b).min(4.0) } else { 1.0 })
            .collect();
        let grain = self.brush.texture;
        let paper = Brush {
            grain: if self.brush.grain == Grain::Noise {
                Grain::Paper
            } else {
                self.brush.grain
            },
            ..self.brush.clone()
        };
        let paper = if grain > 0.0 { Look::new(&paper) } else { look };
        let new: Vec<_> = old
            .par_iter()
            .map(|(c, v)| {
                let mut v = v.clone();
                for (i, p) in v.iter_mut().enumerate().filter(|(_, p)| **p > 0.0) {
                    let (x, y) = (c.0 * t + (i % TILE) as i32, c.1 * t + (i / TILE) as i32);
                    let (fx, fy) = (
                        ((x - bounds.x0) as f32 + 0.5) / cell as f32 - 0.5,
                        ((y - bounds.y0) as f32 + 0.5) / cell as f32 - 0.5,
                    );
                    let (ix, iy) = (fx.max(0.0) as usize, fy.max(0.0) as usize);
                    let (tx, ty) = (fx.max(0.0) - ix as f32, fy.max(0.0) - iy as f32);
                    let at = |x: usize, y: usize| change[y.min(h - 1) * w + x.min(w - 1)];
                    let top = at(ix, iy) + (at(ix + 1, iy) - at(ix, iy)) * tx;
                    let low = at(ix, iy + 1) + (at(ix + 1, iy + 1) - at(ix, iy + 1)) * tx;
                    let hollow = 1.0 + grain * 1.2 * (0.5 - paper.height(x as f32 + 0.5, y as f32 + 0.5));
                    *p = (*p * (top + (low - top) * ty) * hollow).clamp(0.0, 2.5);
                }
                (*c, v)
            })
            .collect();
        for (c, v) in new {
            self.cover.insert(c, v);
            self.touch(c);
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
        if let Some(f) = self.field.get(&c) {
            return self.bent(c, f);
        }
        let mut px = self.base.tile_f32(c);
        let Some(cover) = self.cover.get(&c) else { return px };
        let tints = self.tints.get(&c);
        let (ox, oy) = (c.0 * TILE as i32, c.1 * TILE as i32);
        let hdr = self.depth == Depth::F32;
        let near = matches!(self.mode, Mode::Blur | Mode::Sharpen).then(|| {
            self.base
                .to_raster(Rect::new(ox, oy, ox + TILE as i32, oy + TILE as i32).grow(2))
        });
        let wash = self.brush.engine == Engine::Wash;
        let pigment = self.brush.pigment && self.brush.blend == BlendMode::Normal;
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
                    let (mut col, mut k) = (*col, k);
                    if let Some(s) = &self.brush.pattern {
                        let q = s.repeated(x + self.offset.0, y + self.offset.1);
                        if s.channels() == 4 {
                            col = [q[0], q[1], q[2]];
                        }
                        k *= q[3];
                    }
                    if let Some(t) = tints {
                        let mut q = crate::adjust::rgb_to_hsl(col);
                        q[0] = (q[0] + t[i][0]).rem_euclid(1.0);
                        q[2] = (q[2] + t[i][1]).clamp(0.0, 1.0);
                        col = crate::adjust::hsl_to_rgb(q);
                    }
                    if wash || pigment {
                        // What lies below is stained or mixed; where there is nothing, the paint stands by itself.
                        let under = p[3];
                        let new = if wash {
                            pigment::glaze(rgb, col, k * 1.6, hdr)
                        } else {
                            pigment::mix(rgb, col, k, hdr)
                        };
                        let bare = if self.lock_alpha {
                            0.0
                        } else {
                            k.min(1.0) * (1.0 - under)
                        };
                        let a = under + bare;
                        if a > 0.0 {
                            (0..3).for_each(|j| p[j] = (new[j] * under + col[j] * bare) / a);
                            p[3] = a;
                        }
                    } else {
                        put(p, col, k);
                    }
                }
                Mode::Erase if self.lock_alpha => {}
                Mode::Erase => p[3] *= 1.0 - k,
                Mode::Clone { source, dx, dy } => {
                    let s = source.get(x + dx, y + dy);
                    put(p, [s[0], s[1], s[2]], s[3] * k);
                }
                Mode::Recolor { color, from, tolerance } => {
                    let d = (0..3).map(|j| (rgb[j] - from[j]).powi(2)).sum::<f32>().sqrt();
                    let like = ((tolerance - d) / tolerance.max(1e-3) * 4.0).clamp(0.0, 1.0);
                    let new = crate::blend::blend(BlendMode::Color, rgb, *color, hdr);
                    (0..3).for_each(|j| p[j] += (new[j] - rgb[j]) * k * like);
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
                Mode::Smudge { .. } | Mode::Warp(_) => {}
            }
        }
        px
    }
}

/// `t` parts of `q` in `p`, both with their colours multiplied by alpha.
#[inline]
fn blend_paint(p: Rgba, q: Rgba, t: f32, pigment: bool, linear: bool) -> Rgba {
    let plain: Rgba = std::array::from_fn(|i| p[i] + (q[i] - p[i]) * t);
    if !pigment || t <= 0.0 || p[3] <= 0.002 || q[3] <= 0.002 || plain[3] <= 0.0 {
        return plain;
    }
    let c = |v: Rgba| [v[0] / v[3], v[1] / v[3], v[2] / v[3]];
    let m = pigment::mix(c(p), c(q), q[3] * t / plain[3], linear);
    [m[0] * plain[3], m[1] * plain[3], m[2] * plain[3], plain[3]]
}

/// Move pigment outwards through wet cells; nothing is gained or lost. `rim` is the width of the dark edge in cells.
fn flow(start: &[f32], w: usize, h: usize, wet: f32, rim: f32) -> Vec<f32> {
    let mut mask: Vec<Rgba> = start.iter().map(|v| [(v * 6.0).min(1.0), 0.0, 0.0, 0.0]).collect();
    let water: Vec<f32> = mask.iter().map(|m| m[0]).collect();
    crate::effects::gaussian(&mut mask, w, h, rim);
    let press: Vec<f32> = mask.iter().map(|m| m[0]).collect();
    let mut p = start.to_vec();
    let push = 1.6 * wet * rim.sqrt();
    for _ in 0..(10.0 + 30.0 * wet) as usize {
        // Exchange with the right and lower neighbour, worked out from both sides so that rows are independent.
        let between = |i: usize, j: usize| {
            let open = water[i].min(water[j]);
            if open <= 0.0 {
                return 0.0;
            }
            // Water runs from high pressure to low, taking pigment along, and pigment also spreads by itself.
            let v = ((press[i] - press[j]) * push).clamp(-0.24, 0.24);
            let carried = if v > 0.0 { p[i] * v } else { p[j] * v };
            open * (carried + 0.07 * (p[i] - p[j]))
        };
        p = (0..w * h)
            .into_par_iter()
            .with_min_len(4096)
            .map(|i| {
                let (x, y) = (i % w, i / w);
                let mut v = p[i];
                if x + 1 < w {
                    v -= between(i, i + 1);
                }
                if x > 0 {
                    v += between(i - 1, i);
                }
                if y + 1 < h {
                    v -= between(i, i + w);
                }
                if y > 0 {
                    v += between(i - w, i);
                }
                v.max(0.0)
            })
            .collect();
    }
    p
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::brush::Tip;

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
    fn warping_moves_edges_and_leaves_the_rest_exact() {
        let half = TileMap::generate(Depth::U16, Rect::new(0, 0, 600, 400), |x, _| {
            let v = if x < 300 { 1.0 } else { 0.0 };
            [v, v, v, 1.0]
        });
        let b = Brush {
            size: 80.0,
            hardness: 0.5,
            spacing: 0.05,
            ..Default::default()
        };
        let m = stroke(
            b.clone(),
            Mode::Warp(Warp::Push),
            half.clone(),
            &[(290.0, 100.0), (320.0, 100.0)],
        );
        // The white edge follows the brush, stays sharp and reaches no further than the pointer went.
        assert!(m.get(312, 100)[0] > 0.95, "{:?}", m.get(312, 100));
        assert!(m.get(335, 100)[0] < 0.05, "{:?}", m.get(335, 100));
        assert_eq!(m.get(310, 200), half.get(310, 200));
        // Pushing inwards from the border leaves no gap.
        let m = stroke(
            b.clone(),
            Mode::Warp(Warp::Push),
            half.clone(),
            &[(2.0, 100.0), (60.0, 100.0)],
        );
        assert_eq!(m.get(0, 100), [1.0; 4]);
        // Growing around a point left of the edge moves the edge outwards; shrinking does the opposite.
        let dots = [90.0, 114.0, 90.0, 114.0, 90.0].map(|y| (285.0, y));
        assert!(stroke(b.clone(), Mode::Warp(Warp::Grow), half.clone(), &dots).get(301, 102)[0] > 0.9);
        assert!(stroke(b, Mode::Warp(Warp::Shrink), half, &dots).get(298, 102)[0] < 0.1);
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

    fn draw(b: Brush, mode: Mode, base: TileMap, set: impl Fn(&mut Stroke), pts: &[[f32; 3]]) -> TileMap {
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
        set(&mut s);
        let mut out = base;
        for p in pts {
            s.add(p[0], p[1], p[2]);
            out.set(s.take());
        }
        s.finish();
        out.set(s.take());
        out
    }
    fn across(y: f32, pressure: impl Fn(f32) -> f32) -> Vec<[f32; 3]> {
        (0..=50)
            .map(|i| [50.0 + i as f32 * 10.0, y, pressure(i as f32 / 50.0)])
            .collect()
    }
    fn width_at(m: &TileMap, x: i32) -> f32 {
        (0..400).map(|y| m.get(x, y)[3]).sum()
    }
    fn hard(size: f32) -> Brush {
        Brush {
            size,
            hardness: 1.0,
            ..Default::default()
        }
    }

    #[test]
    fn pressure_and_taper_shape_the_line() {
        let b = Brush {
            pressure_size: true,
            ..hard(40.0)
        };
        let m = draw(
            b,
            Mode::Paint([0.0; 3]),
            TileMap::default(),
            |_| {},
            &across(200.0, |t| t),
        );
        let (a, c) = (width_at(&m, 200), width_at(&m, 450));
        assert!((a - 12.0).abs() < 2.0 && (c - 32.0).abs() < 2.0, "{a} {c}");
        let b = Brush {
            taper_in: 150.0,
            taper_out: 150.0,
            ..hard(30.0)
        };
        let m = draw(
            b,
            Mode::Paint([0.0; 3]),
            TileMap::default(),
            |_| {},
            &across(200.0, |_| 1.0),
        );
        let w = [55, 100, 300, 500, 545].map(|x| width_at(&m, x));
        assert!(
            w[0] < 6.0 && w[1] > w[0] && (w[2] - 30.0).abs() < 1.5 && w[3] > w[4] && w[4] < 6.0,
            "{w:?}"
        );
        assert!((w[1] - w[3]).abs() < 3.0, "both ends alike: {w:?}");
    }

    #[test]
    fn mirrors_follow_a_moved_and_turned_axis() {
        let b = |s| Brush {
            symmetry: s,
            ..hard(10.0)
        };
        let go = |s, set: &dyn Fn(&mut Stroke), x: f32, y: f32| {
            draw(b(s), Mode::Paint([0.0; 3]), TileMap::default(), set, &[[x, y, 1.0]])
        };
        let m = go(Symmetry::Vertical, &|s| s.set_axis(200.0, 0.0, 0.0), 150.0, 50.0);
        assert!(m.get(250, 50)[3] > 0.9 && m.get(150, 50)[3] > 0.9);
        // Turned by 45 degrees, left and right swap across the diagonal.
        let m = go(Symmetry::Vertical, &|s| s.set_axis(200.0, 200.0, 45.0), 260.0, 200.0);
        assert!(m.get(200, 140)[3] > 0.9, "{:?}", m.bounds());
        let m = go(
            Symmetry::Kaleidoscope(4),
            &|s| s.set_axis(200.0, 200.0, 0.0),
            260.0,
            220.0,
        );
        for (x, y) in [
            (260, 220),
            (260, 180),
            (180, 260),
            (220, 260),
            (140, 180),
            (140, 220),
            (220, 140),
            (180, 140),
        ] {
            assert!(m.get(x, y)[3] > 0.9, "{x} {y}");
        }
        let m = go(Symmetry::None, &|s| s.set_wrap(true), 599.0, 399.0);
        for (x, y) in [(598, 398), (1, 398), (598, 1), (1, 1)] {
            assert!(m.get(x, y)[3] > 0.9, "wrapped to {x} {y}");
        }
    }

    #[test]
    fn oil_picks_up_mixes_and_runs_dry() {
        let blue = TileMap::generate(Depth::U16, Rect::new(200, 0, 400, 400), |_, _| [0.05, 0.2, 0.75, 1.0]);
        let b = Brush {
            engine: Engine::Oil,
            pigment: true,
            wetness: 0.8,
            opacity: 0.8,
            ..hard(40.0)
        };
        let yellow = Mode::Paint([1.0, 0.86, 0.05]);
        let m = draw(b.clone(), yellow.clone(), blue, |_| {}, &across(200.0, |_| 1.0));
        let (before, after) = (m.get(120, 200), m.get(430, 200));
        assert!(before[0] > 0.95 && before[1] > 0.8, "clean yellow first: {before:?}");
        assert!(after[0] < before[0] - 0.05, "carries some blue on: {after:?}");
        let green = (200..300).filter(|x| {
            let p = m.get(*x, 200);
            p[3] == 1.0 && p[1] > p[0] * 1.1 && p[1] > p[2] * 1.1
        });
        let n = green.count();
        assert!(n > 10, "green where they meet: {n}, {:?}", m.get(230, 200));
        // A little paint ends on the way; a lot does not.
        let long: Vec<_> = (0..4).flat_map(|i| across(50.0 + i as f32 * 90.0, |_| 1.0)).collect();
        let paint = |load| {
            let b = Brush {
                load,
                wetness: 0.0,
                ..b.clone()
            };
            let m = draw(b, yellow.clone(), TileMap::default(), |_| {}, &long);
            (
                width_at(&m, 100),
                (0..400).skip(290).map(|y| m.get(540, y)[3]).sum::<f32>(),
            )
        };
        let (start, end) = paint(0.1);
        assert!(end < start * 0.2, "{start} {end}");
        assert!(paint(1.0).1 > 35.0);
    }

    #[test]
    fn washes_keep_their_pigment_and_dry_with_dark_edges() {
        let (w, h) = (120, 80);
        let start: Vec<f32> = (0..w * h)
            .map(|i| {
                if (20..100).contains(&(i % w)) && (15..65).contains(&(i / w)) {
                    0.5
                } else {
                    0.0
                }
            })
            .collect();
        let end = flow(&start, w, h, 0.8, 5.0);
        let (a, b): (f32, f32) = (start.iter().sum(), end.iter().sum());
        assert!((a - b).abs() < a * 1e-3, "{a} {b}");
        let edge = end[40 * w + 20..40 * w + 26].iter().copied().fold(0.0, f32::max);
        assert!(edge > end[40 * w + 60] * 1.3, "{edge}");
        assert!(end[5 * w + 5] == 0.0);
        let b = Brush {
            engine: Engine::Wash,
            opacity: 0.6,
            wetness: 0.8,
            ..hard(80.0)
        };
        let m = draw(
            b,
            Mode::Paint([0.1, 0.3, 0.8]),
            white(),
            |_| {},
            &across(200.0, |_| 1.0),
        );
        let rim = (160..180).map(|y| m.get(300, y)[1]).fold(1.0, f32::min);
        assert!(rim < m.get(300, 200)[1] - 0.04, "{rim} {:?}", m.get(300, 200));
        assert_eq!(m.get(300, 100), [1.0; 4]);
    }

    #[test]
    fn pixel_lines_have_no_elbows_and_no_soft_edges() {
        let b = Brush {
            engine: Engine::Pixel,
            tip: Tip::Square,
            pencil: true,
            corners: true,
            ..hard(1.0)
        };
        let pts: Vec<_> = (0..60)
            .map(|i| [10.0 + i as f32 * 0.7, 10.0 + i as f32 * 0.45, 1.0])
            .collect();
        let m = draw(b.clone(), Mode::Paint([0.0; 3]), TileMap::default(), |_| {}, &pts);
        let on = |x: i32, y: i32| m.get(x, y)[3];
        let mut n = 0;
        for y in 5..60 {
            for x in 5..80 {
                assert!(on(x, y) == 0.0 || on(x, y) == 1.0);
                n += on(x, y) as i32;
                for (dx, dy) in [(1, 1), (1, -1), (-1, 1), (-1, -1)] {
                    assert!(on(x, y) * on(x + dx, y) * on(x, y + dy) == 0.0, "elbow at {x} {y}");
                }
            }
        }
        assert_eq!(n, 42, "one pixel for every column");
        let m = draw(
            Brush { size: 4.0, ..b },
            Mode::Paint([0.0; 3]),
            TileMap::default(),
            |_| {},
            &[[100.5, 100.5, 1.0]],
        );
        assert_eq!((m.bounds().width(), m.bounds().height()), (4, 4));
    }

    #[test]
    fn particles_airbrush_and_recolouring() {
        let b = Brush {
            particles: 30,
            particle_size: 0.05,
            flow: 0.6,
            airbrush: true,
            ..hard(120.0)
        };
        let mut s = Stroke::new(
            b,
            Mode::Paint([0.0; 3]),
            TileMap::default(),
            Depth::U16,
            (0, 0),
            Rect::new(0, 0, 600, 400),
            None,
            false,
        );
        s.add(200.0, 200.0, 1.0);
        let one = s.coverage().to_vec(Rect::new(0, 0, 600, 400)).iter().sum::<f32>();
        s.hold(0.25);
        let more = s.coverage().to_vec(Rect::new(0, 0, 600, 400)).iter().sum::<f32>();
        assert!(one > 100.0 && more > one * 3.0, "{one} {more}");
        let two = TileMap::generate(Depth::U16, Rect::new(0, 0, 600, 400), |x, _| {
            if x < 300 {
                [0.8, 0.2, 0.2, 1.0]
            } else {
                [0.2, 0.7, 0.2, 1.0]
            }
        });
        let mode = Mode::Recolor {
            color: [0.1, 0.2, 0.9],
            from: [0.8, 0.2, 0.2],
            tolerance: 0.3,
        };
        let m = draw(hard(60.0), mode, two.clone(), |_| {}, &across(200.0, |_| 1.0));
        assert!(m.get(200, 200)[2] > m.get(200, 200)[0]);
        assert_eq!(m.get(400, 200), two.get(400, 200));
    }

    /// Run with `cargo test --release -- --ignored speed --nocapture`; the numbers go into docs/PERFORMANCE.md.
    #[test]
    #[ignore = "a measurement, not a check"]
    fn speed() {
        let canvas = Rect::new(0, 0, 8000, 6000);
        let base = TileMap::generate(Depth::U16, canvas, |x, y| {
            [x as f32 / 8000.0, y as f32 / 6000.0, 0.5, 1.0]
        });
        let soft = |size| Brush {
            size,
            ..Default::default()
        };
        for (name, b) in [
            ("round 20", soft(20.0)),
            ("round 100", soft(100.0)),
            ("round 500", soft(500.0)),
            ("round 1000", soft(1000.0)),
            (
                "chalk on paper 100",
                Brush {
                    tip: Tip::Chalk,
                    grain: Grain::Paper,
                    texture: 0.8,
                    ..soft(100.0)
                },
            ),
            (
                "bristles, second tip 300",
                Brush {
                    tip: Tip::Bristles,
                    second: Some((Tip::Chalk, 0.4)),
                    ..soft(300.0)
                },
            ),
            (
                "spray 200",
                Brush {
                    particles: 40,
                    particle_size: 0.04,
                    ..soft(200.0)
                },
            ),
            (
                "oil 60",
                Brush {
                    engine: Engine::Oil,
                    pigment: true,
                    spacing: 0.06,
                    ..soft(60.0)
                },
            ),
            (
                "oil 200",
                Brush {
                    engine: Engine::Oil,
                    pigment: true,
                    spacing: 0.06,
                    ..soft(200.0)
                },
            ),
            (
                "watercolour 200",
                Brush {
                    engine: Engine::Wash,
                    texture: 0.4,
                    ..soft(200.0)
                },
            ),
            (
                "kaleidoscope 8, 60",
                Brush {
                    symmetry: Symmetry::Kaleidoscope(8),
                    ..soft(60.0)
                },
            ),
        ] {
            let mut s = Stroke::new(
                b,
                Mode::Paint([0.9, 0.2, 0.1]),
                base.clone(),
                Depth::U16,
                (0, 0),
                canvas,
                None,
                false,
            );
            let mut times = Vec::new();
            for i in 0..240 {
                // About 2400 pixels a second at 240 reports a second.
                let t = std::time::Instant::now();
                s.add(1000.0 + i as f32 * 10.0, 3000.0 + (i as f32 * 0.05).sin() * 400.0, 1.0);
                std::hint::black_box(s.take());
                times.push(t.elapsed().as_secs_f64() * 1000.0);
            }
            let t = std::time::Instant::now();
            s.finish();
            std::hint::black_box(s.take());
            let end = t.elapsed().as_secs_f64() * 1000.0;
            times.sort_by(f64::total_cmp);
            println!(
                "{name:26} per report: median {:6.2} ms, 95% {:6.2} ms, worst {:6.2} ms; end {end:6.1} ms; {} dabs",
                times[120],
                times[228],
                times[239],
                s.dabs()
            );
        }
    }
}
