//! Pictures into paths.
//!
//! Every pixel gets the nearest of a few colours; equal neighbours form regions, and small ones join what surrounds
//! them. A border between two regions is followed once, moved to where the picture's own soft edge says it is, fitted
//! with curves, and used by the regions on both sides, so they meet exactly. Line drawings can be followed along the
//! middle of their lines instead, which gives strokes.
//!
//! No tracing library is used: Potrace is under the GPL, and VTracer fits each region by itself.

use crate::geometry::contours_path;
use crate::nodes::trace_with;
use kurbo::BezPath;
use rayon::prelude::*;
use std::collections::HashMap;
use yarumi_document::art::{Art, Cap, Contour, Figure, Join, Kind, Look, Object, Paint, Pen, Place};
use yarumi_document::palette::to_oklab;
use yarumi_document::{Raster, Rgba};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Mode {
    /// Dark shapes on light ground by a threshold.
    BlackWhite,
    Grey,
    Color,
    /// Everything but the background as one shape.
    Silhouette,
    /// Strokes along the middle of dark lines.
    Lines,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Settings {
    pub mode: Mode,
    /// From 0 to 1; darker counts as ink.
    pub threshold: f32,
    /// Shades or colours.
    pub colors: usize,
    /// Radius in pixels of the smoothing against noise before anything else.
    pub noise: f32,
    /// Regions with fewer pixels are given to a neighbour.
    pub least: usize,
    /// How far curves may stay away from the edge, in pixels.
    pub tolerance: f64,
    /// Turns sharper than this many degrees are corners.
    pub corner: f64,
    /// Leave out what looks like the picture's border.
    pub no_background: bool,
    /// Shapes reach a little under those above, so that no hairlines show between them.
    pub overlap: bool,
}
impl Default for Settings {
    fn default() -> Self {
        Self {
            mode: Mode::Color,
            threshold: 0.5,
            colors: 8,
            noise: 0.5,
            least: 12,
            tolerance: 0.6,
            corner: 50.0,
            no_background: false,
            overlap: true,
        }
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Stats {
    pub shapes: usize,
    pub points: usize,
    pub colors: usize,
}

const NONE: u16 = u16::MAX;
type Lab = [f32; 3];

fn far(a: Lab, b: Lab) -> f32 {
    (0..3).map(|i| (a[i] - b[i]).powi(2)).sum()
}

/// The few colours that stand for all: k-means in Oklab over a histogram, started from the most common ones.
fn palette(px: &[Lab], solid: &[bool], n: usize) -> Vec<Lab> {
    let mut bins: HashMap<[i8; 3], (f32, Lab)> = HashMap::new();
    for (c, _) in px.iter().zip(solid).filter(|(_, s)| **s) {
        let k = [c[0] * 40.0, c[1] * 80.0, c[2] * 80.0].map(|v| v.round().clamp(-127.0, 127.0) as i8);
        let e = bins.entry(k).or_default();
        e.0 += 1.0;
        (0..3).for_each(|i| e.1[i] += c[i]);
    }
    let mut bins: Vec<([i8; 3], f32, Lab)> = bins.into_iter().map(|(k, (n, s))| (k, n, s.map(|v| v / n))).collect();
    // The order of a hash map must not decide about the result.
    bins.sort_by(|a, b| b.1.total_cmp(&a.1).then(a.0.cmp(&b.0)));
    let Some(first) = bins.first() else { return Vec::new() };
    let mut mid = vec![first.2];
    while mid.len() < n.min(bins.len()) {
        // Common and unlike all chosen so far.
        let want = |b: &([i8; 3], f32, Lab)| b.1.sqrt() * mid.iter().map(|m| far(*m, b.2)).fold(f32::MAX, f32::min);
        let Some(b) = bins.iter().max_by(|a, b| want(a).total_cmp(&want(b))) else {
            break;
        };
        if want(b) < 1e-5 {
            break;
        }
        mid.push(b.2);
    }
    for _ in 0..12 {
        let mut sums = vec![(0.0f32, [0.0f32; 3]); mid.len()];
        for (_, n, c) in &bins {
            let s = &mut sums[nearest(&mid, *c)];
            s.0 += n;
            (0..3).for_each(|i| s.1[i] += c[i] * n);
        }
        for (m, s) in mid.iter_mut().zip(sums).filter(|(_, s)| s.0 > 0.0) {
            *m = s.1.map(|v| v / s.0);
        }
    }
    mid
}
fn nearest(list: &[Lab], c: Lab) -> usize {
    let d = |i: &usize| far(list[*i], c);
    (0..list.len()).min_by(|a, b| d(a).total_cmp(&d(b))).unwrap_or(0)
}

struct Plan {
    w: usize,
    h: usize,
    /// The colour of each pixel, [`NONE`] where there is nothing.
    label: Vec<u16>,
    /// What each label is measured by: how strongly a pixel belongs to it rather than to another.
    lab: Vec<Lab>,
    clear: Vec<f32>,
    colors: Vec<Lab>,
}

/// Areas of equal labels, connected over their sides.
fn regions(label: &[u16], w: usize, h: usize) -> (Vec<u32>, Vec<usize>) {
    let mut id = vec![u32::MAX; label.len()];
    let mut size = Vec::new();
    let mut todo = Vec::new();
    for start in 0..label.len() {
        if id[start] != u32::MAX {
            continue;
        }
        let n = size.len() as u32;
        let mut count = 0;
        id[start] = n;
        todo.push(start);
        while let Some(i) = todo.pop() {
            count += 1;
            let (x, y) = (i % w, i / w);
            let mut go = |j: usize| {
                if id[j] == u32::MAX && label[j] == label[i] {
                    id[j] = n;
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
        size.push(count);
    }
    (id, size)
}

/// Give regions smaller than `least` to the neighbour they share the longest border with.
fn merge_small(p: &mut Plan, least: usize) {
    for _ in 0..8 {
        let (id, size) = regions(&p.label, p.w, p.h);
        let mut touch: HashMap<u32, HashMap<u16, usize>> = HashMap::new();
        for i in 0..id.len() {
            let mut side = |a: usize, b: usize| {
                if id[a] != id[b] && size[id[a] as usize] < least {
                    *touch.entry(id[a]).or_default().entry(p.label[b]).or_default() += 1;
                }
            };
            if i % p.w + 1 < p.w {
                side(i, i + 1);
                side(i + 1, i);
            }
            if i + p.w < id.len() {
                side(i, i + p.w);
                side(i + p.w, i);
            }
        }
        if touch.is_empty() {
            return;
        }
        let new: HashMap<u32, u16> = touch
            .into_iter()
            .filter_map(|(r, v)| Some((r, v.into_iter().max_by_key(|(l, n)| (*n, *l))?.0)))
            .collect();
        for i in 0..id.len() {
            if let Some(l) = new.get(&id[i]) {
                p.label[i] = *l;
            }
        }
    }
}

type P2 = [f64; 2];
/// A corner of pixels.
type Spot = (usize, usize);
/// A border between two regions, from one crossing of borders to the next or around in a ring. Corners of pixels.
struct Border {
    points: Vec<(usize, usize)>,
    ring: bool,
    /// Left and right of the way it goes.
    sides: (u32, u32),
}

const OUTSIDE: u32 = u32::MAX;

fn borders(id: &[u32], w: usize, h: usize) -> Vec<Border> {
    let at = |x: isize, y: isize| {
        if x < 0 || y < 0 || x >= w as isize || y >= h as isize {
            OUTSIDE
        } else {
            id[y as usize * w + x as usize]
        }
    };
    // Around a pixel corner: right, down, left, up. The pixels left and right of a step that way.
    let step = [(1isize, 0isize), (0, 1), (-1, 0), (0, -1)];
    let sides = |x: usize, y: usize, d: usize| {
        let (x, y) = (x as isize, y as isize);
        match d {
            0 => (at(x, y - 1), at(x, y)),
            1 => (at(x, y), at(x - 1, y)),
            2 => (at(x - 1, y), at(x - 1, y - 1)),
            _ => (at(x - 1, y - 1), at(x, y - 1)),
        }
    };
    let open = |x: usize, y: usize, d: usize| {
        let (a, b) = sides(x, y, d);
        a != b
    };
    let ways = |x: usize, y: usize| (0..4).filter(|d| open(x, y, *d)).count();
    let row = w + 1;
    let mut seen = vec![0u8; row * (h + 1)];
    let mut out = Vec::new();
    let mut follow = |x: usize, y: usize, d: usize, seen: &mut Vec<u8>| {
        let both = sides(x, y, d);
        let mut b = Border {
            points: vec![(x, y)],
            ring: false,
            sides: both,
        };
        let (mut cx, mut cy, mut d) = (x, y, d);
        loop {
            seen[cy * row + cx] |= 1 << d;
            (cx, cy) = ((cx as isize + step[d].0) as usize, (cy as isize + step[d].1) as usize);
            seen[cy * row + cx] |= 1 << ((d + 2) % 4);
            b.points.push((cx, cy));
            if (cx, cy) == (x, y) {
                b.ring = ways(x, y) == 2;
                break;
            }
            if ways(cx, cy) != 2 {
                break;
            }
            let Some(next) = (0..4).find(|n| *n != (d + 2) % 4 && open(cx, cy, *n)) else {
                break;
            };
            d = next;
        }
        out.push(b);
    };
    // First what starts at crossings, then the rings that are left.
    for cross in [true, false] {
        for y in 0..=h {
            for x in 0..=w {
                if cross && ways(x, y) < 3 {
                    continue;
                }
                for d in 0..4 {
                    if open(x, y, d) && seen[y * row + x] & (1 << d) == 0 {
                        follow(x, y, d, &mut seen);
                    }
                }
            }
        }
    }
    out
}

/// Where the edge between two pixels really is: soft edges tell it to a fraction of a pixel.
fn exact(p: &Plan, a: (usize, usize), b: (usize, usize)) -> P2 {
    let mid = [(a.0 + b.0) as f64 / 2.0, (a.1 + b.1) as f64 / 2.0];
    let flat = a.1 == b.1;
    let (x, y) = (a.0.min(b.0), a.1.min(b.1));
    // The pixels before and behind the edge, and the directions between them.
    let inside = if flat { y > 0 && y < p.h } else { x > 0 && x < p.w };
    if !inside {
        return mid;
    }
    let (i, j) = if flat {
        ((y - 1) * p.w + x, y * p.w + x)
    } else {
        (y * p.w + x - 1, y * p.w + x)
    };
    let (l, r) = (p.label[i], p.label[j]);
    let part = |k: usize| -> Option<f32> {
        Some(match (l, r) {
            (NONE, _) => p.clear[k],
            (_, NONE) => 1.0 - p.clear[k],
            _ => {
                let (c, d) = (*p.colors.get(l as usize)?, *p.colors.get(r as usize)?);
                let q = p.lab[k];
                let all = far(c, d);
                if all < 1e-6 {
                    return None;
                }
                (0..3).map(|n| (q[n] - c[n]) * (d[n] - c[n])).sum::<f32>() / all
            }
        })
    };
    let (Some(s), Some(t)) = (part(i), part(j)) else {
        return mid;
    };
    if t - s < 1e-4 {
        return mid;
    }
    let off = (((0.5 - s) / (t - s)) as f64 - 0.5).clamp(-0.5, 0.5);
    if flat {
        [mid[0], mid[1] + off]
    } else {
        [mid[0] + off, mid[1]]
    }
}

/// A border as curves. Ends at crossings stay where they are, so that all borders meet there.
fn fitted(p: &Plan, b: &Border, s: &Settings) -> Option<Contour> {
    let mut v: Vec<P2> = b.points.windows(2).map(|w| exact(p, w[0], w[1])).collect();
    let end = |q: (usize, usize)| [q.0 as f64, q.1 as f64];
    let last = b.points.len() - 1;
    if !b.ring {
        v.insert(0, end(b.points[0]));
        v.push(end(b.points[last]));
    }
    // The corners of the picture itself are not rounded.
    let edge = |q: &(usize, usize)| (q.0 == 0 || q.0 == p.w) && (q.1 == 0 || q.1 == p.h);
    if b.points.iter().any(edge) {
        let mut out = Vec::new();
        for (i, w) in b.points.windows(2).enumerate() {
            if edge(&w[0]) {
                out.push(end(w[0]));
            }
            out.push(exact(p, w[0], w[1]));
            if i + 2 == b.points.len() && !b.ring {
                out.push(end(w[1]));
            }
        }
        if !b.ring && !edge(&b.points[0]) {
            out.insert(0, end(b.points[0]));
        }
        v = out;
    }
    trace_with(&v, s.tolerance, b.ring, s.corner)
}

fn backwards(c: &Contour) -> Contour {
    let mut c = c.clone();
    crate::nodes::reverse(&mut c);
    c
}

/// All borders of a region joined into closed outlines.
fn outline(list: &[(&Border, &Contour, bool)]) -> Vec<Contour> {
    let mut out: Vec<Contour> = list
        .iter()
        .filter(|(b, _, _)| b.ring)
        .map(|(_, c, _)| (*c).clone())
        .collect();
    // By where they start, going so that the region lies to the right.
    let mut from: HashMap<Spot, Vec<(Contour, Spot)>> = HashMap::new();
    let mut order = Vec::new();
    for (b, c, forward) in list.iter().filter(|(b, _, _)| !b.ring) {
        let (first, last) = (b.points[0], b.points[b.points.len() - 1]);
        let (start, end, c) = if *forward {
            (first, last, (*c).clone())
        } else {
            (last, first, backwards(c))
        };
        from.entry(start).or_default().push((c, end));
        order.push(start);
    }
    for start in order {
        while let Some((mut c, mut end)) = from.get_mut(&start).and_then(|v| v.pop()) {
            while end != start {
                // At a corner where the region touches itself either way closes; both give the same area.
                let Some((d, e)) = from.get_mut(&end).and_then(|v| v.pop()) else {
                    break;
                };
                if let (Some(l), Some(f)) = (c.nodes.last_mut(), d.nodes.first()) {
                    l.after = f.after;
                    l.joint = yarumi_document::art::Joint::Corner;
                }
                c.nodes.extend(d.nodes.into_iter().skip(1));
                end = e;
            }
            if c.nodes.len() > 2 {
                let l = c.nodes.pop();
                if let (Some(l), Some(f)) = (l, c.nodes.first_mut()) {
                    f.before = l.before;
                    f.joint = yarumi_document::art::Joint::Corner;
                }
            }
            c.closed = true;
            out.push(c);
        }
    }
    out.retain(|c| c.nodes.len() > 1);
    out
}

fn lum(c: &Rgba) -> f32 {
    to_oklab([c[0], c[1], c[2]])[0]
}

/// Trace a picture with straight sRGB colours. Positions are in its pixels.
pub fn trace(r: &Raster, s: &Settings) -> (Art, Stats) {
    let (w, h) = (r.width as usize, r.height as usize);
    let mut art = Art::default();
    if w == 0 || h == 0 {
        return (art, Stats::default());
    }
    let mut px: Vec<Rgba> = r
        .data
        .iter()
        .map(|p| [p[0] * p[3], p[1] * p[3], p[2] * p[3], p[3]])
        .collect();
    yarumi_document::effects::gaussian(&mut px, w, h, s.noise);
    let clear: Vec<f32> = px.iter().map(|p| p[3]).collect();
    let mut lab: Vec<Lab> = px
        .par_iter()
        .map(|p| {
            let k = 1.0 / p[3].max(1e-6);
            to_oklab([p[0] * k, p[1] * k, p[2] * k])
        })
        .collect();
    let solid: Vec<bool> = clear.iter().map(|a| *a >= 0.5).collect();
    let grey = matches!(s.mode, Mode::BlackWhite | Mode::Grey | Mode::Lines);
    if grey {
        lab.iter_mut().for_each(|c| (c[1], c[2]) = (0.0, 0.0));
    }
    let two = matches!(s.mode, Mode::BlackWhite | Mode::Lines);
    let colors = if two {
        // Equally far from the threshold, so that it is where the edge goes.
        let t = s.threshold.clamp(0.02, 0.98);
        vec![[t - 1.0, 0.0, 0.0], [t + 1.0, 0.0, 0.0]]
    } else {
        palette(
            &lab,
            &solid,
            if s.mode == Mode::Silhouette {
                s.colors.max(2)
            } else {
                s.colors.clamp(1, 64)
            },
        )
    };
    let label: Vec<u16> = lab
        .par_iter()
        .zip(&solid)
        .map(|(c, s)| if *s { nearest(&colors, *c) as u16 } else { NONE })
        .collect();
    let mut p = Plan {
        w,
        h,
        label,
        lab,
        clear,
        colors,
    };
    let background = {
        let mut n: HashMap<u16, usize> = HashMap::new();
        let ends = (0..w)
            .flat_map(|x| [x, (h - 1) * w + x])
            .chain((0..h).flat_map(|y| [y * w, y * w + w - 1]));
        ends.for_each(|i| *n.entry(p.label[i]).or_default() += 1);
        n.into_iter().max_by_key(|(l, n)| (*n, *l)).map_or(NONE, |v| v.0)
    };
    if two {
        // Paper is no shape.
        p.label.iter_mut().filter(|l| **l == 1).for_each(|l| *l = NONE);
        // Its edge is still one between brightnesses, not one of opacity.
        for (c, q) in p.clear.iter_mut().zip(&p.lab) {
            let t = s.threshold.clamp(0.02, 0.98);
            *c = (*c * (0.5 + (t - q[0]) * 0.5)).clamp(0.0, 1.0);
        }
    }
    merge_small(&mut p, s.least);
    if (s.no_background || s.mode == Mode::Silhouette) && !two && background != NONE {
        // Only what hangs together with the border; the same colour inside belongs to the picture.
        let (id, size) = regions(&p.label, w, h);
        let mut out = vec![false; size.len()];
        for y in 0..h {
            for x in 0..w {
                if (x == 0 || y == 0 || x + 1 == w || y + 1 == h) && p.label[y * w + x] == background {
                    out[id[y * w + x] as usize] = true;
                }
            }
        }
        for (l, i) in p.label.iter_mut().zip(&id).filter(|(_, i)| out[**i as usize]) {
            let _ = i;
            *l = NONE;
        }
        // The edge towards nothing is still the edge towards the background's colour.
        if let Some(back) = p.colors.get(background as usize).copied() {
            let of = |i: usize| p.lab[i];
            let clear: Vec<f32> = (0..w * h)
                .map(|i| {
                    let own = |j: usize| {
                        (p.label[j] != NONE)
                            .then(|| p.colors.get(p.label[j] as usize))
                            .flatten()
                    };
                    let (x, y) = (i % w, i / w);
                    let mut c = own(i);
                    // Outside, the colour of whatever is next.
                    if c.is_none() {
                        for j in [
                            (x > 0).then(|| i - 1),
                            (x + 1 < w).then(|| i + 1),
                            (y > 0).then(|| i - w),
                            (y + 1 < h).then(|| i + w),
                        ]
                        .into_iter()
                        .flatten()
                        {
                            c = c.or(own(j));
                        }
                    }
                    let Some(c) = c else { return 0.0 };
                    let q = of(i);
                    let all = far(back, *c).max(1e-6);
                    ((0..3).map(|n| (q[n] - back[n]) * (c[n] - back[n])).sum::<f32>() / all).clamp(0.0, 1.0)
                })
                .collect();
            p.clear = clear;
        }
    }
    if s.mode == Mode::Lines {
        lines(&p, s, &mut art);
    } else {
        shapes(&mut p, r, s, &mut art);
    }
    let mut seen: Vec<[u8; 3]> = Vec::new();
    let mut stats = Stats {
        shapes: art.objects.len(),
        ..Default::default()
    };
    for o in &art.objects {
        if let Kind::Shape(Figure::Path(c)) = &o.kind {
            stats.points += c.iter().map(|c| c.nodes.len()).sum::<usize>();
        }
        if let Some(Paint::Flat(c)) = o.looks.first().map(|l| &l.paint) {
            seen.push([0, 1, 2].map(|i| (c[i] * 255.0) as u8));
        }
    }
    seen.sort();
    seen.dedup();
    stats.colors = seen.len();
    (art, stats)
}

fn shapes(p: &mut Plan, r: &Raster, s: &Settings, art: &mut Art) {
    if s.mode == Mode::Silhouette {
        p.label.iter_mut().filter(|l| **l != NONE).for_each(|l| *l = 0);
        // Against one colour there is nothing to measure but the background.
        p.colors.truncate(1);
    }
    let (id, size) = regions(&p.label, p.w, p.h);
    let list = borders(&id, p.w, p.h);
    let curves: Vec<Option<Contour>> = list.par_iter().map(|b| fitted(p, b, s)).collect();
    // The picture's own colours, not the smoothed ones.
    let mut mean = vec![(0.0f64, [0.0f64; 3]); size.len()];
    let mut label = vec![NONE; size.len()];
    for (i, k) in id.iter().enumerate() {
        label[*k as usize] = p.label[i];
        let c = r.data[i];
        // Pixels at an edge are mixed with what is next to them.
        let deep = i % p.w > 0
            && i % p.w + 1 < p.w
            && i >= p.w
            && i + p.w < id.len()
            && [i - 1, i + 1, i - p.w, i + p.w].iter().all(|j| id[*j] == *k);
        let k = &mut mean[*k as usize];
        let weight = c[3] as f64 * if deep { 1.0 } else { 1e-4 };
        k.0 += weight;
        (0..3).for_each(|n| k.1[n] += c[n] as f64 * weight);
    }
    // One colour for all regions with the same label.
    let mut shared = vec![(0.0f64, [0.0f64; 3]); p.colors.len()];
    for (l, m) in label.iter().zip(&mean).filter(|(l, _)| **l != NONE) {
        let t = &mut shared[*l as usize];
        t.0 += m.0;
        (0..3).for_each(|n| t.1[n] += m.1[n]);
    }
    let mut of: Vec<Vec<(&Border, &Contour, bool)>> = vec![Vec::new(); size.len()];
    for (b, c) in list.iter().zip(&curves) {
        let Some(c) = c else { continue };
        for (side, forward) in [(b.sides.1, true), (b.sides.0, false)] {
            if side != OUTSIDE && label[side as usize] != NONE {
                of[side as usize].push((b, c, forward));
            }
        }
    }
    let mut order: Vec<usize> = (0..size.len()).filter(|i| !of[*i].is_empty()).collect();
    // Large ones lie below.
    order.sort_by_key(|i| (std::cmp::Reverse(size[*i]), *i));
    let several = order.len() > 1 && !matches!(s.mode, Mode::BlackWhite | Mode::Silhouette);
    let made: Vec<Object> = order
        .par_iter()
        .filter_map(|i| {
            let c = outline(&of[*i]);
            if c.is_empty() {
                return None;
            }
            let color = match s.mode {
                Mode::BlackWhite | Mode::Silhouette => [0.0, 0.0, 0.0, 1.0],
                _ => {
                    let (n, sum) = shared[label[*i] as usize];
                    let c = sum.map(|v| (v / n.max(1e-9)) as f32);
                    if s.mode == Mode::Grey {
                        let l = lum(&[c[0], c[1], c[2], 1.0]);
                        // The grey with the same lightness.
                        let v = l.powi(3);
                        let v = if v <= 0.003_130_8 {
                            v * 12.92
                        } else {
                            1.055 * v.powf(1.0 / 2.4) - 0.055
                        };
                        [v, v, v, 1.0]
                    } else {
                        [c[0], c[1], c[2], 1.0]
                    }
                }
            };
            let mut o = Object::new(Kind::Shape(Figure::Path(c)));
            o.looks.push(Look {
                place: Place::Fill { evenodd: true },
                ..Look::fill(Paint::Flat(color))
            });
            if s.overlap && several {
                o.looks.push(Look::stroke(
                    Paint::Flat(color),
                    Pen {
                        width: 0.6,
                        join: Join::Round,
                        ..Default::default()
                    },
                ));
            }
            Some(o)
        })
        .collect();
    if matches!(s.mode, Mode::BlackWhite | Mode::Silhouette) {
        // Holes are where nothing lies, so all is one path.
        let all: Vec<Contour> = made
            .into_iter()
            .flat_map(|o| match o.kind {
                Kind::Shape(Figure::Path(c)) => c,
                _ => Vec::new(),
            })
            .collect();
        if !all.is_empty() {
            let mut o = Object::new(Kind::Shape(Figure::Path(all)));
            o.looks.push(Look {
                place: Place::Fill { evenodd: true },
                ..Look::fill(Paint::Flat([0.0, 0.0, 0.0, 1.0]))
            });
            art.add(o, None);
        }
        return;
    }
    for o in made {
        art.add(o, None);
    }
}

/// Shave a shape down to lines one pixel wide (Zhang and Suen).
fn thin(ink: &mut [bool], w: usize, h: usize) {
    let around =
        |v: &[bool], i: usize| [i - w, i - w + 1, i + 1, i + w + 1, i + w, i + w - 1, i - 1, i - w - 1].map(|j| v[j]);
    loop {
        let mut any = false;
        for second in [false, true] {
            let v = &*ink;
            let gone: Vec<usize> = (1..h - 1)
                .into_par_iter()
                .flat_map_iter(|y| (1..w - 1).map(move |x| y * w + x))
                .filter(|i| {
                    if !v[*i] {
                        return false;
                    }
                    let n = around(v, *i);
                    let count = n.iter().filter(|v| **v).count();
                    let turns = (0..8).filter(|k| !n[*k] && n[(k + 1) % 8]).count();
                    let (a, b) = if second {
                        (n[0] && n[2] && n[6], n[0] && n[4] && n[6])
                    } else {
                        (n[0] && n[2] && n[4], n[2] && n[4] && n[6])
                    };
                    (2..=6).contains(&count) && turns == 1 && !a && !b
                })
                .collect();
            any |= !gone.is_empty();
            gone.into_iter().for_each(|i| ink[i] = false);
        }
        if !any {
            return;
        }
    }
}

fn lines(p: &Plan, s: &Settings, art: &mut Art) {
    // With an empty rim, so that neighbours always exist.
    let (w, h) = (p.w + 2, p.h + 2);
    let mut ink = vec![false; w * h];
    for y in 0..p.h {
        for x in 0..p.w {
            ink[(y + 1) * w + x + 1] = p.label[y * p.w + x] != NONE;
        }
    }
    let deep = yarumi_document::effects::distance_to(
        &ink.iter().map(|v| if *v { 1.0 } else { 0.0 }).collect::<Vec<f32>>(),
        w,
        h,
        false,
    );
    thin(&mut ink, w, h);
    let near = [
        -(w as isize),
        1,
        w as isize,
        -1,
        1 - w as isize,
        1 + w as isize,
        w as isize - 1,
        -1 - w as isize,
    ];
    let next = |ink: &[bool], i: usize| -> Vec<usize> {
        let go = |d: isize| (i as isize + d) as usize;
        let mut v: Vec<usize> = near[..4].iter().map(|d| go(*d)).filter(|j| ink[*j]).collect();
        // A diagonal step only where no straight way leads there.
        for d in &near[4..] {
            let j = go(*d);
            if ink[j]
                && !v
                    .iter()
                    .any(|k| near[..4].iter().any(|e| (*k as isize + e) as usize == j))
            {
                v.push(j);
            }
        }
        v
    };
    let mut used: std::collections::HashSet<(usize, usize)> = Default::default();
    let mut paths: Vec<(Vec<usize>, bool)> = Vec::new();
    let all: Vec<usize> = (0..w * h).filter(|i| ink[*i]).collect();
    for ends in [true, false] {
        for &i in &all {
            let n = next(&ink, i);
            if ends && n.len() == 2 {
                continue;
            }
            for j in n {
                if used.contains(&(i, j)) {
                    continue;
                }
                let mut v = vec![i, j];
                used.insert((i, j));
                used.insert((j, i));
                loop {
                    let (a, b) = (v[v.len() - 2], v[v.len() - 1]);
                    let n = next(&ink, b);
                    if n.len() != 2 || b == i {
                        break;
                    }
                    let Some(c) = n.into_iter().find(|c| *c != a && !used.contains(&(b, *c))) else {
                        break;
                    };
                    used.insert((b, c));
                    used.insert((c, b));
                    v.push(c);
                }
                let ring = v.len() > 3 && v[0] == v[v.len() - 1];
                paths.push((v, ring));
            }
        }
    }
    for (v, ring) in paths {
        let width = v.iter().map(|i| deep[*i]).sum::<f32>() / v.len() as f32 * 2.0;
        // Whiskers no longer than the line is wide come from its uneven edge.
        let end = |i: usize| next(&ink, i).len() == 1;
        if !ring && (v.len() as f32) < (width * 0.8).max(s.least as f32 / 4.0) && (end(v[0]) != end(v[v.len() - 1])) {
            continue;
        }
        let mut line: Vec<P2> = v.iter().map(|i| [(i % w) as f64 - 0.5, (i / w) as f64 - 0.5]).collect();
        // The steps between pixels are not part of the drawing.
        for _ in 0..3 {
            let old = line.clone();
            for k in 1..old.len() - 1 {
                line[k] = [0, 1].map(|n| (old[k - 1][n] + old[k][n] * 2.0 + old[k + 1][n]) / 4.0);
            }
        }
        if ring {
            line.pop();
        }
        let Some(c) = trace_with(&line, s.tolerance.max(0.3), ring, s.corner) else {
            continue;
        };
        let mut o = Object::new(Kind::Shape(Figure::Path(vec![c])));
        o.looks.push(Look::stroke(
            Paint::Flat([0.0, 0.0, 0.0, 1.0]),
            Pen {
                width: (width as f64).max(0.5),
                cap: Cap::Round,
                join: Join::Round,
                ..Default::default()
            },
        ));
        art.add(o, None);
    }
}

/// The whole tracing as one path, for tests and previews.
pub fn whole(a: &Art) -> BezPath {
    let mut p = BezPath::new();
    for o in &a.objects {
        if let Kind::Shape(Figure::Path(c)) = &o.kind {
            p.extend(contours_path(c));
        }
    }
    p
}

#[cfg(test)]
mod tests {
    use super::*;
    use kurbo::Shape as _;

    /// A picture with soft edges, each pixel mixed from 8 × 8 samples.
    fn picture(w: u32, h: u32, f: impl Fn(f64, f64) -> Rgba) -> Raster {
        let mut r = Raster::new(w, h);
        for (i, p) in r.data.iter_mut().enumerate() {
            let mut c = [0.0f32; 4];
            for k in 0..64 {
                let q = f(
                    (i as u32 % w) as f64 + (k % 8) as f64 / 8.0 + 0.0625,
                    (i as u32 / w) as f64 + (k / 8) as f64 / 8.0 + 0.0625,
                );
                (0..4).for_each(|n| c[n] += q[n] / 64.0);
            }
            *p = c;
        }
        r
    }
    const BLACK: Rgba = [0.0, 0.0, 0.0, 1.0];
    const WHITE: Rgba = [1.0; 4];
    const RED: Rgba = [0.8, 0.1, 0.1, 1.0];
    const BLUE: Rgba = [0.1, 0.2, 0.7, 1.0];

    #[test]
    fn a_disc_becomes_a_round_path() {
        let r = picture(100, 100, |x, y| {
            if (x - 50.3).hypot(y - 49.6) < 30.0 {
                BLACK
            } else {
                WHITE
            }
        });
        let s = Settings {
            mode: Mode::BlackWhite,
            noise: 0.0,
            // Halfway between black and white as the pixels are mixed here.
            threshold: to_oklab([0.5; 3])[0],
            tolerance: 0.3,
            ..Default::default()
        };
        let (a, n) = trace(&r, &s);
        let p = whole(&a);
        assert_eq!((n.shapes, n.colors), (1, 1));
        assert!(n.points <= 12, "{} points", n.points);
        let want = std::f64::consts::PI * 900.0;
        assert!((p.area().abs() - want).abs() < want * 0.01, "{} {want}", p.area());
        let c = p.bounding_box().center();
        assert!((c.x - 50.3).abs() < 0.15 && (c.y - 49.6).abs() < 0.15, "{c:?}");
    }

    #[test]
    fn neighbours_share_their_border_and_corners_stay() {
        // Three colours that meet in one point, and a speck of dust.
        let r = picture(80, 60, |x, y| {
            if (60.0..62.0).contains(&x) && (10.0..12.0).contains(&y) {
                WHITE
            } else if x < 40.0 {
                RED
            } else if y < 30.0 {
                BLUE
            } else {
                BLACK
            }
        });
        let s = Settings {
            colors: 4,
            noise: 0.0,
            overlap: false,
            ..Default::default()
        };
        let (a, n) = trace(&r, &s);
        assert_eq!((n.shapes, n.colors, n.points), (3, 3, 13), "{:#?}", a.objects);
        let area = |o: &Object| match &o.kind {
            Kind::Shape(Figure::Path(c)) => contours_path(c).area().abs(),
            _ => 0.0,
        };
        let v: Vec<f64> = a.objects.iter().map(|o| area(o)).collect();
        assert!(
            (v[0] - 2400.0).abs() < 1.0 && (v[1] - 1200.0).abs() < 1.0 && (v[2] - 1200.0).abs() < 1.0,
            "{v:?}"
        );
        let Paint::Flat(c) = a.objects[0].looks[0].paint else {
            panic!()
        };
        assert!((0..3).all(|i| (c[i] - RED[i]).abs() < 0.01), "{c:?}");
        // Without the background only the other two are left.
        let (_, n) = trace(
            &r,
            &Settings {
                no_background: true,
                ..s
            },
        );
        assert_eq!(n.shapes, 2);
    }

    #[test]
    fn line_drawings_become_strokes() {
        let r = picture(120, 60, |x, y| {
            let bar = (y - 20.0).abs() < 3.0 && (10.0..110.0).contains(&x);
            if bar || ((x - 60.0).hypot(y - 20.0) - 0.0).abs() < 0.0 {
                BLACK
            } else {
                WHITE
            }
        });
        let s = Settings {
            mode: Mode::Lines,
            noise: 0.0,
            ..Default::default()
        };
        let (a, n) = trace(&r, &s);
        assert_eq!(n.shapes, 1);
        let pen = a.objects[0].looks[0].pen().unwrap();
        assert!((pen.width - 6.0).abs() < 1.1, "{}", pen.width);
        let b = whole(&a).bounding_box();
        assert!(
            b.width() > 90.0 && b.height() < 1.0 && (b.y0 - 20.0).abs() < 0.6,
            "{b:?}"
        );
    }

    #[test]
    fn soft_gradients_have_smooth_borders() {
        let r = picture(200, 120, |x, y| {
            let t = ((x + y * 0.3) / 236.0) as f32;
            [0.2 + 0.6 * t, 0.5 - 0.2 * t, 0.7 - 0.6 * t, 1.0]
        });
        let (_, n) = trace(&r, &Settings::default());
        assert_eq!((n.shapes, n.colors), (8, 8));
        assert!(n.points < 60, "{} points", n.points);
    }

    #[test]
    fn a_silhouette_is_one_shape() {
        let r = picture(60, 60, |x, y| {
            let d = (x - 30.0).hypot(y - 30.0);
            if d < 10.0 {
                WHITE
            } else if d < 20.0 {
                RED
            } else {
                WHITE
            }
        });
        let s = Settings {
            mode: Mode::Silhouette,
            noise: 0.0,
            ..Default::default()
        };
        let (a, n) = trace(&r, &s);
        assert_eq!(n.shapes, 1);
        // The white in the middle does not touch the border, so it belongs to it.
        let area = whole(&a).area().abs();
        assert!((area - std::f64::consts::PI * 400.0).abs() < 25.0, "{area}");
    }
}
