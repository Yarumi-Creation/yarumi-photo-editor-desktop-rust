//! Pictures laid out of small repeated tiles, for games. Changing a tile changes every place it is used.

use crate::brush::Stamp;
use crate::{Depth, Raster, Rect, Rgba, TileMap};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;

pub const KIND: &str = "tilemap";
const FLIP_X: u32 = 1 << 30;
const FLIP_Y: u32 = 1 << 31;
const NUMBER: u32 = FLIP_X - 1;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Tilemap {
    pub tile: (u32, u32),
    pub cols: u32,
    pub rows: u32,
    /// 0 for nothing, otherwise the number of the tile counting from 1, with the top bits for mirroring.
    pub cells: Vec<u32>,
    /// Red, green, blue, alpha.
    pub tiles: Vec<Stamp>,
}

fn bytes(p: Rgba) -> [u8; 4] {
    p.map(|v| (v.clamp(0.0, 1.0) * 255.0 + 0.5) as u8)
}

impl Tilemap {
    pub fn new(width: u32, height: u32, tile: (u32, u32)) -> Option<Self> {
        let ok = |v: u32| (1..=256).contains(&v);
        if !ok(tile.0) || !ok(tile.1) {
            return None;
        }
        let (cols, rows) = (width.div_ceil(tile.0), height.div_ceil(tile.1));
        (cols as u64 * rows as u64 <= 4_000_000).then(|| Self {
            tile,
            cols,
            rows,
            cells: vec![0; (cols * rows) as usize],
            tiles: Vec::new(),
        })
    }
    /// Files may hold anything.
    pub fn is_sound(&self) -> bool {
        let (w, h) = self.tile;
        (1..=256).contains(&w)
            && (1..=256).contains(&h)
            && self.cells.len() as u64 == self.cols as u64 * self.rows as u64
            && self
                .tiles
                .iter()
                .all(|t| (t.width, t.height, t.channels()) == (w, h, 4))
            && self.cells.iter().all(|c| (c & NUMBER) as usize <= self.tiles.len())
    }
    /// Cut a picture into tiles, storing equal and mirrored ones once.
    pub fn from_raster(r: &Raster, tile: (u32, u32)) -> Option<Self> {
        let mut m = Self::new(r.width, r.height, tile)?;
        m.tiles.clear();
        let mut known: HashMap<Vec<u8>, u32> = HashMap::new();
        for i in 0..m.cells.len() {
            let (x0, y0) = m.corner(i);
            let px: Vec<[u8; 4]> = (0..tile.0 * tile.1)
                .map(|k| (x0 + (k % tile.0) as i32, y0 + (k / tile.0) as i32))
                .map(|(x, y)| {
                    let inside = x < r.width as i32 && y < r.height as i32;
                    if inside { bytes(r.clamped(x, y)) } else { [0; 4] }
                })
                .collect();
            if px.iter().all(|p| p[3] == 0) {
                continue;
            }
            let turned = |f: u32| -> Vec<u8> { (0..px.len()).flat_map(|k| px[place(k, tile, f)]).collect() };
            m.cells[i] = [0, FLIP_X, FLIP_Y, FLIP_X | FLIP_Y]
                .into_iter()
                .find_map(|f| known.get(&turned(f)).map(|n| n | f))
                .unwrap_or_else(|| {
                    let data = turned(0);
                    m.tiles.extend(Stamp::new(tile.0, tile.1, data.clone()));
                    let n = m.tiles.len() as u32;
                    known.insert(data, n);
                    n
                });
        }
        Some(m)
    }
    fn corner(&self, cell: usize) -> (i32, i32) {
        let (c, r) = (cell as u32 % self.cols, cell as u32 / self.cols);
        ((c * self.tile.0) as i32, (r * self.tile.1) as i32)
    }
    pub fn cell_at(&self, x: i32, y: i32) -> Option<usize> {
        if x < 0 || y < 0 {
            return None;
        }
        let (c, r) = (x as u32 / self.tile.0, y as u32 / self.tile.1);
        (c < self.cols && r < self.rows).then_some((r * self.cols + c) as usize)
    }
    /// The number of the tile in a cell (0 for none) and how it is mirrored.
    pub fn read(&self, cell: usize) -> (u32, bool, bool) {
        let c = self.cells.get(cell).copied().unwrap_or(0);
        (c & NUMBER, c & FLIP_X != 0, c & FLIP_Y != 0)
    }
    pub fn write(&mut self, cell: usize, tile: u32, flip_x: bool, flip_y: bool) {
        if tile as usize <= self.tiles.len()
            && let Some(c) = self.cells.get_mut(cell)
        {
            *c = if tile == 0 {
                0
            } else {
                tile | if flip_x { FLIP_X } else { 0 } | if flip_y { FLIP_Y } else { 0 }
            };
        }
    }
    pub fn render(&self, depth: Depth) -> TileMap {
        if !self.is_sound() {
            return TileMap::default();
        }
        let area = Rect::new(0, 0, (self.cols * self.tile.0) as i32, (self.rows * self.tile.1) as i32);
        TileMap::generate(depth, area, |x, y| {
            let Some(i) = self.cell_at(x, y) else { return [0.0; 4] };
            let (n, ..) = self.read(i);
            if n == 0 {
                return [0.0; 4];
            }
            let k = (y as u32 % self.tile.1 * self.tile.0 + x as u32 % self.tile.0) as usize;
            let k = place(k, self.tile, self.cells[i]) * 4;
            let d = &self.tiles[n as usize - 1].data[k..k + 4];
            std::array::from_fn(|c| d[c] as f32 / 255.0)
        })
    }
    /// Take over what was painted on the rendered map: it changes the tiles underneath, and with them every other place
    /// they are used. Painting on an empty cell makes a new tile.
    pub fn absorb(&mut self, before: &TileMap, after: &TileMap) {
        let (w, h) = self.tile;
        let changed: Vec<_> = after
            .tiles
            .iter()
            .filter(|(c, t)| before.tiles.get(c).map(|b| b.id) != Some(t.id))
            .map(|(c, _)| *c)
            .chain(before.tiles.keys().filter(|c| !after.tiles.contains_key(c)).copied())
            .collect();
        let mut cells: Vec<usize> = Vec::new();
        for (tx, ty) in changed {
            let t = crate::TILE as i32;
            for y in (ty * t..(ty + 1) * t).filter(|y| *y >= 0 && (*y % h as i32 == 0 || *y == ty * t)) {
                for x in (tx * t..(tx + 1) * t).filter(|x| *x >= 0 && (*x % w as i32 == 0 || *x == tx * t)) {
                    cells.extend(self.cell_at(x, y));
                }
            }
        }
        cells.sort_unstable();
        cells.dedup();
        for i in cells {
            let (x0, y0) = self.corner(i);
            let area = Rect::new(x0, y0, x0 + w as i32, y0 + h as i32);
            let (a, b) = (before.to_raster(area), after.to_raster(area));
            if a.data.iter().zip(&b.data).all(|(a, b)| bytes(*a) == bytes(*b)) {
                continue;
            }
            let (mut n, ..) = self.read(i);
            if n == 0 {
                self.tiles.extend(Stamp::new(w, h, vec![0; (w * h * 4) as usize]));
                n = self.tiles.len() as u32;
                self.cells[i] = n;
            }
            let old = &self.tiles[n as usize - 1];
            let mut data = old.data.to_vec();
            for (k, (p, q)) in a.data.iter().zip(&b.data).enumerate() {
                if bytes(*p) != bytes(*q) {
                    let k = place(k, self.tile, self.cells[i]) * 4;
                    data[k..k + 4].copy_from_slice(&bytes(*q));
                }
            }
            if let Some(s) = Stamp::new(w, h, data) {
                self.tiles[n as usize - 1] = s;
            }
        }
    }
    /// All tiles in one picture, for painting programs and game engines.
    pub fn sheet(&self, cols: u32) -> Raster {
        let cols = cols.clamp(1, 256).min(self.tiles.len().max(1) as u32);
        let rows = (self.tiles.len() as u32).div_ceil(cols).max(1);
        let mut r = Raster::new(cols * self.tile.0, rows * self.tile.1);
        for (n, t) in self.tiles.iter().enumerate() {
            let (cx, cy) = (n as u32 % cols * self.tile.0, n as u32 / cols * self.tile.1);
            for (k, p) in t.data.chunks(4).enumerate() {
                let (x, y) = (cx + k as u32 % self.tile.0, cy + k as u32 / self.tile.0);
                r.data[(y * r.width + x) as usize] = std::array::from_fn(|c| p[c] as f32 / 255.0);
            }
        }
        r
    }
}
/// Which pixel of a tile is seen at pixel `k` of a cell mirrored like `flags`.
fn place(k: usize, tile: (u32, u32), flags: u32) -> usize {
    let (w, h) = (tile.0 as usize, tile.1 as usize);
    let (mut x, mut y) = (k % w, k / w);
    if flags & FLIP_X != 0 {
        x = w - 1 - x;
    }
    if flags & FLIP_Y != 0 {
        y = h - 1 - y;
    }
    y * w + x
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tiles_are_shared_and_edits_reach_every_copy() {
        // Three cells: an arrow, its mirror image, nothing; then a plain one.
        let mut r = Raster::new(32, 8);
        for y in 0..8i32 {
            for x in 0..8i32 {
                let v = if x <= y {
                    [1.0, 0.0, 0.0, 1.0]
                } else {
                    [0.0, 0.0, 1.0, 1.0]
                };
                r.data[(y * 32 + x) as usize] = v;
                r.data[(y * 32 + 15 - x) as usize] = v;
                r.data[(y * 32 + 24 + x) as usize] = [0.0, 1.0, 0.0, 1.0];
            }
        }
        let mut m = Tilemap::from_raster(&r, (8, 8)).unwrap();
        assert!(m.is_sound());
        assert_eq!(
            (m.tiles.len(), m.read(0), m.read(1), m.read(2).0, m.read(3).0),
            (2, (1, false, false), (1, true, false), 0, 2)
        );
        let before = m.render(Depth::U8);
        let whole = Rect::new(0, 0, 32, 8);
        assert_eq!(before.to_raster(whole).data, r.data);
        // Paint one pixel in the mirrored cell and one in the empty cell.
        let mut now = before.to_raster(whole);
        now.data[3 * 32 + 14] = [1.0; 4];
        now.data[17] = [1.0; 4];
        m.absorb(&before, &TileMap::from_raster(Depth::U8, &now));
        let got = m.render(Depth::U8).to_raster(whole);
        assert_eq!(got.data[3 * 32 + 14], [1.0; 4]);
        assert_eq!(got.data[3 * 32 + 1], [1.0; 4], "the other copy, mirrored");
        assert_eq!((m.tiles.len(), got.data[17]), (3, [1.0; 4]));
        assert_eq!((m.sheet(2).width, m.sheet(2).height), (16, 16));
        m.write(2, 99, false, false);
        assert_eq!(m.read(2).0, 3, "a tile that does not exist is refused");
        m.cells[0] = 77;
        assert!(!m.is_sound() && m.render(Depth::U8).tiles.is_empty());
    }
}
