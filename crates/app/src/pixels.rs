//! Pixel art and game graphics: palettes in use, hard scaling, seamless pictures, tile layers and sprites.

use crate::params::{self as p, Param};
use crate::state::{App, image};
use crate::tools::round;
use slint::Image;
use std::sync::Arc;
use yarumi_document::composite::flatten;
use yarumi_document::palette::{DITHERS, Palette, extract, reduce};
use yarumi_document::tilemap::{KIND, Tilemap};
use yarumi_document::{Command, Document, Layer, LayerId, LayerKind, Raster, TileMap, mesh};

type P = (f64, f64);

#[derive(Default)]
pub struct State {
    /// Seamless view, and the document it was made of.
    seamless: Option<(Arc<Document>, Image, f32)>,
    /// Tile pictures of the map being edited: the map's data, picture, tiles in a row, height by width.
    sheet: Option<(serde_json::Value, Image, u32, f32)>,
    /// The chosen tile, counting from 1.
    pub tile: u32,
}

/// A picture enlarged without blur, for looking at.
fn enlarged(r: &Raster, edge: u32) -> (u32, u32, Vec<u8>) {
    let k = (edge as f32 / r.width.max(r.height) as f32).max(1.0).floor() as u32;
    let (w, h) = (r.width * k, r.height * k);
    let px = (0..w * h)
        .flat_map(|i| r.clamped((i % w / k) as i32, (i / w / k) as i32))
        .map(|v| (v.clamp(0.0, 1.0) * 255.0 + 0.5) as u8)
        .collect();
    (w, h, px)
}

/// The picture shifted by half and repeated, so that seams show.
fn repeated(r: &Raster) -> (u32, u32, Vec<u8>) {
    let k = (r.width.max(r.height) as f32 * 3.0 / 600.0).max(1.0);
    let (w, h) = (
        (r.width as f32 * 3.0 / k).round().max(1.0) as u32,
        (r.height as f32 * 3.0 / k).round().max(1.0) as u32,
    );
    let px = (0..w * h)
        .flat_map(|i| {
            let (x, y) = (((i % w) as f32 + 0.5) * k, ((i / w) as f32 + 0.5) * k);
            let q = r.clamped(
                (x as i32).rem_euclid(r.width as i32),
                (y as i32).rem_euclid(r.height as i32),
            );
            [q[0], q[1], q[2], q[3]].map(|v| (v.clamp(0.0, 1.0) * 255.0 + 0.5) as u8)
        })
        .collect();
    (w, h, px)
}

pub fn map_of(l: &Layer) -> Option<Tilemap> {
    match &l.kind {
        LayerKind::Derived { source, .. } if source.kind == KIND => serde_json::from_value(source.spec.clone())
            .ok()
            .filter(Tilemap::is_sound),
        _ => None,
    }
}

impl App {
    pub fn studio_params(&mut self) -> Vec<Param> {
        let mut v = Vec::new();
        let Some(doc) = self.d().map(|d| d.doc().clone()) else {
            return v;
        };
        let t = &self.tool;
        v.push(p::toggle("grid", "Show a grid", t.grid));
        v.push(p::slider(
            "grid-size",
            "Grid, pixels",
            self.settings.grid,
            1.0,
            256.0,
            16.0,
            0,
        ));
        v.push(p::tip(
            p::toggle("wrap", "Paint across the edges", t.on("wrap")),
            "What leaves on one side comes back on the other",
        ));
        let on = t.on("seamless");
        v.push(p::toggle("seamless", "Show it repeated", on));
        if on {
            self.seamless();
            if let Some((_, i, tall)) = &self.pixels.seamless {
                v.push(p::pad("seen", "The picture repeated", i.clone(), *tall));
            }
        }
        v.push(p::button("resize", "Enlarge or reduce without blur…"));
        v.push(p::title("Colours"));
        match &doc.palette {
            Some(x) => {
                v.push(p::note(&format!(
                    "The document's palette: {}, {} colours",
                    x.name,
                    x.colors.len()
                )));
                v.push(p::button("reduce", "Redraw the layer with the palette…"));
                v.push(p::button("swap", "Exchange the palette…"));
            }
            None => {
                v.push(p::note(
                    "Set a palette in the Colour panel to exchange its colours or to paint only with them.",
                ));
                v.push(p::button("reduce", "Redraw the layer with few colours…"));
            }
        }
        v.push(p::title("Tiles"));
        let map = self.d().and_then(|d| d.layer()).and_then(|l| Some((l.id, map_of(l)?)));
        match map {
            None => {
                v.push(p::button("map-new", "New tile layer…"));
                v.push(p::note(
                    "On a tile layer, changing one tile changes every place it is used.",
                ));
            }
            Some((id, m)) => {
                v.push(p::note(&format!(
                    "{} × {} tiles of {} × {} pixels, {} different",
                    m.cols,
                    m.rows,
                    m.tile.0,
                    m.tile.1,
                    m.tiles.len()
                )));
                self.sheet(id, &m);
                if let Some((_, i, _, tall)) = &self.pixels.sheet {
                    v.push(p::tip(
                        p::pad("tile", "Tiles", i.clone(), *tall),
                        "Click a tile, then place it with the tile tool",
                    ));
                }
                let now = match self.pixels.tile.min(m.tiles.len() as u32) {
                    0 => "Placing: nothing (clears cells)".to_string(),
                    n => format!("Placing: tile {n}"),
                };
                v.push(p::note(&now));
                v.push(p::button("tile-tool", "Place tiles"));
                v.push(p::button("tile-none", "Clear cells instead"));
                v.push(p::toggle("tile-x", "Mirrored", self.tool.on("tile-x")));
                v.push(p::toggle("tile-y", "Upside down", self.tool.on("tile-y")));
                v.push(p::button("map-sheet", "Export the tiles…"));
            }
        }
        v.push(p::title("Sprites"));
        v.push(p::button("sprites", "Export single sprites…"));
        v.push(p::note(
            "Sheets with all frames of an animation: File, Export animation.",
        ));
        v
    }

    /// Everything in the Studio panel ends up here.
    pub fn studio_side(&mut self, id: &str, v: f32, t: &str, done: bool) {
        match id {
            "camera" | "moving" => self.film_param(id, v, t, done),
            _ if id.starts_with("a-") || id.starts_with("o-") || id.starts_with("k-") => {
                self.film_param(id, v, t, done)
            }
            _ if id.starts_with("l-") => self.lapse_param(id, v),
            _ => self.studio_param(id, v, t),
        }
    }
    pub fn resize_hard(&mut self) {
        let Some((w, h)) = self.d().map(|d| (d.doc().width, d.doc().height)) else {
            return;
        };
        let v = vec![
            p::note(&format!(
                "Now {w} × {h} pixels. Whole multiples keep every pixel the same size."
            )),
            p::slider("k", "Percent", 200.0, 5.0, 1600.0, 200.0, 0),
        ];
        self.ask("Change the size without blur", "Resize", v, move |a, v| {
            let k = v.num("k") as f64 / 100.0;
            let to = |v: u32| ((v as f64 * k).round() as u32).max(1);
            let mut r = Ok(());
            let Some(d) = a.dm() else { return Ok(()) };
            d.ed.edit_live(|d| r = mesh::resize_hard(d, to(w), to(h)));
            match r {
                Ok(()) => d.ed.commit("Size without blur"),
                Err(e) => {
                    d.ed.cancel_live();
                    return Err(e.to_string());
                }
            }
            a.fit_view();
            a.dirty.panels = true;
            Ok(())
        });
    }

    pub fn studio_param(&mut self, id: &str, v: f32, t: &str) {
        self.dirty.panels = true;
        self.dirty.overlay = true;
        match id {
            "grid" => self.command("grid"),
            "grid-size" => {
                self.settings.grid = v.clamp(1.0, 256.0);
                self.tool.grid = true;
                self.settings.save(&self.folders);
                self.dirty.canvas = true;
            }
            "wrap" | "seamless" | "tile-x" | "tile-y" => {
                self.tool.opts.insert(id.into(), v);
            }
            "resize" => self.resize_hard(),
            "reduce" => self.reduce_dialog(),
            "swap" => self.swap_dialog(),
            "map-new" => self.new_map(),
            "tile-tool" => self.set_tool("tiles"),
            "tile-none" => {
                self.pixels.tile = 0;
                self.set_tool("tiles");
            }
            "tile" if t.ends_with("down") => {
                let y = t.split(' ').next().and_then(|y| y.parse::<f32>().ok()).unwrap_or(0.0);
                let map = self.d().and_then(|d| d.layer()).and_then(map_of);
                if let (Some(m), Some((_, _, cols, _))) = (map, &self.pixels.sheet) {
                    let rows = (m.tiles.len() as u32).div_ceil(*cols).max(1);
                    let n = (y * rows as f32) as u32 * cols + (v * *cols as f32) as u32 + 1;
                    if n as usize <= m.tiles.len() {
                        self.pixels.tile = n;
                        self.set_tool("tiles");
                    }
                }
            }
            "map-sheet" => {
                let Some(m) = self.d().and_then(|d| d.layer()).and_then(map_of) else {
                    return;
                };
                self.save_png("Export the tiles", "tiles.png", m.sheet(16));
            }
            "sprites" => self.sprites(),
            _ => {}
        }
    }

    /// Write a picture in the document's colours to a PNG the user chooses.
    pub fn save_png(&mut self, title: &str, name: &str, r: Raster) {
        let Some(color) = self.d().map(|d| d.doc().color.clone()) else {
            return;
        };
        self.pick_target(title, name, "png", move |a, f| {
            let done = png(&r, &color).and_then(|d| std::fs::write(&f, d).map_err(|e| e.to_string()));
            match done {
                Ok(()) => a.say(&format!("Written to {}", f.display())),
                Err(e) => a.fail(&e),
            }
        });
    }

    fn seamless(&mut self) {
        let Some(doc) = self.d().map(|d| d.seen()) else { return };
        if self.pixels.seamless.as_ref().is_some_and(|s| Arc::ptr_eq(&s.0, &doc)) || self.running.contains("seamless") {
            return;
        }
        self.quiet(
            "seamless",
            move || {
                let r = flatten(&doc);
                (doc, repeated(&r))
            },
            |a, (doc, (w, h, px))| {
                a.pixels.seamless = Some((doc, image(&px, w, h), h as f32 / w as f32));
                a.dirty.panels = true;
            },
        );
    }
    fn sheet(&mut self, id: LayerId, m: &Tilemap) {
        let Some(LayerKind::Derived { source, .. }) = self.d().and_then(|d| d.doc().layer(id)).map(|l| &l.kind) else {
            return;
        };
        if self.pixels.sheet.as_ref().is_some_and(|s| s.0 == source.spec) {
            return;
        }
        let cols = (m.tiles.len() as f32).sqrt().ceil().clamp(4.0, 16.0) as u32;
        let cols = cols.min(m.tiles.len().max(1) as u32);
        let r = m.sheet(cols);
        let (w, h, px) = enlarged(&r, 256);
        self.pixels.sheet = Some((source.spec.clone(), image(&px, w, h), cols, h as f32 / w as f32));
    }

    fn reduce_dialog(&mut self) {
        let Some(doc) = self.d().map(|d| d.doc().clone()) else {
            return;
        };
        let own = doc.palette.clone();
        let mut from = vec!["Colours found in the layer"];
        if own.is_some() {
            from.insert(0, "The document's palette");
        }
        let v = vec![
            p::choice("from", "Colours", from, 0),
            p::slider("n", "How many, when found", 16.0, 2.0, 256.0, 16.0, 0),
            p::choice("dither", "Dithering", DITHERS, 0),
            p::slider("strength", "Dithering strength", 100.0, 0.0, 100.0, 100.0, 0),
            p::toggle("keep", "Keep the colours as the document's palette", true),
        ];
        self.ask("Redraw with few colours", "Redraw", v, move |a, v| {
            let own = own.clone().filter(|_| v.index("from") == 0);
            let (n, dither, k) = (v.num("n") as usize, v.index("dither"), v.num("strength") / 100.0);
            let keep = v.on("keep");
            let Some(id) = a.pixel_layer(false) else { return Ok(()) };
            let Some((uid, doc)) = a.d().map(|d| (d.uid, d.doc().clone())) else {
                return Ok(());
            };
            a.job(
                "Reducing colours",
                move |_| {
                    let Some(LayerKind::Raster(t)) = doc.layer(id).map(|l| &l.kind) else {
                        return Err("The layer is gone".into());
                    };
                    let b = t.bounds();
                    let r = t.to_raster(b);
                    let pal = own.unwrap_or_else(|| Palette {
                        name: "Found colours".into(),
                        colors: extract(&r, n).into_iter().map(yarumi_document::palette::byte).collect(),
                        only: false,
                    });
                    let r = reduce(&r, &pal, dither, k);
                    let at = |x: i32, y: i32| r.data[((y - b.y0) * b.width() + x - b.x0) as usize];
                    Ok((TileMap::generate(doc.depth, b, at), pal))
                },
                move |a, (tiles, pal)| {
                    if a.d().is_some_and(|d| d.uid == uid) {
                        a.edit_doc("Reduce colours", |d| {
                            if let Some(l) = d.layer_mut(id) {
                                l.kind = LayerKind::Raster(tiles);
                            }
                            if keep {
                                d.palette = Some(pal);
                            }
                        });
                    }
                },
            );
            Ok(())
        });
    }

    fn swap_dialog(&mut self) {
        self.pick_files(
            "The palette to change to",
            &[("Palettes", crate::colour::PALETTES)],
            false,
            |a, f| {
                let name = f[0].file_name().unwrap_or_default().to_string_lossy().into_owned();
                let r = std::fs::read(&f[0]).map_err(|e| e.to_string());
                match r.and_then(|d| Palette::read(&name, &d)) {
                    Ok(new) => a.swap_palette(new),
                    Err(e) => a.fail(&e),
                }
            },
        );
    }
    fn swap_palette(&mut self, mut new: Palette) {
        self.edit_doc("Exchange palette", |d| {
            let Some(old) = d.palette.clone() else { return };
            let pairs: Vec<_> = old.colors.iter().copied().zip(new.colors.iter().copied()).collect();
            mesh::swap_colors(d, &pairs);
            // Colours without a partner stay.
            new.colors.extend(old.colors.iter().skip(pairs.len()));
            new.only = old.only;
            d.palette = Some(new);
        });
    }

    // ---- Tiles ------------------------------------------------------------------------------------------------

    fn new_map(&mut self) {
        let has = self
            .d()
            .and_then(|d| d.layer())
            .is_some_and(|l| matches!(l.kind, LayerKind::Raster(_)));
        let g = self.settings.grid.round();
        let mut from = vec!["Empty"];
        if has {
            from.push("Cut the layer into tiles");
        }
        let v = vec![
            p::number("w", "Tile width", g),
            p::number("h", "Tile height", g),
            p::choice("from", "Start with", from, usize::from(has)),
        ];
        self.ask("New tile layer", "Create", v, |a, v| {
            let tile = (v.num("w") as u32, v.num("h") as u32);
            let Some(d) = a.d() else { return Ok(()) };
            let doc = d.doc().clone();
            let cut = (v.index("from") == 1)
                .then(|| d.layer().and_then(|l| Some((l.id, l.tiles()?, l.offset))))
                .flatten();
            let m = match cut {
                Some((_, t, o)) => Tilemap::from_raster(&t.to_raster(doc.canvas().offset(-o.0, -o.1)), tile),
                None => Tilemap::new(doc.width, doc.height, tile),
            }
            .ok_or("Tiles are 1 to 256 pixels wide and high")?;
            let old = cut.map(|c| c.0);
            a.add_derived("Tiles", KIND, &m, yarumi_document::transform::Mat3::IDENTITY);
            if let Some(id) = old {
                a.exec(Command::SetVisible(id, false));
            }
            a.pixels.tile = u32::from(!m.tiles.is_empty());
            Ok(())
        });
    }
    /// Place the chosen tile under the pointer; `pick` takes the one that is there.
    pub fn place_tile(&mut self, at: P, pick: bool) {
        let Some((id, mut m)) = self.d().and_then(|d| d.layer()).and_then(|l| Some((l.id, map_of(l)?))) else {
            return self.say("Select a tile layer; the Studio panel makes one");
        };
        let o = self.d().and_then(|d| d.layer()).map_or((0, 0), |l| l.offset);
        let q = round(at);
        let Some(cell) = m.cell_at(q.0 - o.0, q.1 - o.1) else {
            return;
        };
        let (n, x, y) = m.read(cell);
        if pick {
            self.pixels.tile = n;
            self.tool.opts.insert("tile-x".into(), f32::from(x));
            self.tool.opts.insert("tile-y".into(), f32::from(y));
            self.dirty.panels = true;
            return;
        }
        let new = (
            self.pixels.tile.min(m.tiles.len() as u32),
            self.tool.on("tile-x"),
            self.tool.on("tile-y"),
        );
        if new == (n, x, y) || new.0 == 0 && n == 0 {
            return;
        }
        m.write(cell, new.0, new.1, new.2);
        self.put_map(id, &m, false);
    }
    /// Show a changed map. The pixels are made at once, so that drawing on it goes on without a wait.
    pub fn put_map(&mut self, id: LayerId, m: &Tilemap, done: bool) {
        let Some(d) = self.dm() else { return };
        d.ed.edit_live(|doc| {
            let depth = doc.depth;
            if let Some(LayerKind::Derived { source, tiles }) = doc.layer_mut(id).map(|l| &mut l.kind) {
                source.spec = serde_json::to_value(m).unwrap_or_default();
                *tiles = m.render(depth);
                source.stale = false;
            }
        });
        if done {
            d.ed.commit("Paint tiles");
        }
        self.dirty.panels = true;
    }

    // ---- Sprites ----------------------------------------------------------------------------------------------

    fn sprites(&mut self) {
        let g = self.settings.grid.round();
        let v = vec![
            p::choice(
                "what",
                "One file for each",
                ["Cell of a grid", "Layer", "Frame of the animation"],
                0,
            ),
            p::number("w", "Cell width", g),
            p::number("h", "Cell height", g),
            p::slider("scale", "Enlarge", 1.0, 1.0, 16.0, 1.0, 0),
        ];
        self.ask("Export single sprites", "Choose a folder…", v, |a, v| {
            let (what, w, h, k) = (
                v.index("what"),
                v.num("w") as u32,
                v.num("h") as u32,
                v.num("scale") as u32,
            );
            if what == 0 && (w == 0 || h == 0) {
                return Err("The cells need a size".into());
            }
            a.pick_folder("Where to write the sprites", move |a, dir| {
                let Some((doc, name)) = a.d().map(|d| (d.seen(), d.name.clone())) else {
                    return;
                };
                let whole = a.d().map(|d| d.doc().clone());
                a.job(
                    "Exporting sprites",
                    move |p| {
                        let base = std::path::Path::new(&name)
                            .file_stem()
                            .unwrap_or_default()
                            .to_string_lossy()
                            .into_owned();
                        let list: Vec<(String, Raster)> = match what {
                            0 => mesh::slices(&flatten(&doc), w, h)
                                .into_iter()
                                .map(|((x, y), r)| (format!("{base} {} {}", y + 1, x + 1), r))
                                .collect(),
                            1 => doc
                                .layers
                                .iter()
                                .rev()
                                .map(|l| {
                                    let mut l = (**l).clone();
                                    l.visible = true;
                                    let one = Document {
                                        layers: vec![Arc::new(l.clone())],
                                        ..(*doc).clone()
                                    };
                                    let area =
                                        yarumi_document::edit::layer_bounds(&l, doc.canvas()).intersect(&doc.canvas());
                                    (
                                        format!("{base} {}", l.name),
                                        yarumi_document::composite::flatten_area(&one, area),
                                    )
                                })
                                .filter(|(_, r)| r.width > 0 && r.height > 0)
                                .collect(),
                            _ => {
                                let d = whole.ok_or("The document is gone")?;
                                let n = d.anim.as_ref().map_or(1, |a| a.length);
                                (0..n)
                                    .map(|i| (format!("{base} {:04}", i + 1), yarumi_document::anim::render(&d, i)))
                                    .collect()
                            }
                        };
                        if list.is_empty() {
                            return Err("There is nothing to export".into());
                        }
                        let n = list.len();
                        let mut used = std::collections::HashSet::new();
                        for (i, (name, r)) in list.into_iter().enumerate() {
                            if p.stopped() {
                                return Err("Stopped".into());
                            }
                            p.set(i as f32 / n as f32);
                            let r = if k > 1 { times(&r, k) } else { r };
                            let clean: String = name
                                .chars()
                                .map(|c| {
                                    if "\\/:*?\"<>|".contains(c) || c.is_control() {
                                        '_'
                                    } else {
                                        c
                                    }
                                })
                                .collect();
                            let mut f = dir.join(format!("{clean}.png"));
                            let mut again = 2;
                            // Nothing already there is written over.
                            while f.exists() || !used.insert(f.clone()) {
                                f = dir.join(format!("{clean} ({again}).png"));
                                again += 1;
                            }
                            std::fs::write(&f, png(&r, &doc.color)?).map_err(|e| format!("{}: {e}", f.display()))?;
                        }
                        Ok((n, dir))
                    },
                    |a, (n, dir)| a.say(&format!("{n} sprites written to {}", dir.display())),
                );
            });
            Ok(())
        });
    }
}

/// Every pixel becomes a block of `k` × `k`.
pub fn times(r: &Raster, k: u32) -> Raster {
    let mut o = Raster::new(r.width * k, r.height * k);
    for (i, p) in o.data.iter_mut().enumerate() {
        let i = i as u32;
        *p = r.clamped((i % (r.width * k) / k) as i32, (i / (r.width * k) / k) as i32);
    }
    o
}

/// PNG in sRGB.
pub fn png(r: &Raster, color: &yarumi_document::ColorSpace) -> Result<Vec<u8>, String> {
    let px = crate::film::srgb(r, color)?;
    yarumi_formats::motion::write_png(r.width, r.height, &px)
}

/// Take over what a brush did on a tile layer.
pub fn absorb(l: &Layer, before: &TileMap) -> Option<Tilemap> {
    let mut m = map_of(l)?;
    let LayerKind::Derived { tiles, .. } = &l.kind else {
        return None;
    };
    m.absorb(before, tiles);
    Some(m)
}

#[test]
fn enlarging_keeps_pixels_square() {
    let mut r = Raster::new(2, 1);
    r.data = vec![[1.0; 4], [0.0, 0.0, 0.0, 1.0]];
    let t = times(&r, 3);
    assert_eq!((t.width, t.height), (6, 3));
    assert!(t.data.iter().enumerate().all(|(i, p)| p[0] == f32::from(i % 6 < 3)));
    let (w, h, px) = enlarged(&r, 10);
    assert_eq!((w, h, px.len()), (10, 5, 200));
}
