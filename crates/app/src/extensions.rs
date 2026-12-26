//! Running the user's own plugins and AI models on the current layer.

use crate::jobs::Progress;
use crate::params as p;
use crate::state::{App, with};
use std::path::PathBuf;
use std::sync::Arc;
use yarumi_document::art::{Art, Kind, Object, ObjectId};
use yarumi_document::select::Combine;
use yarumi_document::{ColorSpace, Command, Document, Layer, LayerKind, Plane, Raster, TileMap};
use yarumi_extend::model::{Outcome, Task};
use yarumi_extend::plugin::Does;
use yarumi_extend::{Watch, model, plugin};
use yarumi_formats::color::{Converter, Rendering};
use yarumi_vector::geometry;
use yarumi_vector::kurbo::Affine;

struct On<'a>(&'a Progress);
impl Watch for On<'_> {
    fn stopped(&self) -> bool {
        self.0.stopped()
    }
    fn step(&self, v: f32) {
        self.0.set(v);
    }
}

/// Put objects where the topmost of `ids` was, and take those away. `m` leads to the drawing's own units.
fn replace(art: &mut Art, ids: &[ObjectId], list: Vec<Arc<Object>>, m: Affine) -> Vec<ObjectId> {
    let old = art.outermost(ids);
    let at = art
        .objects
        .iter()
        .rposition(|o| old.iter().any(|i| art.trail(*i).first().is_some_and(|t| t.id == o.id)))
        .map(|i| art.objects[i].id);
    let new: Vec<ObjectId> = list
        .into_iter()
        .map(|o| {
            let mut o = Arc::unwrap_or_clone(o);
            geometry::transform(&mut o, m, true);
            art.add(o, None)
        })
        .collect();
    if let Some(i) = at.and_then(|id| art.objects.iter().position(|o| o.id == id)) {
        let made = art.objects.split_off(art.objects.len() - new.len());
        art.objects.splice(i + 1..i + 1, made);
    }
    for i in old {
        art.remove(i);
    }
    new
}

impl App {
    /// Look for plugins and models again. Returns what could not be read.
    pub fn find_extensions(&mut self) -> Vec<String> {
        let (p, mut bad) = plugin::find(&self.folders.dir("plugins"));
        let (m, more) = model::find(&self.folders.dir("models"));
        (self.plugins, self.models) = (p, m);
        bad.extend(more);
        bad.iter().for_each(|b| tracing::warn!("{b}"));
        bad
    }

    pub fn run_plugin(&mut self, i: usize) {
        let Some(x) = self.plugins.get(i).cloned() else { return };
        let mut v: Vec<p::Param> = x
            .params
            .iter()
            .enumerate()
            .map(|(i, c)| p::slider(&i.to_string(), &c.label, c.default, c.min, c.max, c.default, 2))
            .collect();
        let about = match x.kind {
            Does::Filter => "The selected pixel layer is changed; undo brings it back.",
            Does::Objects => "The chosen objects are replaced; undo brings them back.",
            Does::Shapes => "New objects are added to the drawing.",
            Does::Import => "A file is opened as a new document.",
            Does::Export => "The document is written to a new file.",
        };
        v.push(p::note(&format!("{}\n{about}", x.description)));
        if x.kind != Does::Filter {
            return self.ask(&x.name.clone(), "Go on", v, move |a, v| {
                let params: Vec<f32> = (0..x.params.len()).map(|i| v.num(&i.to_string())).collect();
                a.run_on_svg(x.clone(), params)
            });
        }
        self.ask(&x.name.clone(), "Apply", v, move |a, v| {
            let params: Vec<f32> = (0..x.params.len()).map(|i| v.num(&i.to_string())).collect();
            let x = x.clone();
            a.filter_pixels(x.name.clone(), move |r, w| x.run(&r, &params, w))
        });
    }

    /// Run a plugin that works on SVG.
    fn run_on_svg(&mut self, x: plugin::Plugin, params: Vec<f32>) -> Result<(), String> {
        let name = x.name.clone();
        let types = format!("{} files", x.extension);
        match x.kind {
            Does::Import => {
                self.pick_files(&name, &[(&types, &[&x.extension.clone()])], false, move |a, f| {
                    let Some(f) = f.into_iter().next() else { return };
                    a.job(
                        x.name.clone(),
                        move |w| {
                            let title = f.file_stem().unwrap_or_default().to_string_lossy().into_owned();
                            let data = std::fs::read(&f).map_err(|e| format!("{}: {e}", f.display()))?;
                            let made = x.convert(&data, &params, &On(w))?;
                            let (doc, notes) = crate::files::svg_doc(&made, &title)?;
                            Ok((doc, title, notes))
                        },
                        |a, (doc, title, notes)| {
                            a.add_doc(doc, &title);
                            a.set_workspace("vector");
                            a.set_tool("arrow");
                            if !notes.is_empty() {
                                a.list_notes("What is different here", &notes);
                            }
                        },
                    );
                });
            }
            Does::Export => {
                let d = self.d().ok_or("Open a document first")?;
                let (doc, cache) = (d.doc().clone(), self.dev.cache.clone());
                let file = format!("{}.{}", d.name, x.extension);
                self.pick_target(&name, &file, &x.extension.clone(), move |a, f| {
                    let to = f.clone();
                    a.job(
                        x.name.clone(),
                        move |w| {
                            let mut doc = (*doc).clone();
                            let mut notes = crate::develop::finish(&mut doc, &cache);
                            let (text, more) = crate::files::svg_text(&doc, 4, false, false, true, None)?;
                            notes.extend(more);
                            let made = x.convert(text.as_bytes(), &params, &On(w))?;
                            yarumi_formats::write_file(&f, &made, true).map_err(|e| e.to_string())?;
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
            _ => {
                let d = self.d().ok_or("Open a document first")?;
                let doc = d.doc().clone();
                let uid = d.uid;
                let old = (x.kind == Does::Objects).then(|| self.board_here()).flatten();
                let text = match &old {
                    Some(_) => {
                        self.chosen_svg()
                            .filter(|c| !c.0.is_empty())
                            .ok_or("Choose objects first")?
                            .1
                    }
                    None => format!(
                        "<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"{}\" height=\"{}\"></svg>",
                        doc.width, doc.height
                    ),
                };
                let ids = self.chosen();
                let color = doc.color.clone();
                self.job(
                    name.clone(),
                    move |w| {
                        let made = x.convert(text.as_bytes(), &params, &On(w))?;
                        let d = yarumi_vector::svg::read(&made)?;
                        let notes: Vec<String> = d.notes.iter().map(|n| n.to_string()).collect();
                        let mut list = crate::art::on_canvas(d);
                        // The group the text is wrapped in is no object of the drawing. Objects called the same lie in it.
                        let wrap = list
                            .iter()
                            .position(|o| o.name == "Drawing" && matches!(&o.kind, Kind::Group(_)));
                        if let Some(at) = wrap.filter(|_| x.kind == Does::Objects) {
                            let one = list.remove(at);
                            let m = geometry::affine(&one.xform);
                            let inside = one.children().iter().cloned().map(|mut o| {
                                geometry::transform(Arc::make_mut(&mut o), m, true);
                                o
                            });
                            list.splice(at..at, inside.collect::<Vec<_>>());
                        }
                        let c = Converter::new(&ColorSpace::Srgb, &color, Rendering::RelativeColorimetric)
                            .map_err(|e| e.to_string())?;
                        for o in &mut list {
                            Arc::make_mut(o).recolor(&|v| c.color(v));
                        }
                        Ok((list, notes))
                    },
                    move |a, (list, notes)| {
                        if a.d().map(|d| d.uid) != Some(uid) {
                            return a.say("Another document is open now, so the result was not used");
                        }
                        if list.is_empty() {
                            return a.say("The plugin made no objects");
                        }
                        let now = a.board_here();
                        if let Some(b) = &old
                            && !now
                                .as_ref()
                                .is_some_and(|n| n.layer == b.layer && Arc::ptr_eq(&n.art, &b.art))
                        {
                            return a.say("The drawing changed meanwhile, so the result was not used");
                        }
                        let Some(b) = now else {
                            let mut art = Art::default();
                            let ids = list
                                .into_iter()
                                .map(|o| art.add(Arc::unwrap_or_clone(o), None))
                                .collect();
                            a.add_drawing(art);
                            return a.choose_objects(ids);
                        };
                        let m = b.back.0;
                        let back = Affine::new([m[0], m[3], m[1], m[4], m[2], m[5]].map(|v| v / m[8]));
                        a.choose_objects(ids);
                        let gone = old.is_some();
                        a.change_objects(&name, move |art, ids| {
                            Ok(replace(art, if gone { ids } else { &[] }, list, back))
                        });
                        if !notes.is_empty() {
                            a.list_notes("What is different here", &notes);
                        }
                    },
                );
            }
        }
        Ok(())
    }

    /// Change the active pixel layer within the canvas and the selection.
    fn filter_pixels(
        &mut self,
        name: String,
        f: impl FnOnce(Raster, &dyn Watch) -> Result<Raster, String> + Send + 'static,
    ) -> Result<(), String> {
        let d = self.d().ok_or("Open a picture first")?;
        let l = d.layer().ok_or("Select a layer first")?;
        let LayerKind::Raster(t) = &l.kind else {
            return Err("Select a pixel layer, or rasterize this one first".into());
        };
        if l.locked {
            return Err("The layer is locked".into());
        }
        let (uid, id, tiles, doc) = (d.uid, l.id, t.clone(), d.doc().clone());
        let area = doc.canvas().offset(-l.offset.0, -l.offset.1);
        let before = doc.clone();
        self.job(
            name.clone(),
            move |w| {
                let old = tiles.to_raster(area);
                let mut new = f(old.clone(), &On(w))?;
                if let Some(s) = &doc.selection {
                    let k = s.to_vec(doc.canvas());
                    for ((n, o), k) in new.data.iter_mut().zip(&old.data).zip(k) {
                        *n = std::array::from_fn(|c| o[c] + (n[c] - o[c]) * k);
                    }
                }
                // Parts outside the canvas stay as they were.
                let fresh = TileMap::generate(doc.depth, area.union(&tiles.bounds()), |x, y| {
                    if area.contains(x, y) {
                        new.data[((y - area.y0) as usize) * new.width as usize + (x - area.x0) as usize]
                    } else {
                        tiles.get(x, y)
                    }
                });
                Ok(fresh)
            },
            move |a, tiles| {
                let Some(d) = a.by_uid(uid) else { return };
                // Unchanged layers are shared between states of the document.
                let same = matches!((d.doc().layer(id), before.layer(id)), (Some(a), Some(b)) if std::ptr::eq(a, b));
                if !same {
                    return a.say("The layer changed meanwhile, so the result was not used");
                }
                let r = d.ed.execute(Command::SetPixels {
                    id,
                    name: "Plugin",
                    tiles,
                });
                match r {
                    Ok(_) => a.say(&format!("{name} applied")),
                    Err(e) => a.fail(&e.to_string()),
                }
            },
        );
        Ok(())
    }

    pub fn run_model(&mut self, i: usize) {
        let (Some(m), Some(d)) = (self.models.get(i).cloned(), self.d()) else {
            return;
        };
        let (uid, doc) = (d.uid, d.doc().clone());
        self.job(
            m.name.clone(),
            move |w| {
                let mut r = yarumi_document::composite::flatten(&doc);
                let turn = |r: &mut Raster, from: &ColorSpace, to: &ColorSpace| -> Result<(), String> {
                    Converter::new(from, to, Rendering::RelativeColorimetric)
                        .map_err(|e| e.to_string())?
                        .pixels(&mut r.data);
                    Ok(())
                };
                turn(&mut r, &doc.color, &ColorSpace::Srgb)?;
                let same = |r: &Raster| (r.width, r.height) == (doc.width, doc.height);
                Ok(match m.run(&r, &On(w))? {
                    Outcome::Selection(v) => (m.task, Plane::from_vec(doc.canvas(), &v), None),
                    Outcome::Picture(mut o) if same(&o) => {
                        turn(&mut o, &ColorSpace::Srgb, &doc.color)?;
                        let l = Layer::new(m.name.clone(), LayerKind::Raster(TileMap::from_raster(doc.depth, &o)));
                        (m.task, Plane::default(), Some(Err(l)))
                    }
                    // Enlarged pictures do not fit into this document.
                    Outcome::Picture(o) => (
                        m.task,
                        Plane::default(),
                        Some(Ok(Document::from_raster(&m.name, &o, yarumi_document::Depth::U16))),
                    ),
                })
            },
            move |a, (task, plane, picture)| {
                let Some(at) = a.docs.iter().position(|d| d.uid == uid) else {
                    return;
                };
                match picture {
                    Some(Ok(doc)) => {
                        let name = format!("{} enlarged", a.docs[at].name);
                        a.add_doc(doc, &name);
                        a.open_studio();
                    }
                    _ if a.cur != at => {
                        a.say("Go back to that document and run the model again; another one is in front now")
                    }
                    Some(Err(l)) => {
                        a.exec(Command::Add {
                            layer: Box::new(l),
                            above: None,
                        });
                    }
                    None if task == Task::Select => a.select("Model selection", plane, Combine::New),
                    None => {}
                }
            },
        );
    }

    /// Copy a plugin's or model's folder into the program's own.
    pub fn add_extension(&mut self, kind: &'static str) {
        self.pick_folder(&format!("Choose the folder that holds {kind}.json"), move |a, from| {
            let manifest = from.join(format!("{kind}.json"));
            let check = match kind {
                "plugin" => plugin::read(&manifest).map(|p| vec![p.wasm]),
                _ => model::read(&manifest).map(|m| vec![m.file]),
            };
            let files = match check {
                Ok(f) => f,
                Err(e) => return a.fail(&format!("{}: {e}", manifest.display())),
            };
            let to = a
                .folders
                .dir(if kind == "plugin" { "plugins" } else { "models" })
                .join(from.file_name().unwrap_or_default());
            if to.exists() {
                return a.fail(&format!("{} is already there. Remove it first.", to.display()));
            }
            let copy = move |to: PathBuf| -> std::io::Result<()> {
                std::fs::create_dir_all(&to)?;
                for f in files.iter().map(String::as_str).chain(std::iter::once(
                    manifest.file_name().and_then(|n| n.to_str()).unwrap_or_default(),
                )) {
                    std::fs::copy(from.join(f), to.join(f))?;
                }
                Ok(())
            };
            a.job(
                "Copying",
                move |_| copy(to).map_err(|e| e.to_string()),
                |a, ()| {
                    a.find_extensions();
                    a.dirty.panels = true;
                    a.say("Added");
                },
            );
        });
    }
    pub fn rescan(&mut self) {
        let bad = self.find_extensions();
        if !bad.is_empty() {
            self.message("Some extensions cannot be used", &bad.join("\n"));
        }
        with_later();
    }
}
/// The menus show the new list on the next refresh.
fn with_later() {
    slint::Timer::single_shot(std::time::Duration::ZERO, || with(|a| a.dirty.panels = true));
}

#[cfg(test)]
mod tests {
    use super::*;
    use yarumi_document::art::Figure;

    #[test]
    fn what_a_plugin_made_takes_the_place_of_the_chosen() {
        let o = |name: &str| {
            let mut o = Object::new(Kind::Shape(Figure::Ellipse { w: 4.0, h: 4.0 }));
            o.name = name.into();
            o
        };
        let mut a = Art::default();
        let ids: Vec<_> = ["a", "b", "c", "d"].map(|n| a.add(o(n), None)).into();
        let made = vec![Arc::new(o("x")), Arc::new(o("y"))];
        let new = replace(&mut a, &[ids[0], ids[2]], made.clone(), Affine::scale(0.5));
        let names = |a: &Art| a.objects.iter().map(|o| o.name.clone()).collect::<String>();
        assert_eq!(names(&a), "bxyd");
        let r = geometry::bounds(a.get(new[1]).unwrap(), Affine::IDENTITY).unwrap();
        assert!((r.width() - 2.0).abs() < 1e-9);
        replace(&mut a, &[], made, Affine::IDENTITY);
        assert_eq!(names(&a), "bxydxy");
    }
}
