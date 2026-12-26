//! Reading and writing SVG.

mod read;
pub mod share;
pub mod source;
pub mod tidy;
pub mod words;
mod write;

/// The words for the widths of letters, narrowest first.
const WIDTHS: [&str; 9] = [
    "ultra-condensed",
    "extra-condensed",
    "condensed",
    "semi-condensed",
    "normal",
    "semi-expanded",
    "expanded",
    "extra-expanded",
    "ultra-expanded",
];

pub use read::{Drawing, Level, Note, read, unpack};
use resvg::{tiny_skia, usvg};
use std::sync::{Arc, LazyLock};
pub use write::{Options, Pixels, escape, write, write_art};
use yarumi_document::art::{Art, Kind, Object};
use yarumi_document::layer::Source;
use yarumi_document::transform::Mat3;
use yarumi_document::{Layer, LayerKind, Raster, TileMap};

/// What stands in for the checksum until the file is complete.
const NO_SUM: &str = "................";

/// A checksum over everything visible in an element, so that live settings are used only while nobody changed what was
/// written from them.
fn sum(d: &roxmltree::Document, n: roxmltree::Node) -> String {
    /// FNV-1a: the same in every version of this program, unlike the hasher of the standard library.
    struct Fnv(u64);
    impl Fnv {
        fn add(&mut self, v: &str) {
            for b in v.bytes().chain([0xff]) {
                self.0 = (self.0 ^ b as u64).wrapping_mul(0x0100_0000_01b3);
            }
        }
    }
    type Ids<'a, 'i> = std::collections::HashMap<&'a str, roxmltree::Node<'a, 'i>>;
    fn go<'a, 'i>(n: roxmltree::Node<'a, 'i>, ids: &Ids<'a, 'i>, depth: usize, h: &mut Fnv) {
        if let Some(t) = n.text().filter(|_| n.is_text()) {
            t.split_whitespace().for_each(|w| h.add(w));
        }
        if !n.is_element() || depth > 200 {
            return;
        }
        h.add(n.tag_name().name());
        let mut v: Vec<(&str, &str)> = n
            .attributes()
            .map(|a| (a.name(), a.value()))
            .filter(|(k, _)| *k != "id" && !k.starts_with("data-"))
            .collect();
        v.sort();
        for (k, v) in v {
            h.add(k);
            // Names may change when files are joined; what they stand for counts.
            let to = v
                .strip_prefix("url(#")
                .and_then(|v| v.strip_suffix(')'))
                .and_then(|i| ids.get(i));
            match to {
                Some(t) => go(*t, ids, depth + 20, h),
                None => h.add(v),
            }
        }
        n.children().for_each(|c| go(c, ids, depth + 1, h));
        h.add("");
    }
    let ids: Ids = d.descendants().filter_map(|n| Some((n.attribute("id")?, n))).collect();
    let mut h = Fnv(0xcbf2_9ce4_8422_2325);
    go(n, &ids, 0, &mut h);
    format!("{:016x}", h.0)
}
/// Put the checksums in.
fn sealed(mut text: String) -> String {
    if !text.contains(NO_SUM) {
        return text;
    }
    let o = roxmltree::ParsingOptions {
        nodes_limit: 5_000_000,
        ..Default::default()
    };
    let list: Vec<(std::ops::Range<usize>, String)> = match roxmltree::Document::parse_with_options(&text, o) {
        Ok(d) => d
            .descendants()
            .filter_map(|n| {
                let a = n.attribute_node("data-yarumi-sum")?;
                Some((a.range_value(), sum(&d, n)))
            })
            .collect(),
        Err(_) => Vec::new(),
    };
    for (r, s) in list {
        text.replace_range(r, &s);
    }
    text
}
/// Without ties to one document and attributes from elsewhere.
fn strip(o: &mut Object) {
    (o.symbol, o.style, o.id) = (None, None, 0);
    o.attrs.clear();
    o.looks.iter_mut().for_each(|l| l.swatch = None);
    if let Kind::Text(serde_json::Value::Object(v)) = &mut o.kind {
        v.remove("char_style");
        v.remove("para_style");
    }
    if let Kind::Group(c) = &mut o.kind {
        c.iter_mut().for_each(|c| strip(Arc::make_mut(c)));
    }
    for c in [&mut o.clip, &mut o.mask].into_iter().flatten() {
        strip(Arc::make_mut(c));
    }
}

/// The library stands on fonts like Arial and Times New Roman and leaves text out where these are missing. Name
/// installed ones instead.
fn name_generics(db: &mut usvg::fontdb::Database) {
    use usvg::fontdb::{Database, Family, Query, Style, Weight};
    type Set = fn(&mut Database, String);
    let all: [(Family, &[&str], Set); 5] = [
        (
            Family::Serif,
            &["Liberation Serif", "Noto Serif", "DejaVu Serif"],
            Database::set_serif_family,
        ),
        (
            Family::SansSerif,
            &["Liberation Sans", "Noto Sans", "DejaVu Sans"],
            Database::set_sans_serif_family,
        ),
        (
            Family::Monospace,
            &["Liberation Mono", "Noto Sans Mono", "DejaVu Sans Mono"],
            Database::set_monospace_family,
        ),
        (Family::Cursive, &[], Database::set_cursive_family),
        (Family::Fantasy, &[], Database::set_fantasy_family),
    ];
    for (family, names, set) in all {
        let has = |f| {
            let families = &[f];
            db.query(&Query {
                families,
                ..Default::default()
            })
            .is_some()
        };
        if has(family) {
            continue;
        }
        let known = names.iter().find(|n| has(Family::Name(n))).map(|n| n.to_string());
        let any = || {
            let plain = |f: &&usvg::fontdb::FaceInfo| {
                f.style == Style::Normal && f.weight == Weight::NORMAL && f.monospaced == (family == Family::Monospace)
            };
            let f = db.faces().find(plain).or(db.faces().next())?;
            Some(f.families.first()?.0.clone())
        };
        if let Some(name) = known.or_else(any) {
            set(db, name);
        }
    }
}

/// External files named inside an SVG are never opened.
fn trusted_only() -> usvg::Options<'static> {
    static DB: LazyLock<Arc<usvg::fontdb::Database>> = LazyLock::new(|| {
        let mut db = usvg::fontdb::Database::new();
        db.load_system_fonts();
        name_generics(&mut db);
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

/// The bytes of an `.svgz` file.
pub fn pack(data: &[u8]) -> Result<Vec<u8>, String> {
    use std::io::Write;
    let mut z = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::best());
    z.write_all(data).and_then(|()| z.finish()).map_err(|e| e.to_string())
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

#[cfg(test)]
mod tests {
    use super::*;
    use usvg::fontdb::{Database, Family, Query};

    #[test]
    fn some_font_is_always_found() {
        let mut all = Database::new();
        all.load_system_fonts();
        // As on a computer that has none of the usual fonts.
        let odd = ["Arial", "Times New Roman", "Courier New", "Comic Sans MS", "Impact"];
        let Some(f) = all
            .faces()
            .find(|f| !f.families.iter().any(|n| odd.contains(&&n.0[..])))
        else {
            println!("SKIPPED: no fonts here");
            return;
        };
        let mut db = Database::new();
        db.load_font_source(f.source.clone());
        name_generics(&mut db);
        for family in [
            Family::Serif,
            Family::SansSerif,
            Family::Monospace,
            Family::Cursive,
            Family::Fantasy,
        ] {
            let families = &[family];
            let q = Query {
                families,
                weight: f.weight,
                style: f.style,
                stretch: f.stretch,
            };
            assert!(db.query(&q).is_some(), "{family:?}");
        }
        name_generics(&mut Database::new());
    }
}
