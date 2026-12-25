//! Filling line art: small gaps are bridged, colour reaches under soft lines, and what a loop encloses is found.

use crate::effects::distance_to;
use crate::{Plane, Raster, Rect};

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Options {
    /// How different a pixel may be, 0 to 1.
    pub tolerance: f32,
    pub contiguous: bool,
    /// Openings up to this many pixels wide count as closed.
    pub gap: f32,
    /// Pixels to reach under the lines (or to stay away, when negative).
    pub grow: f32,
}

fn unlike(a: [f32; 4], b: [f32; 4]) -> f32 {
    (0..3)
        .map(|i| (a[i] * a[3] - b[i] * b[3]).abs())
        .fold((a[3] - b[3]).abs(), f32::max)
}

/// The area around `(x, y)` that looks like it.
pub fn region(img: &Raster, x: i32, y: i32, o: Options) -> Plane {
    let area = Rect::new(0, 0, img.width as i32, img.height as i32);
    if !area.contains(x, y) {
        return Plane::default();
    }
    let seed = img.clamped(x, y);
    let open: Vec<f32> = img
        .data
        .iter()
        .map(|p| f32::from(unlike(*p, seed) <= o.tolerance.max(0.004)))
        .collect();
    let (w, h) = (img.width as usize, img.height as usize);
    let hit = if o.contiguous {
        flood(&open, w, h, &[y as usize * w + x as usize], o.gap)
    } else {
        open
    };
    grown(&hit, w, h, area, o.grow)
}

/// Everything a loop drawn around the art encloses: paper reached from the loop itself stays free.
pub fn enclosed(img: &Raster, inside: &Plane, o: Options) -> Plane {
    let area = Rect::new(0, 0, img.width as i32, img.height as i32);
    let (w, h) = (img.width as usize, img.height as usize);
    let within: Vec<f32> = inside.to_vec(area);
    let rim: Vec<usize> = (0..w * h)
        .filter(|i| {
            let (x, y) = (i % w, i / w);
            let edge = x == 0 || y == 0 || x + 1 == w || y + 1 == h;
            within[*i] >= 0.5 && (edge || [i - 1, i + 1, i - w, i + w].iter().any(|j| within[*j] < 0.5))
        })
        .collect();
    // The paper is the colour most of the loop runs over.
    let mut counts: std::collections::HashMap<[i32; 4], (usize, usize)> = Default::default();
    for i in &rim {
        let k = img.data[*i].map(|v| (v * 16.0) as i32);
        counts.entry(k).or_insert((0, *i)).0 += 1;
    }
    let Some((_, first)) = counts.into_values().max() else {
        return Plane::default();
    };
    let paper = img.data[first];
    let open: Vec<f32> = img
        .data
        .iter()
        .zip(&within)
        .map(|(p, k)| f32::from(*k >= 0.5 && unlike(*p, paper) <= o.tolerance.max(0.004)))
        .collect();
    let starts: Vec<usize> = rim.into_iter().filter(|i| open[*i] > 0.0).collect();
    let outer = flood(&open, w, h, &starts, o.gap);
    let hit: Vec<f32> = within
        .iter()
        .zip(&outer)
        .map(|(k, o)| f32::from(*k >= 0.5 && *o < 0.5))
        .collect();
    grown(&hit, w, h, area, o.grow)
}

/// Spread through `open` from `seeds`. With `gap`, first only where a disc of that width fits, then back out to the
/// lines, without going through openings it did not fit.
fn flood(open: &[f32], w: usize, h: usize, seeds: &[usize], gap: f32) -> Vec<f32> {
    let spread = |may: &dyn Fn(usize) -> bool, start: Vec<usize>| {
        let mut out = vec![0.0f32; w * h];
        let mut todo = start;
        todo.iter().for_each(|i| out[*i] = 1.0);
        while let Some(i) = todo.pop() {
            let (x, y) = (i % w, i / w);
            let mut go = |j: usize| {
                if out[j] == 0.0 && may(j) {
                    out[j] = 1.0;
                    todo.push(j);
                }
            };
            if x > 0 {
                go(i - 1);
            }
            if x + 1 < w {
                go(i + 1);
            }
            if y > 0 {
                go(i - w);
            }
            if y + 1 < h {
                go(i + w);
            }
        }
        out
    };
    let plain = |i: usize| open[i] >= 0.5;
    if gap < 1.0 {
        return spread(&plain, seeds.iter().copied().filter(|i| plain(*i)).collect());
    }
    let reach = gap / 2.0;
    let room = distance_to(open, w, h, false);
    let wide = |i: usize| room[i] > reach;
    // A click next to a line still means the area beside it: go from there to the nearest roomy place.
    let mut start: Vec<usize> = seeds.iter().copied().filter(|i| wide(*i)).collect();
    if start.is_empty() {
        let mut seen = vec![false; w * h];
        let mut ring: std::collections::VecDeque<(usize, u32)> = seeds.iter().map(|i| (*i, 0)).collect();
        while let Some((i, d)) = ring.pop_front() {
            if wide(i) {
                start.push(i);
                break;
            }
            if seen[i] || !plain(i) || d as f32 > gap * 2.0 {
                continue;
            }
            seen[i] = true;
            let (x, y) = (i % w, i / w);
            if x > 0 {
                ring.push_back((i - 1, d + 1));
            }
            if x + 1 < w {
                ring.push_back((i + 1, d + 1));
            }
            if y > 0 {
                ring.push_back((i - w, d + 1));
            }
            if y + 1 < h {
                ring.push_back((i + w, d + 1));
            }
        }
        if start.is_empty() {
            // The whole area is narrower than the gap.
            return spread(&plain, seeds.iter().copied().filter(|i| plain(*i)).collect());
        }
    }
    let core = spread(&wide, start);
    let far = distance_to(&core, w, h, true);
    let near = |i: usize| plain(i) && far[i] <= reach + 1.5;
    let back = spread(&near, (0..w * h).filter(|i| core[*i] > 0.0).collect());
    // Sharp corners are narrower than the disc everywhere; let paint run into dead ends, but not out of openings:
    // whatever is left over and touches only this area belongs to it.
    let mut out = back;
    let mut seen = vec![false; w * h];
    for s in 0..w * h {
        if seen[s] || !plain(s) || out[s] > 0.0 {
            continue;
        }
        let (mut part, mut todo, mut alone) = (Vec::new(), vec![s], true);
        seen[s] = true;
        while let Some(i) = todo.pop() {
            part.push(i);
            alone &= room[i] <= reach;
            let (x, y) = (i % w, i / w);
            let edge = x == 0 || y == 0 || x + 1 == w || y + 1 == h;
            alone &= !edge;
            for j in [i.wrapping_sub(1), i + 1, i.wrapping_sub(w), i + w] {
                if !edge && j < w * h && plain(j) && !seen[j] && out[j] == 0.0 {
                    seen[j] = true;
                    todo.push(j);
                }
            }
        }
        let touches = part.iter().any(|i| {
            [i.wrapping_sub(1), i + 1, i.wrapping_sub(w), i + w]
                .iter()
                .any(|j| *j < w * h && out[*j] == 1.0)
        });
        if alone && touches {
            part.into_iter().for_each(|i| out[i] = 0.999);
        }
    }
    out
}

/// Move the edge outwards or inwards and make it smooth.
fn grown(hit: &[f32], w: usize, h: usize, area: Rect, by: f32) -> Plane {
    if by == 0.0 {
        return Plane::from_vec(area, &hit.iter().map(|v| f32::from(*v > 0.0)).collect::<Vec<_>>());
    }
    let hard: Vec<f32> = hit.iter().map(|v| f32::from(*v > 0.0)).collect();
    let d = distance_to(&hard, w, h, by > 0.0);
    let v: Vec<f32> = d
        .iter()
        .map(|d| {
            if by > 0.0 {
                (by + 0.5 - d).clamp(0.0, 1.0)
            } else {
                (d + by - 0.5).clamp(0.0, 1.0)
            }
        })
        .collect();
    Plane::from_vec(area, &v)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// White paper with a black ring that has an opening on its right.
    fn ring(opening: f32) -> Raster {
        let mut r = Raster::new(200, 160);
        for (i, p) in r.data.iter_mut().enumerate() {
            let (x, y) = ((i % 200) as f32 - 90.0, (i / 200) as f32 - 80.0);
            let d = (x.hypot(y) - 50.0).abs();
            let line = (2.5 - d).clamp(0.0, 1.0);
            let open = x > 0.0 && y.abs() < opening / 2.0;
            let v = if open { 1.0 } else { 1.0 - line };
            *p = [v, v, v, 1.0];
        }
        r
    }
    fn o(gap: f32, grow: f32) -> Options {
        Options {
            tolerance: 0.2,
            contiguous: true,
            gap,
            grow,
        }
    }
    fn size(p: &Plane) -> f32 {
        p.to_vec(Rect::new(0, 0, 200, 160)).iter().sum()
    }

    #[test]
    fn gaps_are_closed_only_when_asked_and_small_enough() {
        let inside = std::f32::consts::PI * 48.0 * 48.0;
        assert!(
            size(&region(&ring(6.0), 90, 80, o(0.0, 0.0))) > 20_000.0,
            "runs out through the gap"
        );
        let p = region(&ring(6.0), 90, 80, o(10.0, 0.0));
        assert!((size(&p) - inside).abs() < inside * 0.06, "{} of {inside}", size(&p));
        assert_eq!(p.get(170, 80), 0.0);
        assert!(
            size(&region(&ring(24.0), 90, 80, o(10.0, 0.0))) > 15_000.0,
            "a wide opening is one"
        );
        // Clicking close to the line works too.
        assert!((size(&region(&ring(6.0), 90, 126, o(10.0, 0.0))) - inside).abs() < inside * 0.06);
        assert!(region(&ring(0.0), 500, 0, o(0.0, 0.0)).is_empty());
    }

    #[test]
    fn corners_fill_and_growth_reaches_under_soft_lines() {
        // A triangle's corners are narrower than the gap.
        let mut r = Raster::new(200, 160);
        for (i, p) in r.data.iter_mut().enumerate() {
            let (x, y) = ((i % 200) as f32, (i / 200) as f32);
            let e = [y - 20.0, (140.0 - y) - (x - 100.0).abs() * 1.6]
                .into_iter()
                .fold(f32::MAX, f32::min);
            let v = f32::from((e).abs() > 1.5);
            *p = [v, v, v, 1.0];
        }
        let p = region(&r, 100, 60, o(12.0, 0.0));
        assert!(p.get(34, 24) > 0.0 && p.get(100, 134) > 0.0, "corners stay empty");
        assert_eq!(p.get(100, 150), 0.0);
        let (thin, wide) = (
            region(&ring(0.0), 90, 80, o(0.0, 0.0)),
            region(&ring(0.0), 90, 80, o(0.0, 2.0)),
        );
        assert_eq!((thin.get(90 + 48, 80), wide.get(90 + 48, 80)), (0.0, 1.0));
        assert_eq!(wide.get(90 + 53, 80), 0.0);
        assert!(size(&region(&ring(0.0), 90, 80, o(0.0, -3.0))) < size(&thin));
    }

    #[test]
    fn a_loop_fills_what_it_encloses() {
        let hand = crate::select::rect(Rect::new(25, 15, 155, 145), Rect::new(0, 0, 200, 160));
        let p = enclosed(&ring(0.0), &hand, o(0.0, 0.0));
        assert_eq!(
            (p.get(90, 80), p.get(140, 80), p.get(30, 20), p.get(180, 80)),
            (1.0, 1.0, 0.0, 0.0)
        );
        let p = enclosed(&ring(6.0), &hand, o(10.0, 0.0));
        assert_eq!((p.get(90, 80), p.get(30, 20)), (1.0, 0.0));
    }
}
