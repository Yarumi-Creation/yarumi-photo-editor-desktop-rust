//! The Yarumi photo document: tiles, layers, blending, painting, selections and history.
//!
//! Pixels are stored as **straight** (non-premultiplied) alpha at the document's own bit depth. The compositor works
//! on **premultiplied** `f32`. Documents are values: every edit makes a new [`Document`] that shares all untouched
//! tiles with the one before, which is what makes undo cheap.

pub mod adjust;
pub mod anim;
pub mod art;
pub mod assist;
pub mod blend;
pub mod book;
pub mod brush;
pub mod composite;
pub mod edit;
pub mod effects;
pub mod fill;
pub mod kit;
pub mod layer;
pub mod mesh;
pub mod paint;
pub mod palette;
pub mod pigment;
pub mod plane;
pub mod presets;
pub mod retouch;
pub mod select;
pub mod steady;
pub mod tile;
pub mod tilemap;
pub mod transform;

pub use adjust::{AdjustKind, Adjustment};
pub use blend::BlendMode;
pub use edit::{Command, EditError, Editor};
pub use layer::{ColorSpace, Document, Layer, LayerId, LayerKind, Mask};
pub use plane::Plane;
pub use tile::{Depth, Raster, Rgba, TILE, Tile, TileCoord, TileMap};

/// Integer rectangle, `x1`/`y1` exclusive.
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct Rect {
    pub x0: i32,
    pub y0: i32,
    pub x1: i32,
    pub y1: i32,
}

impl Rect {
    pub fn new(x0: i32, y0: i32, x1: i32, y1: i32) -> Self {
        Self { x0, y0, x1, y1 }
    }
    /// From two opposite corners in any order.
    pub fn from_corners(a: (i32, i32), b: (i32, i32)) -> Self {
        Self::new(a.0.min(b.0), a.1.min(b.1), a.0.max(b.0), a.1.max(b.1))
    }
    pub fn width(&self) -> i32 {
        (self.x1 - self.x0).max(0)
    }
    pub fn height(&self) -> i32 {
        (self.y1 - self.y0).max(0)
    }
    pub fn is_empty(&self) -> bool {
        self.x1 <= self.x0 || self.y1 <= self.y0
    }
    pub fn intersect(&self, o: &Rect) -> Rect {
        Rect::new(
            self.x0.max(o.x0),
            self.y0.max(o.y0),
            self.x1.min(o.x1),
            self.y1.min(o.y1),
        )
    }
    pub fn union(&self, o: &Rect) -> Rect {
        if self.is_empty() {
            return *o;
        }
        if o.is_empty() {
            return *self;
        }
        Rect::new(
            self.x0.min(o.x0),
            self.y0.min(o.y0),
            self.x1.max(o.x1),
            self.y1.max(o.y1),
        )
    }
    pub fn offset(&self, dx: i32, dy: i32) -> Rect {
        Rect::new(self.x0 + dx, self.y0 + dy, self.x1 + dx, self.y1 + dy)
    }
    pub fn grow(&self, by: i32) -> Rect {
        Rect::new(self.x0 - by, self.y0 - by, self.x1 + by, self.y1 + by)
    }
    pub fn contains(&self, x: i32, y: i32) -> bool {
        x >= self.x0 && x < self.x1 && y >= self.y0 && y < self.y1
    }
    /// Coordinates of the tiles this rectangle touches.
    pub fn tiles(&self) -> impl Iterator<Item = TileCoord> + use<> {
        let t = TILE as i32;
        let r = *self;
        let (y0, y1) = if r.is_empty() {
            (0, 0)
        } else {
            (r.y0.div_euclid(t), (r.y1 - 1).div_euclid(t) + 1)
        };
        (y0..y1).flat_map(move |y| (r.x0.div_euclid(t)..(r.x1 - 1).div_euclid(t) + 1).map(move |x| (x, y)))
    }
}
