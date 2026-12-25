//! Reference pictures over and beside the canvas. They are saved with the document and never exported by themselves.

use crate::params::{self as p, Param};
use crate::state::{App, image};
use crate::tools::Drag;
use slint::Image;
use std::sync::Arc;
use yarumi_document::composite::flatten;
use yarumi_document::layer::Reference;
use yarumi_document::transform::Mat3;
use yarumi_document::{ColorSpace, Command, Depth, Document, Layer, LayerKind, Raster, TileMap, edit};
use yarumi_formats::color::{Converter, Rendering};
use yarumi_ui::BoardRow;

type P = (f64, f64);

#[derive(Default)]
pub struct State {
    pictures: Vec<(Arc<Layer>, Image)>,
}

/// Longest edge kept of a reference; it is only looked at.
const EDGE: u32 = 2048;

fn matrix(r: &Reference) -> Mat3 {
    Mat3::translate(r.x, r.y)
        .then_after(&Mat3::rotate(r.angle))
        .then_after(&Mat3::scale(r.scale, r.scale))
        .then_after(&Mat3::translate(-(r.width as f64) / 2.0, -(r.height as f64) / 2.0))
}
/// Where a canvas position lies in the picture, in its pixels.
fn inside(r: &Reference, at: P) -> Option<P> {
    let q = matrix(r).inverse()?.apply(at.0, at.1);
    ((0.0..r.width as f64).contains(&q.0) && (0.0..r.height as f64).contains(&q.1)).then_some(q)
}

/// Rows of pictures starting at `x0`, `y0`, each `cell` high.
fn arrange(list: &mut [Reference], x0: f64, y0: f64, height: f64) {
    let rows = (list.len() as f64).sqrt().ceil().max(1.0);
    let cell = height / rows;
    let across = (list.len() as f64 / rows).ceil() as usize;
    let (mut x, mut y) = (x0, y0);
    for (i, r) in list.iter_mut().enumerate() {
        if i > 0 && i % across.max(1) == 0 {
            (x, y) = (x0, y + cell);
        }
        r.scale = cell * 0.95 / r.height as f64;
        r.angle = 0.0;
        let w = r.width as f64 * r.scale;
        (r.x, r.y) = (x + w / 2.0, y + cell / 2.0);
        r.shown = true;
        x += w + cell * 0.05;
    }
}

/// The canvas and all shown references in one picture.
fn whole(doc: &Document) -> Result<(Raster, ColorSpace), String> {
    let mut area = doc.canvas();
    for r in doc.refs.iter().filter(|r| r.shown) {
        let b = matrix(r).bounds(yarumi_document::Rect::new(0, 0, r.width as i32, r.height as i32));
        area = area.union(&b);
    }
    if area.width() > 30_000 || area.height() > 30_000 {
        return Err("The board is larger than 30000 pixels; move the references closer".into());
    }
    let to_doc =
        Converter::new(&ColorSpace::Srgb, &doc.color, Rendering::RelativeColorimetric).map_err(|e| e.to_string())?;
    let mut out = Document::new(area.width() as u32, area.height() as u32, doc.depth);
    out.color = doc.color.clone();
    let mut l = Layer::new(
        "canvas",
        LayerKind::Raster(TileMap::from_raster(doc.depth, &flatten(doc))),
    );
    l.offset = (-area.x0, -area.y0);
    out.push(l);
    for r in doc.refs.iter().filter(|r| r.shown) {
        let Some(t) = r.layer.tiles() else { continue };
        let mut px = t.to_raster(yarumi_document::Rect::new(0, 0, r.width as i32, r.height as i32));
        to_doc.pixels(&mut px.data);
        let mut l = Layer::new("", LayerKind::Raster(TileMap::from_raster(doc.depth, &px)));
        l.opacity = r.opacity;
        let id = out.push(l);
        let matrix = Mat3::translate(-area.x0 as f64, -area.y0 as f64).then_after(&matrix(r));
        edit::apply(&mut out, Command::Transform { id, matrix }).map_err(|e| e.to_string())?;
    }
    Ok((flatten(&out), out.color))
}

impl App {
    fn refs(&self) -> &[Reference] {
        self.d().map_or(&[], |d| &d.doc().refs)
    }
    pub fn board_params(&self) -> Vec<Param> {
        let mut v = vec![
            p::button("load", "Add pictures…"),
            p::button("paste", "Add from the clipboard"),
        ];
        let list = self.refs();
        if list.is_empty() {
            v.push(p::note(
                "References float over the canvas and beside it. They are saved with the document and never appear in exports.",
            ));
            return v;
        }
        v.push(p::button("tool", "Move, scale and turn them"));
        v.push(p::button("arrange", "Lay them out beside the picture"));
        v.push(p::button("export", "Export picture and board…"));
        for (i, r) in list.iter().enumerate() {
            let open = self.open_groups.contains(&format!("ref{i}"));
            v.push(p::header(&format!("{i}:fold"), &r.layer.name, open));
            v.push(p::toggle(&format!("{i}:shown"), "Shown", r.shown));
            if !open {
                continue;
            }
            v.push(p::percent(&format!("{i}:opacity"), "Opacity", r.opacity));
            v.push(p::slider(
                &format!("{i}:scale"),
                "Size, percent",
                r.scale as f32 * 100.0,
                1.0,
                400.0,
                100.0,
                0,
            ));
            v.push(p::slider(
                &format!("{i}:angle"),
                "Turn",
                r.angle as f32,
                -180.0,
                180.0,
                0.0,
                0,
            ));
            v.push(p::button(&format!("{i}:up"), "Bring to the front"));
            v.push(p::button(&format!("{i}:palette"), "Take its colours as palette"));
            v.push(p::button(&format!("{i}:layer"), "Put into the picture as a layer"));
            v.push(p::button(&format!("{i}:remove"), "Remove"));
        }
        v
    }
    pub fn board_param(&mut self, id: &str, v: f32, done: bool) {
        self.dirty.panels = true;
        self.dirty.overlay = true;
        match id {
            "load" => {
                let pics = crate::files::picture_extensions();
                let all: Vec<&str> = pics.iter().map(String::as_str).collect();
                return self.pick_files("Reference pictures", &[("Pictures", &all)], true, |a, f| {
                    a.job(
                        "Reading references",
                        move |_| {
                            f.iter()
                                .map(|f| {
                                    let e = |e: &dyn std::fmt::Display| format!("{}: {e}", f.display());
                                    let l = yarumi_formats::load(f).map_err(|x| e(&x))?;
                                    let edge = EDGE.min(l.raster.width.max(l.raster.height));
                                    let (w, h, px) =
                                        yarumi_formats::thumbnail(&l.raster, &l.color, edge).map_err(|x| e(&x))?;
                                    let name = f.file_stem().unwrap_or_default().to_string_lossy().into_owned();
                                    Ok((name, crate::colour::raster(w, h, &px)))
                                })
                                .collect::<Result<Vec<_>, String>>()
                        },
                        |a, v| v.into_iter().for_each(|(n, r)| a.add_reference(&n, &r)),
                    );
                });
            }
            "paste" => return self.paste_reference(),
            "tool" => return self.set_tool("board"),
            "arrange" => {
                self.edit_doc("Arrange references", |d| {
                    let (w, h) = (d.width as f64, d.height as f64);
                    arrange(&mut d.refs, w * 1.05, 0.0, h);
                });
                return self.fit_board();
            }
            "export" => {
                let Some((doc, name)) = self.d().map(|d| (d.seen(), d.name.clone())) else {
                    return;
                };
                return self.pick_target(
                    "Export picture and board",
                    &format!("{name} board.png"),
                    "png",
                    move |a, f| {
                        let to = f.clone();
                        a.job(
                            "Exporting the board",
                            move |_| {
                                let (r, c) = whole(&doc)?;
                                std::fs::write(&to, crate::pixels::png(&r, &c)?).map_err(|e| e.to_string())
                            },
                            move |a, ()| a.say(&format!("Written to {}", f.display())),
                        );
                    },
                );
            }
            _ => {}
        }
        let Some((i, what)) = id
            .split_once(':')
            .and_then(|(i, w)| Some((i.parse::<usize>().ok()?, w)))
        else {
            return;
        };
        let Some(r) = self.refs().get(i).cloned() else { return };
        match what {
            "fold" => {
                let k = format!("ref{i}");
                if !self.open_groups.remove(&k) {
                    self.open_groups.insert(k);
                }
            }
            "remove" => self.edit_doc("Remove reference", |d| drop(d.refs.remove(i))),
            "up" => self.edit_doc("Reference to the front", |d| {
                let r = d.refs.remove(i);
                d.refs.push(r);
            }),
            "palette" => {
                let Some(t) = r.layer.tiles() else { return };
                let px = t.to_raster(yarumi_document::Rect::new(0, 0, r.width as i32, r.height as i32));
                let colors = yarumi_document::palette::extract(&px, 12);
                self.edit_doc("Palette from reference", |d| {
                    d.palette = Some(yarumi_document::palette::Palette {
                        name: r.layer.name.clone(),
                        colors: colors.into_iter().map(yarumi_document::palette::byte).collect(),
                        only: false,
                    })
                });
                self.say("The palette is in the Colour panel");
            }
            "layer" => {
                let Some(color) = self.d().map(|d| d.doc().color.clone()) else {
                    return;
                };
                let Some(t) = r.layer.tiles() else { return };
                let mut px = t.to_raster(yarumi_document::Rect::new(0, 0, r.width as i32, r.height as i32));
                match Converter::new(&ColorSpace::Srgb, &color, Rendering::RelativeColorimetric) {
                    Ok(c) => c.pixels(&mut px.data),
                    Err(e) => return self.fail(&e.to_string()),
                }
                self.edit_doc("Reference as layer", |d| {
                    let id = d.push(Layer::new(
                        r.layer.name.clone(),
                        LayerKind::Raster(TileMap::from_raster(d.depth, &px)),
                    ));
                    let _ = edit::apply(d, Command::Transform { id, matrix: matrix(&r) });
                    d.refs.remove(i);
                });
            }
            _ => {
                let what = what.to_string();
                let Some(d) = self.dm() else { return };
                d.ed.edit_live(|doc| {
                    let Some(r) = doc.refs.get_mut(i) else { return };
                    match what.as_str() {
                        "shown" => r.shown = v > 0.5,
                        "opacity" => r.opacity = v / 100.0,
                        "scale" => r.scale = (v as f64 / 100.0).max(0.01),
                        "angle" => r.angle = v as f64,
                        _ => {}
                    }
                });
                if done {
                    d.ed.commit("Change reference");
                }
            }
        }
    }
    /// Show the picture and everything beside it.
    fn fit_board(&mut self) {
        let Some(d) = self.dm() else { return };
        let mut area = d.doc().canvas();
        for r in &d.doc().refs {
            area = area.union(&matrix(r).bounds(yarumi_document::Rect::new(0, 0, r.width as i32, r.height as i32)));
        }
        d.view.fit(area.width() as u32, area.height() as u32);
        d.view.center = ((area.x0 + area.x1) as f64 / 2.0, (area.y0 + area.y1) as f64 / 2.0);
        self.dirty.canvas = true;
        self.dirty.overlay = true;
    }

    /// Pixels in sRGB; placed in the middle of what is seen.
    pub fn add_reference(&mut self, name: &str, r: &Raster) {
        if self.d().is_none() {
            return self.say("Open or make a document first");
        }
        let Some(d) = self.d() else { return };
        let seen = self.canvas_view(d);
        let n = d.doc().refs.len() as f64 * 24.0;
        let (w, h) = (seen[2] - seen[0], seen[3] - seen[1]);
        let one = Reference {
            layer: Arc::new(Layer::new(name, LayerKind::Raster(TileMap::from_raster(Depth::U8, r)))),
            width: r.width,
            height: r.height,
            x: (seen[0] + seen[2]) / 2.0 + n * d.view.zoom.recip(),
            y: (seen[1] + seen[3]) / 2.0 + n * d.view.zoom.recip(),
            scale: (w * 0.4 / r.width as f64).min(h * 0.4 / r.height as f64),
            angle: 0.0,
            opacity: 1.0,
            shown: true,
        };
        self.edit_doc("Add reference", |d| d.refs.push(one));
        self.set_tool("board");
    }

    /// For the canvas: pictures in window units.
    pub fn board_rows(&mut self) -> Vec<BoardRow> {
        let Some(d) = self.docs.get(self.cur) else {
            return Vec::new();
        };
        let list = &d.doc().refs;
        let known = std::mem::take(&mut self.board.pictures);
        let mut now = Vec::new();
        let mut rows = Vec::new();
        for r in list {
            let i = known
                .iter()
                .find(|k| Arc::ptr_eq(&k.0, &r.layer))
                .map(|k| k.1.clone())
                .or_else(|| {
                    let t = r.layer.tiles()?;
                    let px = t.to_raster(yarumi_document::Rect::new(0, 0, r.width as i32, r.height as i32));
                    let b: Vec<u8> = px
                        .data
                        .iter()
                        .flat_map(|p| p.map(|v| (v.clamp(0.0, 1.0) * 255.0 + 0.5) as u8))
                        .collect();
                    Some(image(&b, r.width, r.height))
                });
            let Some(i) = i else { continue };
            now.push((r.layer.clone(), i.clone()));
            if !r.shown {
                continue;
            }
            let c = d.view.to_screen(r.x, r.y);
            let k = r.scale * d.view.zoom / self.scale;
            let (w, h) = (r.width as f64 * k, r.height as f64 * k);
            let side = if d.view.mirror { -1.0 } else { 1.0 };
            rows.push(BoardRow {
                x: (c.0 / self.scale - w / 2.0) as f32,
                y: (c.1 / self.scale - h / 2.0) as f32,
                w: w as f32,
                h: h as f32,
                angle: (side * (r.angle + d.view.angle)) as f32,
                opacity: r.opacity,
                picture: i,
                mirrored: d.view.mirror,
            });
        }
        self.board.pictures = now;
        rows
    }

    /// The colour of a reference under a canvas position, in sRGB.
    pub fn reference_color(&self, at: P) -> Option<[f32; 3]> {
        self.refs().iter().rev().filter(|r| r.shown).find_map(|r| {
            let q = inside(r, at)?;
            let c = r.layer.tiles()?.get(q.0 as i32, q.1 as i32);
            (c[3] > 0.5).then_some([c[0], c[1], c[2]])
        })
    }
    /// Corners of a reference on the canvas.
    pub fn board_corners(r: &Reference) -> [P; 4] {
        let (w, h) = (r.width as f64, r.height as f64);
        [(0.0, 0.0), (w, 0.0), (w, h), (0.0, h)].map(|q| matrix(r).apply(q.0, q.1))
    }
    pub fn board_down(&mut self, at: P, ctrl: bool) {
        let reach = self.reach(12.0);
        let hit = self
            .refs()
            .iter()
            .enumerate()
            .rev()
            .filter(|(_, r)| r.shown)
            .find_map(|(i, r)| {
                let corner = App::board_corners(r)
                    .iter()
                    .any(|c| (c.0 - at.0).hypot(c.1 - at.1) < reach);
                (corner || inside(r, at).is_some()).then_some((i, corner))
            });
        if let Some((i, corner)) = hit {
            self.tool.drag = Drag::Board {
                i,
                part: if ctrl { 2 } else { u8::from(corner) },
                from: at,
                was: Box::new(self.refs()[i].clone()),
            };
        }
    }
    pub fn board_drag(&mut self, to: P, shift: bool) {
        let Drag::Board { i, part, from, was } = &self.tool.drag else {
            return;
        };
        let (i, mut r) = (*i, (**was).clone());
        let c = (r.x, r.y);
        let v = |p: P| (p.0 - c.0, p.1 - c.1);
        let (a, b) = (v(*from), v(to));
        match part {
            0 => (r.x, r.y) = (r.x + to.0 - from.0, r.y + to.1 - from.1),
            1 => r.scale = (r.scale * b.0.hypot(b.1) / a.0.hypot(a.1).max(1e-6)).clamp(0.005, 100.0),
            _ => {
                r.angle += (b.1.atan2(b.0) - a.1.atan2(a.0)).to_degrees();
                if shift {
                    r.angle = (r.angle / 15.0).round() * 15.0;
                }
                r.angle = (r.angle + 180.0).rem_euclid(360.0) - 180.0;
            }
        }
        if let Some(d) = self.dm() {
            d.ed.edit_live(|doc| {
                if let Some(x) = doc.refs.get_mut(i) {
                    *x = r;
                }
            });
        }
        self.dirty.overlay = true;
        self.dirty.panels = true;
    }
}

#[test]
fn references_are_found_laid_out_and_exported_only_on_request() {
    let mut px = Raster::new(40, 20);
    px.data.fill([1.0, 0.0, 0.0, 1.0]);
    let r = Reference {
        layer: Arc::new(Layer::new("r", LayerKind::Raster(TileMap::from_raster(Depth::U8, &px)))),
        width: 40,
        height: 20,
        x: 100.0,
        y: 50.0,
        scale: 2.0,
        angle: 90.0,
        opacity: 1.0,
        shown: true,
    };
    assert!(inside(&r, (100.0, 85.0)).is_some(), "turned upright it is 80 high");
    assert!(inside(&r, (135.0, 50.0)).is_none());
    let mut d = Document::new(60, 60, Depth::U8);
    d.push(Layer::new("w", LayerKind::Fill([1.0; 4])));
    d.refs = vec![r.clone(), r];
    let plain = flatten(&d);
    assert!(plain.data.iter().all(|p| *p == [1.0; 4]), "never in the picture itself");
    arrange(&mut d.refs, 63.0, 0.0, 60.0);
    assert!(d.refs.iter().all(|r| r.x > 63.0 && r.angle == 0.0));
    let (all, _) = whole(&d).unwrap();
    assert!(all.width > 63 && all.height >= 60);
    assert_eq!(all.clamped(30, 30), [1.0; 4]);
    assert_eq!(
        all.clamped(d.refs[0].x as i32, d.refs[0].y as i32),
        [1.0, 0.0, 0.0, 1.0]
    );
}
