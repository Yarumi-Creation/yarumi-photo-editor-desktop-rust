use crate::{Paint, Stroke};
use kurbo::{BezPath, Shape as _};
use serde::{Deserialize, Serialize};

/// A point of a free path with its two handles, all in the shape's own coordinates.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct Node {
    pub at: [f64; 2],
    pub before: [f64; 2],
    pub after: [f64; 2],
}

impl Node {
    pub fn corner(x: f64, y: f64) -> Self {
        Self {
            at: [x, y],
            before: [x, y],
            after: [x, y],
        }
    }
}

/// Parametric figures start at the origin so they can be resized by their numbers.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub enum Figure {
    Rect {
        w: f64,
        h: f64,
        radius: f64,
    },
    Ellipse {
        w: f64,
        h: f64,
    },
    /// `inner` below 1 makes a star.
    Polygon {
        r: f64,
        sides: u32,
        inner: f64,
    },
    Line {
        x: f64,
        y: f64,
    },
    Path {
        nodes: Vec<Node>,
        closed: bool,
    },
    /// SVG path data (imported artwork).
    Data(String),
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ShapeSpec {
    pub figure: Figure,
    pub fill: Option<Paint>,
    pub stroke: Option<Stroke>,
    #[serde(default)]
    pub evenodd: bool,
}

impl ShapeSpec {
    pub fn path(&self) -> BezPath {
        match &self.figure {
            Figure::Rect { w, h, radius } => kurbo::Rect::new(0.0, 0.0, *w, *h)
                .to_rounded_rect(radius.min(w.min(*h) / 2.0).max(0.0))
                .to_path(0.05),
            Figure::Ellipse { w, h } => kurbo::Ellipse::new((w / 2.0, h / 2.0), (w / 2.0, h / 2.0), 0.0).to_path(0.02),
            Figure::Polygon { r, sides, inner } => {
                let star = *inner < 0.999;
                let n = (*sides).clamp(3, 200) * if star { 2 } else { 1 };
                let mut p = BezPath::new();
                for i in 0..n {
                    let a = i as f64 / n as f64 * std::f64::consts::TAU - std::f64::consts::FRAC_PI_2;
                    let k = if star && i % 2 == 1 {
                        r * inner.clamp(0.01, 1.0)
                    } else {
                        *r
                    };
                    let q = (r + k * a.cos(), r + k * a.sin());
                    if i == 0 { p.move_to(q) } else { p.line_to(q) }
                }
                p.close_path();
                p
            }
            Figure::Line { x, y } => {
                let mut p = BezPath::new();
                p.move_to((0.0, 0.0));
                p.line_to((*x, *y));
                p
            }
            Figure::Path { nodes, closed } => {
                let mut p = BezPath::new();
                let Some(first) = nodes.first() else { return p };
                p.move_to((first.at[0], first.at[1]));
                let mut join = |a: &Node, b: &Node| {
                    if a.after == a.at && b.before == b.at {
                        p.line_to((b.at[0], b.at[1]));
                    } else {
                        p.curve_to((a.after[0], a.after[1]), (b.before[0], b.before[1]), (b.at[0], b.at[1]));
                    }
                };
                nodes.windows(2).for_each(|w| join(&w[0], &w[1]));
                if *closed && nodes.len() > 1 {
                    join(&nodes[nodes.len() - 1], first);
                    p.close_path();
                }
                p
            }
            Figure::Data(d) => BezPath::from_svg(d).unwrap_or_default(),
        }
    }
}
