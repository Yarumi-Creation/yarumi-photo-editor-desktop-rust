//! Lining up boxes: aligning, spacing out, and what a dragged box snaps to.

use kurbo::{Rect, Vec2};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Edge {
    Left,
    Middle,
    Right,
    Top,
    Center,
    Bottom,
}

/// How far each box moves so that they line up with `to`.
pub fn align(boxes: &[Rect], edge: Edge, to: Rect) -> Vec<Vec2> {
    let at = |r: &Rect| match edge {
        Edge::Left => r.x0,
        Edge::Middle => r.center().x,
        Edge::Right => r.x1,
        Edge::Top => r.y0,
        Edge::Center => r.center().y,
        Edge::Bottom => r.y1,
    };
    let across = matches!(edge, Edge::Left | Edge::Middle | Edge::Right);
    let one = |r: &Rect| {
        let d = at(&to) - at(r);
        if across { Vec2::new(d, 0.0) } else { Vec2::new(0.0, d) }
    };
    boxes.iter().map(one).collect()
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Spread {
    /// Left or upper edges at equal distances.
    Starts,
    Centers,
    /// Right or lower edges at equal distances.
    Ends,
    /// The same space between neighbours.
    Gaps,
    /// This much space between neighbours, the first one staying.
    Fixed(f64),
}

fn span(r: &Rect, vertical: bool) -> (f64, f64) {
    if vertical { (r.y0, r.y1) } else { (r.x0, r.x1) }
}

/// How far each box moves so that they are evenly spaced. The outermost ones stay where they are.
pub fn distribute(boxes: &[Rect], vertical: bool, how: Spread) -> Vec<Vec2> {
    let v: Vec<(f64, f64)> = boxes.iter().map(|r| span(r, vertical)).collect();
    let key = |i: usize| match how {
        Spread::Ends => v[i].1,
        Spread::Centers | Spread::Gaps => (v[i].0 + v[i].1) / 2.0,
        _ => v[i].0,
    };
    let mut order: Vec<usize> = (0..v.len()).collect();
    order.sort_by(|a, b| key(*a).total_cmp(&key(*b)));
    let mut out = vec![Vec2::ZERO; v.len()];
    let (Some(&first), Some(&last)) = (order.first(), order.last()) else {
        return out;
    };
    let steps = (v.len() - 1).max(1) as f64;
    let size: f64 = v.iter().map(|s| s.1 - s.0).sum();
    let gap = match how {
        Spread::Fixed(g) => g,
        _ => (v[last].1 - v[first].0 - size) / steps,
    };
    let mut at = v[first].0;
    for (n, &i) in order.iter().enumerate() {
        let d = match how {
            Spread::Gaps | Spread::Fixed(_) => at - v[i].0,
            _ => key(first) + (key(last) - key(first)) * n as f64 / steps - key(i),
        };
        at += v[i].1 - v[i].0 + gap;
        out[i] = if vertical { Vec2::new(0.0, d) } else { Vec2::new(d, 0.0) };
    }
    out
}

/// What a line to snap to belongs to. Of equally near ones the first kind wins.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Of {
    Guide,
    Board,
    Object,
    Spacing,
    Grid,
}

/// A place on one axis, and from where to where on the other axis it reaches.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Mark {
    pub at: f64,
    pub from: f64,
    pub to: f64,
    pub of: Of,
}

#[derive(Debug, Clone, Default)]
pub struct Targets {
    /// Upright and level lines.
    pub lines: [Vec<Mark>; 2],
    /// Objects, for equal spacing.
    pub boxes: Vec<Rect>,
    /// Distance of grid lines, which start at zero.
    pub grid: Option<f64>,
}

impl Targets {
    /// Edges and middle of a box.
    pub fn add(&mut self, r: Rect, of: Of) {
        let c = r.center();
        for at in [r.x0, c.x, r.x1] {
            self.lines[0].push(Mark {
                at,
                from: r.y0,
                to: r.y1,
                of,
            });
        }
        for at in [r.y0, c.y, r.y1] {
            self.lines[1].push(Mark {
                at,
                from: r.x0,
                to: r.x1,
                of,
            });
        }
        if of == Of::Object {
            self.boxes.push(r);
        }
    }
    pub fn point(&mut self, p: [f64; 2]) {
        for k in 0..2 {
            let (at, o) = (p[k], p[1 - k]);
            self.lines[k].push(Mark {
                at,
                from: o,
                to: o,
                of: Of::Object,
            });
        }
    }
}

/// A line to show: whether it is level, and where.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Hint {
    pub level: bool,
    pub mark: Mark,
}

/// How far a box must still move to lie on something within `reach`, and what that is. The nearest wins on each axis.
/// `edges` says whether the left, middle and right of the box count, and the same from top to bottom.
pub fn snap(t: &Targets, r: Rect, edges: [[bool; 3]; 2], reach: f64) -> (Vec2, Vec<Hint>) {
    let mut out = [0.0; 2];
    let mut found: [Option<Mark>; 2] = [None, None];
    for k in 0..2 {
        let (a, b) = span(&r, k == 1);
        let mine = [a, (a + b) / 2.0, b];
        let mut best: Option<(f64, Mark)> = None;
        let mut offer = |d: f64, m: Mark| {
            // Differences too small to see do not decide between kinds.
            let better = |(e, n): &(f64, Mark)| {
                let (x, y) = (d.abs(), e.abs());
                x < y - reach * 1e-3 || x < y + reach * 1e-3 && m.of < n.of
            };
            if d.abs() <= reach && best.as_ref().is_none_or(better) {
                best = Some((d, m));
            }
        };
        for (at, _) in mine.iter().zip(edges[k]).filter(|e| e.1) {
            for m in &t.lines[k] {
                offer(m.at - at, *m);
            }
            if let Some(g) = t.grid.filter(|g| *g > 0.0) {
                let to = (at / g).round() * g;
                offer(
                    to - at,
                    Mark {
                        at: to,
                        from: 0.0,
                        to: 0.0,
                        of: Of::Grid,
                    },
                );
            }
        }
        // Only a whole box can have neighbours at equal distances.
        if edges[k] == [true; 3] {
            for at in even(&t.boxes, &r, k == 1) {
                offer(
                    at - a,
                    Mark {
                        at,
                        from: 0.0,
                        to: 0.0,
                        of: Of::Spacing,
                    },
                );
            }
        }
        if let Some((d, m)) = best {
            (out[k], found[k]) = (d, Some(m));
        }
    }
    let r = r + Vec2::new(out[0], out[1]);
    let hints = (0..2)
        .filter_map(|k| {
            let mut mark = found[k]?;
            let (a, b) = span(&r, k == 0);
            match mark.of {
                Of::Grid => return None,
                Of::Spacing => (mark.at, mark.from, mark.to) = (span(&r, k == 1).0, a, b),
                _ => (mark.from, mark.to) = (mark.from.min(a), mark.to.max(b)),
            }
            Some(Hint { level: k == 1, mark })
        })
        .collect();
    (Vec2::new(out[0], out[1]), hints)
}

/// Where a box could start so that its space to a neighbour equals another space in the same row or column.
fn even(boxes: &[Rect], r: &Rect, vertical: bool) -> Vec<f64> {
    let (ra, rb) = span(r, !vertical);
    let size = span(r, vertical).1 - span(r, vertical).0;
    let mut row: Vec<(f64, f64)> = boxes
        .iter()
        .filter(|b| span(b, !vertical).0 < rb && span(b, !vertical).1 > ra)
        .map(|b| span(b, vertical))
        .collect();
    row.sort_by(|a, b| a.0.total_cmp(&b.0));
    let mut out = Vec::new();
    for w in row.windows(2) {
        let gap = w[1].0 - w[0].1;
        if gap <= 0.0 {
            continue;
        }
        out.push(w[1].1 + gap);
        out.push(w[0].0 - gap - size);
        if gap >= size {
            out.push(w[0].1 + (gap - size) / 2.0);
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn b(x: f64, y: f64, w: f64) -> Rect {
        Rect::new(x, y, x + w, y + 10.0)
    }

    #[test]
    fn boxes_line_up_and_spread() {
        let v = [b(0.0, 0.0, 10.0), b(70.0, 5.0, 30.0), b(20.0, 9.0, 20.0)];
        let to = v.iter().copied().reduce(|a, b| a.union(b)).unwrap();
        let x = |d: Vec<Vec2>| v.iter().zip(d).map(|(r, d)| r.x0 + d.x).collect::<Vec<_>>();
        assert_eq!(x(align(&v, Edge::Right, to)), [90.0, 70.0, 80.0]);
        assert_eq!(x(align(&v, Edge::Middle, to)), [45.0, 35.0, 40.0]);
        assert!(
            align(&v, Edge::Bottom, to)
                .iter()
                .zip(&v)
                .all(|(d, r)| r.y1 + d.y == 19.0 && d.x == 0.0)
        );
        assert_eq!(x(distribute(&v, false, Spread::Gaps)), [0.0, 70.0, 30.0]);
        assert_eq!(x(distribute(&v, false, Spread::Fixed(5.0))), [0.0, 40.0, 15.0]);
        assert_eq!(x(distribute(&v, false, Spread::Starts)), [0.0, 70.0, 35.0]);
        assert_eq!(x(distribute(&v, false, Spread::Centers)), [0.0, 70.0, 35.0]);
        assert!(distribute(&[], true, Spread::Gaps).is_empty());
    }
    #[test]
    fn a_box_snaps_to_the_nearest() {
        let all = [[true; 3]; 2];
        let mut t = Targets::default();
        t.add(b(0.0, 0.0, 10.0), Of::Object);
        t.add(b(30.0, 0.0, 10.0), Of::Object);
        // Its left edge to the right edge of the first.
        let (d, h) = snap(&t, b(11.5, 100.0, 7.0), all, 2.0);
        assert_eq!((d, h.len()), (Vec2::new(-1.5, 0.0), 1));
        assert_eq!((h[0].mark.from, h[0].mark.to), (0.0, 110.0));
        // Too far away.
        assert_eq!(snap(&t, b(14.0, 100.0, 7.0), all, 2.0).0, Vec2::ZERO);
        // Halfway between both, and as far on as they are apart.
        let (d, h) = snap(&t, b(17.0, 0.5, 8.0), all, 2.0);
        assert_eq!((d, h[0].mark.of), (Vec2::new(-1.0, -0.5), Of::Spacing));
        assert_eq!(snap(&t, b(61.0, 0.0, 8.0), all, 2.0).0.x, -1.0);
        // A guide wins over an object at the same place, and the grid loses against both.
        t.lines[0].push(Mark {
            at: 10.0,
            from: 0.0,
            to: 0.0,
            of: Of::Guide,
        });
        t.grid = Some(10.0);
        let (_, h) = snap(&t, b(11.5, 100.0, 7.0), all, 2.0);
        assert_eq!(h[0].mark.of, Of::Guide);
        // Only the edge that is dragged counts.
        t.grid = None;
        let (d, _) = snap(&t, b(9.0, 100.0, 20.5), [[false, false, true], [false; 3]], 2.0);
        assert_eq!(d, Vec2::new(0.5, 0.0));
    }
}
