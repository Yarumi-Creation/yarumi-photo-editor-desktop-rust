//! Handing layers to other programs: OpenRaster files, and a folder of parts for video editing. The folder is described
//! in docs/EXCHANGE.md.

use crate::params as p;
use crate::state::App;
use std::path::PathBuf;
use std::sync::Arc;
use yarumi_document::art::{Art, Kind, Object, ObjectId, Picture};
use yarumi_document::composite::{flatten, flatten_area};
use yarumi_document::layer::LayerId;
use yarumi_document::transform::Mat3;
use yarumi_document::{
    BlendMode, ColorSpace, Command, Depth, Document, Layer, LayerKind, Plane, Raster, Rect, TileMap,
};
use yarumi_document::{edit, layer};
use yarumi_formats::color::{Converter, Rendering};
use yarumi_formats::ora;
use yarumi_vector::{geometry, svg};

/// Raised when what the folder holds changes in a way older readers cannot follow.
const VERSION: u32 = 1;

fn png(r: &Raster, deep: bool) -> Result<Vec<u8>, String> {
    if !deep {
        let px: Vec<u8> = r
            .data
            .iter()
            .flat_map(|p| p.map(|v| (v.clamp(0.0, 1.0) * 255.0 + 0.5) as u8))
            .collect();
        return yarumi_formats::motion::write_png(r.width, r.height, &px).map_err(|e| e.to_string());
    }
    yarumi_formats::motion::write_png16(r).map_err(|e| e.to_string())
}

/// What the way to sRGB with whole numbers changes.
fn in_srgb(doc: &Document) -> Vec<String> {
    let mut v = Vec::new();
    if doc.color != ColorSpace::Srgb {
        v.push("Colours were converted to sRGB; those outside of it became the nearest ones".into());
    }
    if doc.depth == Depth::F32 {
        v.push("Values are written with 16 bits; those brighter than white were cut off".into());
    }
    v
}

/// What one layer looks like by itself, with its mask and effects but not its opacity and blending.
fn alone(doc: &Document, l: &Layer) -> Option<(Raster, Rect)> {
    let mut d = Document::new(doc.width, doc.height, doc.depth);
    d.color = doc.color.clone();
    d.layers = vec![Arc::new(Layer {
        visible: true,
        clip: false,
        opacity: 1.0,
        blend: BlendMode::Normal,
        ..l.clone()
    })];
    // What lies outside the canvas is kept, but not without end.
    let most = doc.canvas().grow(doc.width.max(doc.height) as i32);
    let area = edit::layer_bounds(l, doc.canvas()).intersect(&most);
    if area.is_empty() {
        return None;
    }
    let r = flatten_area(&d, area);
    // Only as much as is not clear.
    let w = r.width as usize;
    let mut b: Option<Rect> = None;
    for (i, _) in r.data.iter().enumerate().filter(|(_, p)| p[3] > 0.0) {
        let (x, y) = ((i % w) as i32, (i / w) as i32);
        let q = Rect::new(x, y, x + 1, y + 1);
        b = Some(b.map_or(q, |b| b.union(&q)));
    }
    let b = b?;
    let mut out = Raster::new(b.width() as u32, b.height() as u32);
    for (y, row) in out.data.chunks_exact_mut(b.width() as usize).enumerate() {
        let from = (b.y0 as usize + y) * w + b.x0 as usize;
        row.copy_from_slice(&r.data[from..from + b.width() as usize]);
    }
    Some((out, b.offset(area.x0, area.y0)))
}

/// The layers of a document as OpenRaster, and what is different in it.
pub fn to_ora(doc: &Document) -> Result<(Vec<u8>, Vec<String>), String> {
    let c =
        Converter::new(&doc.color, &ColorSpace::Srgb, Rendering::RelativeColorimetric).map_err(|e| e.to_string())?;
    let deep = doc.depth != Depth::U8;
    let mut notes = in_srgb(doc);
    fn go(
        doc: &Document,
        list: &[Arc<Layer>],
        c: &Converter,
        deep: bool,
        notes: &mut Vec<String>,
    ) -> Result<Vec<ora::Layer>, String> {
        let mut v = Vec::new();
        for l in list {
            let what = match &l.kind {
                LayerKind::Adjustment(_) => {
                    notes.push(format!(
                        "{}: adjustments do not exist in OpenRaster; it was left out",
                        l.name
                    ));
                    continue;
                }
                LayerKind::Group(g) if l.mask.is_none() && !l.effects.iter().any(|e| e.enabled) => {
                    ora::What::Group(go(doc, g, c, deep, notes)?)
                }
                kind => {
                    if matches!(kind, LayerKind::Group(_)) {
                        notes.push(format!("{}: a group with a mask or effects became one layer", l.name));
                    } else if matches!(kind, LayerKind::Derived { .. }) {
                        notes.push(format!(
                            "{}: became pixels and cannot be edited as shapes or text",
                            l.name
                        ));
                    }
                    let (mut r, at) = alone(doc, l).unwrap_or_else(|| (Raster::new(1, 1), Rect::new(0, 0, 1, 1)));
                    c.pixels(&mut r.data);
                    ora::What::Picture {
                        x: at.x0,
                        y: at.y0,
                        png: png(&r, deep)?,
                    }
                }
            };
            if l.clip {
                notes.push(format!("{}: is no longer clipped to the layer below", l.name));
            }
            v.push(ora::Layer {
                name: l.name.clone(),
                opacity: l.opacity,
                visible: l.visible,
                blend: l.blend,
                what,
            });
        }
        Ok(v)
    }
    let layers = go(doc, &doc.layers, &c, deep, &mut notes)?;
    let mut all = flatten(doc);
    c.pixels(&mut all.data);
    let (w, h, px) = yarumi_formats::thumbnail(&all, &ColorSpace::Srgb, 256).map_err(|e| e.to_string())?;
    let thumb = yarumi_formats::motion::write_png(w, h, &px).map_err(|e| e.to_string())?;
    let f = ora::File {
        width: doc.width,
        height: doc.height,
        dpi: doc.dpi,
        layers,
    };
    let (data, more) = ora::write(&f, png(&all, deep)?, thumb)?;
    notes.extend(more);
    Ok((data, notes))
}

pub fn from_ora(data: &[u8]) -> Result<(Document, Vec<String>), String> {
    let (f, mut notes) = ora::read(data)?;
    let mut doc = Document::new(f.width, f.height, Depth::U8);
    doc.dpi = f.dpi;
    // Unpacked pixels of all layers together.
    struct Room(u64);
    fn go(list: Vec<ora::Layer>, doc: &mut Document, room: &mut Room, notes: &mut Vec<String>) -> Vec<Arc<Layer>> {
        let mut v = Vec::new();
        for l in list {
            let mut offset = (0, 0);
            let kind = match l.what {
                ora::What::Group(g) => LayerKind::Group(go(g, doc, room, notes)),
                ora::What::Picture { x, y, png } => {
                    let size = yarumi_formats::picture_size(&png).map_or(0, |s| s.0 as u64 * s.1 as u64);
                    if size > room.0 {
                        notes.push(format!("{}: left out, all layers together are too large", l.name));
                        continue;
                    }
                    room.0 -= size;
                    match yarumi_formats::load_bytes(&png) {
                        Ok(mut p) => {
                            if p.color != ColorSpace::Srgb
                                && let Ok(c) =
                                    Converter::new(&p.color, &ColorSpace::Srgb, Rendering::RelativeColorimetric)
                            {
                                c.pixels(&mut p.raster.data);
                            }
                            // As deep as the deepest layer.
                            if p.depth != Depth::U8 && doc.depth == Depth::U8 {
                                doc.depth = Depth::U16;
                            }
                            offset = (x, y);
                            LayerKind::Raster(TileMap::from_raster(Depth::U16, &p.raster))
                        }
                        Err(e) => {
                            notes.push(format!("{}: left out. {e}", l.name));
                            continue;
                        }
                    }
                }
            };
            let mut new = Layer::new(l.name, kind);
            (new.opacity, new.visible, new.blend, new.offset) = (l.opacity, l.visible, l.blend, offset);
            v.push(Arc::new(new));
        }
        v
    }
    let layers = go(f.layers, &mut doc, &mut Room(1 << 30), &mut notes);
    fn settle(list: &mut [Arc<Layer>], depth: Depth) {
        for l in list {
            match &mut Arc::make_mut(l).kind {
                LayerKind::Raster(t) => *t = t.convert(depth),
                LayerKind::Group(g) => settle(g, depth),
                _ => {}
            }
        }
    }
    for l in layers {
        doc.push(Arc::unwrap_or_clone(l));
    }
    let depth = doc.depth;
    settle(&mut doc.layers, depth);
    if doc.layers.is_empty() {
        return Err(notes.pop().unwrap_or("The file has no layers".into()));
    }
    Ok((doc, notes))
}

// ---- A folder of parts --------------------------------------------------------------------------------------------

/// Every top object of a drawing as a layer of its own.
fn apart(l: &Layer) -> Vec<Layer> {
    let LayerKind::Derived { source, .. } = &l.kind else {
        return Vec::new();
    };
    let Some(a) = &source.art else { return Vec::new() };
    a.objects
        .iter()
        .filter(|o| o.visible)
        .map(|o| {
            let mut one = (**o).clone();
            let name = if one.name.is_empty() {
                one.label().to_string()
            } else {
                one.name.clone()
            };
            // Told beside the picture, so that it is not applied twice.
            let (opacity, blend) = (one.opacity, one.blend);
            (one.opacity, one.blend) = (1.0, BlendMode::Normal);
            let mut art = Art::default();
            art.add(one, None);
            let mut new = svg::layer(&name, art, source.xform);
            (new.offset, new.opacity, new.blend) = (l.offset, opacity, blend);
            new
        })
        .collect()
}

/// Write the parts into `dir`, which is new. Returns how many there are and what is different.
fn write_parts(
    doc: &Document,
    title: &str,
    objects: bool,
    dir: &std::path::Path,
    cache: &crate::develop::Cache,
    step: &dyn Fn(f32) -> bool,
) -> Result<(usize, Vec<String>), String> {
    let c =
        Converter::new(&doc.color, &ColorSpace::Srgb, Rendering::RelativeColorimetric).map_err(|e| e.to_string())?;
    let mut notes = in_srgb(doc);
    let mut list: Vec<Layer> = Vec::new();
    for l in doc.layers.iter().filter(|l| l.visible) {
        let split = objects && l.mask.is_none() && !l.effects.iter().any(|e| e.enabled) && l.opacity >= 1.0;
        match (&l.kind, apart(l)) {
            (LayerKind::Adjustment(_), _) => notes.push(format!(
                "{}: adjustments are no part by themselves; it was left out",
                l.name
            )),
            (_, v) if split && !v.is_empty() => list.extend(v),
            _ => list.push((**l).clone()),
        }
        if l.clip {
            notes.push(format!("{}: is no longer clipped to the layer below", l.name));
        }
    }
    let save = |name: &str, data: &[u8]| {
        yarumi_formats::write_file(&dir.join(name), data, false).map_err(|e| format!("{name}: {e}"))
    };
    let mut parts = Vec::new();
    for (i, l) in list.iter().enumerate() {
        if !step(i as f32 / list.len() as f32) {
            return Err("Stopped".into());
        }
        let mut d = Document::new(doc.width, doc.height, doc.depth);
        (d.color, d.dpi) = (doc.color.clone(), doc.dpi);
        d.push(Layer {
            opacity: 1.0,
            blend: BlendMode::Normal,
            clip: false,
            ..l.clone()
        });
        crate::develop::finish(&mut d, cache);
        let seen = alone(&d, &d.layers[0]).map(|(_, r)| r.intersect(&doc.canvas()));
        let Some(area) = seen.filter(|r| !r.is_empty()) else {
            notes.push(format!("{}: is empty and was left out", l.name));
            continue;
        };
        let safe: String = l
            .name
            .chars()
            .map(|c| {
                if c.is_alphanumeric() || "-_".contains(c) {
                    c
                } else {
                    '-'
                }
            })
            .take(40)
            .collect();
        let stem = format!("{:03}-{}", parts.len() + 1, safe.trim_matches('-'));
        // As large as the canvas, so that parts laid over each other fit.
        let mut r = flatten(&d);
        c.pixels(&mut r.data);
        save(&format!("{stem}.png"), &png(&r, doc.depth != Depth::U8)?)?;
        let mut part = serde_json::json!({
            "name": l.name,
            "file": format!("{stem}.png"),
            "box": [area.x0, area.y0, area.width(), area.height()],
            "opacity": l.opacity,
            "blend": l.blend.label(),
        });
        if matches!(&l.kind, LayerKind::Derived { source, .. } if layer_is_vector(source)) {
            let (text, more) = crate::files::svg_text(&d, 4, true, false, true, None)?;
            save(&format!("{stem}.svg"), text.as_bytes())?;
            part["svg"] = format!("{stem}.svg").into();
            notes.extend(more);
        }
        parts.push(part);
    }
    if parts.is_empty() {
        return Err("There is nothing to see in this document".into());
    }
    let n = parts.len();
    let about = serde_json::json!({
        "format": "yarumi-parts",
        "version": VERSION,
        "name": title,
        "width": doc.width,
        "height": doc.height,
        "dpi": doc.dpi,
        "color": "sRGB",
        "parts": parts,
    });
    let text = serde_json::to_string_pretty(&about).map_err(|e| e.to_string())?;
    save("parts.json", text.as_bytes())?;
    notes.sort();
    notes.dedup();
    Ok((n, notes))
}
fn layer_is_vector(s: &layer::Source) -> bool {
    s.art.is_some() || [yarumi_vector::TEXT, yarumi_vector::SHAPE].contains(&s.kind.as_str())
}

impl App {
    /// True when the command was one of these.
    pub fn exchange_command(&mut self, id: &str) -> bool {
        match id {
            "export-ora" => self.export_ora(),
            "export-parts" => self.export_parts(),
            "vec-selection" => self.select_objects(),
            "vec-picture" => self.picture_object(),
            _ => return false,
        }
        true
    }

    fn export_ora(&mut self) {
        let Some((doc, name)) = self.d().map(|d| (d.doc().clone(), d.name.clone())) else {
            return;
        };
        let cache = self.dev.cache.clone();
        self.pick_target("Export as OpenRaster", &format!("{name}.ora"), "ora", move |a, f| {
            let to = f.clone();
            a.job(
                "Exporting OpenRaster",
                move |_| {
                    let mut doc = (*doc).clone();
                    let mut notes = crate::develop::finish(&mut doc, &cache);
                    let (data, more) = to_ora(&doc)?;
                    notes.extend(more);
                    yarumi_formats::write_file(&f, &data, true).map_err(|e| e.to_string())?;
                    Ok(notes)
                },
                move |a, notes| {
                    a.say(&format!("Exported {}", to.display()));
                    if !notes.is_empty() {
                        a.list_notes("Exported, with these differences", &notes);
                    }
                },
            );
        });
    }

    fn export_parts(&mut self) {
        let Some((doc, title)) = self.d().map(|d| (d.doc().clone(), d.name.clone())) else {
            return;
        };
        let v = vec![
            p::choice("by", "One part for each", ["Layer", "Object of the drawings"], 0),
            p::note(
                "Makes a new folder with a transparent PNG of the whole canvas for each part, an editable SVG beside it where it is a drawing, and parts.json, which lists them from bottom to top. Yarumi Video and other video programs can stack and animate the PNG files; they need not be installed.",
            ),
        ];
        self.ask("Export parts for video", "Choose where…", v, move |a, v| {
            let objects = v.index("by") == 1;
            let (doc, title, cache) = (doc.clone(), title.clone(), a.dev.cache.clone());
            a.pick_folder("Where to put the new folder", move |a, into: PathBuf| {
                let dir = yarumi_library::ingest::free_name(into.join(format!("{title} parts")));
                let to = dir.clone();
                a.job(
                    "Exporting parts",
                    move |w| {
                        std::fs::create_dir(&dir).map_err(|e| format!("{}: {e}", dir.display()))?;
                        let r = write_parts(&doc, &title, objects, &dir, &cache, &|v| {
                            w.set(v);
                            !w.stopped()
                        });
                        if r.is_err() {
                            // Half of the parts would look like all of them; the folder is new and holds nothing else.
                            let _ = std::fs::remove_dir_all(&dir);
                        }
                        r
                    },
                    move |a, (n, notes)| {
                        a.say(&format!("Exported {n} parts to {}", to.display()));
                        if !notes.is_empty() {
                            a.list_notes("Exported, with these differences", &notes);
                        }
                    },
                );
            });
            Ok(())
        });
    }

    /// A picture as an object, which shapes can clip.
    fn picture_object(&mut self) {
        let pics = crate::files::picture_extensions();
        let all: Vec<&str> = pics.iter().map(String::as_str).collect();
        self.pick_files("Picture for the drawing", &[("Pictures", &all)], false, |a, f| {
            let (Some(f), Some(canvas)) = (f.into_iter().next(), a.d().map(|d| d.doc().canvas())) else {
                return;
            };
            let (cache, space) = (a.dev.cache.clone(), a.settings.photo_space);
            let name = crate::files::stem(&f);
            a.job(
                "Reading the picture",
                move |_| {
                    let mut doc = match crate::files::read(&f, false, &cache, space)? {
                        crate::files::Opened::Doc { doc, .. } | crate::files::Opened::Photo(doc) => doc,
                    };
                    crate::develop::finish(&mut doc, &cache);
                    let mut r = flatten(&doc);
                    // Pictures in drawings are sRGB, as in SVG, and without what the file told about its camera.
                    Converter::new(&doc.color, &ColorSpace::Srgb, Rendering::RelativeColorimetric)
                        .map_err(|e| e.to_string())?
                        .pixels(&mut r.data);
                    Ok((png(&r, false)?, r.width as f64, r.height as f64, in_srgb(&doc)))
                },
                move |a, (data, w, h, notes)| {
                    let (cw, ch) = (canvas.width() as f64, canvas.height() as f64);
                    let k = (cw / w).min(ch / h).min(1.0);
                    let (w, h) = (w * k, h * k);
                    let mut o = Object::new(Kind::Picture(Picture {
                        w,
                        h,
                        data: Arc::new(data),
                    }));
                    o.name = name;
                    o.xform = [1.0, 0.0, 0.0, 1.0, (cw - w) / 2.0, (ch - h) / 2.0];
                    a.add_object(o);
                    if !notes.is_empty() {
                        a.say(&notes.join(" "));
                    }
                },
            );
        });
    }

    /// The area the chosen objects cover as a selection, from which a layer mask can be made.
    fn select_objects(&mut self) {
        let Some(b) = self.board_here() else { return };
        let ids = b.art.outermost(&self.chosen());
        let Some(doc) = self.d().map(|d| d.doc().clone()) else {
            return;
        };
        let plane = covered(&doc, b.layer, &b.art, &ids, &self.dev.cache);
        let Some(plane) = plane else {
            return self.say("Choose something that covers an area first");
        };
        self.exec(Command::Select {
            name: "Select the area of objects",
            plane: Some(plane),
        });
        self.say("Selected. Add mask in the Layer menu hides everything else of a layer");
    }
}

fn covered(
    doc: &Document,
    layer: LayerId,
    all: &Art,
    ids: &[ObjectId],
    cache: &crate::develop::Cache,
) -> Option<Plane> {
    let l = doc.layer(layer)?;
    let LayerKind::Derived { source, .. } = &l.kind else {
        return None;
    };
    let mut art = Art::default();
    for id in ids {
        let mut o: Object = (**all.get(*id)?).clone();
        o.xform = geometry::placed(all, *id).as_coeffs();
        (o.visible, o.opacity) = (true, 1.0);
        art.add(o, None);
    }
    let mut d = Document::new(doc.width, doc.height, Depth::U16);
    let mut new = svg::layer(
        "",
        art,
        Mat3::translate(l.offset.0 as f64, l.offset.1 as f64).then_after(&source.xform),
    );
    new.offset = (0, 0);
    d.push(new);
    crate::develop::finish(&mut d, cache);
    let r = flatten(&d);
    if r.data.iter().all(|p| p[3] <= 0.0) {
        return None;
    }
    let w = r.width as usize;
    Some(Plane::generate(doc.canvas(), |x, y| {
        r.data[y as usize * w + x as usize][3]
    }))
}

#[cfg(test)]
mod tests {
    use super::*;
    use yarumi_document::art::{Figure, Look, Paint};

    fn drawing() -> (Document, ObjectId) {
        let mut art = Art::default();
        let mut first = 0;
        for (i, x) in [10.0, 40.0].into_iter().enumerate() {
            let mut o = Object::new(Kind::Shape(Figure::Rect {
                w: 20.0,
                h: 10.0,
                corners: Default::default(),
            }));
            o.name = format!("box {i}");
            o.xform = [1.0, 0.0, 0.0, 1.0, x, 5.0];
            o.opacity = 0.5;
            o.looks = vec![Look::fill(Paint::Flat([1.0, 0.0, 0.0, 1.0]))];
            let id = art.add(o, None);
            first = if i == 0 { id } else { first };
        }
        let mut doc = Document::new(80, 40, Depth::U8);
        let below = Raster {
            data: vec![[0.0, 0.0, 1.0, 1.0]; 80 * 40],
            ..Raster::new(80, 40)
        };
        doc.push(Layer::new(
            "paper",
            LayerKind::Raster(TileMap::from_raster(Depth::U8, &below)),
        ));
        doc.push(svg::layer("boxes", art, Mat3::IDENTITY));
        crate::develop::finish(&mut doc, &Default::default());
        (doc, first)
    }

    #[test]
    fn openraster_looks_the_same() {
        let (mut doc, _) = drawing();
        let Some(l) = doc.layers.last_mut() else { panic!() };
        (Arc::make_mut(l).opacity, Arc::make_mut(l).blend) = (0.7, BlendMode::Multiply);
        let (data, notes) = to_ora(&doc).unwrap();
        assert!(notes.iter().any(|n| n.contains("became pixels")));
        let (back, notes) = from_ora(&data).unwrap();
        assert!(notes.is_empty() && back.layers.len() == 2 && back.depth == Depth::U8);
        for (a, b) in flatten(&doc).data.iter().zip(&flatten(&back).data) {
            assert!(a.iter().zip(b).all(|(a, b)| (a - b).abs() < 0.01), "{a:?} {b:?}");
        }
    }
    #[test]
    fn parts_are_listed_and_whole() {
        let (doc, _) = drawing();
        let dir = std::env::temp_dir().join(format!("yarumi-parts-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let (n, _) = write_parts(&doc, "a", true, &dir, &Default::default(), &|_| true).unwrap();
        let v: serde_json::Value = serde_json::from_slice(&std::fs::read(dir.join("parts.json")).unwrap()).unwrap();
        assert_eq!(
            (n, v["version"].as_u64(), v["parts"].as_array().unwrap().len()),
            (3, Some(1), 3)
        );
        let p = &v["parts"][1];
        assert_eq!((p["name"].as_str(), p["opacity"].as_f64()), (Some("box 0"), Some(0.5)));
        assert_eq!(p["box"], serde_json::json!([10, 5, 20, 10]));
        let png = std::fs::read(dir.join(p["file"].as_str().unwrap())).unwrap();
        let r = yarumi_formats::load_bytes(&png).unwrap().raster;
        // The opacity is told, not drawn.
        assert_eq!(
            (r.width, r.data[80 * 8 + 15][3], r.data[80 * 8 + 45][3]),
            (80, 1.0, 0.0)
        );
        let text = std::fs::read_to_string(dir.join(p["svg"].as_str().unwrap())).unwrap();
        assert!(yarumi_vector::svg::read(text.as_bytes()).is_ok());
        std::fs::remove_dir_all(&dir).unwrap();
    }
    #[test]
    fn objects_become_a_selection() {
        let (doc, id) = drawing();
        let LayerKind::Derived { source, .. } = &doc.layers[1].kind else {
            panic!()
        };
        let art = source.art.clone().unwrap();
        let p = covered(&doc, doc.layers[1].id, &art, &[id], &Default::default()).unwrap();
        assert_eq!((p.get(15, 8), p.get(45, 8), p.get(5, 8)), (1.0, 0.0, 0.0));
    }
}
