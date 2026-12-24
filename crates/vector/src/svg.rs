//! Reading and writing SVG.

use crate::{Figure, Paint, SHAPE, ShapeSpec, Stroke, TEXT, TextSpec, path_of};
use resvg::{tiny_skia, usvg};
use std::fmt::Write;
use std::sync::{Arc, LazyLock};
use yarumi_document::layer::Source;
use yarumi_document::transform::Mat3;
use yarumi_document::{Document, Layer, LayerKind, Raster, TileMap};

/// External files named inside an SVG are never opened.
fn options() -> usvg::Options<'static> {
    static DB: LazyLock<Arc<usvg::fontdb::Database>> = LazyLock::new(|| {
        let mut db = usvg::fontdb::Database::new();
        db.load_system_fonts();
        Arc::new(db)
    });
    usvg::Options {
        fontdb: DB.clone(),
        image_href_resolver: usvg::ImageHrefResolver {
            resolve_data: usvg::ImageHrefResolver::default_data_resolver(),
            resolve_string: Box::new(|_, _| None),
        },
        ..Default::default()
    }
}

fn parse(data: &[u8]) -> Result<usvg::Tree, String> {
    usvg::Tree::from_data(data, &options()).map_err(|e| e.to_string())
}

/// Draw at the file's own size, or `long_edge` pixels. Returns sRGB pixels with straight alpha.
pub fn rasterize(data: &[u8], long_edge: Option<u32>) -> Result<(Raster, (f32, f32)), String> {
    let t = parse(data)?;
    let (w, h) = (t.size().width(), t.size().height());
    let k = long_edge.map_or(1.0, |e| e as f32 / w.max(h));
    let (pw, ph) = ((w * k).round().max(1.0), (h * k).round().max(1.0));
    if pw * ph > 400e6 {
        return Err("The drawing is too large".into());
    }
    let mut m = tiny_skia::Pixmap::new(pw as u32, ph as u32).ok_or("The drawing has no size")?;
    resvg::render(&t, tiny_skia::Transform::from_scale(pw / w, ph / h), &mut m.as_mut());
    let mut r = Raster::new(pw as u32, ph as u32);
    for (o, p) in r.data.iter_mut().zip(m.pixels()) {
        let c = p.demultiply();
        *o = [c.red(), c.green(), c.blue(), c.alpha()].map(|v| v as f32 / 255.0);
    }
    Ok((r, (w, h)))
}

fn color(p: &usvg::Paint, opacity: f32, notes: &mut Vec<String>) -> Paint {
    let rgba = |c: usvg::Color, a: f32| [c.red as f32 / 255.0, c.green as f32 / 255.0, c.blue as f32 / 255.0, a];
    let stops = |s: &[usvg::Stop], angle: f32| match (s.first(), s.last()) {
        (Some(a), Some(b)) => Paint::Gradient {
            start: rgba(a.color(), a.opacity().get() * opacity),
            end: rgba(b.color(), b.opacity().get() * opacity),
            angle,
        },
        _ => Paint::Solid([0.0, 0.0, 0.0, opacity]),
    };
    match p {
        usvg::Paint::Color(c) => Paint::Solid(rgba(*c, opacity)),
        usvg::Paint::LinearGradient(g) => {
            if g.stops().len() > 2 {
                notes.push("Gradients keep only their first and last colour".into());
            }
            stops(g.stops(), (g.y2() - g.y1()).atan2(g.x2() - g.x1()).to_degrees())
        }
        usvg::Paint::RadialGradient(g) => {
            notes.push("Radial gradients became linear ones".into());
            stops(g.stops(), 0.0)
        }
        usvg::Paint::Pattern(_) => {
            notes.push("Patterns were replaced by grey".into());
            Paint::Solid([0.5, 0.5, 0.5, opacity])
        }
    }
}

/// Every path as an editable shape layer (bottom first), with notes on what could not be kept.
pub fn import(data: &[u8]) -> Result<(Vec<Layer>, Vec<String>), String> {
    fn walk(g: &usvg::Group, out: &mut Vec<Layer>, notes: &mut Vec<String>) {
        if g.clip_path().is_some() || g.mask().is_some() || !g.filters().is_empty() {
            notes.push("Clipping, masks and filters were left out".into());
        }
        for n in g.children() {
            match n {
                usvg::Node::Group(g) => walk(g, out, notes),
                usvg::Node::Text(t) => {
                    notes.push("Text became outlines".into());
                    walk(t.flattened(), out, notes);
                }
                usvg::Node::Image(_) => notes.push("Embedded pictures were left out".into()),
                usvg::Node::Path(p) if p.is_visible() => {
                    let mut d = String::new();
                    for s in p.data().segments() {
                        use tiny_skia::PathSegment::*;
                        let _ = match s {
                            MoveTo(a) => write!(d, "M{} {}", a.x, a.y),
                            LineTo(a) => write!(d, "L{} {}", a.x, a.y),
                            QuadTo(a, b) => write!(d, "Q{} {} {} {}", a.x, a.y, b.x, b.y),
                            CubicTo(a, b, c) => write!(d, "C{} {} {} {} {} {}", a.x, a.y, b.x, b.y, c.x, c.y),
                            Close => write!(d, "Z"),
                        };
                    }
                    let t = p.abs_transform();
                    let xform = Mat3([t.sx, t.kx, t.tx, t.ky, t.sy, t.ty, 0.0, 0.0, 1.0].map(|v| v as f64));
                    let fill = p.fill().map(|f| color(f.paint(), f.opacity().get(), notes));
                    let stroke = p.stroke().map(|s| Stroke {
                        width: s.width().get(),
                        color: match color(s.paint(), s.opacity().get(), notes) {
                            Paint::Solid(c) | Paint::Gradient { start: c, .. } => c,
                        },
                        dash: s.dasharray().map(<[f32]>::to_vec).unwrap_or_default(),
                        round: s.linecap() == usvg::LineCap::Round,
                    });
                    let evenodd = p.fill().is_some_and(|f| f.rule() == usvg::FillRule::EvenOdd);
                    let spec = ShapeSpec {
                        figure: Figure::Data(d),
                        fill,
                        stroke,
                        evenodd,
                    };
                    let source = Source {
                        kind: SHAPE.into(),
                        spec: serde_json::to_value(spec).unwrap_or_default(),
                        xform,
                        stale: true,
                    };
                    let name = if p.id().is_empty() { "Shape" } else { p.id() };
                    let mut l = Layer::new(
                        name,
                        LayerKind::Derived {
                            source,
                            tiles: TileMap::default(),
                        },
                    );
                    l.opacity = 1.0;
                    out.push(l);
                }
                usvg::Node::Path(_) => {}
            }
        }
    }
    let t = parse(data)?;
    let (mut out, mut notes) = (Vec::new(), Vec::new());
    walk(t.root(), &mut out, &mut notes);
    notes.sort();
    notes.dedup();
    Ok((out, notes))
}

/// Text and shape layers as SVG paths. Also returns the names of visible layers SVG output cannot hold.
pub fn export(d: &Document) -> (String, Vec<String>) {
    let mut out = format!(
        "<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"{0}\" height=\"{1}\" viewBox=\"0 0 {0} {1}\">\n",
        d.width, d.height
    );
    let mut left_out = Vec::new();
    let mut gradients = 0;
    fn go(d: &[Arc<Layer>], out: &mut String, left_out: &mut Vec<String>, n: &mut u32) {
        let hex = |c: [f32; 4]| {
            let b = |v: f32| (v.clamp(0.0, 1.0) * 255.0 + 0.5) as u8;
            (format!("#{:02x}{:02x}{:02x}", b(c[0]), b(c[1]), b(c[2])), c[3])
        };
        for l in d.iter().filter(|l| l.visible) {
            match &l.kind {
                LayerKind::Group(c) => {
                    let _ = writeln!(out, "<g opacity=\"{}\">", l.opacity);
                    go(c, out, left_out, n);
                    out.push_str("</g>\n");
                }
                LayerKind::Derived { source, .. } if source.kind == SHAPE || source.kind == TEXT => {
                    let (fill, stroke, evenodd) = if source.kind == SHAPE {
                        match serde_json::from_value::<ShapeSpec>(source.spec.clone()) {
                            Ok(s) => (s.fill, s.stroke, s.evenodd),
                            Err(_) => continue,
                        }
                    } else {
                        match serde_json::from_value::<TextSpec>(source.spec.clone()) {
                            Ok(s) => (Some(s.fill), s.stroke, false),
                            Err(_) => continue,
                        }
                    };
                    let Some(p) = path_of(source) else { continue };
                    let fill = match fill {
                        None => "fill=\"none\"".to_string(),
                        Some(Paint::Solid(c)) => format!("fill=\"{}\" fill-opacity=\"{}\"", hex(c).0, c[3]),
                        Some(Paint::Gradient { start, end, angle }) => {
                            *n += 1;
                            let ((a, ao), (b, bo)) = (hex(start), hex(end));
                            let _ = writeln!(
                                out,
                                "<linearGradient id=\"g{n}\" gradientTransform=\"rotate({angle} .5 .5)\"><stop \
                                 stop-color=\"{a}\" stop-opacity=\"{ao}\"/><stop offset=\"1\" stop-color=\"{b}\" \
                                 stop-opacity=\"{bo}\"/></linearGradient>"
                            );
                            format!("fill=\"url(#g{n})\"")
                        }
                    };
                    let stroke = stroke.map_or(String::new(), |s| {
                        let m = source.xform.0;
                        let k = (m[0] * m[4] - m[1] * m[3]).abs().sqrt() as f32;
                        format!(
                            " stroke=\"{}\" stroke-opacity=\"{}\" stroke-width=\"{}\"",
                            hex(s.color).0,
                            s.color[3],
                            s.width * k
                        )
                    });
                    let rule = if evenodd { " fill-rule=\"evenodd\"" } else { "" };
                    let _ = writeln!(
                        out,
                        "<path transform=\"translate({} {})\" opacity=\"{}\" {fill}{stroke}{rule} d=\"{}\"/>",
                        l.offset.0,
                        l.offset.1,
                        l.opacity,
                        p.to_svg()
                    );
                    if l.mask.is_some() || l.effects.iter().any(|e| e.enabled) {
                        left_out.push(format!("{} (mask and effects)", l.name));
                    }
                }
                _ => left_out.push(l.name.clone()),
            }
        }
    }
    go(&d.layers, &mut out, &mut left_out, &mut gradients);
    out.push_str("</svg>\n");
    (out, left_out)
}
