//! PDF files for printing: pages from artboards, what to check before, and opening the pages of others.

use crate::dialogs::Dialog;
use crate::params::{self as p, Param, Values};
use crate::state::App;
use std::sync::Arc;
use yarumi_document::art::{Kind, Object, Place};
use yarumi_document::kit::Artboard;
use yarumi_document::layer::LayerKind;
use yarumi_document::{BlendMode, ColorSpace, Command, Depth, Document, Layer, TileMap, edit};
use yarumi_formats::vector_pdf::{Pages, Print, Sheet, write};
use yarumi_vector::kurbo::{Affine, Rect, Shape};
use yarumi_vector::{geometry, make};

/// More pages would make one document nobody can work with.
const MOST_PAGES: usize = 60;
/// Pixels in an inch that a picture should have on paper.
const FINE: f64 = 200.0;

struct How {
    boards: Vec<Artboard>,
    dpi: f64,
    bleed: bool,
    nets: Option<usize>,
    print: Print,
}

fn whole(d: &Document) -> Artboard {
    Artboard {
        name: String::new(),
        x: 0.0,
        y: 0.0,
        w: d.width as f64,
        h: d.height as f64,
        bleed: 0.0,
        safe: 0.0,
        outputs: Vec::new(),
    }
}
fn frame(b: &Artboard, by: f64) -> Rect {
    Rect::new(b.x, b.y, b.x + b.w, b.y + b.h).inflate(by, by)
}

/// Every object that can be seen, with its way to the canvas.
fn seen(d: &Document, f: &mut dyn FnMut(&Object, Affine)) {
    fn go(o: &Object, m: Affine, f: &mut dyn FnMut(&Object, Affine)) {
        if !o.visible {
            return;
        }
        let m = m * geometry::affine(&o.xform);
        f(o, m);
        make::held(o).iter().for_each(|o| go(o, m, f));
    }
    for (_, l) in d.walk() {
        if let (true, LayerKind::Derived { source, .. }) = (l.visible, &l.kind)
            && let Some(a) = &source.art
        {
            let x = source.xform.0;
            let m = Affine::translate((l.offset.0 as f64, l.offset.1 as f64))
                * Affine::new([x[0], x[3], x[1], x[4], x[2], x[5]]);
            a.objects.iter().for_each(|o| go(o, m, f));
        }
    }
}

/// Whether a layer that can be seen has a picture. One colour all over, as in a background, is none.
fn has_pixels(d: &Document) -> bool {
    let plain = |t: &TileMap| {
        let r = t.bounds();
        let first = t.get(r.x0, r.y0);
        (r.y0..r.y1).all(|y| (r.x0..r.x1).all(|x| t.get(x, y) == first))
    };
    d.walk().iter().filter(|(_, l)| l.visible).any(|(_, l)| match &l.kind {
        LayerKind::Raster(t) => !plain(t),
        LayerKind::Derived { source, .. } => {
            source.art.is_none() && ![yarumi_vector::TEXT, yarumi_vector::SHAPE].contains(&source.kind.as_str())
        }
        _ => false,
    })
}

/// What a print shop would send the file back for.
fn preflight(d: &Document, boards: &[Artboard], dpi: f64, fonts: &[String], pixels: bool) -> Vec<String> {
    let mut v: Vec<String> = Vec::new();
    let mut add = |t: String| {
        if !v.contains(&t) {
            v.push(t);
        }
    };
    let canvas = Rect::new(0.0, 0.0, d.width as f64, d.height as f64);
    let mm = |px: f64| px / dpi * 25.4;
    let name = |o: &Object| {
        if o.name.is_empty() {
            o.label().to_string()
        } else {
            format!("\"{}\"", o.name)
        }
    };
    for b in boards {
        let of = if b.name.is_empty() {
            "The page".to_string()
        } else {
            format!("Artboard \"{}\"", b.name)
        };
        let r = frame(b, 0.0);
        if canvas.intersect(r).area() < r.area() * 0.999 {
            add(format!(
                "{of} reaches over the edge of the canvas; that part will be empty"
            ));
        }
        let mut hits = [false; 2];
        seen(d, &mut |o, m| {
            if matches!(o.kind, Kind::Group(_)) && o.combine.is_none() {
                return;
            }
            let Some(q) = geometry::bounds(o, m * geometry::affine(&o.xform).inverse()) else {
                return;
            };
            if q.intersect(r).area() <= 0.0 {
                return;
            }
            // At the cut, and not on over all of the bleed.
            let gone = |edge: f64, out: f64| out > edge - 0.5 && out < edge + b.bleed - 0.5;
            let near = gone(r.x1, q.x1) || gone(r.y1, q.y1) || gone(-r.x0, -q.x0) || gone(-r.y0, -q.y0);
            let over = q.x1 > r.x1 - 0.5 || q.y1 > r.y1 - 0.5 || q.x0 < r.x0 + 0.5 || q.y0 < r.y0 + 0.5;
            hits[0] |= b.bleed <= 0.0 && over;
            hits[1] |= b.bleed > 0.0 && near;
        });
        if hits[0] {
            add(format!(
                "{of} has no bleed, and something reaches its edge: a white line may show where it is cut. The Artboard tool gives it one"
            ));
        }
        if hits[1] {
            add(format!(
                "{of}: something ends at the cut or within the bleed; let it reach {:.1} mm further",
                mm(b.bleed)
            ));
        }
    }
    let inside = |q: Rect| boards.iter().any(|b| q.intersect(frame(b, b.bleed)).area() > 0.0);
    let (mut thin, mut clear) = (0, false);
    seen(d, &mut |o, m| {
        if !geometry::bounds(o, m * geometry::affine(&o.xform).inverse()).is_some_and(inside) {
            return;
        }
        clear |= o.opacity < 1.0 || o.blend != BlendMode::Normal || o.mask.is_some();
        clear |= o.looks.iter().any(|l| l.on && l.opacity < 1.0);
        let scale = m.determinant().abs().sqrt();
        for l in o.looks.iter().filter(|l| l.on) {
            if let Place::Stroke(q) = &l.place {
                let w = if q.fixed { q.width } else { q.width * scale };
                thin += (w > 0.0 && w / dpi * 72.0 < 0.25) as usize;
            }
        }
        match &o.kind {
            Kind::Text(_) => {
                for f in geometry::text_of(o).iter().flat_map(|t| t.fonts()) {
                    if !f.is_empty() && !fonts.iter().any(|h| h.eq_ignore_ascii_case(&f)) {
                        add(format!("The font {f} is not on this computer; another takes its place"));
                    }
                }
            }
            Kind::Picture(p) => {
                let size = yarumi_formats::picture_size(&p.data);
                let across = p.w * m.as_coeffs()[0].hypot(m.as_coeffs()[1]) / dpi;
                if let Some((w, _)) = size
                    && across > 0.0
                    && w as f64 / across < FINE
                {
                    add(format!(
                        "The picture {} has only {:.0} pixels per inch at its size",
                        name(o),
                        w as f64 / across
                    ));
                }
            }
            _ => {}
        }
    });
    if thin > 0 {
        add(format!(
            "{thin} lines are thinner than a quarter of a point and may break up"
        ));
    }
    clear |= d
        .walk()
        .iter()
        .any(|(_, l)| l.visible && (l.opacity < 1.0 || l.blend != BlendMode::Normal));
    if pixels && dpi < FINE {
        add(format!(
            "Layers of pixels are printed at {dpi:.0} per inch, which looks coarse; {FINE:.0} to 300 are usual"
        ));
    }
    if clear {
        add("Transparency and blending stay as they are. Very old printing systems need them flattened: export a picture for those".into());
    }
    if d.color != ColorSpace::Srgb {
        add(format!(
            "The colours of {} are converted to sRGB",
            yarumi_formats::color::describe(&d.color)
        ));
    }
    v
}

fn sizes(boards: &[Artboard], dpi: f64) -> String {
    let one = |b: &Artboard| {
        let mm = |v: f64| v / dpi * 25.4;
        format!("{:.1} × {:.1} mm", mm(b.w), mm(b.h))
    };
    match boards {
        [b] => format!("One page of {}", one(b)),
        b if b.iter().all(|x| (x.w, x.h) == (b[0].w, b[0].h)) => format!("{} pages of {}", b.len(), one(&b[0])),
        b => format!(
            "{} pages, the first of {}",
            b.len(),
            b.first().map(one).unwrap_or_default()
        ),
    }
}

/// One page as a drawing.
fn page(doc: &Document, cache: &crate::develop::Cache, b: &Artboard, h: &How) -> Result<(Sheet, Vec<String>), String> {
    let bleed = if h.bleed { b.bleed.round() } else { 0.0 };
    let r = frame(b, bleed).round();
    let r = yarumi_document::Rect::new(r.x0 as i32, r.y0 as i32, r.x1 as i32, r.y1 as i32);
    let mut d = doc.clone();
    if r != d.canvas() {
        edit::apply(&mut d, Command::Crop(r)).map_err(|e| e.to_string())?;
        crate::develop::finish(&mut d, cache);
    }
    let (svg, notes) = crate::files::svg_text(&d, 4, false, false, true, h.nets)?;
    let sheet = Sheet {
        svg,
        w: r.width() as f64,
        h: r.height() as f64,
        bleed,
        dpi: h.dpi,
    };
    Ok((sheet, notes))
}

impl App {
    pub fn export_pdf(&mut self) {
        let Some((doc, title)) = self.d().map(|d| (d.doc().clone(), d.name.clone())) else {
            return;
        };
        let now = self.d().and_then(|d| d.sheet).map_or(0, |i| i + 1);
        let boards = doc.boards.clone();
        let mut pages: Vec<String> = Vec::new();
        if boards.is_empty() {
            pages.push("The canvas".into());
        } else {
            pages.push("Every artboard, a page each".into());
            pages.extend(boards.iter().map(|b| b.name.clone()));
            pages.push("The canvas".into());
        }
        let chosen = {
            let doc = doc.clone();
            move |i: usize| -> Vec<Artboard> {
                match i {
                    0 if !doc.boards.is_empty() => doc.boards.clone(),
                    i if i <= doc.boards.len() && i > 0 => vec![doc.boards[i - 1].clone()],
                    _ => vec![whole(&doc)],
                }
            }
        };
        let fonts = yarumi_vector::text::families();
        let pixels = has_pixels(&doc);
        let any_bleed = boards.iter().any(|b| b.bleed > 0.0);
        let controls = {
            let (doc, chosen, title) = (doc.clone(), chosen.clone(), title.clone());
            move |v: Option<&Values>| -> Vec<Param> {
                let on = |id: &str, first: bool| v.map_or(first, |v| v.on(id));
                let at = |id: &str, first: usize| v.map_or(first, |v| v.index(id));
                let which = at("pages", now.min(pages.len() - 1));
                let typed = v.map_or(p_short(doc.dpi as f64), |v| v.text("dpi"));
                let mut c = vec![
                    p::choice("pages", "Pages", &pages, which),
                    p::number("dpi", "Pixels per inch", &typed),
                ];
                let boards = chosen(which);
                let dpi = resolution(&typed);
                match dpi {
                    Some(dpi) => c.push(p::note(&sizes(&boards, dpi))),
                    None => c.push(p::note("Give the resolution as a number between 10 and 10000")),
                }
                if any_bleed {
                    c.push(p::toggle("bleed", "With the bleed", on("bleed", true)));
                }
                c.push(p::toggle("crop", "Crop marks", on("crop", false)));
                c.push(p::toggle("register", "Registration marks", on("register", false)));
                c.push(p::choice(
                    "letters",
                    "Text",
                    ["Keep as text, with its font", "Convert to outlines"],
                    at("letters", 0),
                ));
                c.push(p::choice(
                    "nets",
                    "Gradient meshes",
                    ["As pictures", "As many flat shapes"],
                    at("nets", 0),
                ));
                c.push(p::text("title", "Title", &v.map_or(title.clone(), |v| v.text("title"))));
                c.push(p::title("Checked before printing"));
                let mut found = dpi.map_or(Vec::new(), |dpi| preflight(&doc, &boards, dpi, &fonts, pixels));
                if found.is_empty() {
                    found.push("Nothing found".into());
                }
                c.extend(found.iter().take(12).map(|n| p::note(&format!("• {n}"))));
                if found.len() > 12 {
                    c.push(p::note(&format!("… and {} more", found.len() - 12)));
                }
                c.push(p::note(
                    "Colours are RGB with the sRGB profile. CMYK, spot colours, overprint and the PDF/X standards are not supported; a print shop that asks for them has to convert the file.",
                ));
                c
            }
        };
        let first = controls(None);
        let mut d = Dialog::new("Export as PDF", "Export…", first, move |a, v| {
            let dpi = resolution(&v.text("dpi")).ok_or("Give the resolution as a number between 10 and 10000")?;
            let has = |id: &str| v.0.iter().any(|p| p.id == id) && v.on(id);
            let how = How {
                boards: chosen(v.index("pages")),
                dpi,
                bleed: has("bleed"),
                nets: (v.index("nets") == 1).then_some(yarumi_vector::pathfinder::NET_STEPS),
                print: Print {
                    title: v.text("title"),
                    crop_marks: has("crop"),
                    registration: has("register"),
                    outlines: v.index("letters") == 1,
                    font: yarumi_vector::text::usual(),
                    effects_dpi: 300.0,
                },
            };
            let (doc, cache) = (doc.clone(), a.dev.cache.clone());
            a.pick_target("Export as PDF", &format!("{title}.pdf"), "pdf", move |a, f| {
                let to = f.clone();
                a.job(
                    "Exporting PDF",
                    move |w| {
                        let mut doc = (*doc).clone();
                        let mut notes = crate::develop::finish(&mut doc, &cache);
                        let mut sheets = Vec::new();
                        for (i, b) in how.boards.iter().enumerate() {
                            if w.stopped() {
                                return Err("Stopped".into());
                            }
                            w.set(i as f32 / (how.boards.len() + 1) as f32);
                            let (s, more) = page(&doc, &cache, b, &how)?;
                            sheets.push(s);
                            for n in more {
                                if !notes.contains(&n) {
                                    notes.push(n);
                                }
                            }
                        }
                        let (data, more) = write(&sheets, &how.print)?;
                        notes.extend(more);
                        yarumi_formats::write_file(&f, &data, true).map_err(|e| e.to_string())?;
                        Ok((sheets.len(), notes))
                    },
                    move |a, (n, notes)| {
                        let pages = if n == 1 {
                            "one page".into()
                        } else {
                            format!("{n} pages")
                        };
                        a.say(&format!("Exported {} with {pages}", to.display()));
                        if !notes.is_empty() {
                            a.list_notes("Exported, with these differences", &notes);
                        }
                    },
                );
            });
            Ok(())
        })
        .changing(move |_, id, v| ["pages", "dpi"].contains(&id).then(|| controls(Some(v))));
        d.width = 560.0;
        self.show(d);
    }
}
fn p_short(v: f64) -> String {
    crate::art::short(v)
}
fn resolution(t: &str) -> Option<f64> {
    let n: f64 = t.trim().replace(',', ".").parse().ok()?;
    (10.0..=10_000.0).contains(&n).then_some(n)
}

/// Take away clips that cut nothing off, and groups that hold one object and do nothing, as each letter comes in.
/// `m` leads from around the object to the page.
fn unwrap(o: &mut Arc<Object>, m: Affine, page: Rect) {
    let one = Arc::make_mut(o);
    let m = m * geometry::affine(&one.xform);
    // Only numbers the reader gave.
    one.name.clear();
    let idle = |c: &Arc<Object>| {
        let Some(r) = geometry::bounds(c, m) else {
            return false;
        };
        // As large as its box: a rectangle that is not turned.
        let area = (m * geometry::affine(&c.xform) * geometry::path(c).unwrap_or_default())
            .area()
            .abs();
        c.clip.is_none()
            && (area - r.area()).abs() < r.area() * 1e-6
            && r.inflate(0.02, 0.02).union(page) == r.inflate(0.02, 0.02)
    };
    if one.clip.as_ref().is_some_and(idle) {
        one.clip = None;
    }
    let Kind::Group(c) = &mut one.kind else {
        return;
    };
    c.iter_mut().for_each(|o| unwrap(o, m, page));
    let [one] = &c[..] else {
        return;
    };
    let mut one = (**one).clone();
    let nothing = Object {
        id: o.id,
        xform: o.xform,
        kind: o.kind.clone(),
        ..Object::new(Kind::Group(Vec::new()))
    };
    if nothing == **o {
        one.xform = (geometry::affine(&o.xform) * geometry::affine(&one.xform)).as_coeffs();
        *o = Arc::new(one);
    }
}

/// All pages side by side, each on an artboard of its own when there are several.
pub fn open(data: Vec<u8>, name: &str) -> Result<(Document, Vec<String>), String> {
    let f = Pages::open(data)?;
    let n = f.count().min(MOST_PAGES);
    let mut notes = Vec::new();
    if f.count() > n {
        notes.push(format!(
            "The file has {} pages; only the first {n} were opened",
            f.count()
        ));
    }
    let columns = (n as f64).sqrt().ceil() as usize;
    const GAP: f64 = 48.0;
    let (mut x, mut y, mut tall) = (0.0, 0.0, 0.0f64);
    let mut places = Vec::new();
    for i in 0..n {
        let (w, h) = f.size(i);
        if i > 0 && i % columns == 0 {
            (x, y, tall) = (0.0, y + tall.ceil() + GAP, 0.0);
        }
        places.push((x, y, w, h));
        x += w.ceil() + GAP;
        tall = tall.max(h);
    }
    let right = places.iter().map(|p| p.0 + p.2).fold(1.0, f64::max).ceil();
    let low = places.iter().map(|p| p.1 + p.3).fold(1.0, f64::max).ceil();
    if right.max(low) > 65_000.0 {
        return Err("The pages are too large to be opened together".into());
    }
    let mut doc = Document::new(right as u32, low as u32, Depth::U8);
    // The size on paper stays: a point of the file is a pixel here.
    doc.dpi = 72.0;
    for (i, (x, y, w, h)) in places.iter().enumerate() {
        let (svg, missing) = f.svg(i);
        let mut d = yarumi_vector::svg::read(svg.as_bytes())?;
        let to_page = Affine::new([
            d.xform.0[0],
            d.xform.0[3],
            d.xform.0[1],
            d.xform.0[4],
            d.xform.0[2],
            d.xform.0[5],
        ]);
        let page = Rect::new(0.0, 0.0, *w, *h).inset(-0.01);
        d.art.objects.iter_mut().for_each(|o| unwrap(o, to_page, page));
        let of = |t: &str| {
            if n > 1 {
                format!("Page {}: {t}", i + 1)
            } else {
                t.to_string()
            }
        };
        notes.extend(missing.iter().map(|t| of(t)));
        // Copies and line numbers are of the text in between, not of the file.
        let real = d.notes.iter().filter(|t| !t.text.starts_with("linked copies"));
        notes.extend(real.map(|t| of(t.to_string().rsplit_once(" (").map_or("", |t| t.0))));
        let title = if n > 1 {
            format!("Page {}", i + 1)
        } else {
            name.to_string()
        };
        let mut l: Layer = yarumi_vector::svg::layer(&title, d.art, d.xform);
        l.offset = (*x as i32, *y as i32);
        doc.push(l);
        if n > 1 {
            doc.boards.push(Artboard {
                name: title,
                x: *x,
                y: *y,
                w: *w,
                h: *h,
                ..whole(&doc)
            });
        }
    }
    notes.push("Letters came as shapes, as PDF files hold them; they are no text any more".into());
    Ok((doc, notes))
}

#[cfg(test)]
mod tests {
    use super::*;
    use yarumi_document::art::{Art, Figure, Look, Paint, Pen};
    use yarumi_document::transform::Mat3;

    #[test]
    fn only_idle_groups_go() {
        let mut e = Object::new(Kind::Shape(Figure::Ellipse { w: 1.0, h: 1.0 }));
        e.xform[4] = 3.0;
        let mut g = Object::new(Kind::Group(vec![Arc::new(e)]));
        g.xform = [2.0, 0.0, 0.0, 2.0, 1.0, 0.0];
        let mut o = Arc::new(g.clone());
        unwrap(&mut o, Affine::IDENTITY, Rect::ZERO);
        assert!(matches!(o.kind, Kind::Shape(_)) && o.xform == [2.0, 0.0, 0.0, 2.0, 7.0, 0.0]);
        g.opacity = 0.5;
        let mut o = Arc::new(g.clone());
        unwrap(&mut o, Affine::IDENTITY, Rect::ZERO);
        assert_eq!(*o, g);
        // Clips go when all of the page lies in them.
        let mut frame = Object::new(Kind::Shape(Figure::Rect {
            w: 10.0,
            h: 10.0,
            corners: Default::default(),
        }));
        frame.xform = [1.0, 0.0, 0.0, 1.0, -0.5, 0.0];
        g.clip = Some(Arc::new(frame));
        for (size, stays) in [(19.0, false), (30.0, true)] {
            let mut o = Arc::new(g.clone());
            unwrap(&mut o, Affine::IDENTITY, Rect::new(0.0, 0.0, size, 19.0));
            assert_eq!(o.clip.is_some(), stays);
        }
    }
    #[test]
    fn a_page_is_checked_written_and_opened_again() {
        let mut art = Art::default();
        let mut o = Object::new(Kind::Shape(Figure::Rect {
            w: 100.0,
            h: 50.0,
            corners: Default::default(),
        }));
        let pen = Pen {
            width: 0.1,
            ..Default::default()
        };
        o.looks = vec![
            Look::fill(Paint::Flat([1.0, 0.0, 0.0, 1.0])),
            Look::stroke(Paint::Flat([0.0, 0.0, 0.0, 1.0]), pen),
        ];
        art.add(o, None);
        let mut d = Document::new(200, 100, Depth::U8);
        d.push(yarumi_vector::svg::layer("Drawing", art, Mat3::IDENTITY));
        let mut b = whole(&d);
        b.name = "A".into();
        let has = |d: &Document, b: &Artboard, t: &str| {
            let v = preflight(d, std::slice::from_ref(b), 72.0, &[], has_pixels(d));
            v.iter().any(|n| n.contains(t))
        };
        assert!(has(&d, &b, "no bleed") && has(&d, &b, "thinner"));
        assert!(!has(&d, &b, "over the edge"));
        b.bleed = 9.0;
        assert!(has(&d, &b, "further"));
        b.x = 150.0;
        assert!(has(&d, &b, "over the edge") && !has(&d, &b, "thinner"));
        (b.x, b.bleed) = (0.0, 0.0);
        let how = How {
            boards: Vec::new(),
            dpi: 144.0,
            bleed: false,
            nets: None,
            print: Print::default(),
        };
        let sheets: Vec<Sheet> = (0..3)
            .map(|_| page(&d, &Default::default(), &b, &how).unwrap().0)
            .collect();
        let (data, _) = write(&sheets, &how.print).unwrap();
        let (back, _) = open(data, "x").unwrap();
        assert_eq!(
            (back.boards.len(), back.boards[1].x, back.boards[2].y),
            (3, 148.0, 98.0)
        );
        let mut red = None;
        seen(&back, &mut |o, m| {
            if o.looks
                .first()
                .is_some_and(|l| matches!(&l.paint, Paint::Flat(c) if c[0] > 0.9 && c[1] < 0.1))
            {
                red = red.or(geometry::bounds(o, m * geometry::affine(&o.xform).inverse()));
            }
        });
        let r = red.expect("the red rectangle");
        assert!(
            (r.width() - 50.0).abs() < 0.1 && (r.height() - 25.0).abs() < 0.1,
            "{r:?}"
        );
    }
}
