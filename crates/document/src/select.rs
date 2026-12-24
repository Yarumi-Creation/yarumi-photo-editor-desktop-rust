//! Making and refining selections.

use crate::blend::lum;
use crate::{Plane, Raster, Rect};
use rayon::prelude::*;
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum Combine {
    New,
    Add,
    Subtract,
    Intersect,
}

pub fn combine(old: Option<&Plane>, new: Plane, op: Combine, canvas: Rect) -> Plane {
    let Some(old) = old.filter(|_| op != Combine::New) else {
        // Nothing selected means everything may be edited, so subtracting starts from the whole canvas.
        return if op == Combine::Subtract {
            Plane::generate(canvas, |x, y| 1.0 - new.get(x, y))
        } else {
            new
        };
    };
    Plane::generate(canvas, |x, y| {
        let (a, b) = (old.get(x, y), new.get(x, y));
        match op {
            Combine::New => b,
            Combine::Add => a.max(b),
            Combine::Subtract => a.min(1.0 - b),
            Combine::Intersect => a.min(b),
        }
    })
}

pub fn rect(r: Rect, canvas: Rect) -> Plane {
    Plane::generate(r.intersect(&canvas), |_, _| 1.0)
}

/// Anti-aliased ellipse filling `r`.
pub fn ellipse(r: Rect, canvas: Rect) -> Plane {
    let (cx, cy) = ((r.x0 + r.x1) as f32 / 2.0, (r.y0 + r.y1) as f32 / 2.0);
    let (rx, ry) = ((r.width() as f32 / 2.0).max(0.5), (r.height() as f32 / 2.0).max(0.5));
    Plane::generate(r.intersect(&canvas), |x, y| {
        let (dx, dy) = ((x as f32 + 0.5 - cx) / rx, (y as f32 + 0.5 - cy) / ry);
        let d = dx.hypot(dy);
        // Distance to the edge from the gradient of the implicit function.
        let g = ((dx / rx).powi(2) + (dy / ry).powi(2)).sqrt() / d.max(1e-6);
        ((1.0 - d) / g.max(1e-6) + 0.5).clamp(0.0, 1.0)
    })
}

/// Anti-aliased fill of closed outlines. `nonzero` picks the winding rule, else even-odd.
pub fn polygon(outlines: &[Vec<[f32; 2]>], canvas: Rect, nonzero: bool) -> Plane {
    const SUB: i32 = 8;
    let pts = outlines.iter().flatten();
    let (mut lo, mut hi) = ([f32::MAX; 2], [f32::MIN; 2]);
    for p in pts {
        (0..2).for_each(|i| (lo[i], hi[i]) = (lo[i].min(p[i]), hi[i].max(p[i])));
    }
    if lo[0] >= hi[0] || !lo.iter().chain(&hi).all(|v| v.is_finite()) {
        return Plane::default();
    }
    let area = Rect::new(
        lo[0].floor() as i32,
        lo[1].floor() as i32,
        hi[0].ceil() as i32,
        hi[1].ceil() as i32,
    )
    .intersect(&canvas);
    if area.is_empty() {
        return Plane::default();
    }
    let edges: Vec<[f32; 4]> = outlines
        .iter()
        .filter(|o| o.len() > 2)
        .flat_map(|o| (0..o.len()).map(|i| (o[i], o[(i + 1) % o.len()])))
        .filter(|(a, b)| a[1] != b[1])
        .map(|(a, b)| [a[0], a[1], b[0], b[1]])
        .collect();
    let w = area.width() as usize;
    let mut cover = vec![0.0f32; w * area.height() as usize];
    cover.par_chunks_mut(w).enumerate().for_each(|(row, line)| {
        let mut hits: Vec<(f32, i32)> = Vec::new();
        let y0 = (area.y0 + row as i32) as f32;
        let near: Vec<_> = edges
            .iter()
            .filter(|e| e[1].min(e[3]) < y0 + 1.0 && e[1].max(e[3]) > y0)
            .collect();
        for s in 0..SUB {
            let y = y0 + (s as f32 + 0.5) / SUB as f32;
            hits.clear();
            for e in &near {
                if (e[1] <= y) != (e[3] <= y) {
                    let x = e[0] + (y - e[1]) / (e[3] - e[1]) * (e[2] - e[0]);
                    hits.push((x - area.x0 as f32, if e[3] > e[1] { 1 } else { -1 }));
                }
            }
            hits.sort_by(|a, b| a.0.total_cmp(&b.0));
            let mut wind = 0;
            for p in hits.windows(2) {
                wind += p[0].1;
                let inside = if nonzero { wind != 0 } else { wind % 2 != 0 };
                if inside {
                    let (a, b) = (p[0].0.clamp(0.0, w as f32), p[1].0.clamp(0.0, w as f32));
                    let (ia, ib) = (a as usize, (b.ceil() as usize).min(w));
                    for (x, v) in line.iter_mut().enumerate().take(ib).skip(ia) {
                        *v += (b.min(x as f32 + 1.0) - a.max(x as f32)).max(0.0) / SUB as f32;
                    }
                }
            }
        }
    });
    Plane::from_vec(area, &cover)
}

pub fn invert(p: &Plane, canvas: Rect) -> Plane {
    Plane::generate(canvas, |x, y| 1.0 - p.get(x, y))
}

fn blurred(p: &Plane, canvas: Rect, sigma: f32) -> Vec<f32> {
    let mut px: Vec<_> = p.to_vec(canvas).into_iter().map(|v| [v; 4]).collect();
    crate::effects::gaussian(&mut px, canvas.width() as usize, canvas.height() as usize, sigma);
    px.into_iter().map(|p| p[0]).collect()
}
pub fn feather(p: &Plane, canvas: Rect, radius: f32) -> Plane {
    Plane::from_vec(canvas, &blurred(p, canvas, radius / 2.0))
}
/// Round off jagged outlines without moving them.
pub fn smooth(p: &Plane, canvas: Rect, radius: f32) -> Plane {
    let v: Vec<f32> = blurred(p, canvas, radius / 2.0)
        .iter()
        .map(|v| ((v - 0.5) * 4.0 + 0.5).clamp(0.0, 1.0))
        .collect();
    Plane::from_vec(canvas, &v)
}
/// Grow (positive) or shrink (negative) by whole-pixel distance.
pub fn grow(p: &Plane, canvas: Rect, by: f32) -> Plane {
    let (w, h) = (canvas.width() as usize, canvas.height() as usize);
    let v = p.to_vec(canvas);
    let grow = by > 0.0;
    let d = crate::effects::distance_to(&v, w, h, grow);
    let r = by.abs();
    let out: Vec<f32> = d
        .iter()
        .zip(&v)
        .map(|(d, v)| {
            let k = (r + 0.5 - d).clamp(0.0, 1.0);
            if grow { k.max(*v) } else { (1.0 - k).min(*v) }
        })
        .collect();
    Plane::from_vec(canvas, &out)
}

fn close(a: [f32; 4], b: [f32; 4], tol: f32) -> f32 {
    let d = (0..3)
        .map(|i| (a[i] * a[3] - b[i] * b[3]).abs())
        .fold((a[3] - b[3]).abs(), f32::max);
    // A soft shoulder of a tenth of the tolerance anti-aliases the edge.
    ((tol * 1.1 - d) / (tol * 0.1).max(1.0 / 512.0)).clamp(0.0, 1.0)
}

/// Magic wand: pixels like the one at `(x, y)`; with `contiguous`, only those connected to it.
pub fn wand(img: &Raster, x: i32, y: i32, tolerance: f32, contiguous: bool) -> Plane {
    let area = Rect::new(0, 0, img.width as i32, img.height as i32);
    if !area.contains(x, y) {
        return Plane::default();
    }
    let seed = img.clamped(x, y);
    if !contiguous {
        return Plane::generate(area, |x, y| close(img.clamped(x, y), seed, tolerance));
    }
    grow_region(img, &[(x, y)], |p, _| close(p, seed, tolerance))
}

/// Quick selection: spread from painted points to neighbours that resemble both their neighbour and the points.
pub fn quick(img: &Raster, seeds: &[(i32, i32)], tolerance: f32) -> Plane {
    let area = Rect::new(0, 0, img.width as i32, img.height as i32);
    let mut picks: Vec<[f32; 4]> = seeds
        .iter()
        .filter(|s| area.contains(s.0, s.1))
        .map(|s| img.clamped(s.0, s.1))
        .collect();
    let step = picks.len().div_ceil(16).max(1);
    picks = picks.into_iter().step_by(step).collect();
    grow_region(img, seeds, |p, from| {
        let like = picks.iter().map(|s| close(p, *s, tolerance * 1.5)).fold(0.0, f32::max);
        like.min(close(p, from, tolerance * 0.5))
    })
}

fn grow_region(img: &Raster, seeds: &[(i32, i32)], like: impl Fn([f32; 4], [f32; 4]) -> f32) -> Plane {
    let (w, h) = (img.width as i32, img.height as i32);
    let mut out = vec![0.0f32; (w * h) as usize];
    let mut todo: Vec<(i32, i32)> = Vec::new();
    for &(x, y) in seeds.iter().filter(|s| s.0 >= 0 && s.1 >= 0 && s.0 < w && s.1 < h) {
        out[(y * w + x) as usize] = 1.0;
        todo.push((x, y));
    }
    while let Some((x, y)) = todo.pop() {
        let here = img.data[(y * w + x) as usize];
        for (nx, ny) in [(x - 1, y), (x + 1, y), (x, y - 1), (x, y + 1)] {
            if nx < 0 || ny < 0 || nx >= w || ny >= h {
                continue;
            }
            let i = (ny * w + nx) as usize;
            if out[i] > 0.0 {
                continue;
            }
            let k = like(img.data[i], here);
            out[i] = k;
            if k >= 1.0 {
                todo.push((nx, ny));
            }
        }
    }
    Plane::from_vec(Rect::new(0, 0, w, h), &out)
}

/// Everything near a colour, regardless of position.
pub fn color_range(img: &Raster, color: [f32; 3], fuzz: f32) -> Plane {
    Plane::generate(Rect::new(0, 0, img.width as i32, img.height as i32), |x, y| {
        let p = img.clamped(x, y);
        let d = (0..3).map(|i| (p[i] - color[i]).powi(2)).sum::<f32>().sqrt();
        (1.0 - d / fuzz.max(0.001)).clamp(0.0, 1.0) * p[3]
    })
}

/// Pixels by brightness: full inside `lo..hi`, fading over `soft` on both sides.
pub fn luminosity(img: &Raster, lo: f32, hi: f32, soft: f32) -> Plane {
    Plane::generate(Rect::new(0, 0, img.width as i32, img.height as i32), |x, y| {
        let p = img.clamped(x, y);
        let l = lum([p[0], p[1], p[2]]);
        let s = soft.max(1e-4);
        ((l - lo) / s + 1.0)
            .clamp(0.0, 1.0)
            .min(((hi - l) / s + 1.0).clamp(0.0, 1.0))
            * p[3]
    })
}

/// One channel (0-2 colour, 3 alpha) as a selection.
pub fn channel(img: &Raster, ch: usize) -> Plane {
    Plane::generate(Rect::new(0, 0, img.width as i32, img.height as i32), |x, y| {
        img.clamped(x, y)[ch.min(3)].clamp(0.0, 1.0)
    })
}

/// Magnetic lasso: the cheapest path between two points along strong edges, within a window around them.
pub fn live_wire(img: &Raster, a: (i32, i32), b: (i32, i32)) -> Vec<(i32, i32)> {
    let full = Rect::new(0, 0, img.width as i32, img.height as i32);
    if !full.contains(a.0, a.1) || !full.contains(b.0, b.1) {
        return vec![a, b];
    }
    let win = Rect::from_corners(a, b).grow(40).intersect(&full);
    let w = win.width();
    let l = |x: i32, y: i32| {
        let p = img.clamped(x, y);
        lum([p[0], p[1], p[2]])
    };
    let cost = |x: i32, y: i32| {
        let g = (l(x + 1, y) - l(x - 1, y)).hypot(l(x, y + 1) - l(x, y - 1));
        1.0 / (0.03 + g)
    };
    let id = |x: i32, y: i32| ((y - win.y0) * w + (x - win.x0)) as usize;
    let mut best = vec![f32::INFINITY; (w * win.height()) as usize];
    let mut from = vec![(0i32, 0i32); best.len()];
    let mut heap = std::collections::BinaryHeap::new();
    best[id(a.0, a.1)] = 0.0;
    // Costs as ordered integers; precision of 1/64 is ample here.
    heap.push((std::cmp::Reverse(0u64), a.0, a.1));
    while let Some((std::cmp::Reverse(c), x, y)) = heap.pop() {
        if (x, y) == b {
            break;
        }
        if c as f32 / 64.0 > best[id(x, y)] + 0.1 {
            continue;
        }
        for (dx, dy) in [(-1, 0), (1, 0), (0, -1), (0, 1), (-1, -1), (1, 1), (-1, 1), (1, -1)] {
            let (nx, ny) = (x + dx, y + dy);
            if win.contains(nx, ny) {
                let step = if dx != 0 && dy != 0 {
                    std::f32::consts::SQRT_2
                } else {
                    1.0
                };
                let n = best[id(x, y)] + cost(nx, ny) * step;
                if n < best[id(nx, ny)] {
                    best[id(nx, ny)] = n;
                    from[id(nx, ny)] = (x, y);
                    heap.push((std::cmp::Reverse((n * 64.0) as u64), nx, ny));
                }
            }
        }
    }
    let mut path = vec![b];
    let mut at = b;
    while at != a && path.len() < best.len() {
        at = from[id(at.0, at.1)];
        path.push(at);
    }
    path.reverse();
    path
}

#[cfg(test)]
mod tests {
    use super::*;
    const C: Rect = Rect {
        x0: 0,
        y0: 0,
        x1: 300,
        y1: 300,
    };

    fn area(p: &Plane) -> f32 {
        p.to_vec(C).iter().sum()
    }

    #[test]
    fn shapes_have_the_right_area() {
        assert_eq!(area(&rect(Rect::new(-5, 10, 20, 20), C)), 200.0);
        let e = area(&ellipse(Rect::new(50, 50, 250, 150), C));
        assert!((e / (std::f32::consts::PI * 100.0 * 50.0) - 1.0).abs() < 0.002, "{e}");
        let t = area(&polygon(&[vec![[10.0, 10.0], [110.0, 10.0], [10.0, 110.0]]], C, false));
        assert!((t - 5000.0).abs() < 10.0, "{t}");
        // A square inside a square: a hole with even-odd, solid with non-zero.
        let sq = |a: f32, b: f32| vec![[a, a], [b, a], [b, b], [a, b]];
        assert_eq!(area(&polygon(&[sq(10.0, 50.0), sq(20.0, 40.0)], C, false)), 1200.0);
        assert_eq!(area(&polygon(&[sq(10.0, 50.0), sq(20.0, 40.0)], C, true)), 1600.0);
    }

    #[test]
    fn combining_growing_and_feathering() {
        let a = rect(Rect::new(0, 0, 100, 100), C);
        let b = rect(Rect::new(50, 0, 150, 100), C);
        assert_eq!(area(&combine(Some(&a), b.clone(), Combine::Add, C)), 15000.0);
        assert_eq!(area(&combine(Some(&a), b.clone(), Combine::Subtract, C)), 5000.0);
        assert_eq!(area(&combine(Some(&a), b.clone(), Combine::Intersect, C)), 5000.0);
        assert_eq!(area(&combine(None, b, Combine::Subtract, C)), 80000.0);
        let m = rect(Rect::new(100, 100, 200, 200), C);
        assert_eq!(grow(&m, C, 10.0).get(95, 150), 1.0);
        assert_eq!(grow(&m, C, 10.0).get(85, 150), 0.0);
        assert_eq!(grow(&m, C, -10.0).get(105, 150), 0.0);
        assert_eq!(grow(&m, C, -10.0).get(115, 150), 1.0);
        let f = feather(&m, C, 10.0);
        assert!((f.get(100, 150) - 0.5).abs() < 0.06 && (area(&f) - 10000.0).abs() < 20.0);
    }

    #[test]
    fn wand_follows_connection_and_tolerance() {
        let mut r = Raster::new(300, 300);
        for (i, p) in r.data.iter_mut().enumerate() {
            let x = i % 300;
            *p = if (100..200).contains(&x) {
                [0.0, 0.0, 0.0, 1.0]
            } else {
                [0.8, 0.8, 0.8, 1.0]
            };
        }
        assert_eq!(area(&wand(&r, 10, 10, 0.1, true)), 30000.0);
        assert_eq!(area(&wand(&r, 10, 10, 0.1, false)), 60000.0);
        assert_eq!(area(&wand(&r, 10, 10, 0.9, true)), 90000.0);
        assert_eq!(area(&quick(&r, &[(150, 5), (150, 6)], 0.1)), 30000.0);
        // The wire between two points beside the edge runs along it.
        let path = live_wire(&r, (99, 10), (99, 200));
        assert!(path.iter().all(|p| (97..=102).contains(&p.0)));
        assert_eq!((path[0], *path.last().unwrap()), ((99, 10), (99, 200)));
    }

    #[test]
    fn tone_ranges() {
        let mut r = Raster::new(300, 300);
        r.data.iter_mut().enumerate().for_each(|(i, p)| {
            *p = [(i % 300) as f32 / 299.0; 3]
                .map(|v| v)
                .iter()
                .copied()
                .chain([1.0])
                .collect::<Vec<_>>()
                .try_into()
                .unwrap()
        });
        let p = luminosity(&r, 0.4, 0.6, 0.1);
        assert_eq!((p.get(150, 0), p.get(20, 0)), (1.0, 0.0));
        assert!(p.get(105, 0) > 0.3 && p.get(105, 0) < 0.7);
    }
}
