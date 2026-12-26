//! Reading and writing SVG.

mod read;
mod write;

pub use read::{Drawing, Level, Note, read, unpack};
use resvg::{tiny_skia, usvg};
use std::sync::{Arc, LazyLock};
pub use write::{Options, Pixels, write, write_art};
use yarumi_document::art::Art;
use yarumi_document::layer::Source;
use yarumi_document::transform::Mat3;
use yarumi_document::{Layer, LayerKind, Raster, TileMap};

/// External files named inside an SVG are never opened.
fn trusted_only() -> usvg::Options<'static> {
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
    usvg::Tree::from_data(data, &trusted_only()).map_err(|e| e.to_string())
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

/// A new vector layer.
pub fn layer(name: &str, art: Art, xform: Mat3) -> Layer {
    let source = Source {
        kind: crate::ART.into(),
        spec: serde_json::Value::Null,
        xform,
        stale: true,
        art: Some(Arc::new(art)),
        drawn: Default::default(),
    };
    Layer::new(
        name,
        LayerKind::Derived {
            source,
            tiles: TileMap::default(),
        },
    )
}
