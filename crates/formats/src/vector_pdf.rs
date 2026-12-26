//! PDF files with shapes and text instead of pictures. Drawings come and go as SVG, which the rest of the program
//! already writes and reads.

use hayro_svg::hayro_interpret::{InterpreterSettings, InterpreterWarning, font::FontQuery};
use hayro_svg::hayro_syntax::{LoadPdfError, Pdf};
use krilla::geom::{Rect, Size, Transform};
use krilla::metadata::Metadata;
use krilla::page::PageSettings;
use krilla::{Document, SerializeSettings};
use krilla_svg::{SurfaceExt, SvgSettings};
use read_fonts::{FontRef, TableProvider, tables::os2::Os2};
use std::fmt::Write;
use std::sync::{Arc, LazyLock, Mutex};
use usvg_pdf::fontdb::{self, Database, Family, Query, Style, Weight};
use usvg_pdf::{Group, Node, Options, Tree};

/// One page: a drawing in sRGB, in pixels, with the bleed on all sides.
pub struct Sheet {
    pub svg: String,
    pub w: f64,
    pub h: f64,
    pub bleed: f64,
    pub dpi: f64,
}
#[derive(Debug, Clone, Default)]
pub struct Print {
    pub title: String,
    pub crop_marks: bool,
    pub registration: bool,
    /// Letters as shapes instead of text with its font.
    pub outlines: bool,
    /// The font for text that only asks for one without serifs.
    pub font: Option<String>,
    /// What blurs and shadows are drawn at.
    pub effects_dpi: f64,
}
/// Around the bleed for marks, in points.
const ROOM: f64 = 27.0;
/// Larger pages are not allowed by the format.
const MOST: f64 = 14_400.0;

fn fonts() -> Arc<Database> {
    static DB: LazyLock<Arc<Database>> = LazyLock::new(|| {
        let mut db = Database::new();
        db.load_system_fonts();
        // The names usually stood for are missing on Linux.
        for (family, names, set) in [
            (
                Family::SansSerif,
                ["Liberation Sans", "Noto Sans", "DejaVu Sans"],
                Database::set_sans_serif_family as fn(&mut Database, String),
            ),
            (
                Family::Serif,
                ["Liberation Serif", "Noto Serif", "DejaVu Serif"],
                Database::set_serif_family,
            ),
            (
                Family::Monospace,
                ["Liberation Mono", "Noto Sans Mono", "DejaVu Sans Mono"],
                Database::set_monospace_family,
            ),
        ] {
            let has = |f: Family| {
                let families = &[f];
                db.query(&Query {
                    families,
                    ..Default::default()
                })
                .is_some()
            };
            if !has(family)
                && let Some(n) = names.iter().find(|n| has(Family::Name(n)))
            {
                set(&mut db, n.to_string());
            }
        }
        Arc::new(db)
    });
    DB.clone()
}
/// Nothing outside of the drawing is opened.
fn parse(svg: &str, font: Option<&str>) -> Result<Tree, String> {
    let mut fontdb = fonts();
    if let Some(f) = font {
        Arc::make_mut(&mut fontdb).set_sans_serif_family(f);
    }
    let o = Options {
        fontdb,
        image_href_resolver: usvg_pdf::ImageHrefResolver {
            resolve_data: usvg_pdf::ImageHrefResolver::default_data_resolver(),
            resolve_string: Box::new(|_, _| None),
        },
        ..Default::default()
    };
    Tree::from_str(svg, &o).map_err(|e| e.to_string())
}

/// The names of fonts in a drawing whose makers do not allow them to be put into files.
fn closed_fonts(t: &Tree) -> Vec<String> {
    fn go(g: &Group, out: &mut Vec<fontdb::ID>) {
        for n in g.children() {
            match n {
                Node::Group(g) => go(g, out),
                Node::Text(t) => {
                    for s in t.layouted() {
                        out.extend(s.positioned_glyphs.iter().map(|g| g.font));
                    }
                }
                _ => {}
            }
            n.subroots(|g| go(g, out));
        }
    }
    let mut ids = Vec::new();
    go(t.root(), &mut ids);
    ids.sort();
    ids.dedup();
    let db = t.fontdb();
    let closed = |id: &fontdb::ID| {
        let may = db.with_face_data(*id, |data, i| {
            Some(may_embed(&FontRef::from_index(data, i).ok()?.os2().ok()?))
        });
        // Fonts that say nothing allow it.
        may.flatten() == Some(false)
    };
    let mut names: Vec<String> = ids
        .iter()
        .filter(|i| closed(i))
        .filter_map(|i| Some(db.face(*i)?.families.first()?.0.clone()))
        .collect();
    names.sort();
    names.dedup();
    names
}

/// Lines at the corners of the cut, and crosses with rings in the middle of each side, as a drawing in points.
fn marks(w: f64, h: f64, trim: [f64; 4], bleed: f64, p: &Print) -> String {
    let [x0, y0, x1, y1] = trim;
    let mut d = String::new();
    if p.crop_marks {
        let (near, far) = (bleed + 3.0, bleed + 21.0);
        for y in [y0, y1] {
            let _ = write!(d, "M{} {y}H{}M{} {y}H{}", x0 - far, x0 - near, x1 + near, x1 + far);
        }
        for x in [x0, x1] {
            let _ = write!(d, "M{x} {}V{}M{x} {}V{}", y0 - far, y0 - near, y1 + near, y1 + far);
        }
    }
    if p.registration {
        let off = bleed + ROOM / 2.0;
        let (cx, cy) = ((x0 + x1) / 2.0, (y0 + y1) / 2.0);
        for (x, y) in [(cx, y0 - off), (cx, y1 + off), (x0 - off, cy), (x1 + off, cy)] {
            let _ = write!(
                d,
                "M{} {y}h16M{x} {}v16M{} {y}a4 4 0 1 0 8 0a4 4 0 1 0 -8 0",
                x - 8.0,
                y - 8.0,
                x - 4.0
            );
        }
    }
    format!(
        "<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"{w}\" height=\"{h}\"><path d=\"{d}\" fill=\"none\" stroke=\"#000\" stroke-width=\".25\"/></svg>"
    )
}

/// All pages as one file, and what is different in it. Colours are given in sRGB with its profile.
pub fn write(pages: &[Sheet], p: &Print) -> Result<(Vec<u8>, Vec<String>), String> {
    let mut doc = Document::new_with(SerializeSettings {
        no_device_cs: true,
        ..Default::default()
    });
    let mut notes: Vec<String> = Vec::new();
    if pages.is_empty() {
        return Err("There are no pages".into());
    }
    for s in pages {
        let k = 72.0 / s.dpi;
        if !(k.is_finite() && k > 0.0 && s.w > 0.0 && s.h > 0.0) {
            return Err("A page has no size".into());
        }
        let (w, h, bleed) = (s.w * k, s.h * k, s.bleed * k);
        let room = if p.crop_marks || p.registration { ROOM } else { 0.0 };
        let (all_w, all_h) = (w + 2.0 * room, h + 2.0 * room);
        if all_w.max(all_h) > MOST {
            return Err(format!(
                "A page would be {:.0} × {:.0} inches. PDF pages have at most 200 × 200; raise the resolution of the document",
                all_w / 72.0,
                all_h / 72.0
            ));
        }
        let t = parse(&s.svg, p.font.as_deref())?;
        let closed = if p.outlines { Vec::new() } else { closed_fonts(&t) };
        for f in &closed {
            let n = format!("{f} may not be put into files, so text on its page became shapes");
            if !notes.contains(&n) {
                notes.push(n);
            }
        }
        let rect = |x: f64, y: f64, w: f64, h: f64| {
            Rect::from_xywh(x as f32, y as f32, w as f32, h as f32).ok_or("A page has no size".to_string())
        };
        let whole = PageSettings::from_wh(all_w as f32, all_h as f32).ok_or("A page has no size")?;
        let trim = rect(room + bleed, room + bleed, w - 2.0 * bleed, h - 2.0 * bleed)?;
        let bleeds = rect(room, room, w, h)?;
        let page = whole.with_bleed_box(Some(bleeds)).with_trim_box(Some(trim));
        let mut page = doc.start_page_with(page);
        let mut to = page.surface();
        to.push_transform(&Transform::from_translate(room as f32, room as f32));
        let size = Size::from_wh(w as f32, h as f32).ok_or("A page has no size")?;
        let how = SvgSettings {
            embed_text: !p.outlines && closed.is_empty(),
            // Effects are drawn in pixels of the drawing, this many times finer.
            filter_scale: (p.effects_dpi / s.dpi).clamp(1.0, 8.0) as f32,
        };
        to.draw_svg(&t, size, how).ok_or("The drawing could not be written")?;
        to.pop();
        if room > 0.0 {
            let trim = [room + bleed, room + bleed, all_w - room - bleed, all_h - room - bleed];
            let t = parse(&marks(all_w, all_h, trim, bleed, p), None)?;
            let size = Size::from_wh(all_w as f32, all_h as f32).ok_or("A page has no size")?;
            to.draw_svg(&t, size, SvgSettings::default());
        }
        to.finish();
        page.finish();
    }
    let mut about = Metadata::new().creator("Yarumi Photo".into());
    if !p.title.is_empty() {
        about = about.title(p.title.clone());
    }
    doc.set_metadata(about);
    let data = doc.finish().map_err(|e| e.to_string())?;
    Ok((data, notes))
}

/// A PDF file, or an Illustrator file that carries one.
pub struct Pages(Pdf);
impl Pages {
    pub fn open(data: Vec<u8>) -> Result<Self, String> {
        let head = &data[..data.len().min(1024)];
        let has = |t: &[u8]| head.windows(t.len()).any(|w| w == t);
        if !has(b"%PDF-") {
            return Err(if has(b"%!PS") || data.starts_with(&[0xC5, 0xD0, 0xD3, 0xC6]) {
                "This is PostScript (EPS or an old Illustrator file), a program that would have to be run to see the drawing. It is not opened here; save it as PDF or SVG where it was made"
                    .into()
            } else {
                "This is no PDF file".to_string()
            });
        }
        let pdf = Pdf::new(data).map_err(|e| match e {
            LoadPdfError::Decryption(_) => "The file is locked with a password".to_string(),
            LoadPdfError::Invalid => "The file is damaged".to_string(),
        })?;
        if pdf.pages().is_empty() {
            return Err("The file has no pages".into());
        }
        Ok(Self(pdf))
    }
    pub fn count(&self) -> usize {
        self.0.pages().len()
    }
    /// Width and height in points.
    pub fn size(&self, i: usize) -> (f64, f64) {
        let (w, h) = self.0.pages()[i].render_dimensions();
        (w as f64, h as f64)
    }
    /// A page as a drawing in points, and what is missing from it. Letters are shapes in it.
    pub fn svg(&self, i: usize) -> (String, Vec<String>) {
        let notes = Arc::new(Mutex::new(Vec::new()));
        let out = notes.clone();
        let how = InterpreterSettings {
            font_resolver: Arc::new(resolve),
            warning_sink: Arc::new(move |w| {
                let t = match w {
                    InterpreterWarning::UnsupportedFont => "A font could not be read; its text is missing",
                    InterpreterWarning::ImageDecodeFailure => "A picture could not be read",
                    InterpreterWarning::UnresolvedAnnotationAppearance => "A comment or form field could not be shown",
                    _ => "Something could not be shown",
                };
                let mut v = out.lock().unwrap_or_else(|e| e.into_inner());
                if !v.contains(&t) {
                    v.push(t);
                }
            }),
            ..Default::default()
        };
        let page = &self.0.pages()[i];
        let cache = hayro_svg::RenderCache::new();
        let svg = hayro_svg::convert(page, &cache, &how, &Default::default());
        let v = notes.lock().unwrap_or_else(|e| e.into_inner());
        (svg, v.iter().map(|t| t.to_string()).collect())
    }
}

/// A font of this computer for text whose own is not in the file.
fn resolve(q: &FontQuery) -> Option<(hayro_svg::hayro_interpret::font::FontData, u32)> {
    let (names, serif, mono, bold, italic) = match q {
        FontQuery::Standard(s) => {
            let n = s.postscript_name();
            let mono = n.starts_with("Courier");
            let bold = n.contains("Bold");
            let italic = n.contains("Italic") || n.contains("Oblique");
            (vec![n.to_string()], n.starts_with("Times"), mono, bold, italic)
        }
        FontQuery::Fallback(f) => {
            let names = [&f.post_script_name, &f.font_name, &f.font_family];
            (
                names.into_iter().flatten().cloned().collect(),
                f.is_serif,
                f.is_fixed_pitch,
                f.is_bold || f.font_weight >= 600,
                f.is_italic,
            )
        }
    };
    let db = fonts();
    let exact = db.faces().find(|f| names.contains(&f.post_script_name)).map(|f| f.id);
    let general = match (mono, serif) {
        (true, _) => Family::Monospace,
        (_, true) => Family::Serif,
        _ => Family::SansSerif,
    };
    let id = exact.or_else(|| {
        let mut families: Vec<Family> = names.iter().map(|n| Family::Name(n)).collect();
        families.push(general);
        db.query(&Query {
            families: &families,
            weight: if bold { Weight::BOLD } else { Weight::NORMAL },
            style: if italic { Style::Italic } else { Style::Normal },
            ..Default::default()
        })
    })?;
    db.with_face_data(id, |data, i| {
        let data: hayro_svg::hayro_interpret::font::FontData = Arc::new(data.to_vec());
        (data, i)
    })
}

/// Whether the maker of a font allows a part of it in files. Only "restricted" by itself forbids it, and "no parts",
/// which older tables do not know.
fn may_embed(t: &Os2) -> bool {
    t.fs_type() & 0xf != 2 && (t.version() < 2 || t.fs_type() & 0x100 == 0)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sheet(body: &str) -> Sheet {
        Sheet {
            svg: format!("<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"220\" height=\"120\">{body}</svg>"),
            w: 220.0,
            h: 120.0,
            bleed: 10.0,
            dpi: 144.0,
        }
    }

    #[test]
    fn pages_have_the_size_of_the_drawing_and_can_be_read_again() {
        let one = sheet(
            "<rect x=\"10\" y=\"10\" width=\"60\" height=\"30\" fill=\"#f00\"/><text x=\"40\" y=\"80\" font-size=\"30\">Hi</text>",
        );
        let p = Print {
            title: "A <title>".into(),
            crop_marks: true,
            registration: true,
            effects_dpi: 300.0,
            ..Default::default()
        };
        let (data, _) = write(&[one, sheet("<circle r=\"9\"/>")], &p).unwrap();
        let f = Pages::open(data).unwrap();
        assert_eq!(f.count(), 2);
        // Half a point for each pixel, and room for the marks.
        assert_eq!(f.size(0), (110.0 + 2.0 * ROOM, 60.0 + 2.0 * ROOM));
        let page = &f.0.pages()[0];
        let trim = page
            .raw()
            .get::<hayro_svg::hayro_syntax::object::Rect>("TrimBox".as_bytes())
            .unwrap();
        assert_eq!((trim.x0, trim.width()), (ROOM + 5.0, 100.0));
        let (svg, notes) = f.svg(0);
        assert!(svg.contains("#ff0000") && notes.is_empty(), "{notes:?} {svg}");
        // Without marks and bleed the page is the drawing.
        let mut plain = sheet("");
        plain.bleed = 0.0;
        let f = Pages::open(write(&[plain], &Print::default()).unwrap().0).unwrap();
        assert_eq!(f.size(0), (110.0, 60.0));
    }
    #[test]
    fn other_and_damaged_files_are_refused() {
        let why = |d: &[u8]| Pages::open(d.to_vec()).err().unwrap();
        assert!(why(b"%!PS-Adobe-3.0 EPSF-3.0\n").contains("PostScript"));
        assert!(why(b"GIF89a").contains("no PDF"));
        why(b"%PDF-1.7\nnothing at all");
        let big = Sheet { dpi: 1.0, ..sheet("") };
        assert!(write(&[big], &Print::default()).unwrap_err().contains("200"));
    }

    #[test]
    fn closed_fonts_are_seen() {
        use read_fonts::{FontData, FontRead};
        // The table's first five fields: version, width, weight, class, and what is allowed.
        let is = |version: u8, kind: u16| {
            let mut t = vec![0; 100];
            t[1] = version;
            t[8..10].copy_from_slice(&kind.to_be_bytes());
            may_embed(&Os2::read(FontData::new(&t)).unwrap())
        };
        assert!(is(4, 0) && is(4, 8) && is(2, 6) && is(1, 0x100));
        assert!(!is(4, 2) && !is(4, 0x108));
    }
}
