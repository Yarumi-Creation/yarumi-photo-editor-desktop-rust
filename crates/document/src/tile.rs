//! Sparse tiled rasters at 8-bit, 16-bit or 32-bit float.

use crate::Rect;
use rayon::prelude::*;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

/// Tile edge length in pixels.
pub const TILE: usize = 256;
pub const TILE_AREA: usize = TILE * TILE;

pub type Rgba = [f32; 4];
pub type TileCoord = (i32, i32);

/// Bits per channel the document stores. Never lowered without an explicit command.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum Depth {
    U8,
    U16,
    F32,
}

impl Depth {
    pub fn label(self) -> &'static str {
        match self {
            Depth::U8 => "8-bit",
            Depth::U16 => "16-bit",
            Depth::F32 => "32-bit float",
        }
    }
    pub fn bytes_per_pixel(self) -> usize {
        match self {
            Depth::U8 => 4,
            Depth::U16 => 8,
            Depth::F32 => 16,
        }
    }
}

/// Straight-alpha RGBA pixels, row by row.
#[derive(Debug, Clone, PartialEq)]
pub enum Pixels {
    U8(Box<[[u8; 4]]>),
    U16(Box<[[u16; 4]]>),
    F32(Box<[[f32; 4]]>),
}

fn to_u8(v: f32) -> u8 {
    (v.clamp(0.0, 1.0) * 255.0 + 0.5) as u8
}
pub(crate) fn to_u16(v: f32) -> u16 {
    (v.clamp(0.0, 1.0) * 65535.0 + 0.5) as u16
}

impl Pixels {
    pub fn from_f32(depth: Depth, px: &[Rgba]) -> Self {
        match depth {
            Depth::U8 => Pixels::U8(px.iter().map(|p| p.map(to_u8)).collect()),
            Depth::U16 => Pixels::U16(px.iter().map(|p| p.map(to_u16)).collect()),
            Depth::F32 => Pixels::F32(px.into()),
        }
    }
    pub fn get(&self, i: usize) -> Rgba {
        match self {
            Pixels::U8(p) => p[i].map(|v| v as f32 / 255.0),
            Pixels::U16(p) => p[i].map(|v| v as f32 / 65535.0),
            Pixels::F32(p) => p[i],
        }
    }
    pub fn to_f32(&self) -> Vec<Rgba> {
        match self {
            Pixels::U8(p) => p.iter().map(|p| p.map(|v| v as f32 / 255.0)).collect(),
            Pixels::U16(p) => p.iter().map(|p| p.map(|v| v as f32 / 65535.0)).collect(),
            Pixels::F32(p) => p.to_vec(),
        }
    }
    pub fn depth(&self) -> Depth {
        match self {
            Pixels::U8(_) => Depth::U8,
            Pixels::U16(_) => Depth::U16,
            Pixels::F32(_) => Depth::F32,
        }
    }
    /// True when every pixel is fully transparent, so the tile need not be stored.
    pub fn is_clear(&self) -> bool {
        match self {
            Pixels::U8(p) => p.iter().all(|p| p[3] == 0),
            Pixels::U16(p) => p.iter().all(|p| p[3] == 0),
            Pixels::F32(p) => p.iter().all(|p| p[3] == 0.0),
        }
    }
}

static NEXT_TILE: AtomicU64 = AtomicU64::new(1);
/// Process-wide unique number: equal ids mean equal contents, so GPU copies can be reused.
pub(crate) fn next_tile_id() -> u64 {
    NEXT_TILE.fetch_add(1, Ordering::Relaxed)
}

/// An immutable `TILE`×`TILE` block of pixels.
#[derive(Debug)]
pub struct Tile {
    pub id: u64,
    pub pixels: Pixels,
}

impl Tile {
    pub fn new(pixels: Pixels) -> Arc<Self> {
        Arc::new(Self {
            id: next_tile_id(),
            pixels,
        })
    }
}

/// Split a coordinate into tile index and position inside the tile.
#[inline]
pub fn split(v: i32) -> (i32, usize) {
    (v.div_euclid(TILE as i32), v.rem_euclid(TILE as i32) as usize)
}

/// A sparse image: missing tiles are transparent.
#[derive(Debug, Clone, Default)]
pub struct TileMap {
    pub tiles: Arc<BTreeMap<TileCoord, Arc<Tile>>>,
}

impl TileMap {
    pub fn get(&self, x: i32, y: i32) -> Rgba {
        let ((tx, px), (ty, py)) = (split(x), split(y));
        self.tiles
            .get(&(tx, ty))
            .map_or([0.0; 4], |t| t.pixels.get(py * TILE + px))
    }
    /// Tile contents as `f32`, transparent when absent.
    pub fn tile_f32(&self, c: TileCoord) -> Vec<Rgba> {
        self.tiles
            .get(&c)
            .map_or_else(|| vec![[0.0; 4]; TILE_AREA], |t| t.pixels.to_f32())
    }
    /// Replace tiles; fully transparent ones are dropped.
    pub fn set(&mut self, new: Vec<(TileCoord, Arc<Tile>)>) {
        let map = Arc::make_mut(&mut self.tiles);
        for (c, t) in new {
            if t.pixels.is_clear() {
                map.remove(&c);
            } else {
                map.insert(c, t);
            }
        }
    }
    /// Pixel bounds rounded out to whole tiles.
    pub fn tile_bounds(&self) -> Rect {
        let t = TILE as i32;
        self.tiles.keys().fold(Rect::new(0, 0, 0, 0), |r, &(x, y)| {
            r.union(&Rect::new(x * t, y * t, (x + 1) * t, (y + 1) * t))
        })
    }
    /// Exact bounds of the pixels that are not fully transparent.
    pub fn bounds(&self) -> Rect {
        let t = TILE as i32;
        self.tiles
            .par_iter()
            .map(|(&(tx, ty), tile)| {
                let mut r = Rect::new(i32::MAX, i32::MAX, i32::MIN, i32::MIN);
                for i in 0..TILE_AREA {
                    if tile.pixels.get(i)[3] > 0.0 {
                        let (x, y) = ((i % TILE) as i32, (i / TILE) as i32);
                        r = Rect::new(r.x0.min(x), r.y0.min(y), r.x1.max(x + 1), r.y1.max(y + 1));
                    }
                }
                if r.is_empty() {
                    Rect::new(0, 0, 0, 0)
                } else {
                    r.offset(tx * t, ty * t)
                }
            })
            .reduce(|| Rect::new(0, 0, 0, 0), |a, b| a.union(&b))
    }
    /// Build the tiles covering `area` from a per-pixel function, in parallel.
    pub fn generate(depth: Depth, area: Rect, f: impl Fn(i32, i32) -> Rgba + Sync) -> Self {
        let coords: Vec<_> = area.tiles().collect();
        let mut map = TileMap::default();
        map.set(
            coords
                .into_par_iter()
                .map(|(tx, ty)| {
                    let mut buf = vec![[0.0; 4]; TILE_AREA];
                    let (ox, oy) = (tx * TILE as i32, ty * TILE as i32);
                    for (i, p) in buf.iter_mut().enumerate() {
                        let (x, y) = (ox + (i % TILE) as i32, oy + (i / TILE) as i32);
                        if area.contains(x, y) {
                            *p = f(x, y);
                        }
                    }
                    ((tx, ty), Tile::new(Pixels::from_f32(depth, &buf)))
                })
                .collect(),
        );
        map
    }
    pub fn from_raster(depth: Depth, r: &Raster) -> Self {
        Self::generate(depth, Rect::new(0, 0, r.width as i32, r.height as i32), |x, y| {
            r.data[y as usize * r.width as usize + x as usize]
        })
    }
    pub fn to_raster(&self, area: Rect) -> Raster {
        let (w, h) = (area.width() as usize, area.height() as usize);
        let mut data = vec![[0.0; 4]; w * h];
        if w > 0 {
            data.par_chunks_mut(w).enumerate().for_each(|(row, line)| {
                let (ty, py) = split(area.y0 + row as i32);
                let mut x = 0;
                while x < w {
                    let (tx, px) = split(area.x0 + x as i32);
                    let n = (TILE - px).min(w - x);
                    if let Some(t) = self.tiles.get(&(tx, ty)) {
                        for k in 0..n {
                            line[x + k] = t.pixels.get(py * TILE + px + k);
                        }
                    }
                    x += n;
                }
            });
        }
        Raster {
            width: w as u32,
            height: h as u32,
            data,
        }
    }
    pub fn bytes(&self) -> usize {
        self.tiles
            .values()
            .map(|t| t.pixels.depth().bytes_per_pixel() * TILE_AREA)
            .sum()
    }
    pub fn convert(&self, depth: Depth) -> Self {
        let tiles = self
            .tiles
            .par_iter()
            .map(|(&c, t)| (c, Tile::new(Pixels::from_f32(depth, &t.pixels.to_f32()))));
        Self {
            tiles: Arc::new(tiles.collect::<Vec<_>>().into_iter().collect()),
        }
    }
}

/// A plain contiguous straight-alpha `f32` image, used at the edges of the system (import, export, filters).
#[derive(Debug, Clone, PartialEq)]
pub struct Raster {
    pub width: u32,
    pub height: u32,
    pub data: Vec<Rgba>,
}

impl Raster {
    pub fn new(width: u32, height: u32) -> Self {
        Self {
            width,
            height,
            data: vec![[0.0; 4]; width as usize * height as usize],
        }
    }
    /// Pixel with coordinates clamped to the edge.
    #[inline]
    pub fn clamped(&self, x: i32, y: i32) -> Rgba {
        let x = x.clamp(0, self.width as i32 - 1) as usize;
        let y = y.clamp(0, self.height as i32 - 1) as usize;
        self.data[y * self.width as usize + x]
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn integer_depths_round_trip_exactly() {
        let px: Vec<Rgba> = (0..=65535u32).map(|v| [v as f32 / 65535.0; 4]).collect();
        let Pixels::U16(p) = Pixels::from_f32(Depth::U16, &px) else {
            unreachable!()
        };
        assert!(p.iter().enumerate().all(|(i, p)| p[0] as usize == i));
        let px: Vec<Rgba> = (0..=255u32).map(|v| [v as f32 / 255.0; 4]).collect();
        let Pixels::U8(p) = Pixels::from_f32(Depth::U8, &px) else {
            unreachable!()
        };
        assert!(p.iter().enumerate().all(|(i, p)| p[0] as usize == i));
    }

    #[test]
    fn raster_round_trip_across_tiles_and_negative_coordinates() {
        let area = Rect::new(-300, -10, 300, 270);
        let f = |x: i32, y: i32| [(x + 300) as f32 / 600.0, (y + 10) as f32 / 280.0, 0.5, 1.0];
        let m = TileMap::generate(Depth::F32, area, f);
        assert_eq!(m.bounds(), area);
        let r = m.to_raster(area.grow(5));
        assert_eq!(r.data[0], [0.0; 4]);
        assert_eq!(r.data[5 * r.width as usize + 5], f(-300, -10));
        assert_eq!(m.get(299, 269), f(299, 269));
    }

    #[test]
    fn clear_tiles_are_not_stored() {
        let m = TileMap::generate(Depth::U8, Rect::new(0, 0, 600, 600), |_, _| [1.0, 0.0, 0.0, 0.0]);
        assert!(m.tiles.is_empty());
    }
}
