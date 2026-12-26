//! Exporting objects and artboards as the assets they were set up as, many at once, and what helps with icons.
//!
//! Pictures are drawn by the renderer of the document at the size asked for, so drawings are sharp at every size. A file
//! is only written over if this session wrote it and nobody has changed it since; everything else is kept, and the new
//! file gets a number.

use crate::develop::Cache;
use crate::dialogs::Dialog;
use crate::jobs::Progress;
use crate::params::{self as p, Param};
use crate::sheets::file_stem;
use crate::state::{App, image};
use std::collections::{HashMap, HashSet};
use std::hash::{Hash, Hasher};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use yarumi_document::art::{Art, Figure, Kind, Look, Object, ObjectId, Paint};
use yarumi_document::kit::{Artboard, Output};
use yarumi_document::transform::Mat3;
use yarumi_document::{Command, Depth, Document, LayerId, LayerKind, Raster, edit};
use yarumi_formats::ExportOptions;
use yarumi_vector::kurbo::{Affine, Vec2};
use yarumi_vector::svg::tidy;
use yarumi_vector::{geometry, svg};

const LARGEST: f64 = 16384.0;
const DRAWN: [&str; 3] = ["SVG", "SVG, small", "SVGZ"];
/// What the small sizes are shown in.
const SIZES: [u32; 5] = [16, 24, 32, 48, 64];

/// Where a document was exported to. Not saved with it: a project from somebody else must not write files by itself.
#[derive(Default)]
pub struct Last {
    folder: Option<PathBuf>,
    auto: bool,
}
type Icon = (std::sync::Weak<Document>, Option<What>);
#[derive(Default)]
pub struct State {
    /// The files written by this session, and what was in them.
    ours: HashMap<PathBuf, u64>,
    icon: Option<(slint::Image, String)>,
    icon_of: Option<Icon>,
    twice: bool,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum What {
    Canvas,
    Board(usize),
    Object(LayerId, ObjectId),
}
#[derive(Clone)]
struct Want {
    what: What,
    name: String,
    outputs: Vec<Output>,
}

#[derive(Debug, Clone, Copy, PartialEq)]
enum Size {
    Times(f64),
    /// The longer edge.
    Long(f64),
    Wide(f64),
    High(f64),
}
fn sizes(t: &str) -> Result<Vec<Size>, String> {
    let list = t.split([' ', ',', ';']).filter(|t| !t.is_empty());
    let v: Result<Vec<_>, String> = list
        .map(|t| {
            let n = |s: &str| s.parse::<f64>().ok().filter(|n| *n > 0.0 && *n <= LARGEST);
            let last = t.chars().last().map(|c| c.to_ascii_lowercase());
            let cut = t.char_indices().last().map_or("", |c| &t[..c.0]);
            match last {
                Some('x') => n(cut).map(Size::Times),
                Some('w') => n(cut).map(Size::Wide),
                Some('h') => n(cut).map(Size::High),
                _ => n(t).map(Size::Long),
            }
            .ok_or(format!("\"{t}\" is no size. Write 2x, 64, 200w or 100h"))
        })
        .collect();
    match v {
        Ok(v) if v.is_empty() => Ok(vec![Size::Times(1.0)]),
        v => v,
    }
}
impl Size {
    fn of(self, w: u32, h: u32) -> Result<(u32, u32), String> {
        let (fw, fh) = (w as f64, h as f64);
        let k = match self {
            Size::Times(k) => k,
            Size::Long(n) => n / fw.max(fh),
            Size::Wide(n) => n / fw,
            Size::High(n) => n / fh,
        };
        let (w, h) = ((fw * k).round().max(1.0), (fh * k).round().max(1.0));
        if w > LARGEST || h > LARGEST {
            return Err(format!("{w} × {h} pixels are too many"));
        }
        Ok((w as u32, h as u32))
    }
    /// What tells the files of different sizes apart.
    fn mark(self) -> String {
        match self {
            Size::Times(1.0) => String::new(),
            Size::Times(k) => format!("@{k}x"),
            Size::Long(n) => format!("-{n}"),
            Size::Wide(n) => format!("-{n}w"),
            Size::High(n) => format!("-{n}h"),
        }
    }
}

fn presets() -> Vec<(&'static str, Vec<Output>)> {
    let o = |format: &str, sizes: &str, name: &str| Output {
        format: format.into(),
        sizes: sizes.into(),
        name: name.into(),
    };
    let usual = "{name}{scale}";
    vec![
        (
            "Web, 1x to 3x",
            vec![o("PNG", "1x 2x 3x", usual), o("SVG, small", "", "{name}")],
        ),
        (
            "Icon library",
            vec![
                o("SVG, small", "", "svg/{name}"),
                o("PNG", "1x 2x 3x", "png/{name}{scale}"),
            ],
        ),
        (
            "App icon",
            vec![
                o("PNG", "16 32 48 64 128 256 512 1024", "{name}/{w}x{h}"),
                o("ICO", "16 24 32 48 64 128 256", "{name}/{name}"),
            ],
        ),
        (
            "Favicon",
            vec![
                o("ICO", "16 32 48", "favicon"),
                o("SVG, small", "", "favicon"),
                o("PNG", "180 192 512", "favicon{scale}"),
            ],
        ),
        (
            "By screen density",
            [
                ("1x", "mdpi"),
                ("1.5x", "hdpi"),
                ("2x", "xhdpi"),
                ("3x", "xxhdpi"),
                ("4x", "xxxhdpi"),
            ]
            .map(|(s, d)| o("PNG", s, &format!("drawable-{d}/{{name}}")))
            .into(),
        ),
    ]
}
fn formats() -> Vec<String> {
    let known = yarumi_formats::FORMATS.iter().filter(|f| !f.write.is_empty());
    DRAWN
        .iter()
        .map(|d| d.to_string())
        .chain(known.map(|f| f.name.to_string()))
        .collect()
}
/// The extension of a format's files.
fn ext(format: &str) -> Result<&'static str, String> {
    match format {
        "SVG" | "SVG, small" => Ok("svg"),
        "SVGZ" => Ok("svgz"),
        f => {
            let o = ExportOptions {
                format: f.into(),
                ..Default::default()
            };
            Ok(o.info().map_err(|e| e.to_string())?.ext[0])
        }
    }
}

/// The section of a panel about exporting. It starts closed.
pub fn params(list: &[Output], groups: &HashSet<String>, v: &mut Vec<Param>) {
    let open = groups.contains("fold-outputs");
    let title = match list.len() {
        0 => "Export".to_string(),
        n => format!("Export ({n})"),
    };
    v.push(p::header("fold-outputs", &title, open));
    if !open {
        return;
    }
    let names = formats();
    for (i, o) in list.iter().enumerate() {
        let id = |t: &str| format!("out:{i}:{t}");
        let at = names.iter().position(|n| *n == o.format).unwrap_or(0);
        v.push(p::choice(&id("format"), "Format", names.iter(), at));
        if !DRAWN.contains(&o.format.as_str()) {
            v.push(p::hinted(&id("sizes"), "Sizes", &o.sizes, "1x 2x, 64, 200w or 100h"));
        }
        v.push(p::hinted(&id("name"), "File name", &o.name, "{name}{scale}"));
        v.push(p::button(&id("remove"), "Remove"));
    }
    v.push(p::button("out-add", "Add a format"));
    let own = ["From a preset…"].into_iter().chain(presets().into_iter().map(|p| p.0));
    v.push(p::choice("out-preset", "", own, 0));
    if list.is_empty() {
        v.push(p::note(
            "What is set up here is exported with File → Export assets, many at once.",
        ));
    } else {
        v.push(p::note(
            "In names, {name}, {doc}, {scale}, {w} and {h} are filled in; a slash makes a folder.",
        ));
        v.push(p::button("out-own", "My presets…"));
        v.push(p::button("out-now", "Export these…"));
    }
}

/// Everything of a document that is set up to be exported.
fn wants(doc: &Document) -> Vec<Want> {
    let mut v: Vec<Want> = doc
        .boards
        .iter()
        .enumerate()
        .map(|(i, b)| Want {
            what: What::Board(i),
            name: b.name.clone(),
            outputs: b.outputs.clone(),
        })
        .collect();
    for (l, a) in drawings(doc) {
        v.extend(a.walk().into_iter().map(|(_, o)| Want {
            what: What::Object(l, o.id),
            name: match o.name.is_empty() {
                true => o.label().to_string(),
                false => o.name.clone(),
            },
            outputs: o.outputs.clone(),
        }));
    }
    v.retain(|w| !w.outputs.is_empty());
    v
}
fn drawings(doc: &Document) -> Vec<(LayerId, Arc<Art>)> {
    fn walk(list: &[Arc<yarumi_document::Layer>], out: &mut Vec<(LayerId, Arc<Art>)>) {
        for l in list {
            match &l.kind {
                LayerKind::Group(v) => walk(v, out),
                LayerKind::Derived { source, .. } => out.extend(source.art.clone().map(|a| (l.id, a))),
                _ => {}
            }
        }
    }
    let mut v = Vec::new();
    walk(&doc.layers, &mut v);
    v
}

/// The part of a document by itself, at its own size.
fn cut(doc: &Document, what: What) -> Result<Document, String> {
    let (l, id) = match what {
        What::Canvas => return Ok(doc.clone()),
        What::Board(i) => {
            let b = doc.boards.get(i).ok_or("The artboard is gone")?;
            let r = [b.x, b.y, b.x + b.w, b.y + b.h].map(|v| v.round() as i32);
            let mut d = doc.clone();
            let r = yarumi_document::Rect::new(r[0], r[1], r[2], r[3]);
            edit::apply(&mut d, Command::Crop(r)).map_err(|e| e.to_string())?;
            return Ok(d);
        }
        What::Object(l, id) => (l, id),
    };
    let b = doc
        .layer(l)
        .and_then(crate::art::Board::of)
        .ok_or("The drawing is gone")?;
    let mut o = (**b.art.get(id).ok_or("The object is gone")?).clone();
    o.visible = true;
    o.xform = (b.to_canvas_affine() * geometry::around(&b.art, id) * Affine::new(o.xform)).as_coeffs();
    let r = svg::source::seen(&o).filter(|r| r.width() > 0.0 && r.height() > 0.0);
    let r = r.ok_or("There is nothing to see")?.expand();
    if r.width() > LARGEST || r.height() > LARGEST {
        return Err("The object is too large".into());
    }
    let mut art = Art::default();
    art.add(o, None);
    let mut d = Document::new(r.width() as u32, r.height() as u32, doc.depth);
    (d.color, d.kit, d.dpi) = (doc.color.clone(), doc.kit.clone(), doc.dpi);
    d.push(svg::layer("", art, Mat3::translate(-r.x0, -r.y0)));
    Ok(d)
}
/// A document as a picture of another size, in sRGB.
fn draw(
    doc: &Document,
    w: u32,
    h: u32,
    cache: &Cache,
    o: &ExportOptions,
) -> Result<(Raster, yarumi_document::ColorSpace, Vec<String>), String> {
    let mut d = doc.clone();
    let mut notes = Vec::new();
    if (w, h) != (d.width, d.height) {
        // Effects of layers are measured in pixels, so they would come out too weak or too strong.
        if d.walk()
            .iter()
            .any(|(_, l)| l.visible && l.effects.iter().any(|e| e.enabled))
        {
            notes.extend(crate::develop::finish(&mut d, cache));
            let (r, space) = yarumi_formats::render(&d, o).map_err(|e| e.to_string())?;
            notes.push(
                "layer effects do not change with the size, so other sizes were made from the finished picture".into(),
            );
            return Ok((yarumi_document::transform::resize(&r, w, h), space, notes));
        }
        edit::apply(&mut d, Command::ResizeImage(w, h)).map_err(|e| e.to_string())?;
    }
    notes.extend(crate::develop::finish(&mut d, cache));
    let (r, space) = yarumi_formats::render(&d, o).map_err(|e| e.to_string())?;
    Ok((r, space, notes))
}

/// Fill in a file name. Names come from the document, which may be anybody's, so nothing leaves the folder.
fn file_name(t: &str, name: &str, doc: &str, scale: &str, (w, h): (u32, u32)) -> Result<PathBuf, String> {
    let safe = |t: &str| file_stem(t);
    let filled = t
        .replace("{w}", &w.to_string())
        .replace("{h}", &h.to_string())
        .replace("{scale}", scale)
        .replace("{doc}", &safe(doc))
        .replace("{name}", &safe(name));
    let mut out = PathBuf::new();
    for part in filled.split(['/', '\\']).map(str::trim).filter(|p| !p.is_empty()) {
        if part.trim_matches('.').is_empty() {
            return Err(format!("\"{t}\" is no usable file name"));
        }
        let part = file_stem(part);
        // Names Windows keeps for devices.
        let first = part.split('.').next().unwrap_or("").to_ascii_uppercase();
        let device = ["CON", "PRN", "AUX", "NUL"].contains(&first.as_str())
            || first.len() == 4 && (first.starts_with("COM") || first.starts_with("LPT"));
        out.push(if device { format!("_{part}") } else { part });
    }
    match out.as_os_str().is_empty() {
        true => Err(format!("\"{t}\" is no usable file name")),
        false => Ok(out),
    }
}

struct File {
    name: PathBuf,
    data: Vec<u8>,
}
/// The files of one output, without their extension being looked at twice.
fn make(
    cutout: &Document,
    o: &Output,
    name: &str,
    title: &str,
    cache: &Cache,
    notes: &mut Vec<String>,
) -> Result<Vec<File>, String> {
    let e = ext(&o.format)?;
    let own = (cutout.width, cutout.height);
    let file = |scale: &str, size, data| {
        let mut n = file_name(&o.name, name, title, scale, size)?.into_os_string();
        n.push(format!(".{e}"));
        Ok::<_, String>(File { name: n.into(), data })
    };
    if DRAWN.contains(&o.format.as_str()) {
        let mut d = cutout.clone();
        notes.extend(crate::develop::finish(&mut d, cache));
        let small = o.format == "SVG, small";
        let (mut t, more) = crate::files::svg_text(&d, 3, !small, false, true, None)?;
        notes.extend(more);
        if small {
            t = tidy::tidy(&t, &tidy::Settings::default())?.text;
        }
        let data = if o.format == "SVGZ" {
            svg::pack(t.as_bytes())?
        } else {
            t.into_bytes()
        };
        return Ok(vec![file("", own, data)?]);
    }
    let how = ExportOptions {
        format: o.format.clone(),
        depth: Depth::U8,
        metadata: false,
        ..Default::default()
    };
    let list = sizes(&o.sizes)?;
    if o.format == "ICO" {
        let mut all = Vec::new();
        for s in &list {
            let (w, h) = s.of(own.0, own.1)?;
            let (r, _, more) = draw(cutout, w, h, cache, &how)?;
            notes.extend(more);
            all.push(r);
        }
        let data = yarumi_formats::icon(&all).map_err(|e| e.to_string())?;
        return Ok(vec![file("", own, data)?]);
    }
    let one = |s: &Size| {
        let (w, h) = s.of(own.0, own.1)?;
        let (r, space, more) = draw(cutout, w, h, cache, &how)?;
        let data = yarumi_formats::encode(&r, &space, None, cutout.dpi, &how).map_err(|e| e.to_string())?;
        Ok::<_, String>((file(&s.mark(), (w, h), data)?, more))
    };
    let mut out = Vec::new();
    for s in &list {
        let (f, more) = one(s)?;
        out.push(f);
        notes.extend(more);
    }
    Ok(out)
}

#[derive(Default)]
struct Report {
    files: Vec<PathBuf>,
    renamed: usize,
    stopped: bool,
    errors: Vec<String>,
    notes: Vec<String>,
}
fn mark(data: &[u8]) -> u64 {
    let mut h = std::hash::DefaultHasher::new();
    data.hash(&mut h);
    h.finish()
}
/// Export into a folder. One that fails does not keep the others from being written.
fn export(
    doc: &Document,
    title: &str,
    list: &[Want],
    dir: &Path,
    ours: &mut HashMap<PathBuf, u64>,
    cache: &Cache,
    w: &Progress,
) -> Report {
    let mut r = Report::default();
    // Names that differ only in case are one file on many systems.
    let mut now: HashSet<String> = HashSet::new();
    let count = list.iter().map(|w| w.outputs.len()).sum::<usize>().max(1);
    let mut done = 0;
    for x in list {
        let part = cut(doc, x.what);
        for o in &x.outputs {
            if w.stopped() {
                r.stopped = true;
                return r;
            }
            w.set(done as f32 / count as f32);
            done += 1;
            let mut notes = Vec::new();
            let files = part
                .as_ref()
                .map_err(|e| e.clone())
                .and_then(|d| make(d, o, &x.name, title, cache, &mut notes));
            for n in notes {
                let n = format!("{}: {n}", x.name);
                if !r.notes.contains(&n) {
                    r.notes.push(n);
                }
            }
            let mut put = |f: File| {
                let to = dir.join(&f.name);
                let key = |p: &Path| p.to_string_lossy().to_lowercase();
                std::fs::create_dir_all(to.parent().unwrap_or(dir)).map_err(|e| e.to_string())?;
                let old = !now.contains(&key(&to))
                    && ours
                        .get(&to)
                        .is_some_and(|m| std::fs::read(&to).is_ok_and(|d| mark(&d) == *m));
                let free = if old {
                    to.clone()
                } else {
                    yarumi_library::ingest::free_name(to.clone())
                };
                r.renamed += (free != to) as usize;
                yarumi_formats::write_file(&free, &f.data, old).map_err(|e| e.to_string())?;
                now.insert(key(&free));
                ours.insert(free.clone(), mark(&f.data));
                r.files.push(free);
                Ok::<_, String>(())
            };
            if let Err(e) = files.and_then(|v| v.into_iter().try_for_each(&mut put)) {
                r.errors.push(format!("{} as {}: {e}", x.name, o.format));
            }
        }
    }
    r
}

/// The small sizes side by side on white, on black, and in one colour.
fn sampler(doc: &Document, cache: &Cache) -> Result<(Vec<u8>, u32, u32), String> {
    let gap = 8;
    let (w, row) = (SIZES.iter().sum::<u32>() + gap * 6, SIZES[4] + gap * 2);
    let h = row * 3;
    let mut px = vec![255u8; (w * h * 4) as usize];
    for y in row..row * 2 {
        for x in 0..w {
            px[((y * w + x) * 4) as usize..][..3].fill(0);
        }
    }
    let how = ExportOptions::default();
    let mut x0 = gap;
    for s in SIZES {
        let (iw, ih) = Size::Long(s as f64).of(doc.width, doc.height)?;
        let (r, _, _) = draw(doc, iw, ih, cache, &how)?;
        for (i, c) in r.data.iter().enumerate() {
            let (x, y) = (x0 + (s - iw) / 2 + i as u32 % iw, i as u32 / iw + (row - ih) / 2);
            for (n, back, one) in [(0, 1.0, false), (1, 0.0, false), (2, 1.0, true)] {
                let at = (((y + n * row) * w + x) * 4) as usize;
                for k in 0..3 {
                    let v = if one { 0.0 } else { c[k] };
                    px[at + k] = ((v * c[3] + back * (1.0 - c[3])).clamp(0.0, 1.0) * 255.0).round() as u8;
                }
            }
        }
        x0 += s + gap;
    }
    Ok((px, w, h))
}

/// Bring the edges of a chosen object to whole pixels. Lines of an odd width have their middle on half pixels.
fn to_pixels(b: &crate::art::Board, art: &mut Art, id: ObjectId) -> bool {
    let m = b.to_canvas_affine();
    let Some(o) = art.get(id) else { return false };
    let Some(r) = geometry::bounds(o, m * geometry::around(art, id)) else {
        return false;
    };
    let scale = (m * geometry::around(art, id) * Affine::new(o.xform))
        .determinant()
        .abs()
        .sqrt();
    let odd = o.looks.iter().rev().find_map(|l| l.pen()).is_some_and(|q| {
        let w = (q.width * scale).round();
        q.side == yarumi_document::art::Side::Center && w % 2.0 == 1.0
    });
    let off = if odd { 0.5 } else { 0.0 };
    let to = |v: f64| (v - off).round() + off;
    let along = |a: f64, b: f64| {
        let (x, w) = (to(a), if b - a < 1e-9 { 0.0 } else { (b - a).round().max(1.0) });
        (x, if w > 0.0 { w / (b - a) } else { 1.0 })
    };
    let ((x, kx), (y, ky)) = (along(r.x0, r.x1), along(r.y0, r.y1));
    let c = Affine::translate(Vec2::new(x, y))
        * Affine::scale_non_uniform(kx, ky)
        * Affine::translate(Vec2::new(-r.x0, -r.y0));
    let near = c
        .as_coeffs()
        .iter()
        .zip(Affine::IDENTITY.as_coeffs())
        .all(|(a, b)| (a - b).abs() < 1e-9);
    !near && {
        let own = m.inverse() * c * m;
        crate::art::change(art, &[id], own, false);
        true
    }
}

impl App {
    /// Change a list of outputs as asked for in a panel; false if there is nothing to keep.
    pub fn change_outputs(&mut self, list: &mut Vec<Output>, id: &str, v: f32, text: &str) -> bool {
        match id {
            "out-add" => list.push(match list.last() {
                None => Output::default(),
                Some(o) => o.clone(),
            }),
            "out-preset" => match (v as usize).checked_sub(1).and_then(|i| presets().into_iter().nth(i)) {
                Some(x) => *list = x.1,
                None => return false,
            },
            "out-own" => {
                self.own_outputs(list.clone());
                return false;
            }
            "out-now" => {
                self.begin_deliver(true);
                return false;
            }
            _ => {
                let mut parts = id.split(':').skip(1);
                let i = parts.next().and_then(|i| i.parse::<usize>().ok());
                let (Some(i), Some(what)) = (i, parts.next()) else {
                    return false;
                };
                let Some(o) = list.get_mut(i) else { return false };
                match what {
                    "format" => match formats().into_iter().nth(v as usize) {
                        Some(f) => o.format = f,
                        None => return false,
                    },
                    "sizes" => match sizes(text) {
                        Ok(_) => o.sizes = text.trim().into(),
                        Err(e) => {
                            self.say(&e);
                            return false;
                        }
                    },
                    "name" => match file_name(text, "a", "b", "", (1, 1)) {
                        Ok(_) => o.name = text.trim().into(),
                        Err(e) => {
                            self.say(&e);
                            return false;
                        }
                    },
                    _ => drop(list.remove(i)),
                }
            }
        }
        true
    }
    fn own_outputs(&mut self, list: Vec<Output>) {
        let names: Vec<String> = self.settings.outputs.keys().cloned().collect();
        let v = vec![
            p::choice(
                "do",
                "",
                ["Keep these as a preset", "Use a preset", "Delete a preset"],
                0,
            ),
            p::hinted("name", "Name", "", "For keeping"),
            p::choice("which", "Preset", names.iter(), 0),
        ];
        self.ask("My export presets", "Go", v, move |a, v| {
            let which = names.get(v.index("which"));
            match v.index("do") {
                0 => {
                    let n = v.text("name").trim().to_string();
                    if n.is_empty() {
                        return Err("Give the preset a name".into());
                    }
                    a.settings.outputs.insert(n, list.clone());
                }
                1 => {
                    let l = which.and_then(|n| a.settings.outputs.get(n)).cloned();
                    let l = l.ok_or("There is no preset of your own yet")?;
                    a.put_outputs(l);
                }
                _ => {
                    let n = which.ok_or("There is no preset of your own yet")?;
                    a.settings.outputs.remove(n);
                }
            }
            a.settings.save(&a.folders);
            Ok(())
        });
    }
    /// Give the chosen artboard or objects these outputs.
    pub fn put_outputs(&mut self, list: Vec<Output>) {
        if self.tool.id == "artboard" {
            let Some(i) = self.d().and_then(|d| d.sheet) else {
                return;
            };
            return self.edit_doc("Change what is exported", |d| {
                if let Some(b) = d.boards.get_mut(i) {
                    b.outputs = list;
                }
            });
        }
        self.change_objects("Change what is exported", |a, ids| {
            for i in ids {
                if let Some(o) = a.get_mut(*i) {
                    o.outputs = list.clone();
                }
            }
            Ok(ids.to_vec())
        });
    }

    /// Only what is chosen, or everything that is set up.
    fn wanted(&self, chosen: bool) -> Vec<Want> {
        let Some(d) = self.d() else { return Vec::new() };
        let mut v = wants(d.ed.committed());
        if chosen {
            let sheet = self.tool.id == "artboard";
            let layer = d.active();
            v.retain(|w| match w.what {
                What::Board(i) => sheet && d.sheet == Some(i),
                What::Object(l, id) => !sheet && layer == Some(l) && d.objects.contains(&id),
                What::Canvas => false,
            });
        }
        v
    }
    fn begin_deliver(&mut self, chosen: bool) {
        let list = self.wanted(chosen);
        if list.is_empty() {
            return self.say("Nothing is set up yet. Choose an object or artboard and open Export in its panel");
        }
        let Some(d) = self.d() else { return };
        let mut v = vec![p::note(&format!(
            "{} things in {} formats:",
            list.len(),
            list.iter().map(|w| w.outputs.len()).sum::<usize>()
        ))];
        for w in list.iter().take(12) {
            let o: Vec<String> = w
                .outputs
                .iter()
                .map(|o| match DRAWN.contains(&o.format.as_str()) || o.sizes.is_empty() {
                    true => o.format.clone(),
                    false => format!("{} {}", o.format, o.sizes),
                })
                .collect();
            v.push(p::note(&format!("{}: {}", w.name, o.join(", "))));
        }
        if list.len() > 12 {
            v.push(p::note(&format!("and {} more", list.len() - 12)));
        }
        v.push(p::toggle(
            "auto",
            "Export again after each saving, while this is open",
            d.deliver.auto,
        ));
        v.push(p::note(
            "Files that this session wrote and nobody has changed since are replaced. All others are kept; the new ones get a number.",
        ));
        self.ask("Export assets", "Choose a folder…", v, move |a, v| {
            let (auto, list) = (v.on("auto"), list.clone());
            a.pick_folder("Export assets to", move |a, dir| {
                if let Some(d) = a.dm() {
                    d.deliver = Last {
                        folder: Some(dir.clone()),
                        auto,
                    };
                }
                let uid = a.d().map(|d| d.uid);
                a.deliver(uid, list, dir, false);
            });
            Ok(())
        });
    }
    fn deliver(&mut self, uid: Option<u64>, list: Vec<Want>, dir: PathBuf, again: bool) {
        let Some(d) = uid.and_then(|u| self.by_uid(u)) else {
            return;
        };
        let (doc, title) = (d.ed.committed().clone(), d.name.clone());
        let (cache, mut ours) = (self.dev.cache.clone(), self.deliver.ours.clone());
        self.job(
            "Exporting assets",
            move |w| {
                let mut doc = (*doc).clone();
                let mut first = crate::develop::finish(&mut doc, &cache);
                let mut r = export(&doc, &title, &list, &dir, &mut ours, &cache, w);
                first.append(&mut r.notes);
                r.notes = first;
                Ok((r, dir, ours))
            },
            move |a, (r, dir, ours)| {
                a.deliver.ours.extend(ours);
                let mut t = format!("Exported {} files to {}", r.files.len(), dir.display());
                if r.stopped {
                    t = format!("Stopped. {t}");
                }
                if r.renamed > 0 {
                    t += &format!("; {} got a number because the name was taken", r.renamed);
                }
                a.say(&t);
                // After each saving, only what went wrong is worth a window.
                let mut all = r.errors;
                if !again {
                    all.extend(r.notes);
                }
                if !all.is_empty() {
                    a.list_notes("Exported, with these remarks", &all);
                }
            },
        );
    }
    /// The project was saved: export again if that was asked for.
    pub fn deliver_saved(&mut self, uid: u64) {
        let Some(d) = self.by_uid(uid) else { return };
        let Some(dir) = d.deliver.folder.clone().filter(|_| d.deliver.auto) else {
            return;
        };
        let list = wants(d.ed.committed());
        if !list.is_empty() {
            self.deliver(Some(uid), list, dir, true);
        }
    }

    pub fn deliver_command(&mut self, id: &str) -> bool {
        match id {
            "assets-export" => self.begin_deliver(false),
            "assets-again" => {
                let Some(d) = self.d() else { return true };
                let (uid, dir) = (d.uid, d.deliver.folder.clone());
                match dir {
                    Some(dir) => {
                        let list = self.wanted(false);
                        self.deliver(Some(uid), list, dir, false);
                    }
                    None => self.begin_deliver(false),
                }
            }
            "icon-guides" => {
                let on = self.tool.opt("icon-guides") > 0.5;
                self.tool.opts.insert("icon-guides".into(), if on { 0.0 } else { 1.0 });
                self.dirty.overlay = true;
                self.dirty.panels = true;
            }
            "vec-pixels" => {
                let Some(b) = self.board_open() else { return true };
                let mut n = 0;
                self.change_objects("Align to whole pixels", |a, ids| {
                    for i in a.outermost(ids) {
                        n += to_pixels(&b, a, i) as usize;
                    }
                    match n {
                        0 => Err("Everything chosen lies on whole pixels already".into()),
                        _ => Ok(ids.to_vec()),
                    }
                });
                if n > 0 {
                    self.say(&format!("Moved to whole pixels: {n}"));
                }
            }
            "new-icon" => self.new_icon(),
            _ => return false,
        }
        true
    }

    // ---- Icons -----------------------------------------------------------------------------------------------------

    /// What the small sizes are shown of: the chosen artboard, the one around the chosen object, or the canvas.
    fn icon_what(&self) -> Option<What> {
        let d = self.d()?;
        let boards = &d.doc().boards;
        let own = d.sheet.filter(|i| *i < boards.len() && self.tool.id == "artboard");
        let around = || {
            let b = self.board_here()?;
            let r = crate::art::box_of(&b.art, &d.objects)?;
            let c = b.to_canvas_affine() * r.center();
            boards
                .iter()
                .position(|b| (b.x..b.x + b.w).contains(&c.x) && (b.y..b.y + b.h).contains(&c.y))
        };
        Some(
            own.or_else(around)
                .or((!boards.is_empty()).then_some(0))
                .map_or(What::Canvas, What::Board),
        )
    }
    pub fn icon_params(&self, v: &mut Vec<Param>) {
        let open = self.open_groups.contains("fold-icon");
        v.push(p::header("fold-icon", "Small sizes", open));
        if !open {
            return;
        }
        match &self.deliver.icon {
            Some((i, t)) => {
                v.push(p::note(t));
                if i.size().width > 0 {
                    v.push(p::picture(
                        "icon",
                        "The small sizes",
                        i.clone(),
                        if self.deliver.twice { 2.0 } else { 1.0 },
                    ));
                }
            }
            None => v.push(p::note("Drawing…")),
        }
        v.push(p::toggle("icon-twice", "Twice as large", self.deliver.twice));
        v.push(p::toggle(
            "icon-guides",
            "Icon guides",
            self.tool.opt("icon-guides") > 0.5,
        ));
    }
    pub fn icon_param(&mut self, id: &str, v: f32) -> bool {
        match id {
            "icon-twice" => self.deliver.twice = v > 0.5,
            "icon-guides" => drop(self.deliver_command(id)),
            _ => return false,
        }
        self.dirty.panels = true;
        true
    }
    /// Draw the small sizes again once the document has changed, if they are shown.
    pub fn icon_sync(&mut self) {
        if !self.open_groups.contains("fold-icon") {
            return;
        }
        let what = self.icon_what();
        let (Some(d), Some(at)) = (self.d(), what) else { return };
        let doc = d.ed.committed().clone();
        let same = |i: &Icon| i.1 == what && i.0.upgrade().is_some_and(|o| Arc::ptr_eq(&o, &doc));
        if self.deliver.icon_of.as_ref().is_some_and(same) {
            return;
        }
        let name = match at {
            What::Board(i) => doc.boards[i].name.clone(),
            _ => "The canvas".into(),
        };
        let cache = self.dev.cache.clone();
        self.quiet(
            "icon",
            move || (cut(&doc, at).and_then(|d| sampler(&d, &cache)), Arc::downgrade(&doc)),
            move |a, (r, of)| {
                a.deliver.icon_of = Some((of, Some(at)));
                a.deliver.icon = Some(match r {
                    Ok((px, w, h)) => {
                        let t =
                            format!("{name} at 16, 24, 32, 48 and 64 pixels: on white, on black, and as one colour.");
                        (image(&px, w, h), t)
                    }
                    Err(e) => (slint::Image::default(), e),
                });
                a.dirty.panels = true;
            },
        );
    }

    fn new_icon(&mut self) {
        let v = vec![
            p::choice("what", "Start with", TEMPLATES, 0),
            p::text("name", "Name", "Icon"),
            p::slider("count", "Icons", 12.0, 1.0, 60.0, 12.0, 0),
            p::note(
                "The number of icons counts for sets only. All start empty, with their sizes, clear edges and export already set up.",
            ),
        ];
        self.show(Dialog::new("New icon or logo", "Create", v, |a, v| {
            let name = Some(v.text("name").trim().to_string()).filter(|n| !n.is_empty());
            let doc = template(
                v.index("what"),
                name.as_deref().unwrap_or("Icon"),
                v.num("count") as usize,
            );
            a.add_doc(doc, name.as_deref().unwrap_or("Icon")).ed.mark_saved();
            a.set_workspace("vector");
            a.tool.opts.insert("icon-guides".into(), 1.0);
            // Corners and points then go to whole pixels, unless Alt is held.
            a.settings.grid = 1.0;
            a.tool.grid = true;
            a.set_tool("rect");
            a.fit_view();
            Ok(())
        }));
    }
}

const TEMPLATES: [&str; 5] = [
    "Interface icon, 24 × 24",
    "Set of interface icons, 24 × 24",
    "App icon, 1024 × 1024",
    "Favicon, 64 × 64",
    "Logo sheet",
];
fn template(which: usize, name: &str, count: usize) -> Document {
    let sets = presets();
    let set = |i: usize| sets[i].1.clone();
    let board = |name: String, [x, y, w, h]: [f64; 4], safe: f64, outputs: Vec<Output>| Artboard {
        name,
        x,
        y,
        w,
        h,
        bleed: 0.0,
        safe,
        outputs,
    };
    let mut art = Art::default();
    let boards: Vec<Artboard> = match which {
        0 => vec![board(name.into(), [0.0, 0.0, 24.0, 24.0], 2.0, set(1))],
        1 => {
            let count = count.clamp(1, 60);
            let wide = (count as f64).sqrt().ceil() as usize;
            let at = |i: usize| {
                [
                    8.0 + (i % wide) as f64 * 32.0,
                    8.0 + (i / wide) as f64 * 32.0,
                    24.0,
                    24.0,
                ]
            };
            (0..count)
                .map(|i| board(format!("{name} {}", i + 1), at(i), 2.0, set(1)))
                .collect()
        }
        2 => vec![board(name.into(), [0.0, 0.0, 1024.0, 1024.0], 100.0, set(2))],
        3 => vec![board(name.into(), [0.0, 0.0, 64.0, 64.0], 4.0, set(3))],
        _ => {
            let row = |t: &str, x: f64, y: f64, w: f64| board(format!("{name} {t}"), [x, y, w, 400.0], 40.0, set(0));
            let v = vec![
                row("wide", 40.0, 40.0, 1200.0),
                row("mark", 1280.0, 40.0, 400.0),
                row("one colour", 40.0, 480.0, 1200.0),
                row("on dark", 40.0, 920.0, 1200.0),
            ];
            let b = &v[3];
            let mut back = Object::new(Kind::Shape(Figure::Rect {
                w: b.w,
                h: b.h,
                corners: Default::default(),
            }));
            back.name = "Dark background".into();
            (back.xform, back.locked) = ([1.0, 0.0, 0.0, 1.0, b.x, b.y], true);
            back.looks = vec![Look::fill(Paint::Flat([0.0, 0.0, 0.0, 1.0]))];
            art.add(back, None);
            v
        }
    };
    let edge = if boards.len() > 1 { boards[0].x } else { 0.0 };
    let size = |f: fn(&Artboard) -> f64| (boards.iter().map(f).fold(1.0, f64::max) + edge) as u32;
    let mut d = Document::new(size(|b| b.x + b.w), size(|b| b.y + b.h), Depth::U8);
    d.push(svg::layer("Drawing", art, Mat3::IDENTITY));
    d.boards = boards;
    d
}

#[cfg(test)]
mod tests {
    use super::*;

    fn doc() -> Document {
        let mut d = template(1, "Star", 2);
        let mut a = Art::default();
        let mut o = Object::new(Kind::Shape(Figure::Rect {
            w: 10.0,
            h: 5.0,
            corners: Default::default(),
        }));
        o.name = "a/b".into();
        o.xform = [1.0, 0.0, 0.0, 1.0, 10.0, 12.0];
        o.looks = vec![Look::fill(Paint::Flat([1.0, 0.0, 0.0, 1.0]))];
        o.outputs = vec![Output {
            sizes: "1x 3x".into(),
            ..Default::default()
        }];
        a.add(o, None);
        d.layers.clear();
        d.push(svg::layer("Drawing", a, Mat3::IDENTITY));
        d
    }

    #[test]
    fn sizes_are_read_and_applied() {
        use Size::*;
        assert_eq!(
            sizes("1x, 2.5X 64;20w 7h").unwrap(),
            [Times(1.0), Times(2.5), Long(64.0), Wide(20.0), High(7.0)]
        );
        assert_eq!(sizes(" ").unwrap(), [Times(1.0)]);
        for bad in ["x", "0", "-3", "big", "1e9", "nan", "infx", "é"] {
            assert!(sizes(bad).is_err(), "{bad}");
        }
        assert_eq!(Long(64.0).of(100, 50), Ok((64, 32)));
        assert_eq!(High(1.0).of(3, 900), Ok((1, 1)));
        assert!(Times(1000.0).of(100, 100).is_err());
    }

    #[test]
    fn names_never_leave_the_folder() {
        let n = |t: &str, name: &str| {
            file_name(t, name, "d", "@2x", (3, 4)).map(|p| p.to_string_lossy().replace('\\', "/"))
        };
        assert_eq!(n("{name}{scale}", "../../x").unwrap(), "..-..-x@2x");
        assert_eq!(n("/{doc}/{w}x{h}", "n").unwrap(), "d/3x4");
        assert_eq!(n("C:/x", "n").unwrap(), "C-/x");
        assert_eq!(n("{name}", "con").unwrap(), "_con");
        assert!(n("../{name}", "n").is_err());
        assert!(n("", "n").is_err());
    }

    #[test]
    fn assets_are_sharp_and_only_our_own_files_are_replaced() {
        let dir = std::env::temp_dir().join(format!("yarumi-deliver-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let (d, cache, w) = (doc(), Cache::default(), Progress::default());
        let mut ours = HashMap::new();
        std::fs::write(dir.join("a-b.png"), b"not ours").unwrap();
        let go = |ours: &mut HashMap<PathBuf, u64>| {
            let r = export(&d, "doc", &wants(&d), &dir, ours, &cache, &w);
            assert_eq!(r.errors, Vec::<String>::new());
            let v: Vec<String> = r
                .files
                .iter()
                .map(|f| f.strip_prefix(&dir).unwrap().to_string_lossy().replace('\\', "/"))
                .collect();
            v
        };
        let first = go(&mut ours);
        let part = [
            "svg/Star 1.svg",
            "png/Star 1.png",
            "png/Star 1@2x.png",
            "png/Star 1@3x.png",
        ];
        assert_eq!(first[..4], part);
        assert_eq!(first[8..], ["a-b-2.png", "a-b@3x.png"]);
        assert_eq!(std::fs::read(dir.join("a-b.png")).unwrap(), b"not ours");
        // The object alone, three times as large, with hard edges and nothing around it.
        let r = yarumi_formats::load(&dir.join("a-b@3x.png")).unwrap();
        let r = r.raster;
        assert_eq!((r.width, r.height), (30, 15));
        assert!(r.data.iter().all(|p| p[0] > 0.99 && p[1] < 0.01 && p[3] == 1.0));
        // Our own files are written again under their names, unless somebody changed them.
        std::fs::write(dir.join("png/Star 1.png"), b"changed").unwrap();
        let again = go(&mut ours);
        assert_eq!(again[0], "svg/Star 1.svg");
        assert_eq!(again[1], "png/Star 1-2.png");
        assert_eq!(std::fs::read(dir.join("png/Star 1.png")).unwrap(), b"changed");
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn icons_hold_all_sizes() {
        let mut d = doc();
        d.boards[0].outputs = vec![Output {
            format: "ICO".into(),
            sizes: "16 32 48".into(),
            name: "favicon".into(),
        }];
        let c = cut(&d, What::Board(0)).unwrap();
        let f = make(
            &c,
            &d.boards[0].outputs[0],
            "x",
            "d",
            &Cache::default(),
            &mut Vec::new(),
        )
        .unwrap();
        assert_eq!(f[0].name, Path::new("favicon.ico"));
        assert_eq!(f[0].data[..6], [0, 0, 1, 0, 3, 0]);
        assert_eq!([6, 22, 38].map(|i| f[0].data[i]), [16, 32, 48]);
        let (px, w, h) = sampler(&c, &Cache::default()).unwrap();
        assert_eq!(px.len(), (w * h * 4) as usize);
        for i in 0..TEMPLATES.len() {
            let d = template(i, "n", 7);
            assert!(
                d.boards
                    .iter()
                    .all(|b| b.is_sound() && b.x + b.w <= d.width as f64 && b.y + b.h <= d.height as f64)
            );
        }
    }

    #[test]
    fn objects_come_to_whole_pixels() {
        let mut a = Art::default();
        let mut o = Object::new(Kind::Shape(Figure::Rect {
            w: 10.3,
            h: 5.0,
            corners: Default::default(),
        }));
        o.xform = [1.0, 0.0, 0.0, 1.0, 3.4, 7.0];
        let id = a.add(o, None);
        let l = svg::layer("", a.clone(), Mat3::IDENTITY);
        let b = crate::art::Board::of(&l).unwrap();
        assert!(to_pixels(&b, &mut a, id));
        let r = geometry::bounds(a.get(id).unwrap(), Affine::IDENTITY).unwrap();
        assert!(
            [r.x0 - 3.0, r.x1 - 13.0, r.y0 - 7.0, r.y1 - 12.0]
                .iter()
                .all(|v| v.abs() < 1e-9),
            "{r:?}"
        );
        assert!(!to_pixels(&b, &mut a, id));
    }
}
