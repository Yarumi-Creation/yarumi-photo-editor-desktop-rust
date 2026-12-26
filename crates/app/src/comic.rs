//! Comic pages in the window: page strip, panels, bubbles, tones and lines, and books as PDF or CBZ.

use crate::dialogs::Dialog;
use crate::params::{self as p, Param};
use crate::state::{App, image};
use crate::tools::Drag;
use slint::Image;
use std::collections::HashMap;
use std::sync::Arc;
use yarumi_document::book::{self, Book};
use yarumi_document::layer::Source;
use yarumi_document::transform::Mat3;
use yarumi_document::{Command, Depth, Document, Layer, LayerId, LayerKind, TileMap};
use yarumi_formats::pages::{self, Layout, Page};
use yarumi_ui::PageRow;
use yarumi_vector::comic::{BUBBLE, Balloon, Bubble, LAYOUTS, LINES, Lines, PANELS, Panels, TONE, TONES, Tone};
use yarumi_vector::text::TextSpec;

type P = (f64, f64);

#[derive(Default)]
pub struct State {
    pictures: HashMap<(u64, LayerId), (Arc<Layer>, Image)>,
}

/// Name, width and height in millimetres, bleed, margin.
const PAPERS: [(&str, f64, f64, f64, f64); 7] = [
    ("Manga manuscript, B4", 257.0, 364.0, 5.0, 18.0),
    ("Book, B5", 182.0, 257.0, 3.0, 12.0),
    ("A4", 210.0, 297.0, 3.0, 12.0),
    ("A5", 148.0, 210.0, 3.0, 10.0),
    ("American comic", 168.0, 260.0, 3.2, 10.0),
    ("Webtoon strip, 800 × 5000 pixels", 0.0, 0.0, 0.0, 0.0),
    ("Square, 2000 × 2000 pixels", 0.0, 0.0, 0.0, 0.0),
];
const SHEETS: [&str; 5] = [
    "Panels",
    "Empty page",
    "Character sheet",
    "Thumbnail sketches, 6 to a page",
    "Thumbnail sketches, 12 to a page",
];

fn spec<T: serde::de::DeserializeOwned>(s: &Source) -> Option<T> {
    serde_json::from_value(s.spec.clone()).ok()
}
fn derived(name: &str, kind: &str, spec: &impl serde::Serialize, xform: Mat3) -> Layer {
    let source = Source {
        kind: kind.into(),
        spec: serde_json::to_value(spec).unwrap_or_default(),
        xform,
        stale: true,
        art: None,
        drawn: Default::default(),
    };
    let tiles = TileMap::default();
    Layer::new(name, LayerKind::Derived { source, tiles })
}

/// The layers above the drawing for a kind of page.
fn furniture(kind: usize, layout: usize, w: f64, h: f64, margin: f64) -> Vec<Layer> {
    let gap = (w.min(h) * 0.02).round();
    let sheet = |cols: usize, rows: usize| {
        let mut p = Panels::layout(0, (w, h), margin, gap);
        let (cw, ch) = (
            (w - 2.0 * margin - gap * (cols - 1) as f64) / cols as f64,
            (h - 2.0 * margin - gap * (rows - 1) as f64) / rows as f64,
        );
        p.panels = (0..cols * rows)
            .map(|i| {
                let (x, y) = (
                    margin + (i % cols) as f64 * (cw + gap),
                    margin + (i / cols) as f64 * (ch + gap),
                );
                vec![[x, y], [x + cw, y], [x + cw, y + ch], [x, y + ch]]
            })
            .collect();
        p.border = (w as f32 / 500.0).max(1.0);
        p
    };
    match kind {
        0 => vec![derived(
            "Panels",
            PANELS,
            &Panels::layout(layout, (w, h), margin, gap),
            Mat3::IDENTITY,
        )],
        2 => {
            let mut p = sheet(1, 1);
            let (iw, ih) = (w - 2.0 * margin, h - 2.0 * margin);
            // Three views above, faces and colours below.
            let cells = [
                ("Front", 0.0, 0.0, 1.0 / 3.0, 0.62),
                ("Side", 1.0 / 3.0, 0.0, 1.0 / 3.0, 0.62),
                ("Back", 2.0 / 3.0, 0.0, 1.0 / 3.0, 0.62),
                ("Expressions", 0.0, 0.62, 0.62, 0.38),
                ("Colours and notes", 0.62, 0.62, 0.38, 0.38),
            ]
            .map(|(n, x, y, cw, ch)| (n, margin + x * iw, margin + y * ih, cw * iw - gap, ch * ih - gap));
            p.panels = cells
                .iter()
                .map(|(_, x, y, cw, ch)| vec![[*x, *y], [x + cw, *y], [x + cw, y + ch], [*x, y + ch]])
                .collect();
            let size = (h as f32 / 60.0).max(8.0);
            let mut v = vec![derived("Areas", PANELS, &p, Mat3::IDENTITY)];
            v.extend(cells.map(|(n, x, y, ..)| {
                let t = TextSpec {
                    text: n.into(),
                    size,
                    ..Default::default()
                };
                derived(
                    n,
                    yarumi_vector::TEXT,
                    &t,
                    Mat3::translate(x + gap, y + gap + size as f64),
                )
            }));
            v
        }
        3 => vec![derived("Frames", PANELS, &sheet(2, 3), Mat3::IDENTITY)],
        4 => vec![derived("Frames", PANELS, &sheet(3, 4), Mat3::IDENTITY)],
        _ => Vec::new(),
    }
}

/// Put `new` on the page shown, above everything on it.
fn on_page(d: &mut Document, new: Vec<Layer>) {
    for mut l in new {
        d.assign_ids(&mut l);
        let page = d.book.as_ref().and_then(|b| b.pages.get(b.current).copied());
        match page.and_then(|p| d.layer_mut(p)).map(|g| &mut g.kind) {
            Some(LayerKind::Group(list)) => list.push(Arc::new(l)),
            _ => d.layers.push(Arc::new(l)),
        }
    }
}

impl App {
    fn book(&self) -> Option<&Book> {
        self.d()?.doc().book.as_ref()
    }
    /// Groups of pages that are not shown.
    pub fn other_pages(doc: &Document) -> Vec<LayerId> {
        doc.book.as_ref().map_or(Vec::new(), |b| {
            let now = b.pages.get(b.current);
            b.pages.iter().copied().filter(|p| Some(p) != now).collect()
        })
    }

    pub fn page_params(&self) -> Vec<Param> {
        let Some(b) = self.book() else {
            return vec![p::button("add", "Make this page one"), p::button("new", "New comic…")];
        };
        vec![
            p::button("add", "Add page…"),
            p::button("back", "Earlier"),
            p::button("on", "Later"),
            p::button("remove", "Delete page"),
            p::toggle("rtl", "Right to left", b.right_to_left),
        ]
    }
    pub fn page_param(&mut self, id: &str, v: f32) {
        match id {
            "add" => self.command("page-add"),
            "new" => self.command("page-new"),
            "back" => self.command("page-earlier"),
            "on" => self.command("page-later"),
            "remove" => self.command("page-remove"),
            "rtl" => self.edit_doc("Reading direction", |d| {
                if let Some(b) = &mut d.book {
                    b.right_to_left = v > 0.5;
                }
            }),
            _ => {}
        }
    }
    pub fn page_rows(&mut self) -> Vec<PageRow> {
        let Some((uid, doc, lut)) = self
            .d()
            .and_then(|d| Some((d.uid, d.doc().clone(), d.lut.as_ref()?.2.clone())))
        else {
            return Vec::new();
        };
        let Some(b) = &doc.book else { return Vec::new() };
        let mut old = Vec::new();
        let rows = b
            .pages
            .iter()
            .enumerate()
            .map(|(i, id)| {
                let l = doc.layers.iter().find(|l| l.id == *id);
                let got = self.comic.pictures.get(&(uid, *id));
                // Being shown is not a change of the page.
                let same = |a: &Arc<Layer>, b: &Arc<Layer>| {
                    Arc::ptr_eq(a, b)
                        || a.children().len() == b.children().len()
                            && a.children().iter().zip(b.children()).all(|(a, b)| Arc::ptr_eq(a, b))
                };
                if let Some(l) = l
                    && got.is_none_or(|g| !same(&g.0, l))
                {
                    old.push((i, l.clone()));
                }
                PageRow {
                    name: format!("{}", i + 1).into(),
                    picture: got.map(|g| g.1.clone()).unwrap_or_default(),
                    selected: i == b.current,
                }
            })
            .collect();
        let live = self.d().is_some_and(|d| d.ed.is_live());
        if !old.is_empty() && !live && !self.running.contains("pages") {
            self.quiet(
                "pages",
                move || {
                    old.into_iter()
                        .map(|(i, l)| {
                            let o = crate::panels::overview(&book::page(&doc, i), &lut);
                            (l, o.width, o.height, o.small)
                        })
                        .collect::<Vec<_>>()
                },
                move |a, v| {
                    for (l, w, h, px) in v {
                        a.comic.pictures.insert((uid, l.id), (l, image(&px, w, h)));
                    }
                    let open: Vec<u64> = a.docs.iter().map(|d| d.uid).collect();
                    a.comic.pictures.retain(|k, _| open.contains(&k.0));
                    a.dirty.panels = true;
                },
            );
        }
        rows
    }
    /// Turn to a page and select its drawing.
    pub fn go_page(&mut self, i: usize) {
        self.tool_cancel();
        let Some(d) = self.dm() else { return };
        d.ed.patch(|doc| book::go(doc, i));
        let first = d.doc().book.as_ref().and_then(|b| {
            let g = d.doc().layer(*b.pages.get(b.current)?)?;
            let paint = g
                .children()
                .iter()
                .rev()
                .find(|l| matches!(l.kind, LayerKind::Raster(_)));
            Some(paint.or(g.children().last()).map_or(g.id, |l| l.id))
        });
        d.selected = first.into_iter().collect();
        self.dirty.canvas = true;
        self.dirty.panels = true;
        self.dirty.overlay = true;
    }

    pub fn page_command(&mut self, id: &str) {
        self.dirty.canvas = true;
        self.dirty.panels = true;
        let now = self.book().map_or(0, |b| b.current);
        match id {
            "page-new" => self.new_comic(),
            "page-show" => {
                self.below = if self.below == "pages" { "" } else { "pages" };
                self.set_workspace("paint");
            }
            "page-add" if self.book().is_none() => {
                self.edit_doc("Pages", |d| {
                    book::add_page(d);
                });
                self.below = "pages";
                self.set_workspace("paint");
                self.go_page(0);
            }
            "page-add" => self.add_page_dialog(),
            "page-earlier" | "page-later" => {
                let to = if id == "page-later" {
                    now + 1
                } else {
                    now.wrapping_sub(1)
                };
                self.edit_doc("Move page", |d| {
                    if let Some(b) = d.book.as_mut().filter(|b| to < b.pages.len()) {
                        b.pages.swap(now, to);
                        b.current = to;
                    }
                });
            }
            "page-remove" => {
                let Some(b) = self.book() else { return };
                if b.pages.len() < 2 {
                    return self.say("A comic keeps at least one page");
                }
                let page = b.pages[now];
                self.edit_doc("Delete page", |d| {
                    d.layers.retain(|l| l.id != page);
                    if let Some(b) = &mut d.book {
                        b.pages.remove(now);
                    }
                    book::go(d, now.min(d.book.as_ref().map_or(1, |b| b.pages.len()) - 1));
                });
                self.go_page(self.book().map_or(0, |b| b.current));
            }
            "page-setup" => self.page_setup(),
            "page-pdf" => self.export_book(true),
            "page-cbz" => self.export_book(false),
            "comic-panels" => {
                let v = vec![p::choice("layout", "Arrangement", LAYOUTS, 4)];
                self.ask("Panels", "Add", v, |a, v| {
                    let (w, h, m) = a.page_box();
                    let l = furniture(0, v.index("layout"), w, h, m);
                    a.edit_doc("Add panels", |d| on_page(d, l));
                    a.set_tool("panel-cut");
                    a.refresh_sources();
                    Ok(())
                });
            }
            "comic-focus" | "comic-speed" => {
                let r = self.d().map(|d| {
                    let doc = d.doc();
                    let c = doc.canvas();
                    doc.selection.as_ref().map_or(c, |s| s.bounds().intersect(&c))
                });
                let Some(r) = r else { return };
                let focus = id == "comic-focus";
                let l = Lines::new(focus, r.width() as f64, r.height() as f64);
                let name = if focus { "Focus lines" } else { "Speed lines" };
                let new = self.add_derived(name, LINES, &l, Mat3::translate(r.x0 as f64, r.y0 as f64));
                self.mask_by_selection(new);
            }
            "comic-tone" => {
                let dpi = self.d().map_or(300.0, |d| d.doc().dpi) as f64;
                let t = Tone {
                    pattern: 0,
                    cell: (dpi / 60.0).max(4.0) * 1.5,
                    angle: 45.0,
                    density: 0.3,
                    fade: None,
                    color: [0.0, 0.0, 0.0, 1.0],
                };
                let new = self.add_derived("Screentone", TONE, &t, Mat3::IDENTITY);
                self.mask_by_selection(new);
                self.say("Change the tone in the Properties panel; its mask decides where it shows");
            }
            _ => tracing::error!("command {id} is not connected"),
        }
    }
    fn mask_by_selection(&mut self, id: Option<LayerId>) {
        let sel = self.d().and_then(|d| d.doc().selection.clone());
        if let (Some(id), Some(s)) = (id, sel) {
            self.exec(Command::SetMask(id, Some(yarumi_document::Mask::new(s))));
        }
    }
    /// Width, height and the distance of panels from the edge.
    fn page_box(&self) -> (f64, f64, f64) {
        let Some(d) = self.d() else { return (1.0, 1.0, 0.0) };
        let (w, h) = (d.doc().width as f64, d.doc().height as f64);
        let m = self.book().map_or(0.0, |b| (b.bleed + b.margin) as f64);
        (w, h, if m > 0.0 { m } else { w.min(h) * 0.04 })
    }

    fn new_comic(&mut self) {
        let v = vec![
            p::text("name", "Title", "Comic"),
            p::choice("paper", "Page", PAPERS.iter().map(|p| p.0), 0),
            p::choice("dpi", "Resolution", ["150 dpi", "300 dpi", "350 dpi", "600 dpi"], 1),
            p::slider("n", "Pages", 4.0, 1.0, 64.0, 4.0, 0),
            p::choice("what", "Every page", SHEETS, 0),
            p::choice("layout", "Panels", LAYOUTS, 4),
            p::toggle("rtl", "Reads from right to left", true),
            p::note("Bleed and margins come with the paper and can be changed in Pages, Page setup."),
        ];
        self.ask("New comic", "Create", v, |a, v| {
            let (_, mw, mh, bleed, margin) = PAPERS[v.index("paper").min(PAPERS.len() - 1)];
            let dpi = [150.0, 300.0, 350.0, 600.0][v.index("dpi").min(3)];
            let px = |mm: f64| (mm / 25.4 * dpi).round();
            let (w, h) = match v.index("paper") {
                5 => (800.0, 5000.0),
                6 => (2000.0, 2000.0),
                _ => (px(mw + 2.0 * bleed), px(mh + 2.0 * bleed)),
            };
            let (bleed, margin) = (px(bleed), px(margin));
            let mut d = Document::new(w as u32, h as u32, Depth::U8);
            d.dpi = dpi as f32;
            d.push(Layer::new("Paper", LayerKind::Fill([1.0; 4])));
            d.push(Layer::new("Drawing", LayerKind::Raster(TileMap::default())));
            let edge = if margin > 0.0 { bleed + margin } else { w * 0.04 };
            for i in 0..v.num("n").max(1.0) as usize {
                book::add_page(&mut d);
                on_page(&mut d, furniture(v.index("what"), v.index("layout"), w, h, edge));
                if let Some(b) = d.book.as_mut().filter(|_| i == 0) {
                    (b.right_to_left, b.bleed, b.margin) = (v.on("rtl"), bleed as f32, margin as f32);
                }
            }
            book::go(&mut d, 0);
            let name = v.text("name");
            a.add_doc(d, if name.trim().is_empty() { "Comic" } else { name.trim() });
            a.below = "pages";
            a.set_workspace("paint");
            a.go_page(0);
            a.refresh_sources();
            Ok(())
        });
    }
    fn add_page_dialog(&mut self) {
        let v = vec![
            p::choice("what", "Page", SHEETS, 0),
            p::choice("layout", "Panels", LAYOUTS, 4),
        ];
        self.ask("Add a page", "Add", v, |a, v| {
            let (w, h, m) = a.page_box();
            let l = furniture(v.index("what"), v.index("layout"), w, h, m);
            a.edit_doc("Add page", |d| {
                book::add_page(d);
                on_page(d, l);
            });
            let now = a.book().map_or(0, |b| b.current);
            a.go_page(now);
            a.refresh_sources();
            Ok(())
        });
    }
    fn page_setup(&mut self) {
        let Some((b, dpi)) = self.book().cloned().zip(self.d().map(|d| d.doc().dpi)) else {
            return self.say("This document has no pages yet; Pages, Add page makes this one the first");
        };
        let mm = move |px: f32| format!("{:.1}", px / dpi * 25.4);
        let v = vec![
            p::text("bleed", "Bleed, mm", &mm(b.bleed)),
            p::text("margin", "Margin, mm", &mm(b.margin)),
            p::toggle("rtl", "Reads from right to left", b.right_to_left),
            p::note("The bleed is cut off after printing; the margin keeps text away from the cut."),
        ];
        self.ask("Page setup", "Use", v, move |a, v| {
            let px = |id: &str| {
                let v: f32 = v.text(id).trim().replace(',', ".").parse().ok()?;
                (0.0..200.0).contains(&v).then_some(v / 25.4 * dpi)
            };
            let (Some(bleed), Some(margin)) = (px("bleed"), px("margin")) else {
                return Err("Write bleed and margin in millimetres, from 0 to 200".into());
            };
            let rtl = v.on("rtl");
            a.edit_doc("Page setup", |d| {
                if let Some(b) = &mut d.book {
                    (b.bleed, b.margin, b.right_to_left) = (bleed, margin, rtl);
                }
            });
            Ok(())
        });
    }
    /// Cut and margin of the page, for the canvas.
    pub fn page_lines(&self) -> Vec<Vec<P>> {
        let (Some(b), Some(d)) = (self.book(), self.d()) else {
            return Vec::new();
        };
        let (w, h) = (d.doc().width as f64, d.doc().height as f64);
        [b.bleed, b.bleed + b.margin]
            .into_iter()
            .filter(|v| *v > 0.0)
            .map(|v| {
                let v = v as f64;
                vec![(v, v), (w - v, v), (w - v, h - v), (v, h - v), (v, v)]
            })
            .collect()
    }

    fn export_book(&mut self, pdf: bool) {
        let Some((doc, name)) = self.d().map(|d| (d.doc().clone(), d.name.clone())) else {
            return;
        };
        let n = doc.book.as_ref().map_or(1, |b| b.pages.len());
        let base = std::path::Path::new(&name)
            .file_stem()
            .unwrap_or_default()
            .to_string_lossy()
            .into_owned();
        let mut v = vec![
            p::text("title", "Title", &base),
            p::choice("kind", "Pictures", ["JPEG, small", "Lossless, large"], 0),
            p::slider("quality", "JPEG quality", 92.0, 30.0, 100.0, 92.0, 0),
            p::slider("scale", "Size, percent", 100.0, 10.0, 100.0, 100.0, 0),
        ];
        let bleed = doc.book.as_ref().map_or(0.0, |b| b.bleed);
        if bleed > 0.0 {
            v.push(p::toggle("cut", "Leave out the bleed", !pdf));
            v.push(p::note("For printing keep the bleed; the PDF says where to cut."));
        }
        let title = if pdf {
            "Export pages as PDF"
        } else {
            "Export pages as CBZ"
        };
        let d = Dialog::new(title, "Export…", v, move |a, v| {
            let (title, lossless, q, k) = (
                v.text("title").trim().to_string(),
                v.index("kind") == 1,
                v.num("quality") as u8,
                v.num("scale") / 100.0,
            );
            let cut = v.on("cut");
            let doc = doc.clone();
            let ext = if pdf { "pdf" } else { "cbz" };
            a.pick_target(
                if pdf { "Export as PDF" } else { "Export as CBZ" },
                &format!("{base}.{ext}"),
                ext,
                move |a, f| {
                    let cache = a.dev.cache.clone();
                    let to = f.clone();
                    a.job(
                        "Exporting pages",
                        move |w| {
                            let mut doc = (*doc).clone();
                            crate::develop::finish(&mut doc, &cache);
                            let rtl = doc.book.as_ref().is_some_and(|b| b.right_to_left);
                            let one = |i: usize| -> Result<(u32, u32, Vec<u8>), String> {
                                if w.stopped() {
                                    return Err("Stopped".into());
                                }
                                w.set(i as f32 / n as f32);
                                let d = book::page(&doc, i);
                                let c = d.canvas();
                                let area = if cut { c.grow(-(bleed.round() as i32)) } else { c };
                                let r = yarumi_document::composite::flatten_area(&d, area);
                                let r = crate::film::scaled(r, k, false);
                                // Paper is white where nothing was drawn.
                                let px = crate::film::srgb(&r, &d.color)?;
                                let rgb = px
                                    .as_chunks::<4>()
                                    .0
                                    .iter()
                                    .flat_map(|p| {
                                        let a = p[3] as u32;
                                        [p[0], p[1], p[2]].map(|v| ((v as u32 * a + 255 * (255 - a) + 127) / 255) as u8)
                                    })
                                    .collect();
                                Ok((r.width, r.height, rgb))
                            };
                            let data = if pdf {
                                let l = Layout {
                                    title,
                                    dpi: doc.dpi * k,
                                    bleed: if cut { 0.0 } else { bleed * k },
                                    right_to_left: rtl,
                                    quality: (!lossless).then_some(q),
                                };
                                pages::pdf(n, &l, |i| {
                                    let (width, height, rgb) = one(i)?;
                                    Ok(Page { width, height, rgb })
                                })?
                            } else {
                                let mut v = Vec::new();
                                for i in 0..n {
                                    let (w, h, rgb) = one(i)?;
                                    v.push(pages::picture(w, h, &rgb, (!lossless).then_some(q))?);
                                }
                                pages::cbz(&title, rtl, v)?
                            };
                            yarumi_formats::write_file(&to, &data, true).map_err(|e| e.to_string())
                        },
                        move |a, ()| a.say(&format!("{n} pages written to {}", f.display())),
                    );
                },
            );
            Ok(())
        });
        self.show(d);
    }

    // ---- Tools ------------------------------------------------------------------------------------------------

    /// A line dragged across panels divides them.
    pub fn cut_panels(&mut self, a: P, b: P) {
        let is = |l: &Layer| matches!(&l.kind, LayerKind::Derived { source, .. } if source.kind == PANELS);
        let Some(d) = self.d() else { return };
        // The selected panels, or those on the page shown.
        let shown = App::other_pages(d.doc());
        let found = d.layer().filter(|l| is(l)).cloned().or_else(|| {
            d.doc()
                .layers
                .iter()
                .filter(|l| !shown.contains(&l.id))
                .flat_map(|l| {
                    if l.children().is_empty() {
                        vec![l]
                    } else {
                        l.children().iter().collect()
                    }
                })
                .find(|l| is(l))
                .map(|l| (**l).clone())
        });
        let Some(l) = found else {
            return self.say("There are no panels on this page; Pages, Add panels makes some");
        };
        let LayerKind::Derived { source, .. } = &l.kind else {
            return;
        };
        let (Some(mut s), Some(inv)) = (spec::<Panels>(source), source.xform.inverse()) else {
            return;
        };
        let to = |p: P| {
            let q = inv.apply(p.0 - l.offset.0 as f64, p.1 - l.offset.1 as f64);
            [q.0, q.1]
        };
        if !s.cut(to(a), to(b), self.tool.opt("panel-gap") as f64) {
            return self.say("Drag a line all the way through a panel to divide it");
        }
        self.set_spec(l.id, source.clone(), &s, true);
    }
    pub fn bubble_down(&mut self, at: P) {
        // The tip of the selected bubble's tail can be dragged.
        let r = self.reach(10.0);
        if let Some(q) = self.tail()
            && (q.0 - at.0).hypot(q.1 - at.1) < r
        {
            self.tool.drag = Drag::Tail;
            return;
        }
        self.tool.drag = Drag::Span { from: at, to: at };
    }
    /// The tail's tip on the canvas.
    pub fn tail(&self) -> Option<P> {
        let l = self.d()?.layer()?;
        let LayerKind::Derived { source, .. } = &l.kind else {
            return None;
        };
        if source.kind != BUBBLE {
            return None;
        }
        let b: Bubble = spec(source)?;
        let t = b.tail.unwrap_or([0.0, b.h * 0.9]);
        let q = source.xform.apply(t[0], t[1]);
        Some((q.0 + l.offset.0 as f64, q.1 + l.offset.1 as f64))
    }
    pub fn drag_tail(&mut self, to: P, done: bool) {
        let Some(l) = self.d().and_then(|d| d.layer()).cloned() else {
            return;
        };
        let LayerKind::Derived { source, .. } = &l.kind else {
            return;
        };
        let (Some(mut b), Some(inv)) = (spec::<Bubble>(source), source.xform.inverse()) else {
            return;
        };
        let q = inv.apply(to.0 - l.offset.0 as f64, to.1 - l.offset.1 as f64);
        // Dropped inside: no tail.
        let inside = (q.0 / b.w * 2.0).hypot(q.1 / b.h * 2.0) < 0.8;
        b.tail = (!inside).then_some([q.0, q.1]);
        self.set_spec(l.id, source.clone(), &b, done);
        self.dirty.overlay = true;
    }
    pub fn place_bubble(&mut self, a: P, b: P) {
        let (w, h) = ((a.0 - b.0).abs(), (a.1 - b.1).abs());
        let shape = Balloon::ALL[(self.tool.opt("balloon") as usize).min(Balloon::ALL.len() - 1)].0;
        let mut s = Bubble::new(shape, w, h, (h as f32 / 6.0).clamp(6.0, 400.0));
        s.text.text = "Text".into();
        // Words lie over everything else on the page.
        if let Some(d) = self.dm()
            && let Some(b) = &d.doc().book
            && let Some(top) = b
                .pages
                .get(b.current)
                .and_then(|p| d.doc().layer(*p)?.children().last())
        {
            d.selected = vec![top.id];
        }
        self.add_derived(
            "Speech bubble",
            BUBBLE,
            &s,
            Mat3::translate((a.0 + b.0) / 2.0, (a.1 + b.1) / 2.0),
        );
        self.say("Write the text in the Properties panel; drag the end of the tail to point it");
    }

    // ---- Properties -------------------------------------------------------------------------------------------

    pub fn comic_params(source: &Source) -> Option<(&'static str, Vec<Param>)> {
        let c = |c: [f32; 4]| [c[0], c[1], c[2]];
        match source.kind.as_str() {
            PANELS => {
                let s: Panels = spec(source)?;
                Some((
                    "Panels",
                    vec![
                        p::note(&format!(
                            "{} panels. Drag with the Panel knife to divide them.",
                            s.panels.len()
                        )),
                        p::slider("c-border", "Border", s.border, 0.0, 40.0, 4.0, 1),
                        p::color("c-color", "Border colour", c(s.color)),
                        p::toggle("c-paper", "Cover what is outside", s.paper.is_some()),
                    ],
                ))
            }
            BUBBLE => {
                let s: Bubble = spec(source)?;
                let i = Balloon::ALL.iter().position(|b| b.0 == s.shape).unwrap_or(0);
                Some((
                    "Speech bubble",
                    vec![
                        p::multiline("c-text", "Text", &s.text.text),
                        p::choice("c-shape", "Shape", Balloon::ALL.iter().map(|b| b.1), i),
                        crate::panels::font_choice("c-font", &s.text.font),
                        p::slider("c-size", "Text size", s.text.size, 4.0, 300.0, 36.0, 0),
                        p::color("c-ink", "Text colour", text_color(&s.text)),
                        p::slider("c-w", "Width", s.w as f32, 10.0, 4000.0, 400.0, 0),
                        p::slider("c-h", "Height", s.h as f32, 10.0, 4000.0, 250.0, 0),
                        p::toggle("c-tail", "Tail", s.tail.is_some()),
                        p::slider("c-tw", "Tail width", s.tail_width as f32, 1.0, 400.0, 40.0, 0),
                        p::slider("c-line", "Outline", s.line, 0.0, 40.0, 4.0, 1),
                        p::color("c-color", "Outline colour", c(s.color)),
                        p::color("c-fill", "Bubble colour", c(s.fill)),
                    ],
                ))
            }
            LINES => {
                let s: Lines = spec(source)?;
                let mut v = vec![
                    p::slider("c-count", "Lines", s.count as f32, 3.0, 600.0, 160.0, 0),
                    p::slider("c-width", "Thickness", s.width as f32, 0.5, 100.0, 5.0, 1),
                    p::percent("c-wild", "Unevenness", s.wild as f32),
                    p::color("c-color", "Colour", c(s.color)),
                    p::button("c-seed", "Another arrangement"),
                ];
                if s.focus {
                    let k = |i: usize, of: f64| (s.center[i] / of.max(1.0) * 100.0) as f32;
                    v.push(p::slider("c-cx", "Middle, across", k(0, s.size.0), 0.0, 100.0, 50.0, 0));
                    v.push(p::slider("c-cy", "Middle, down", k(1, s.size.1), 0.0, 100.0, 50.0, 0));
                    let f = (s.free.0 / s.size.0.max(1.0) * 100.0) as f32;
                    v.push(p::slider("c-free", "Free area", f, 0.0, 100.0, 28.0, 0));
                } else {
                    v.push(p::slider("c-angle", "Direction", s.angle as f32, -180.0, 180.0, 0.0, 0));
                }
                Some((if s.focus { "Focus lines" } else { "Speed lines" }, v))
            }
            TONE => {
                let s: Tone = spec(source)?;
                Some((
                    "Screentone",
                    vec![
                        p::choice("c-pattern", "Pattern", TONES, s.pattern as usize),
                        p::slider("c-cell", "Spacing", s.cell as f32, 2.0, 100.0, 8.0, 1),
                        p::slider("c-angle", "Angle", s.angle as f32, 0.0, 180.0, 45.0, 0),
                        p::percent("c-density", "Darkness", s.density as f32),
                        p::toggle("c-fade", "Fade towards the bottom", s.fade.is_some()),
                        p::percent("c-to", "Fade to", s.fade.map_or(0.0, |f| f.0 as f32)),
                        p::color("c-color", "Colour", c(s.color)),
                    ],
                ))
            }
            yarumi_document::tilemap::KIND => Some((
                "Tiles",
                vec![p::note(
                    "Tiles are chosen and placed in the Studio panel of the Painting Studio.",
                )],
            )),
            _ => None,
        }
    }

    #[allow(clippy::too_many_arguments)] // the same values as every properties panel gets
    pub fn comic_param(
        &mut self,
        id: LayerId,
        source: Source,
        what: &str,
        v: f32,
        t: &str,
        color: Option<[f32; 3]>,
        done: bool,
    ) {
        let on = v > 0.5;
        let put = |c: &mut [f32; 4]| {
            if let Some(n) = color {
                c[..3].copy_from_slice(&n);
            }
        };
        match source.kind.as_str() {
            PANELS => {
                let Some(mut s) = spec::<Panels>(&source) else { return };
                match what {
                    "c-border" => s.border = v,
                    "c-color" => put(&mut s.color),
                    "c-paper" => s.paper = on.then_some([1.0; 4]),
                    _ => return,
                }
                self.set_spec(id, source, &s, done);
            }
            BUBBLE => {
                let Some(mut s) = spec::<Bubble>(&source) else { return };
                match what {
                    "c-text" => s.text.text = t.into(),
                    "c-shape" => s.shape = Balloon::ALL[(v as usize).min(Balloon::ALL.len() - 1)].0,
                    "c-font" => s.text.font = crate::panels::font_at(v),
                    "c-size" => s.text.size = v,
                    "c-ink" => {
                        if let Some(n) = color {
                            s.text.fill = yarumi_vector::Paint::Solid([n[0], n[1], n[2], 1.0]);
                        }
                    }
                    "c-w" => s.w = v as f64,
                    "c-h" => s.h = v as f64,
                    "c-tail" => s.tail = on.then_some([-s.w * 0.25, s.h * 0.9]),
                    "c-tw" => s.tail_width = v as f64,
                    "c-line" => s.line = v,
                    "c-color" => put(&mut s.color),
                    "c-fill" => put(&mut s.fill),
                    _ => return,
                }
                self.set_spec(id, source, &s, done);
            }
            LINES => {
                let Some(mut s) = spec::<Lines>(&source) else { return };
                match what {
                    "c-count" => s.count = v as u32,
                    "c-width" => s.width = v as f64,
                    "c-wild" => s.wild = v as f64 / 100.0,
                    "c-color" => put(&mut s.color),
                    "c-seed" => s.seed = s.seed.wrapping_add(1),
                    "c-cx" => s.center[0] = s.size.0 * v as f64 / 100.0,
                    "c-cy" => s.center[1] = s.size.1 * v as f64 / 100.0,
                    "c-free" => s.free = (s.size.0 * v as f64 / 100.0, s.size.1 * v as f64 / 100.0),
                    "c-angle" => s.angle = v as f64,
                    _ => return,
                }
                self.set_spec(id, source, &s, done);
            }
            TONE => {
                let Some(mut s) = spec::<Tone>(&source) else { return };
                let (w, h) = self
                    .d()
                    .map_or((1.0, 1.0), |d| (d.doc().width as f64, d.doc().height as f64));
                let line = |to: f64| Some((to, [w / 2.0, 0.0], [w / 2.0, h]));
                match what {
                    "c-pattern" => s.pattern = v as u8,
                    "c-cell" => s.cell = v as f64,
                    "c-angle" => s.angle = v as f64,
                    "c-density" => s.density = v as f64 / 100.0,
                    "c-fade" => s.fade = if on { line(0.0) } else { None },
                    "c-to" => s.fade = line(v as f64 / 100.0),
                    "c-color" => put(&mut s.color),
                    _ => return,
                }
                self.set_spec(id, source, &s, done);
            }
            _ => {}
        }
    }
}

fn text_color(t: &TextSpec) -> [f32; 3] {
    match &t.fill {
        yarumi_vector::Paint::Solid(c) => [c[0], c[1], c[2]],
        _ => [0.0; 3],
    }
}

#[test]
fn page_furniture_stays_on_the_page() {
    for kind in 0..SHEETS.len() {
        for l in furniture(kind, 4, 1000.0, 1400.0, 60.0) {
            let LayerKind::Derived { source, .. } = &l.kind else {
                panic!()
            };
            let r = yarumi_vector::render(source, yarumi_document::Rect::new(0, 0, 1000, 1400), Depth::U8).unwrap();
            assert!(!r.tiles.is_empty(), "{} {}", SHEETS[kind], l.name);
            if let Some(s) = spec::<Panels>(source).filter(|_| source.kind == PANELS) {
                let inside = |q: &[f64; 2]| (59.0..=941.0).contains(&q[0]) && (59.0..=1341.0).contains(&q[1]);
                assert!(s.panels.iter().flatten().all(inside), "{}", SHEETS[kind]);
            }
        }
    }
    let mut d = Document::new(20, 20, Depth::U8);
    book::add_page(&mut d);
    book::add_page(&mut d);
    on_page(&mut d, furniture(0, 0, 20.0, 20.0, 1.0));
    assert_eq!(d.layers.len(), 2);
    assert_eq!(d.layers[1].children().len(), 3, "paper, drawing, panels");
}
