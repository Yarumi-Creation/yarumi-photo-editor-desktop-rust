//! Running the user's own plugins and AI models on the current layer.

use crate::jobs::Progress;
use crate::params as p;
use crate::state::{App, with};
use std::path::PathBuf;
use yarumi_document::select::Combine;
use yarumi_document::{ColorSpace, Command, Document, Layer, LayerKind, Plane, Raster, TileMap};
use yarumi_extend::model::{Outcome, Task};
use yarumi_extend::{Watch, model, plugin};
use yarumi_formats::color::{Converter, Rendering};

struct On<'a>(&'a Progress);
impl Watch for On<'_> {
    fn stopped(&self) -> bool {
        self.0.stopped()
    }
    fn step(&self, v: f32) {
        self.0.set(v);
    }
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
        v.push(p::note(&format!(
            "{}\nThe selected pixel layer is changed; undo brings it back.",
            x.description
        )));
        self.ask(&x.name.clone(), "Apply", v, move |a, v| {
            let params: Vec<f32> = (0..x.params.len()).map(|i| v.num(&i.to_string())).collect();
            let x = x.clone();
            a.filter_pixels(x.name.clone(), move |r, w| x.run(&r, &params, w))
        });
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
                        a.set_workspace("edit");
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
