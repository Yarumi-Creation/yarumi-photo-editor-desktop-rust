//! What part of the canvas is visible, and how.

use yarumi_document::Rect;

#[derive(Debug, Clone, PartialEq)]
pub struct View {
    /// Output size in physical pixels.
    pub width: u32,
    pub height: u32,
    /// Screen pixels per canvas pixel.
    pub zoom: f64,
    /// Canvas point shown at the middle of the view.
    pub center: (f64, f64),
    /// Clockwise rotation in degrees.
    pub angle: f64,
    /// Left and right exchanged, to see mistakes in a drawing.
    pub mirror: bool,
    pub background: [f32; 3],
    pub checks: [[f32; 3]; 2],
    /// Show where highlights or shadows are clipped.
    pub clipping: bool,
    /// Grid spacing in canvas pixels.
    pub grid: Option<f32>,
    /// Position of the moving selection outline, 0..1.
    pub phase: f32,
    /// Tint what is not selected instead of outlining the selection.
    pub quick_mask: bool,
    pub overlay: [f32; 4],
}

pub const MIN_ZOOM: f64 = 0.01;
pub const MAX_ZOOM: f64 = 64.0;

impl Default for View {
    fn default() -> Self {
        Self {
            width: 1,
            height: 1,
            zoom: 1.0,
            center: (0.0, 0.0),
            angle: 0.0,
            mirror: false,
            background: [0.0; 3],
            checks: [[0.16; 3], [0.11; 3]],
            clipping: false,
            grid: None,
            phase: 0.0,
            quick_mask: false,
            overlay: [0.9, 0.1, 0.2, 0.5],
        }
    }
}

impl View {
    pub fn to_canvas(&self, x: f64, y: f64) -> (f64, f64) {
        let (s, c) = self.angle.to_radians().sin_cos();
        let (dx, dy) = (
            (x - self.width as f64 / 2.0) / self.zoom * self.side(),
            (y - self.height as f64 / 2.0) / self.zoom,
        );
        (self.center.0 + dx * c + dy * s, self.center.1 - dx * s + dy * c)
    }
    pub fn to_screen(&self, x: f64, y: f64) -> (f64, f64) {
        let (s, c) = self.angle.to_radians().sin_cos();
        let (dx, dy) = ((x - self.center.0) * self.zoom, (y - self.center.1) * self.zoom);
        (
            self.width as f64 / 2.0 + (dx * c - dy * s) * self.side(),
            self.height as f64 / 2.0 + dx * s + dy * c,
        )
    }
    fn side(&self) -> f64 {
        if self.mirror { -1.0 } else { 1.0 }
    }
    /// A direction on screen, in degrees, as it is on the canvas.
    pub fn direction(&self, deg: f64) -> f64 {
        let d = if self.mirror { 180.0 - deg } else { deg };
        (d - self.angle).rem_euclid(360.0)
    }
    /// Zoom by a factor, keeping the canvas point under the given screen position still.
    pub fn zoom_at(&mut self, x: f64, y: f64, factor: f64) {
        let before = self.to_canvas(x, y);
        self.zoom = (self.zoom * factor).clamp(MIN_ZOOM, MAX_ZOOM);
        let after = self.to_canvas(x, y);
        self.center = (self.center.0 + before.0 - after.0, self.center.1 + before.1 - after.1);
    }
    /// Move the picture by screen pixels.
    pub fn pan(&mut self, dx: f64, dy: f64) {
        let m = (self.width as f64 / 2.0, self.height as f64 / 2.0);
        self.center = self.to_canvas(m.0 - dx, m.1 - dy);
    }
    pub fn fit(&mut self, w: u32, h: u32) {
        let (s, c) = self.angle.to_radians().sin_cos();
        let (bw, bh) = (
            w as f64 * c.abs() + h as f64 * s.abs(),
            w as f64 * s.abs() + h as f64 * c.abs(),
        );
        let z = (self.width as f64 * 0.94 / bw).min(self.height as f64 * 0.94 / bh);
        self.zoom = z.clamp(MIN_ZOOM, MAX_ZOOM);
        self.center = (w as f64 / 2.0, h as f64 / 2.0);
    }
    /// Rows of the screen-to-canvas map: `(mx, my, t)`.
    pub(crate) fn matrix(&self) -> ([f32; 2], [f32; 2], [f32; 2]) {
        let o = self.to_canvas(0.0, 0.0);
        let (x, y) = (self.to_canvas(1.0, 0.0), self.to_canvas(0.0, 1.0));
        (
            [(x.0 - o.0) as f32, (x.1 - o.1) as f32],
            [(y.0 - o.0) as f32, (y.1 - o.1) as f32],
            [o.0 as f32, o.1 as f32],
        )
    }
    /// Reduction level: a cached pixel covers `2^level` canvas pixels and at most two screen pixels per axis.
    pub(crate) fn level(&self) -> u32 {
        ((1.0 / self.zoom).log2().floor().max(0.0) as u32).min(7)
    }
    /// Pixels show as crisp squares from 200 % on.
    pub(crate) fn nearest(&self) -> bool {
        self.zoom >= 2.0 || (self.zoom == 1.0 && self.angle == 0.0 && !self.mirror)
    }
    /// Canvas area in view, clipped to the canvas.
    pub fn visible(&self, w: u32, h: u32) -> Rect {
        let (sw, sh) = (self.width as f64, self.height as f64);
        let pts = [(0.0, 0.0), (sw, 0.0), (0.0, sh), (sw, sh)].map(|p| self.to_canvas(p.0, p.1));
        let f = |g: fn(f64, f64) -> f64, k: fn(&(f64, f64)) -> f64| pts.iter().map(k).reduce(g).unwrap_or(0.0);
        // A margin of one cached pixel for interpolation.
        let m = (1 << self.level()) as f64;
        Rect::new(
            (f(f64::min, |p| p.0) - m).floor() as i32,
            (f(f64::min, |p| p.1) - m).floor() as i32,
            (f(f64::max, |p| p.0) + m).ceil() as i32,
            (f(f64::max, |p| p.1) + m).ceil() as i32,
        )
        .intersect(&Rect::new(0, 0, w as i32, h as i32))
    }
}

/// Conversion from document colours to the screen: 33³ entries, red fastest. For linear documents it is indexed by
/// the sRGB encoding of the value.
#[derive(Clone, PartialEq)]
pub struct DisplayLut {
    pub table: Vec<[f32; 3]>,
    pub linear_input: bool,
}
pub const LUT_SIZE: usize = 33;

impl DisplayLut {
    pub fn identity(linear_input: bool) -> Self {
        let v = |i: usize| i as f32 / (LUT_SIZE - 1) as f32;
        let n = LUT_SIZE;
        Self {
            table: (0..n * n * n)
                .map(|i| [v(i % n), v(i / n % n), v(i / (n * n))])
                .collect(),
            linear_input,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mapping_zooming_and_fitting() {
        let mut v = View {
            width: 800,
            height: 600,
            zoom: 0.37,
            center: (120.0, 40.0),
            angle: 33.0,
            ..Default::default()
        };
        let c = v.to_canvas(17.0, 555.0);
        let s = v.to_screen(c.0, c.1);
        assert!((s.0 - 17.0).abs() < 1e-9 && (s.1 - 555.0).abs() < 1e-9);
        v.zoom_at(17.0, 555.0, 3.0);
        let d = v.to_canvas(17.0, 555.0);
        assert!((c.0 - d.0).abs() < 1e-9 && (c.1 - d.1).abs() < 1e-9);
        v.mirror = true;
        let c = v.to_canvas(17.0, 555.0);
        let s = v.to_screen(c.0, c.1);
        assert!((s.0 - 17.0).abs() < 1e-9 && (s.1 - 555.0).abs() < 1e-9);
        let (o, d) = (v.to_canvas(0.0, 0.0), v.to_canvas(0.0, 1.0));
        let down = (d.1 - o.1).atan2(d.0 - o.0).to_degrees().rem_euclid(360.0);
        assert!((v.direction(90.0) - down).abs() < 1e-6, "{down}");
        v.mirror = false;
        v.zoom_at(0.0, 0.0, 1e9);
        assert_eq!(v.zoom, MAX_ZOOM);
        v.angle = 0.0;
        v.fit(8000, 1000);
        assert_eq!(v.visible(8000, 1000), Rect::new(0, 0, 8000, 1000));
        let before = v.to_canvas(400.0, 300.0);
        v.pan(10.0, 0.0);
        assert!((v.to_canvas(410.0, 300.0).0 - before.0).abs() < 1e-9);
    }
}
