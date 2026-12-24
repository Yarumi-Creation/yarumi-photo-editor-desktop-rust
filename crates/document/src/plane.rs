//! Single-channel 16-bit planes: layer masks, selections and saved channels.

use crate::Rect;
use crate::tile::{TILE, TILE_AREA, TileCoord, next_tile_id, split, to_u16};
use rayon::prelude::*;
use std::collections::BTreeMap;
use std::sync::Arc;

#[derive(Debug)]
pub struct PlaneTile {
    pub id: u64,
    pub data: Box<[u16]>,
}

impl PlaneTile {
    pub fn new(data: Box<[u16]>) -> Arc<Self> {
        Arc::new(Self {
            id: next_tile_id(),
            data,
        })
    }
}

/// Sparse coverage; tiles that are absent hold `outside` everywhere.
#[derive(Debug, Clone, Default)]
pub struct Plane {
    pub tiles: Arc<BTreeMap<TileCoord, Arc<PlaneTile>>>,
    pub outside: u16,
}

impl Plane {
    pub fn solid(v: f32) -> Self {
        Self {
            tiles: Default::default(),
            outside: to_u16(v),
        }
    }
    pub fn get(&self, x: i32, y: i32) -> f32 {
        let ((tx, px), (ty, py)) = (split(x), split(y));
        self.tiles
            .get(&(tx, ty))
            .map_or(self.outside, |t| t.data[py * TILE + px]) as f32
            / 65535.0
    }
    pub fn tile_f32(&self, c: TileCoord) -> Vec<f32> {
        self.tiles.get(&c).map_or_else(
            || vec![self.outside as f32 / 65535.0; TILE_AREA],
            |t| t.data.iter().map(|&v| v as f32 / 65535.0).collect(),
        )
    }
    pub fn set(&mut self, new: Vec<(TileCoord, Vec<f32>)>) {
        let outside = self.outside;
        let new: Vec<_> = new
            .into_par_iter()
            .map(|(c, v)| {
                let d: Box<[u16]> = v.iter().map(|&v| to_u16(v)).collect();
                (c, (!d.iter().all(|&v| v == outside)).then(|| PlaneTile::new(d)))
            })
            .collect();
        let map = Arc::make_mut(&mut self.tiles);
        for (c, t) in new {
            match t {
                Some(t) => map.insert(c, t),
                None => map.remove(&c),
            };
        }
    }
    /// Build from a function inside `area`; zero outside it.
    pub fn generate(area: Rect, f: impl Fn(i32, i32) -> f32 + Sync) -> Self {
        let coords: Vec<_> = area.tiles().collect();
        let mut p = Plane::default();
        p.set(
            coords
                .into_par_iter()
                .map(|(tx, ty)| {
                    let (ox, oy) = (tx * TILE as i32, ty * TILE as i32);
                    let v = (0..TILE_AREA)
                        .map(|i| {
                            let (x, y) = (ox + (i % TILE) as i32, oy + (i / TILE) as i32);
                            if area.contains(x, y) { f(x, y) } else { 0.0 }
                        })
                        .collect();
                    ((tx, ty), v)
                })
                .collect(),
        );
        p
    }
    /// Contiguous copy of `area`.
    pub fn to_vec(&self, area: Rect) -> Vec<f32> {
        let w = area.width() as usize;
        let mut out = vec![0.0; w * area.height() as usize];
        if w > 0 {
            out.par_chunks_mut(w).enumerate().for_each(|(row, line)| {
                for (x, v) in line.iter_mut().enumerate() {
                    *v = self.get(area.x0 + x as i32, area.y0 + row as i32);
                }
            });
        }
        out
    }
    pub fn from_vec(area: Rect, v: &[f32]) -> Self {
        let w = area.width() as usize;
        Self::generate(area, |x, y| v[(y - area.y0) as usize * w + (x - area.x0) as usize])
    }
    pub fn is_empty(&self) -> bool {
        self.outside == 0 && self.tiles.is_empty()
    }
    pub fn tile_bounds(&self) -> Rect {
        let t = TILE as i32;
        self.tiles.keys().fold(Rect::new(0, 0, 0, 0), |r, &(x, y)| {
            r.union(&Rect::new(x * t, y * t, (x + 1) * t, (y + 1) * t))
        })
    }
    /// Bounds of the coverage above zero (tiles only).
    pub fn bounds(&self) -> Rect {
        let tb = self.tile_bounds();
        let mut r = Rect::new(i32::MAX, i32::MAX, i32::MIN, i32::MIN);
        for (&(tx, ty), t) in self.tiles.iter() {
            for (i, _) in t.data.iter().enumerate().filter(|(_, v)| **v > 0) {
                let (x, y) = (
                    tx * TILE as i32 + (i % TILE) as i32,
                    ty * TILE as i32 + (i / TILE) as i32,
                );
                r = Rect::new(r.x0.min(x), r.y0.min(y), r.x1.max(x + 1), r.y1.max(y + 1));
            }
        }
        if r.is_empty() {
            Rect::new(tb.x0, tb.y0, tb.x0, tb.y0)
        } else {
            r
        }
    }
}
