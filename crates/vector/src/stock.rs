//! Patterns and brushes: making them from objects, and a few to start with.

use crate::geometry;
use kurbo::{Affine, Vec2};
use std::sync::Arc;
use yarumi_document::Rgba;
use yarumi_document::art::{Brush, Contour, Figure, Kind, Laid, Look, Object, Paint, STILL, Tile};

/// Copies without numbers, moved by `d`.
fn moved(list: &[Object], d: Vec2) -> Vec<Arc<Object>> {
    list.iter()
        .map(|o| {
            let mut o = o.clone();
            o.xform = (Affine::translate(d) * geometry::affine(&o.xform)).as_coeffs();
            Arc::new(o)
        })
        .collect()
}

/// Objects as a pattern. A plain rectangle without fill and stroke below the others says what repeats, so that parts may
/// reach over the edge; otherwise it is the box around all.
pub fn pattern_of(list: &[Object]) -> Option<Tile> {
    let empty = |o: &Object| matches!(o.kind, Kind::Shape(Figure::Rect { .. })) && !o.looks.iter().any(|l| l.on);
    let (frame, rest) = match list {
        [f, rest @ ..] if empty(f) && !rest.is_empty() => (geometry::bounds(f, Affine::IDENTITY)?, rest),
        _ => (
            list.iter()
                .filter_map(|o| geometry::bounds(o, Affine::IDENTITY))
                .reduce(|a, b| a.union(b))?,
            list,
        ),
    };
    (frame.width() > 1e-6 && frame.height() > 1e-6 && !rest.is_empty()).then(|| Tile {
        w: frame.width(),
        h: frame.height(),
        gap: [0.0; 2],
        shift: 0.0,
        parts: moved(rest, -frame.origin().to_vec2()),
        xform: STILL,
    })
}
/// Objects drawn from left to right as a brush.
pub fn brush_of(list: &[Object], laid: Laid) -> Option<Brush> {
    let r = list
        .iter()
        .filter_map(|o| geometry::bounds(o, Affine::IDENTITY))
        .reduce(|a, b| a.union(b))?;
    let b = Brush {
        laid,
        parts: moved(list, -r.origin().to_vec2()),
        ..Default::default()
    };
    // Only outlines can be bent along a line.
    let pen = yarumi_document::art::Pen::default();
    let line = kurbo::Shape::to_path(&kurbo::Line::new((0.0, 0.0), (10.0, 0.0)), 0.1);
    (!crate::ink::laid(&line, &pen, 1.0, &b).is_empty()).then_some(b)
}

fn shape(f: Figure, x: f64, y: f64, c: Rgba) -> Object {
    let mut o = Object::new(Kind::Shape(f));
    o.xform = [1.0, 0.0, 0.0, 1.0, x, y];
    o.looks.push(Look::fill(Paint::Flat(c)));
    o
}
fn rect(x: f64, y: f64, w: f64, h: f64, c: Rgba) -> Object {
    let corners = Default::default();
    shape(Figure::Rect { w, h, corners }, x, y, c)
}
fn drawn(d: &str, c: Rgba) -> Object {
    let p = kurbo::BezPath::from_svg(d).unwrap_or_default();
    let list: Vec<Contour> = geometry::contours(&p);
    shape(Figure::Path(list), 0.0, 0.0, c)
}

pub const PATTERNS: [&str; 7] = [
    "Stripes",
    "Dots",
    "Checks",
    "Crosshatch",
    "Bricks",
    "Waves",
    "Triangles",
];
/// One of the patterns in one colour, repeating about every `size`.
pub fn pattern(i: usize, size: f64, c: Rgba) -> Tile {
    let s = size.max(1e-3);
    let mut t = Tile {
        w: s,
        h: s,
        gap: [0.0; 2],
        shift: 0.0,
        parts: Vec::new(),
        xform: STILL,
    };
    let circle = |x: f64, y: f64, d: f64| shape(Figure::Ellipse { w: d, h: d }, x, y, c);
    let line = |d: &str| {
        let mut o = drawn(d, c);
        o.looks = vec![Look::stroke(
            Paint::Flat(c),
            yarumi_document::art::Pen {
                width: 0.12,
                ..Default::default()
            },
        )];
        o.xform = [s, 0.0, 0.0, s, 0.0, 0.0];
        o
    };
    let parts = match i {
        0 => vec![rect(0.0, 0.0, s, s / 2.0, c)],
        1 => {
            t.shift = 0.5;
            vec![circle(s * 0.25, s * 0.25, s * 0.5)]
        }
        2 => vec![
            rect(0.0, 0.0, s / 2.0, s / 2.0, c),
            rect(s / 2.0, s / 2.0, s / 2.0, s / 2.0, c),
        ],
        3 => vec![line(
            "M0 0L1 1M-0.5 0.5L0.5 1.5M0.5 -0.5L1.5 0.5M1 0L0 1M0.5 -0.5L-0.5 0.5M1.5 0.5L0.5 1.5",
        )],
        4 => {
            (t.h, t.shift) = (s / 2.0, 0.5);
            vec![rect(s * 0.03, s * 0.03, s * 0.94, s * 0.44, c)]
        }
        5 => {
            t.h = s / 2.0;
            vec![line(
                "M-0.25 0.375C-0.125 0.5 -0.125 0.5 0 0.25C0.125 0 0.375 0 0.5 0.25C0.625 0.5 0.875 0.5 1 0.25C1.125 0 1.125 0 1.25 0.125",
            )]
        }
        _ => {
            (t.h, t.shift) = (s * 0.866, 0.5);
            let d = format!("M{} {}L{} {}L{} {}Z", s * 0.5, 0.0, s, s * 0.866, 0.0, s * 0.866);
            vec![drawn(&d, c)]
        }
    };
    t.parts = parts.into_iter().map(Arc::new).collect();
    t
}

/// Brushes to start with, drawn for this program.
pub fn brushes() -> Vec<(&'static str, Brush)> {
    let c = [0.0, 0.0, 0.0, 1.0];
    let make = |laid, list: &[&str]| Brush {
        laid,
        parts: list.iter().map(|d| Arc::new(drawn(d, c))).collect(),
        tint: true,
        ..Default::default()
    };
    vec![
        (
            "Taper",
            make(Laid::Stretched, &["M0 5C20 0 55 0 100 5C55 10 20 10 0 5Z"]),
        ),
        (
            "Dry ink",
            make(
                Laid::Stretched,
                &[
                    "M0 4C12 0 40 1 70 1.5L96 3L84 3.6L100 4.2L72 4.6L88 5.4L52 5.2L78 6.6L44 6.4L60 8L30 7.8C16 8 4 8 0 4Z",
                    "M8 9C26 8.6 44 8.8 58 9.4C40 10 22 10 8 9Z",
                ],
            ),
        ),
        (
            "Chain",
            Brush {
                gap: 0.15,
                ..make(
                    Laid::Repeated,
                    &[
                        "M4 0L16 0C18.2 0 20 1.8 20 4C20 6.2 18.2 8 16 8L4 8C1.8 8 0 6.2 0 4C0 1.8 1.8 0 4 0ZM4 2.4C3.1 2.4 2.4 3.1 2.4 4C2.4 4.9 3.1 5.6 4 5.6L16 5.6C16.9 5.6 17.6 4.9 17.6 4C17.6 3.1 16.9 2.4 16 2.4Z",
                    ],
                )
            },
        ),
        (
            "Leaves",
            Brush {
                gap: 0.1,
                stray: 0.6,
                vary: 0.5,
                turn: 0.35,
                seed: 1,
                ..make(Laid::Strewn, &["M0 5C4 0 13 0 20 5C13 10 4 10 0 5Z"])
            },
        ),
        (
            "Spatter",
            Brush {
                gap: 0.2,
                stray: 1.0,
                vary: 0.9,
                turn: 1.0,
                seed: 3,
                ..make(
                    Laid::Strewn,
                    &["M5 0C8 0 10 2 10 5C10 8 8 10 5 10C2 10 0 8 0 5C0 2 2 0 5 0Z"],
                )
            },
        ),
    ]
}

#[cfg(test)]
mod tests {
    use super::*;
    use yarumi_document::art::Pen;

    #[test]
    fn everything_in_stock_draws() {
        let c = [0.2, 0.4, 0.6, 1.0];
        for (i, name) in PATTERNS.iter().enumerate() {
            let look = Look::fill(Paint::Tile(Arc::new(pattern(i, 24.0, c))));
            assert!(look.is_sound(), "{name}");
            let mut o = rect(0.0, 0.0, 240.0, 240.0, c);
            o.looks = vec![look];
            let mut a = yarumi_document::art::Art::default();
            a.add(o, None);
            let l = crate::svg::layer("", a.clone(), yarumi_document::transform::Mat3::IDENTITY);
            let yarumi_document::LayerKind::Derived { source, .. } = &l.kind else {
                panic!()
            };
            let clip = yarumi_document::Rect::new(0, 0, 240, 240);
            let depth = yarumi_document::Depth::F32;
            let t = crate::scene::render(source, &a, &Default::default(), clip, depth, &|_| {}).0;
            let on: f32 = t.to_raster(clip).data.iter().map(|p| p[3]).sum::<f32>() / 57600.0;
            assert!((0.1..0.9).contains(&on), "{name} covers {on}");
        }
        let line = kurbo::Shape::to_path(&kurbo::Line::new((0.0, 0.0), (300.0, 40.0)), 0.1);
        for (name, b) in brushes() {
            let pen = Pen {
                brush: Some(Arc::new(b.clone())),
                ..Default::default()
            };
            assert!(Look::stroke(Paint::Flat(c), pen.clone()).is_sound());
            assert!(!crate::ink::laid(&line, &pen, 12.0, &b).is_empty(), "{name}");
        }
    }

    #[test]
    fn an_empty_rectangle_is_the_frame_of_a_pattern() {
        let c = [0.0, 0.0, 0.0, 1.0];
        let mut f = rect(10.0, 10.0, 50.0, 40.0, c);
        f.looks.clear();
        let dot = rect(50.0, 20.0, 20.0, 10.0, c);
        let t = pattern_of(&[f.clone(), dot.clone()]).unwrap();
        assert_eq!((t.w, t.h, t.parts.len(), t.parts[0].xform[4]), (50.0, 40.0, 1, 40.0));
        let t = pattern_of(std::slice::from_ref(&dot)).unwrap();
        assert_eq!((t.w, t.h, t.parts[0].xform[4]), (20.0, 10.0, 0.0));
        assert!(pattern_of(&[]).is_none());
        assert!(brush_of(&[f], Laid::Repeated).is_none());
        assert!(brush_of(&[dot], Laid::Repeated).is_some());
    }
}
