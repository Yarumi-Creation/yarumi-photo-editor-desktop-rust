//! Editable text and shape layers. Both become outlines (`kurbo` paths), which are filled by the document's own
//! antialiased polygon code, so they stay sharp under any transform.

pub mod align;
pub mod autotrace;
pub mod chart;
pub mod combine;
pub mod comic;
pub mod geometry;
pub mod ink;
pub use kurbo;
pub mod kit;
pub mod live;
pub mod make;
pub mod net;
pub mod nodes;
pub mod pathfinder;
pub mod scene;
pub mod shape;
pub mod stock;
pub mod svg;
pub mod text;

use kurbo::{Affine, BezPath, PathEl, Shape as _};
use serde::{Deserialize, Serialize};
pub use shape::{Figure, ShapeSpec};
pub use text::{Align, TextSpec};
use yarumi_document::layer::Source;
use yarumi_document::transform::Mat3;
use yarumi_document::{Depth, Plane, Rect, Rgba, TILE, TileMap, blend, select, tilemap};

pub const TEXT: &str = "text";
pub const SHAPE: &str = "shape";
/// A drawing with any number of objects, in `Source::art`.
pub const ART: &str = "art";

/// What a closed outline is filled with. Colours are straight RGBA in the document's own colour space.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub enum Paint {
    Solid(Rgba),
    /// Along the box of the shape at `angle` degrees.
    Gradient {
        start: Rgba,
        end: Rgba,
        angle: f32,
    },
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Stroke {
    pub width: f32,
    pub color: Rgba,
    /// Lengths of dashes and gaps; empty for a solid line.
    #[serde(default)]
    pub dash: Vec<f32>,
    #[serde(default)]
    pub round: bool,
}

pub fn outline(p: &BezPath, s: &Stroke) -> BezPath {
    let (cap, join) = if s.round {
        (kurbo::Cap::Round, kurbo::Join::Round)
    } else {
        (kurbo::Cap::Butt, kurbo::Join::Miter)
    };
    let mut style = kurbo::Stroke::new(s.width.max(0.01) as f64)
        .with_caps(cap)
        .with_join(join);
    if s.dash.iter().any(|d| *d > 0.0) && s.dash.iter().all(|d| *d >= 0.0) {
        style = style.with_dashes(0.0, s.dash.iter().map(|d| *d as f64));
    }
    kurbo::stroke(p, &style, &Default::default(), fineness(p.bounding_box(), 0.05))
}

/// How far lines may be off: `want`, but never less than a ten-millionth of the shape. Files can ask for sizes at which
/// anything finer would fill all memory, and in no view is that as much as a pixel.
pub(crate) fn fineness(all: kurbo::Rect, want: f64) -> f64 {
    want.max(all.width().hypot(all.height()) * 1e-7)
}

/// Straight-line outlines of a path after `m`, fine enough for antialiasing.
pub fn flatten(p: &BezPath, m: &Mat3) -> Vec<Vec<[f32; 2]>> {
    // Subdivide in the shape's own space by the largest scale of the transform; perspective is applied to points.
    let b = p.bounding_box();
    let at = |x: f64, y: f64| m.apply(x, y);
    let c = b.center();
    let (o, dx, dy) = (at(c.x, c.y), at(c.x + 1.0, c.y), at(c.x, c.y + 1.0));
    let scale = (dx.0 - o.0)
        .hypot(dx.1 - o.1)
        .max((dy.0 - o.0).hypot(dy.1 - o.1))
        .clamp(1e-3, 1e4);
    let mut out: Vec<Vec<[f32; 2]>> = Vec::new();
    kurbo::flatten(p, fineness(b, 0.08 / scale), |e| match e {
        PathEl::MoveTo(q) => {
            let q = at(q.x, q.y);
            out.push(vec![[q.0 as f32, q.1 as f32]]);
        }
        PathEl::LineTo(q) => {
            let q = at(q.x, q.y);
            if let Some(l) = out.last_mut() {
                l.push([q.0 as f32, q.1 as f32]);
            }
        }
        PathEl::ClosePath => {
            if let Some(l) = out.last_mut() {
                l.push(l[0]);
            }
        }
        _ => {}
    });
    out.retain(|l| l.len() > 1);
    out
}

struct Part {
    cover: Plane,
    paint: Paint,
    area: Rect,
}

fn part(p: &BezPath, m: &Mat3, paint: Paint, clip: Rect, nonzero: bool) -> Option<Part> {
    let lines = flatten(p, m);
    let mut area: Option<[f32; 4]> = None;
    for q in lines.iter().flatten() {
        let a = area.get_or_insert([q[0], q[1], q[0], q[1]]);
        *a = [a[0].min(q[0]), a[1].min(q[1]), a[2].max(q[0]), a[3].max(q[1])];
    }
    let a = area.filter(|a| a.iter().all(|v| v.is_finite()))?;
    let area = Rect::new(
        a[0].floor() as i32,
        a[1].floor() as i32,
        a[2].ceil() as i32,
        a[3].ceil() as i32,
    );
    let inside = area.intersect(&clip);
    if inside.is_empty() {
        return None;
    }
    Some(Part {
        cover: select::polygon(&lines, inside, nonzero),
        paint,
        area,
    })
}

fn draw(parts: &[Part], depth: Depth) -> TileMap {
    use yarumi_document::tile::{Pixels, Tile};
    let mut coords: Vec<_> = parts.iter().flat_map(|p| p.cover.tiles.keys().copied()).collect();
    coords.sort_unstable();
    coords.dedup();
    let t = TILE as i32;
    let mut out = TileMap::default();
    out.set(
        coords
            .into_iter()
            .map(|c| {
                let mut px = vec![[0.0f32; 4]; TILE * TILE];
                for p in parts {
                    let cover = p.cover.tile_f32(c);
                    let color = |i: usize| match &p.paint {
                        Paint::Solid(c) => *c,
                        Paint::Gradient { start, end, angle } => {
                            let (s, co) = angle.to_radians().sin_cos();
                            let (hw, hh) = (p.area.width() as f32 / 2.0, p.area.height() as f32 / 2.0);
                            let x = (c.0 * t + (i % TILE) as i32) as f32 + 0.5 - p.area.x0 as f32 - hw;
                            let y = (c.1 * t + (i / TILE) as i32) as f32 + 0.5 - p.area.y0 as f32 - hh;
                            let reach = (hw * co.abs() + hh * s.abs()).max(1.0);
                            let k = ((x * co + y * s) / reach * 0.5 + 0.5).clamp(0.0, 1.0);
                            std::array::from_fn(|n| start[n] + (end[n] - start[n]) * k)
                        }
                    };
                    for (i, a) in cover.iter().enumerate().filter(|(_, a)| **a > 0.0) {
                        let s = color(i);
                        px[i] = blend::over(
                            px[i],
                            [s[0], s[1], s[2]],
                            s[3] * a,
                            blend::BlendMode::Normal,
                            false,
                            true,
                        );
                    }
                }
                px.iter_mut()
                    .for_each(|p| *p = yarumi_document::composite::unpremultiply(*p));
                (c, Tile::new(Pixels::from_f32(depth, &px)))
            })
            .collect(),
    );
    out
}

/// What a text or shape layer says about itself.
pub enum Outlined {
    Shape(ShapeSpec),
    Text(TextSpec),
}
impl Outlined {
    pub fn of(s: &Source) -> Option<Self> {
        match s.kind.as_str() {
            SHAPE => serde_json::from_value(s.spec.clone()).ok().map(Self::Shape),
            TEXT => serde_json::from_value(s.spec.clone()).ok().map(Self::Text),
            _ => None,
        }
    }
}

/// Draw a text or shape layer. `clip` limits the work to the canvas and some room around it.
pub fn render(source: &Source, clip: Rect, depth: Depth) -> Result<TileMap, String> {
    if let Some(r) = comic::render(source, clip, depth) {
        return r;
    }
    if source.kind == tilemap::KIND {
        let m: tilemap::Tilemap = serde_json::from_value(source.spec.clone()).map_err(|e| e.to_string())?;
        return Ok(m.render(depth));
    }
    let parts: Vec<Part> = match source.kind.as_str() {
        TEXT => {
            let spec: TextSpec = serde_json::from_value(source.spec.clone()).map_err(|e| e.to_string())?;
            let p = text::outlines(&spec).path;
            let mut v = Vec::new();
            v.extend(part(&p, &source.xform, spec.fill.clone(), clip, true));
            if let Some(s) = &spec.stroke {
                v.extend(part(&outline(&p, s), &source.xform, Paint::Solid(s.color), clip, true));
            }
            v
        }
        SHAPE => {
            let spec: ShapeSpec = serde_json::from_value(source.spec.clone()).map_err(|e| e.to_string())?;
            let p = spec.path();
            let mut v = Vec::new();
            if let Some(f) = &spec.fill {
                v.extend(part(&p, &source.xform, f.clone(), clip, !spec.evenodd));
            }
            if let Some(s) = &spec.stroke {
                v.extend(part(&outline(&p, s), &source.xform, Paint::Solid(s.color), clip, true));
            }
            v
        }
        k => return Err(format!("No renderer for \"{k}\" layers")),
    };
    Ok(draw(&parts, depth))
}

/// The path after a transform; perspective turns curves into short lines.
pub fn moved(p: &BezPath, m: &Mat3) -> BezPath {
    let a = m.0;
    if a[6] == 0.0 && a[7] == 0.0 && a[8] != 0.0 {
        return Affine::new([a[0], a[3], a[1], a[4], a[2], a[5]].map(|v| v / a[8])) * p.clone();
    }
    let mut out = BezPath::new();
    for l in flatten(p, m) {
        out.move_to((l[0][0] as f64, l[0][1] as f64));
        l[1..].iter().for_each(|q| out.line_to((q[0] as f64, q[1] as f64)));
        out.close_path();
    }
    out
}

/// Change every colour of a text or shape layer, for converting documents.
pub fn recolor(source: &mut Source, f: impl Fn([f32; 3]) -> [f32; 3]) {
    let one = |c: &mut Rgba| {
        let n = f([c[0], c[1], c[2]]);
        c[..3].copy_from_slice(&n);
    };
    let paint = |p: &mut Paint| match p {
        Paint::Solid(c) => one(c),
        Paint::Gradient { start, end, .. } => {
            one(start);
            one(end);
        }
    };
    if source.kind == TEXT
        && let Ok(mut s) = serde_json::from_value::<TextSpec>(source.spec.clone())
    {
        paint(&mut s.fill);
        s.stroke.iter_mut().for_each(|s| one(&mut s.color));
        source.spec = serde_json::to_value(s).unwrap_or_default();
    } else if source.kind == SHAPE
        && let Ok(mut s) = serde_json::from_value::<ShapeSpec>(source.spec.clone())
    {
        s.fill.iter_mut().for_each(paint);
        s.stroke.iter_mut().for_each(|s| one(&mut s.color));
        source.spec = serde_json::to_value(s).unwrap_or_default();
    } else {
        comic::recolor(source, &one);
    }
    if let Some(a) = &mut source.art {
        let a = std::sync::Arc::make_mut(a);
        a.objects
            .iter_mut()
            .for_each(|o| std::sync::Arc::make_mut(o).recolor(&f));
        source.drawn = Default::default();
    }
}

/// The outline of a text or shape layer in canvas coordinates (selections, vector masks, SVG).
pub fn path_of(source: &Source) -> Option<BezPath> {
    let p = match source.kind.as_str() {
        TEXT => text::outlines(&serde_json::from_value(source.spec.clone()).ok()?).path,
        SHAPE => serde_json::from_value::<ShapeSpec>(source.spec.clone()).ok()?.path(),
        _ => return None,
    };
    Some(moved(&p, &source.xform))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn source(kind: &str, spec: impl Serialize) -> Source {
        Source {
            kind: kind.into(),
            spec: serde_json::to_value(spec).unwrap(),
            xform: Mat3::translate(20.0, 30.0),
            stale: false,
            art: None,
            drawn: Default::default(),
        }
    }

    #[test]
    fn shapes_have_the_right_area() {
        let clip = Rect::new(0, 0, 400, 400);
        let area = |f: Figure, stroke: Option<Stroke>| {
            let fill = stroke.is_none().then_some(Paint::Solid([1.0, 0.0, 0.0, 1.0]));
            let s = ShapeSpec {
                figure: f,
                fill,
                stroke,
                evenodd: false,
            };
            let t = render(&source(SHAPE, s), clip, Depth::U16).unwrap();
            t.to_raster(clip).data.iter().map(|p| p[3] as f64).sum::<f64>()
        };
        let near = |a: f64, b: f64| assert!((a - b).abs() < b * 0.01, "{a} vs {b}");
        near(
            area(
                Figure::Rect {
                    w: 100.0,
                    h: 50.5,
                    radius: 0.0,
                },
                None,
            ),
            5050.0,
        );
        near(
            area(Figure::Ellipse { w: 100.0, h: 60.0 }, None),
            std::f64::consts::PI * 50.0 * 30.0,
        );
        near(
            area(
                Figure::Polygon {
                    r: 50.0,
                    sides: 4,
                    inner: 1.0,
                },
                None,
            ),
            5000.0,
        );
        let line = Stroke {
            width: 4.0,
            color: [1.0; 4],
            dash: vec![],
            round: false,
        };
        near(area(Figure::Line { x: 100.0, y: 0.0 }, Some(line.clone())), 400.0);
        near(
            area(
                Figure::Rect {
                    w: 100.0,
                    h: 50.0,
                    radius: 0.0,
                },
                Some(line),
            ),
            1200.0,
        );
    }

    #[test]
    fn text_is_shaped_wrapped_and_scaled() {
        let clip = Rect::new(0, 0, 900, 900);
        let spec = TextSpec {
            text: "Yarumi".into(),
            size: 60.0,
            ..Default::default()
        };
        let b = |s: &TextSpec| render(&source(TEXT, s), clip, Depth::U8).unwrap().bounds();
        let one = b(&spec);
        if one.is_empty() {
            eprintln!("SKIPPED: this machine has no fonts");
            return;
        }
        let big = b(&TextSpec {
            size: 120.0,
            ..spec.clone()
        });
        assert!((big.width() as f32 / one.width() as f32 - 2.0).abs() < 0.05);
        let spaced = b(&TextSpec {
            tracking: 200.0,
            ..spec.clone()
        });
        assert!(spaced.width() > one.width() + 40);
        let wrapped = b(&TextSpec {
            text: "Yarumi Yarumi".into(),
            width: Some(250.0),
            ..spec.clone()
        });
        assert!(
            wrapped.height() > one.height() + 40 && wrapped.width() < one.width() + 30,
            "{wrapped:?} {one:?}"
        );
        // Right-to-left and combining text must not vanish.
        assert!(
            !b(&TextSpec {
                text: "שלום é 日本".into(),
                ..spec
            })
            .is_empty()
        );
    }

    #[test]
    fn text_follows_a_path() {
        let mut spec = TextSpec {
            text: "around and around".into(),
            size: 30.0,
            ..Default::default()
        };
        if text::outlines(&spec).path.is_empty() {
            return;
        }
        spec.along = Some("M 0 200 A 200 200 0 0 1 400 200".into());
        let b = text::outlines(&spec).path.bounding_box();
        assert!(b.y0 < 150.0 && b.height() > 60.0, "{b:?}");
    }
}
