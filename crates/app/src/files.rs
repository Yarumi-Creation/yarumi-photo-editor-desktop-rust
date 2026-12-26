//! Opening, saving, exporting, the clipboard, recovery copies and closing.

use crate::dialogs::Dialog;
use crate::jobs::Progress;
use crate::params::{self as p, Param, Values};
use crate::state::{App, image, with};
use crate::{develop, panels};
use serde::{Deserialize, Serialize};
use slint::Image;
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;
use yarumi_document::composite::{flatten, flatten_area};
use yarumi_document::{
    ColorSpace, Command, Depth, Document, Layer, LayerKind, Plane, Raster, Rect, TileMap, adjust::Cube, edit,
};
use yarumi_formats::color::{Converter, Named, Rendering};
use yarumi_formats::{ExportOptions, FORMATS};
use yarumi_project::EXTENSION;
use yarumi_ui::RecentRow;

type Clip = (Vec<u8>, Raster, ColorSpace, (i32, i32));

#[derive(Default)]
pub struct State {
    pub objects: crate::art::State,
    pub last_selection: Option<Plane>,
    /// What the system clipboard got from us, and the same pixels at full depth.
    clip: Option<Clip>,
    board: Option<arboard::Clipboard>,
    export: Option<ExportOptions>,
    again: Option<(PathBuf, ExportOptions)>,
    thumbs: HashMap<PathBuf, Image>,
    pub recovered: Vec<Recovered>,
    /// Held open while this copy runs, so another one does not take its recovery files.
    lock: Option<(PathBuf, std::fs::File)>,
    quitting: bool,
}

pub struct Recovered {
    file: PathBuf,
    note: Note,
}
/// Beside each recovery copy.
#[derive(Serialize, Deserialize, Clone)]
struct Note {
    name: String,
    path: Option<PathBuf>,
    photo: Option<i64>,
}

pub enum Opened {
    Doc {
        doc: Document,
        name: String,
        project: bool,
        notes: Vec<String>,
    },
    Photo(Document),
}

const OK: Rendering = Rendering::RelativeColorimetric;

/// Files that open as vector drawings. EPS is only named to say why it cannot be opened.
const DRAWINGS: [&str; 5] = ["svg", "svgz", "pdf", "ai", "eps"];

/// A document from SVG, and what is different in it.
pub fn svg_doc(data: &[u8], name: &str) -> Result<(Document, Vec<String>), String> {
    let d = yarumi_vector::svg::read(data)?;
    let mut doc = Document::new(d.width, d.height, Depth::U8);
    doc.push(yarumi_vector::svg::layer(name, d.art, d.xform));
    Ok((doc, d.notes.iter().map(|n| n.to_string()).collect()))
}

fn ext(p: &Path) -> String {
    p.extension().unwrap_or_default().to_string_lossy().to_lowercase()
}
pub fn stem(p: &Path) -> String {
    p.file_stem().unwrap_or_default().to_string_lossy().into_owned()
}

/// Read any supported file. `photo` opens pictures as developable photos, which RAW files always are.
pub fn read(path: &Path, photo: bool, cache: &develop::Cache, space: yarumi_develop::Output) -> Result<Opened, String> {
    let fail = |e: String| format!("{}: {e}", path.file_name().unwrap_or_default().to_string_lossy());
    match ext(path).as_str() {
        EXTENSION => {
            let mut doc = yarumi_project::load(path).map_err(|e| fail(e.to_string()))?;
            yarumi_document::effects::refresh(&mut doc);
            Ok(Opened::Doc {
                doc,
                name: stem(path),
                project: true,
                notes: Vec::new(),
            })
        }
        "svg" | "svgz" => {
            let data = std::fs::read(path).map_err(|e| fail(e.to_string()))?;
            let (doc, notes) = svg_doc(&data, &stem(path)).map_err(fail)?;
            Ok(Opened::Doc {
                doc,
                name: stem(path),
                project: false,
                notes,
            })
        }
        "ora" => {
            let data = std::fs::read(path).map_err(|e| fail(e.to_string()))?;
            let (doc, notes) = crate::exchange::from_ora(&data).map_err(fail)?;
            Ok(Opened::Doc {
                doc,
                name: stem(path),
                project: false,
                notes,
            })
        }
        "pdf" | "ai" | "eps" => {
            let data = std::fs::read(path).map_err(|e| fail(e.to_string()))?;
            let (doc, notes) = crate::print::open(data, &stem(path)).map_err(fail)?;
            Ok(Opened::Doc {
                doc,
                name: stem(path),
                project: false,
                notes,
            })
        }
        _ if photo || yarumi_develop::is_raw(path) => {
            let o = develop::open_photo(cache, path)?;
            Ok(Opened::Photo(develop::photo_document(
                &o,
                path,
                Default::default(),
                space,
            )))
        }
        _ => {
            let l = yarumi_formats::load(path).map_err(|e| fail(e.to_string()))?;
            let notes = l.notes.clone();
            Ok(Opened::Doc {
                doc: l.into_document(&stem(path)),
                name: stem(path),
                project: false,
                notes,
            })
        }
    }
}

pub fn picture_extensions() -> Vec<String> {
    yarumi_formats::readable_extensions()
        .into_iter()
        .map(String::from)
        .chain(yarumi_develop::raw_extensions())
        .collect()
}

// ---- Export options as controls ---------------------------------------------------------------------------------

const DEPTHS: [Depth; 3] = [Depth::U8, Depth::U16, Depth::F32];

pub fn export_params(o: &ExportOptions, doc: Option<&Document>) -> Vec<Param> {
    let formats: Vec<_> = FORMATS.iter().filter(|f| !f.write.is_empty()).collect();
    let f = o.info().ok();
    let i = formats.iter().position(|x| x.name == o.format).unwrap_or(0);
    let mut v = vec![p::choice("format", "Format", formats.iter().map(|f| f.name), i)];
    let Some(f) = f else { return v };
    if f.write.len() > 1 {
        let d = o.actual_depth(f);
        v.push(p::choice(
            "depth",
            "Bit depth",
            f.write.iter().map(|d| d.label()),
            f.write.iter().position(|x| *x == d).unwrap_or(0),
        ));
    }
    if f.quality {
        v.push(p::slider("quality", "Quality", o.quality as f32, 1.0, 100.0, 90.0, 0));
    }
    v.push(p::hinted(
        "edge",
        "Longest edge",
        &o.long_edge.map_or(String::new(), |e| e.to_string()),
        "Full size",
    ));
    if o.actual_depth(f) != Depth::F32 {
        let n = ["Keep the document's"]
            .into_iter()
            .chain(Named::ALL.iter().map(|n| n.label()));
        v.push(p::choice(
            "profile",
            "Colour profile",
            n,
            o.profile
                .and_then(|q| Named::ALL.iter().position(|n| *n == q))
                .map_or(0, |i| i + 1),
        ));
        v.push(p::choice(
            "intent",
            "Rendering",
            Rendering::ALL.iter().map(|r| r.label()),
            Rendering::ALL.iter().position(|r| *r == o.intent).unwrap_or(1),
        ));
        if f.icc {
            v.push(p::toggle("embed", "Embed the profile", o.embed_profile));
        }
    }
    if f.exif {
        v.push(p::toggle("meta", "Keep camera metadata", o.metadata));
    }
    if !f.alpha {
        v.push(p::color("matte", "Behind transparency", o.matte));
    }
    if let Some(d) = doc {
        v.extend(yarumi_formats::warnings(d, o).iter().map(|w| p::note(w)));
    }
    v
}

pub fn read_export(v: &Values, old: &ExportOptions) -> ExportOptions {
    let has = |id: &str| v.0.iter().any(|p| p.id == id);
    let formats: Vec<_> = FORMATS.iter().filter(|f| !f.write.is_empty()).collect();
    let mut o = old.clone();
    let was = o.format.clone();
    o.format = formats[v.index("format").min(formats.len() - 1)].name.into();
    if o.format != was {
        // The depth list belonged to the other format.
        let deepest = o.info().ok().and_then(|f| f.write.last()).copied().unwrap_or(Depth::U8);
        if !o.info().is_ok_and(|f| f.write.contains(&o.depth)) {
            o.depth = deepest;
        }
    } else if has("depth")
        && let Ok(f) = o.info()
    {
        o.depth = *f.write.get(v.index("depth")).unwrap_or(&DEPTHS[0]);
    }
    if has("quality") {
        o.quality = v.num("quality").clamp(1.0, 100.0) as u8;
    }
    o.long_edge = v.text("edge").trim().parse().ok().filter(|e| *e > 0);
    if has("profile") {
        o.profile = v
            .index("profile")
            .checked_sub(1)
            .and_then(|i| Named::ALL.get(i).copied());
        o.intent = Rendering::ALL[v.index("intent").min(Rendering::ALL.len() - 1)];
    }
    if has("embed") {
        o.embed_profile = v.on("embed");
    }
    if has("meta") {
        o.metadata = v.on("meta");
    }
    if has("matte") {
        o.matte = v.color("matte");
    }
    o
}

pub fn preset_list(a: &App) -> Vec<(String, ExportOptions)> {
    let mut v: Vec<(String, ExportOptions)> = ExportOptions::presets()
        .into_iter()
        .map(|(n, o)| (n.into(), o))
        .collect();
    v.extend(a.settings.exports.iter().map(|(n, o)| (n.clone(), o.clone())));
    v
}
pub fn preset_choice(a: &App) -> Param {
    p::choice(
        "preset",
        "Start from",
        ["Current choices".to_string()]
            .into_iter()
            .chain(preset_list(a).into_iter().map(|x| x.0)),
        0,
    )
}
pub fn preset_at(a: &App, i: usize) -> Option<ExportOptions> {
    Some(preset_list(a).into_iter().nth(i.checked_sub(1)?)?.1)
}

impl App {
    /// Ask for files without stopping the window. `YARUMI_PHOTO_PICK` answers instead, for automated tests.
    pub fn pick_files(
        &mut self,
        title: &str,
        kinds: &[(&str, &[&str])],
        many: bool,
        then: impl FnOnce(&mut App, Vec<PathBuf>) + 'static,
    ) {
        let mut d = self.file_dialog(title);
        for (n, e) in kinds {
            d = d.add_filter(*n, e);
        }
        self.answer(
            async move {
                let v = if many {
                    d.pick_files().await
                } else {
                    d.pick_file().await.map(|f| vec![f])
                };
                v.unwrap_or_default().iter().map(|f| f.path().to_path_buf()).collect()
            },
            then,
        );
    }
    pub fn pick_folder(&mut self, title: &str, then: impl FnOnce(&mut App, PathBuf) + 'static) {
        let d = self.file_dialog(title);
        self.answer(
            async move { d.pick_folder().await.iter().map(|f| f.path().to_path_buf()).collect() },
            |a, mut v| then(a, v.remove(0)),
        );
    }
    pub fn pick_target(&mut self, title: &str, name: &str, ext: &str, then: impl FnOnce(&mut App, PathBuf) + 'static) {
        let mut d = self
            .file_dialog(title)
            .add_filter(ext.to_uppercase(), &[ext])
            .set_file_name(name);
        if let Some(dir) = self.d().and_then(|d| d.path.as_ref().or(d.origin.as_ref())?.parent()) {
            d = d.set_directory(dir);
        }
        let e = ext.to_string();
        self.answer(
            async move { d.save_file().await.iter().map(|f| f.path().to_path_buf()).collect() },
            move |a, mut v| {
                let f = v.remove(0);
                // Dialogs on some systems do not add the extension.
                let f = if f.extension().is_none() {
                    f.with_extension(e)
                } else {
                    f
                };
                then(a, f)
            },
        );
    }
    fn file_dialog(&self, title: &str) -> rfd::AsyncFileDialog {
        let d = rfd::AsyncFileDialog::new().set_title(title);
        match self.ui.upgrade() {
            Some(ui) => d.set_parent(&slint::ComponentHandle::window(&ui).window_handle()),
            None => d,
        }
    }
    fn answer(
        &mut self,
        question: impl std::future::Future<Output = Vec<PathBuf>> + 'static,
        then: impl FnOnce(&mut App, Vec<PathBuf>) + 'static,
    ) {
        let done = move |v: Vec<PathBuf>| {
            with(|a| {
                if !v.is_empty() {
                    then(a, v);
                }
            })
        };
        let r = match std::env::var_os("YARUMI_PHOTO_PICK") {
            Some(v) => slint::spawn_local(async move { done(std::env::split_paths(&v).collect()) }),
            None => slint::spawn_local(async move { done(question.await) }),
        };
        if let Err(e) = r {
            self.fail(&e.to_string());
        }
    }

    pub fn load_lut(&mut self, then: impl FnOnce(&mut App, Cube) + 'static) {
        self.pick_files(
            "Load a LUT",
            &[("LUT", &["cube"])],
            false,
            |a, f| match std::fs::read_to_string(&f[0])
                .map_err(|e| e.to_string())
                .and_then(|t| Cube::parse(&stem(&f[0]), &t))
            {
                Ok(c) => then(a, c),
                Err(e) => a.fail(&format!("{}: {e}", f[0].display())),
            },
        );
    }

    // ---- Opening ------------------------------------------------------------------------------------------------

    pub fn open(&mut self, photo: bool) {
        let pics = picture_extensions();
        let mut all: Vec<&str> = pics.iter().map(String::as_str).collect();
        all.push(EXTENSION);
        all.extend(DRAWINGS);
        all.push("ora");
        self.pick_files(
            "Open",
            &[
                ("Pictures and projects", &all),
                ("Projects", &[EXTENSION]),
                ("All files", &["*"]),
            ],
            true,
            move |a, f| a.open_paths(f, photo),
        );
    }

    pub fn open_paths(&mut self, files: Vec<PathBuf>, photo: bool) {
        for f in files {
            let f = std::path::absolute(&f).unwrap_or(f);
            if let Some(i) = self.docs.iter().position(|d| d.path.as_ref() == Some(&f)) {
                self.cur = i;
                self.open_studio();
                continue;
            }
            match ext(&f).as_str() {
                "cube" | "json" => {
                    self.import_looks(vec![f]);
                    continue;
                }
                _ => {}
            }
            let (cache, space, path) = (self.dev.cache.clone(), self.settings.photo_space, f.clone());
            self.job(
                format!("Opening {}", stem(&f)),
                move |_| read(&path, photo, &cache, space),
                move |a, o| a.opened(o, f),
            );
        }
    }

    fn opened(&mut self, o: Opened, path: PathBuf) {
        let (doc, name, project, notes, photo) = match o {
            Opened::Doc {
                doc,
                name,
                project,
                notes,
            } => (doc, name, project, notes, false),
            Opened::Photo(doc) => (doc, stem(&path), false, Vec::new(), true),
        };
        let photo_id = photo.then(|| self.lib.by_path(&path)).flatten();
        let d = self.add_doc(doc, &name);
        d.ed.mark_saved();
        d.photo_id = photo_id;
        d.origin = Some(path.clone());
        if project {
            d.path = Some(path.clone());
        }
        // Settings made in the library belong to the photo.
        if let Some(s) = photo_id
            .and_then(|i| self.lib.photo(i))
            .and_then(|p| p.settings)
            .and_then(|j| serde_json::from_str(&j).ok())
        {
            self.develop("Library settings", true, |x| *x = s);
            if let Some(d) = self.dm() {
                d.ed.mark_saved();
            }
        }
        self.settings.remember(&path);
        self.settings.save(&self.folders);
        let vector = DRAWINGS.contains(&ext(&path).as_str());
        let (place, tool) = match (photo, vector) {
            (true, _) => ("develop", "hand"),
            (_, true) => ("vector", "arrow"),
            _ => ("edit", "brush"),
        };
        self.set_workspace(place);
        self.set_tool(tool);
        if vector && !notes.is_empty() {
            self.list_notes(&format!("{name}: what is different here"), &notes);
            return self.say(&format!("Opened {name}"));
        }
        self.say(&if notes.is_empty() {
            format!("Opened {name}")
        } else {
            format!("{name}: {}", notes.join(" "))
        });
    }

    /// Presets and LUTs, from the menu or dropped on the program.
    pub fn import_looks(&mut self, files: Vec<PathBuf>) {
        let dir = self.folders.dir("presets");
        let mut n = 0;
        for f in files {
            let x = if ext(&f) == "cube" {
                std::fs::read_to_string(&f)
                    .map_err(|e| e.to_string())
                    .and_then(|t| Cube::parse(&stem(&f), &t))
                    .map(|c| {
                        let settings = yarumi_develop::Settings {
                            lut: Some(c.into()),
                            ..Default::default()
                        };
                        develop::Preset {
                            name: stem(&f),
                            groups: vec!["Effects".into()],
                            settings,
                            file: None,
                        }
                    })
            } else {
                develop::read_preset(&f)
            };
            let to = yarumi_library::ingest::free_name(dir.join(format!("{}.json", stem(&f))));
            let r = x
                .and_then(|x| serde_json::to_vec(&x).map_err(|e| e.to_string()))
                .and_then(|b| std::fs::write(to, b).map_err(|e| e.to_string()));
            match r {
                Ok(()) => n += 1,
                Err(e) => self.fail(&format!("{}: {e}", f.display())),
            }
        }
        self.dev.presets = develop::load_presets(&dir);
        self.dirty.panels = true;
        if n > 0 {
            self.say(&format!("{n} added to the presets"));
        }
    }

    fn new_document(&mut self) {
        let sizes = [
            ("Custom", 0, 0),
            ("Full HD, 1920 × 1080", 1920, 1080),
            ("4K, 3840 × 2160", 3840, 2160),
            ("Square, 2048 × 2048", 2048, 2048),
            ("Portrait, 1080 × 1350", 1080, 1350),
            ("Phone wallpaper, 1440 × 3200", 1440, 3200),
            ("A4 at 300 dpi", 2480, 3508),
            ("A3 at 300 dpi", 3508, 4961),
            ("Photo 15 × 10 cm at 300 dpi", 1772, 1181),
        ];
        let v = vec![
            p::text("name", "Name", "Untitled"),
            p::choice("size", "Size", sizes.iter().map(|s| s.0), 1),
            p::number("w", "Width", 1920),
            p::number("h", "Height", 1080),
            p::number("dpi", "Pixels per inch", 72),
            p::choice("depth", "Bit depth", DEPTHS.iter().map(|d| d.label()), 0),
            p::choice(
                "profile",
                "Colour profile",
                Named::ALL
                    .iter()
                    .filter(|n| **n != Named::LinearSrgb)
                    .map(|n| n.label()),
                0,
            ),
            p::choice(
                "back",
                "Background",
                ["White", "Black", "Transparent", "Background colour"],
                0,
            ),
            p::note("32-bit documents are linear and can hold values brighter than white."),
        ];
        let d = Dialog::new("New image", "Create", v, |a, v| {
            let (w, h) = crate::commands::size(v)?;
            let depth = DEPTHS[v.index("depth").min(2)];
            let mut doc = Document::new(w, h, depth);
            let named: Vec<Named> = Named::ALL.into_iter().filter(|n| *n != Named::LinearSrgb).collect();
            if depth != Depth::F32 {
                doc.color = named[v.index("profile").min(named.len() - 1)]
                    .space()
                    .map_err(|e| e.to_string())?;
            }
            doc.dpi = v.num("dpi").clamp(1.0, 10_000.0);
            let c = match v.index("back") {
                0 => Some([1.0; 3]),
                1 => Some([0.0; 3]),
                3 => Some(a.bg),
                _ => None,
            };
            let tiles = match c {
                Some(c) => {
                    let c = Converter::new(&ColorSpace::Srgb, &doc.color, OK)
                        .map_err(|e| e.to_string())?
                        .color(c);
                    TileMap::generate(depth, doc.canvas(), |_, _| [c[0], c[1], c[2], 1.0])
                }
                None => TileMap::default(),
            };
            doc.push(Layer::new(
                if c.is_some() { "Background" } else { "Layer 1" },
                LayerKind::Raster(tiles),
            ));
            let name = v.text("name").trim().to_string();
            a.add_doc(doc, if name.is_empty() { "Untitled" } else { &name })
                .ed
                .mark_saved();
            a.open_studio();
            a.set_tool("brush");
            Ok(())
        })
        .changing(move |_, id, v| {
            let mut n = v.0.to_vec();
            let mut set = |i: usize, x: i32| (n[i].value, n[i].text) = (x as f32, x.to_string().into());
            match id {
                "size" => {
                    let (name, w, h) = sizes[v.index("size").min(sizes.len() - 1)];
                    if w > 0 {
                        set(2, w);
                        set(3, h);
                        set(4, if name.contains("300 dpi") { 300 } else { 72 });
                    }
                }
                "w" | "h" => n[1].value = 0.0,
                _ => {}
            }
            Some(n)
        });
        self.show(d);
    }

    // ---- Saving -------------------------------------------------------------------------------------------------

    pub fn save(&mut self, ask: bool) {
        let Some(d) = self.d() else { return };
        match d.path.clone().filter(|_| !ask) {
            Some(f) => self.save_to(f),
            None => {
                let name = format!("{}.{EXTENSION}", d.name);
                self.pick_target("Save project", &name, EXTENSION, |a, f| {
                    // Never write a project over a picture.
                    let f = if ext(&f) == EXTENSION {
                        f
                    } else {
                        PathBuf::from(format!("{}.{EXTENSION}", f.display()))
                    };
                    a.save_to(f);
                });
            }
        }
    }

    fn save_to(&mut self, file: PathBuf) {
        self.tool_cancel();
        let cache = self.dev.cache.clone();
        let Some(d) = self.dm() else { return };
        let (uid, doc, saver) = (d.uid, d.ed.committed().clone(), d.saver.clone());
        // Changes made while the file is being written count as unsaved again.
        d.ed.mark_saved();
        let to = file.clone();
        self.job(
            "Saving",
            move |_| {
                let mut doc = (*doc).clone();
                let notes = develop::finish(&mut doc, &cache);
                let r = saver.lock().unwrap_or_else(|e| e.into_inner()).save(&doc, &to);
                Ok((r.map_err(|e| format!("The project could not be saved: {e}")), notes))
            },
            move |a, (r, notes)| {
                let quitting = a.files.quitting;
                match r {
                    Ok(()) => {
                        if let Some(d) = a.by_uid(uid) {
                            (d.name, d.path) = (stem(&file), Some(file.clone()));
                        }
                        a.drop_backup(uid);
                        a.settings.remember(&file);
                        a.settings.save(&a.folders);
                        a.files.thumbs.remove(&file);
                        a.deliver_saved(uid);
                        a.say(&if notes.is_empty() {
                            format!("Saved {}", file.display())
                        } else {
                            notes.join(" ")
                        });
                        if quitting {
                            a.quit();
                        }
                    }
                    Err(e) => {
                        a.files.quitting = false;
                        if let Some(d) = a.by_uid(uid) {
                            d.ed.mark_unsaved();
                        }
                        a.fail(&e);
                    }
                }
                a.dirty.panels = true;
            },
        );
    }

    pub fn file_command(&mut self, id: &str) {
        match id {
            "new" => self.new_document(),
            "open" => self.open(self.workspace() == "develop"),
            "open-develop" => self.open(true),
            "place" => self.place(),
            "save" => self.save(false),
            "save-as" => self.save(true),
            "revert" => {
                let back = self.dm().is_some_and(|d| d.ed.revert());
                self.say(if back {
                    "Back to the last saved state; undo returns"
                } else {
                    "This document was never saved"
                });
            }
            "export" => self.export(),
            "export-again" => match self.files.again.clone() {
                Some((f, o)) => self.export_to(f, o, true),
                None => self.export(),
            },
            "export-svg" => self.export_svg(),
            "info" => self.document_info(),
            "close" => self.close(self.cur),
            "quit" => self.quit(),
            "cut" | "copy" => self.copy(id == "cut", false),
            "copy-merged" => self.copy(false, true),
            "paste" => self.paste(false),
            "paste-new" => self.paste(true),
            "preset-import" => self.pick_files(
                "Import presets or LUTs",
                &[("Presets and LUTs", &["json", "cube"])],
                true,
                |a, f| a.import_looks(f),
            ),
            "diagnostics" => self.pick_target("Save a diagnostic report", "yarumi-photo-report.txt", "txt", |a, f| {
                let t = a.report();
                match std::fs::write(&f, t) {
                    Ok(()) => a.say(&format!("Saved {}", f.display())),
                    Err(e) => a.fail(&e.to_string()),
                }
            }),
            _ => tracing::error!("command {id} is not connected"),
        }
    }

    /// Put files into the current document as layers.
    fn place(&mut self) {
        let pics = picture_extensions();
        let mut all: Vec<&str> = pics.iter().map(String::as_str).collect();
        all.extend(DRAWINGS);
        all.push("ora");
        self.pick_files("Place as layer", &[("Pictures", &all)], true, |a, files| {
            let Some((to, canvas)) = a.d().map(|d| (d.doc().color.clone(), d.doc().canvas())) else {
                return;
            };
            let (cache, space) = (a.dev.cache.clone(), a.settings.photo_space);
            a.job(
                "Placing",
                move |_| {
                    let (mut v, mut notes) = (Vec::new(), Vec::new());
                    for f in files {
                        let mut doc = match read(&f, false, &cache, space)? {
                            Opened::Doc { doc, notes: n, .. } => {
                                notes.extend(n);
                                doc
                            }
                            Opened::Photo(doc) => doc,
                        };
                        let vector = DRAWINGS.contains(&ext(&f).as_str());
                        if vector {
                            let c = Converter::new(&doc.color, &to, OK).map_err(|e| e.to_string())?;
                            let shift = (
                                (canvas.width() - doc.width as i32) / 2,
                                (canvas.height() - doc.height as i32) / 2,
                            );
                            for l in &doc.layers {
                                let mut l = (**l).clone();
                                if let LayerKind::Derived { source, .. } = &mut l.kind {
                                    yarumi_vector::recolor(source, |v| c.color(v));
                                }
                                l.offset = (l.offset.0 + shift.0, l.offset.1 + shift.1);
                                v.push(l);
                            }
                            continue;
                        }
                        develop::finish(&mut doc, &cache);
                        let mut r = flatten(&doc);
                        Converter::new(&doc.color, &to, OK)
                            .map_err(|e| e.to_string())?
                            .pixels(&mut r.data);
                        let depth = doc.depth;
                        v.push(Layer::new(stem(&f), LayerKind::Raster(TileMap::from_raster(depth, &r))));
                    }
                    Ok((v, notes))
                },
                |a, (layers, notes)| {
                    if !notes.is_empty() {
                        a.list_notes("What is different here", &notes);
                    }
                    let Some(depth) = a.d().map(|d| d.doc().depth) else {
                        return;
                    };
                    for mut l in layers {
                        if let LayerKind::Raster(t) = &mut l.kind {
                            *t = t.convert(depth);
                            let b = t.bounds();
                            let c = a.d().map(|d| d.doc().canvas()).unwrap_or(b);
                            l.offset = ((c.width() - b.width()) / 2, (c.height() - b.height()) / 2);
                        }
                        let above = a.d().and_then(|d| d.active());
                        a.exec(Command::Add {
                            layer: Box::new(l),
                            above,
                        });
                    }
                },
            );
        });
    }

    // ---- Exporting ----------------------------------------------------------------------------------------------

    fn export(&mut self) {
        self.tool_cancel();
        let Some(doc) = self.d().map(|d| d.seen()) else {
            return;
        };
        let o = self.files.export.clone().unwrap_or_else(|| {
            let clear = !matches!(doc.layers.first().map(|l| &l.kind), Some(LayerKind::Derived { .. }));
            if clear {
                ExportOptions::default()
            } else {
                ExportOptions {
                    format: "JPEG".into(),
                    ..Default::default()
                }
            }
        });
        self.files.export = Some(o.clone());
        let mut v = vec![preset_choice(self)];
        v.extend(export_params(&o, Some(&doc)));
        v.push(p::hinted("save", "Save choices as", "", "Name for a preset"));
        let shown = doc.clone();
        let mut d = Dialog::new("Export", "Export…", v, move |a, v| {
            let old = a.files.export.clone().unwrap_or_default();
            let o = read_export(v, &old);
            let f = o.info().map_err(|e| e.to_string())?;
            let edge = v.text("edge");
            if !edge.trim().is_empty() && o.long_edge.is_none() {
                return Err("The longest edge must be a number of pixels, or empty for full size".into());
            }
            a.files.export = Some(o.clone());
            let name = v.text("save").trim().to_string();
            if !name.is_empty() {
                a.settings.exports.insert(name, o.clone());
                a.settings.save(&a.folders);
            }
            let name = a.d().map_or("picture".into(), |d| d.name.clone());
            a.pick_target("Export", &format!("{name}.{}", f.ext[0]), f.ext[0], move |a, to| {
                // Writing over the picture this came from would destroy the original.
                if a.d().and_then(|d| d.origin.as_ref()).is_some_and(|o| same_file(o, &to)) {
                    a.fail("That is the original file. Exports never replace it; choose another name.");
                    return;
                }
                let real = yarumi_formats::format_for(&to).map(|x| x.name);
                if real != Some(f.name) {
                    a.fail(&format!("The name must end in .{} for {}", f.ext[0], f.name));
                    return;
                }
                a.export_to(to, o, true);
            });
            Ok(())
        })
        .changing(move |a, id, v| {
            let old = a.files.export.clone().unwrap_or_default();
            let o = match id {
                "preset" => preset_at(a, v.index("preset"))?,
                "save" => return None,
                _ => read_export(v, &old),
            };
            a.files.export = Some(o.clone());
            let mut n = vec![Param {
                value: if id == "preset" { v.num("preset") } else { 0.0 },
                ..preset_choice(a)
            }];
            n.extend(export_params(&o, Some(&shown)));
            n.extend(v.0.last().cloned());
            Some(n)
        });
        d.width = 540.0;
        self.show(d);
    }

    fn export_to(&mut self, file: PathBuf, o: ExportOptions, overwrite: bool) {
        let Some(doc) = self.d().map(|d| d.ed.committed().clone()) else {
            return;
        };
        self.files.again = Some((file.clone(), o.clone()));
        let cache = self.dev.cache.clone();
        let to = file.clone();
        self.job(
            "Exporting",
            move |w: &Progress| {
                let mut doc = (*doc).clone();
                let notes = develop::finish(&mut doc, &cache);
                w.set(0.4);
                let e = |e: yarumi_formats::FormatError| e.to_string();
                let (r, space) = yarumi_formats::render(&doc, &o).map_err(e)?;
                w.set(0.7);
                let data = yarumi_formats::encode(&r, &space, doc.exif.as_ref().map(|e| e.as_slice()), doc.dpi, &o)
                    .map_err(e)?;
                if w.stopped() {
                    return Err("Stopped".into());
                }
                yarumi_formats::write_file(&to, &data, overwrite).map_err(e)?;
                Ok((data.len(), r.width, r.height, notes))
            },
            move |a, (n, w, h, notes)| {
                a.say(&format!(
                    "Exported {} ({w} × {h}, {}) {}",
                    file.display(),
                    bytes(n as u64),
                    notes.join(" ")
                ));
            },
        );
    }

    fn export_svg(&mut self) {
        let Some((doc, name)) = self.d().map(|d| (d.doc().clone(), d.name.clone())) else {
            return;
        };
        let v = vec![
            p::choice("pixels", "Layers of pixels", ["Embed as pictures", "Leave out"], 0),
            p::choice("letters", "Text", ["Keep as text", "Convert to outlines"], 0),
            p::tip(
                p::choice("nets", "Gradient meshes", ["As pictures", "As many flat shapes"], 0),
                "SVG has no gradient meshes, so other programs see one or the other",
            ),
            p::tip(
                p::toggle("editable", "Keep shapes and text editable here", true),
                "Adds the numbers of stars, corners and text to the file; other programs ignore them",
            ),
            p::slider("digits", "Decimals", 3.0, 0.0, 8.0, 3.0, 0),
            p::note(
                "SVG has no layer masks, effects or adjustments. Layers with them are embedded as pictures, and a list tells what was left out.",
            ),
        ];
        let d = Dialog::new("Export as SVG", "Export…", v, move |a, v| {
            let (pixels, outlines, editable) = (v.index("pixels") == 0, v.index("letters") == 1, v.on("editable"));
            let nets = (v.index("nets") == 1).then_some(yarumi_vector::pathfinder::NET_STEPS);
            let (digits, doc, cache) = (v.num("digits") as usize, doc.clone(), a.dev.cache.clone());
            a.pick_target("Export as SVG", &format!("{name}.svg"), "svg", move |a, f| {
                let to = f.clone();
                a.job(
                    "Exporting SVG",
                    move |_| {
                        let mut doc = (*doc).clone();
                        let mut notes = develop::finish(&mut doc, &cache);
                        let (text, left) = svg_text(&doc, digits, editable, outlines, pixels, nets)?;
                        notes.extend(left);
                        yarumi_formats::write_file(&f, text.as_bytes(), true).map_err(|e| e.to_string())?;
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
            Ok(())
        });
        self.show(d);
    }

    fn document_info(&mut self) {
        let Some(d) = self.d() else { return };
        let doc = d.doc();
        let mut t = vec![
            format!(
                "{} × {} pixels, {:.1} megapixels",
                doc.width,
                doc.height,
                doc.width as f64 * doc.height as f64 / 1e6
            ),
            format!(
                "{:.1} × {:.1} cm at {:.0} dpi",
                doc.width as f32 / doc.dpi * 2.54,
                doc.height as f32 / doc.dpi * 2.54,
                doc.dpi
            ),
            format!("{}, {}", doc.depth.label(), yarumi_formats::color::describe(&doc.color)),
            format!("{} layers, {} undo steps", doc.walk().len(), d.ed.steps().len() - 1),
            format!("Memory for all steps: {}", bytes(d.ed.bytes() as u64)),
        ];
        t.extend(d.path.as_ref().map(|p| format!("Project: {}", p.display())));
        t.extend(
            d.origin
                .as_ref()
                .filter(|o| d.path.as_ref() != Some(o))
                .map(|p| format!("Opened from: {}", p.display())),
        );
        let mut v: Vec<Param> = t.iter().map(|t| p::note(t)).collect();
        if let Some(i) = doc
            .exif
            .as_deref()
            .and_then(|e| yarumi_formats::exif_info::from_block(e))
        {
            v.push(p::title("Camera"));
            v.extend(crate::library::facts(&i).iter().map(|t| p::note(t)));
        }
        let mut d = Dialog::new("Document information", "Close", v, |_, _| Ok(()));
        d.cancel.clear();
        self.show(d);
    }

    // ---- Clipboard ----------------------------------------------------------------------------------------------

    pub fn clipboard(&mut self) -> Result<&mut arboard::Clipboard, String> {
        if self.files.board.is_none() {
            self.files.board =
                Some(arboard::Clipboard::new().map_err(|e| format!("The clipboard cannot be used: {e}"))?);
        }
        self.files.board.as_mut().ok_or_else(String::new)
    }

    fn copy(&mut self, cut: bool, merged: bool) {
        let Some(d) = self.d() else { return };
        let doc = if merged { d.seen() } else { d.doc().clone() };
        let area = doc
            .selection
            .as_ref()
            .map_or(doc.canvas(), Plane::bounds)
            .intersect(&doc.canvas());
        if area.is_empty() {
            return self.say("There is nothing to copy");
        }
        let mut r = if merged {
            flatten_area(&doc, area)
        } else {
            let Some(l) = d.layer() else { return };
            let Some(t) = l.tiles() else {
                return self.say("This layer has no pixels of its own; copy everything visible instead");
            };
            t.to_raster(area.offset(-l.offset.0, -l.offset.1))
        };
        if let Some(s) = &doc.selection {
            for (i, p) in r.data.iter_mut().enumerate() {
                p[3] *= s.get(
                    area.x0 + (i as u32 % r.width) as i32,
                    area.y0 + (i as u32 / r.width) as i32,
                );
            }
        }
        let mut out = r.clone();
        if let Ok(c) = Converter::new(&doc.color, &ColorSpace::Srgb, OK) {
            c.pixels(&mut out.data);
        }
        let px: Vec<u8> = out
            .data
            .iter()
            .flat_map(|p| p.map(|v| (v.clamp(0.0, 1.0) * 255.0 + 0.5) as u8))
            .collect();
        self.files.clip = Some((px.clone(), r, doc.color.clone(), (area.x0, area.y0)));
        let img = arboard::ImageData {
            width: out.width as usize,
            height: out.height as usize,
            bytes: px.into(),
        };
        let put = self
            .clipboard()
            .and_then(|b| b.set_image(img).map_err(|e| e.to_string()));
        if let Err(e) = put {
            // Copying inside the program still works.
            tracing::warn!("system clipboard: {e}");
            self.say("Copied inside Yarumi Photo only; the system clipboard refused the picture");
        }
        if cut {
            self.command("clear");
        }
    }

    pub fn paste_reference(&mut self) {
        match self.clipboard().and_then(|b| b.get_image().map_err(|e| e.to_string())) {
            Ok(i) => {
                let r = crate::colour::raster(i.width as u32, i.height as u32, &i.bytes);
                self.add_reference("Pasted", &r);
            }
            Err(_) => self.say("There is no picture on the clipboard"),
        }
    }

    pub fn paste(&mut self, new: bool) {
        let sys = self.clipboard().and_then(|b| b.get_image().map_err(|e| e.to_string()));
        let own = self.files.clip.clone();
        let (mut r, from, at) = match (sys, own) {
            // Our own copy keeps its full depth and place.
            (Ok(i), Some((px, r, c, at))) if i.width == r.width as usize && same_picture(&px, &i.bytes) => {
                (r, c, Some(at))
            }
            (Ok(i), _) => {
                let data = i
                    .bytes
                    .as_chunks::<4>()
                    .0
                    .iter()
                    .map(|p| p.map(|v| v as f32 / 255.0))
                    .collect();
                (
                    Raster {
                        width: i.width as u32,
                        height: i.height as u32,
                        data,
                    },
                    ColorSpace::Srgb,
                    None,
                )
            }
            (Err(_), Some((_, r, c, at))) => (r, c, Some(at)),
            (Err(_), None) => return self.say("There is no picture on the clipboard"),
        };
        if r.data.is_empty() {
            return;
        }
        if new || self.d().is_none() {
            let depth = if from == ColorSpace::LinearSrgb {
                Depth::F32
            } else {
                Depth::U16
            };
            let mut doc = Document::from_raster("Pasted", &r, depth);
            doc.color = from;
            self.add_doc(doc, "Pasted");
            self.open_studio();
            return;
        }
        let Some((doc, active)) = self.d().map(|d| (d.doc().clone(), d.active())) else {
            return;
        };
        match Converter::new(&from, &doc.color, OK) {
            Ok(c) => c.pixels(&mut r.data),
            Err(e) => return self.fail(&e.to_string()),
        }
        let mut l = Layer::new("Pasted", LayerKind::Raster(TileMap::from_raster(doc.depth, &r)));
        let c: Rect = doc.canvas();
        l.offset = at
            .filter(|a| c.contains(a.0, a.1))
            .unwrap_or(((c.width() - r.width as i32) / 2, (c.height() - r.height as i32) / 2));
        self.exec(Command::Add {
            layer: Box::new(l),
            above: active,
        });
        self.open_studio();
    }

    // ---- Closing ------------------------------------------------------------------------------------------------

    pub fn close(&mut self, i: usize) {
        let Some(d) = self.docs.get(i) else { return };
        let uid = d.uid;
        self.cur = i;
        self.tool_cancel();
        self.keep_settings();
        let Some(d) = self.d() else { return };
        // The catalog keeps the settings of its photos.
        let kept = d.photo_id.is_some() && App::photo_only(d.doc());
        if !d.ed.is_modified() || kept {
            self.forget(uid);
            if self.files.quitting {
                self.quit();
            }
            return;
        }
        let q = format!("\"{}\" has changes that are not saved.", d.name);
        self.show(
            Dialog::new("Save changes?", "Save", vec![p::note(&q)], |a, _| {
                a.save(false);
                Ok(())
            })
            .other("Don't save", move |a| {
                a.forget(uid);
                if a.files.quitting {
                    a.quit();
                }
            })
            .cancelled(|a| a.files.quitting = false),
        );
    }
    fn forget(&mut self, uid: u64) {
        self.drop_backup(uid);
        self.docs.retain(|d| d.uid != uid);
        self.lapse.forget(uid);
        self.thumbs.retain(|k, _| k.0 != uid);
        self.cur = self.cur.min(self.docs.len().saturating_sub(1));
        (self.split, self.dev.before) = (1.0, None);
        self.dirty.canvas = true;
        self.dirty.overlay = true;
        self.dirty.panels = true;
        if self.docs.is_empty() && !self.files.quitting && (self.studio() || self.workspace() == "develop") {
            self.set_workspace("home");
        }
    }

    /// Close everything, asking about unsaved work one document at a time.
    pub fn quit(&mut self) {
        if self.dialog.is_some() {
            return;
        }
        self.files.quitting = true;
        if let Some(j) = self.jobs.iter().find(|j| !j.progress.stopped()) {
            let q = format!("\"{}\" is still running.", j.name);
            self.show(
                Dialog::new("Quit now?", "Stop it and quit", vec![p::note(&q)], |a, _| {
                    a.jobs
                        .iter()
                        .for_each(|j| j.progress.stop.store(true, std::sync::atomic::Ordering::Relaxed));
                    a.quit();
                    Ok(())
                })
                .danger()
                .cancelled(|a| a.files.quitting = false),
            );
            return;
        }
        if !self.docs.is_empty() {
            self.close(self.docs.len() - 1);
            return;
        }
        self.hand_over();
        self.settings.save(&self.folders);
        if let Some((dir, lock)) = self.files.lock.take() {
            drop(lock);
            let _ = std::fs::remove_dir_all(dir);
        }
        let _ = slint::quit_event_loop();
    }

    // ---- Recovery -----------------------------------------------------------------------------------------------

    /// Claim a folder for this run and look for what earlier runs left behind.
    pub fn start_recovery(&mut self) {
        let root = self.folders.dir("recovery");
        for d in std::fs::read_dir(&root)
            .into_iter()
            .flatten()
            .flatten()
            .map(|d| d.path())
            .filter(|d| d.is_dir())
        {
            let Ok(lock) = std::fs::OpenOptions::new()
                .write(true)
                .create(true)
                .truncate(false)
                .open(d.join("lock"))
            else {
                continue;
            };
            // Locked means that copy of the program is still running.
            if lock.try_lock().is_err() {
                continue;
            }
            let mut any = false;
            for f in std::fs::read_dir(&d).into_iter().flatten().flatten().map(|f| f.path()) {
                if ext(&f) == EXTENSION
                    && let Some(note) = std::fs::read(f.with_extension("json"))
                        .ok()
                        .and_then(|t| serde_json::from_slice(&t).ok())
                {
                    any = true;
                    self.files.recovered.push(Recovered { file: f, note });
                }
            }
            drop(lock);
            if !any {
                let _ = std::fs::remove_dir_all(&d);
            }
        }
        let own = root.join(format!("{}-{}", std::process::id(), yarumi_library::now()));
        let made = std::fs::create_dir_all(&own)
            .and_then(|_| std::fs::File::create(own.join("lock")))
            .and_then(|f| f.try_lock().map(|_| f).map_err(Into::into));
        match made {
            Ok(f) => self.files.lock = Some((own, f)),
            Err(e) => self.fail(&format!("Recovery copies cannot be written: {e}")),
        }
    }

    pub fn autosave(&mut self) {
        let Some(dir) = self.files.lock.as_ref().map(|l| l.0.clone()) else {
            return;
        };
        let mut todo = Vec::new();
        for d in &mut self.docs {
            let doc = d.ed.committed().clone();
            if d.ed.is_modified() && d.backed_up.as_ref().is_none_or(|b| !Arc::ptr_eq(b, &doc)) {
                d.backed_up = Some(doc.clone());
                let note = Note {
                    name: d.name.clone(),
                    path: d.path.clone(),
                    photo: d.photo_id,
                };
                todo.push((dir.join(format!("{}.{EXTENSION}", d.uid)), doc, note));
            }
        }
        if todo.is_empty() {
            return;
        }
        self.quiet(
            "autosave",
            move || -> Result<(), String> {
                for (f, doc, note) in todo {
                    yarumi_project::Saver::default()
                        .save(&doc, &f)
                        .map_err(|e| e.to_string())?;
                    let n = serde_json::to_vec(&note).map_err(|e| e.to_string())?;
                    std::fs::write(f.with_extension("json"), n).map_err(|e| e.to_string())?;
                }
                Ok(())
            },
            |a, r| {
                if let Err(e) = r {
                    a.fail(&format!("A recovery copy could not be written: {e}"));
                }
            },
        );
    }
    fn drop_backup(&mut self, uid: u64) {
        if let Some((d, _)) = &self.files.lock {
            let f = d.join(format!("{uid}.{EXTENSION}"));
            let _ = std::fs::remove_file(f.with_extension("json"));
            let _ = std::fs::remove_file(f);
        }
        if let Some(d) = self.by_uid(uid) {
            d.backed_up = None;
        }
    }
    pub fn recover(&mut self, i: usize, open: bool) {
        if i >= self.files.recovered.len() {
            return;
        }
        let r = self.files.recovered.remove(i);
        self.dirty.panels = true;
        let clean = |f: &Path| {
            let _ = std::fs::remove_file(f.with_extension("json"));
            let _ = std::fs::remove_file(f);
        };
        if !open {
            clean(&r.file);
            return;
        }
        match yarumi_project::load(&r.file) {
            Ok(mut doc) => {
                yarumi_document::effects::refresh(&mut doc);
                let photo = App::photo_only(&doc);
                let d = self.add_doc(doc, &r.note.name);
                (d.path, d.photo_id) = (r.note.path, r.note.photo);
                self.set_workspace(if photo { "develop" } else { "edit" });
                // Keep the copy until this run has written its own.
                self.autosave();
                let f = r.file;
                self.timers.push({
                    let t = slint::Timer::default();
                    t.start(slint::TimerMode::SingleShot, Duration::from_secs(60), move || clean(&f));
                    t
                });
                self.say("Recovered. Save it to keep it.");
            }
            Err(e) => self.fail(&format!("The recovery copy cannot be read: {e}")),
        }
    }

    // ---- Home ---------------------------------------------------------------------------------------------------

    pub fn home_panels(&mut self) {
        let recent = self.settings.recent.clone();
        let missing: Vec<PathBuf> = recent
            .iter()
            .filter(|p| !self.files.thumbs.contains_key(*p))
            .cloned()
            .collect();
        if !missing.is_empty() {
            self.quiet(
                "recent",
                move || missing.into_iter().map(|p| (recent_thumb(&p), p)).collect::<Vec<_>>(),
                |a, v| {
                    for (t, p) in v {
                        a.files
                            .thumbs
                            .insert(p, t.map_or(Image::default(), |(w, h, px)| image(&px, w, h)));
                    }
                    a.dirty.panels = true;
                },
            );
        }
        let rows = recent
            .iter()
            .map(|f| RecentRow {
                path: f.to_string_lossy().as_ref().into(),
                name: f.file_name().unwrap_or_default().to_string_lossy().as_ref().into(),
                info: f.parent().map(|p| p.display().to_string()).unwrap_or_default().into(),
                thumb: self.files.thumbs.get(f).cloned().unwrap_or_default(),
            })
            .collect();
        let old = self
            .files
            .recovered
            .iter()
            .map(|r| RecentRow {
                name: r.note.name.as_str().into(),
                info: r
                    .note
                    .path
                    .as_ref()
                    .map_or("never saved".into(), |p| p.display().to_string())
                    .into(),
                ..Default::default()
            })
            .collect();
        self.global(|g| {
            panels::sync(&g.get_recent(), rows);
            panels::sync(&g.get_recovered(), old);
        });
    }
    pub fn open_recent(&mut self, i: usize) {
        let Some(f) = self.settings.recent.get(i).cloned() else {
            return;
        };
        if !f.exists() {
            self.settings.recent.remove(i);
            self.settings.save(&self.folders);
            self.dirty.panels = true;
            return self.fail(&format!(
                "{} is no longer there and was removed from the list",
                f.display()
            ));
        }
        let photo = yarumi_develop::is_raw(&f) || self.lib.by_path(&f).is_some();
        self.open_paths(vec![f], photo);
    }
}

/// The document as SVG with sRGB colours, and what is different in it.
pub fn svg_text(
    doc: &Document,
    digits: usize,
    editable: bool,
    outlines: bool,
    pixels: bool,
    nets: Option<usize>,
) -> Result<(String, Vec<String>), String> {
    let c = Converter::new(&doc.color, &ColorSpace::Srgb, OK).map_err(|e| e.to_string())?;
    fn recolor(l: &mut Arc<Layer>, c: &Converter) {
        let one = |v: &mut [f32; 4]| {
            let n = c.color([v[0], v[1], v[2]]);
            v[..3].copy_from_slice(&n);
        };
        match &mut Arc::make_mut(l).kind {
            LayerKind::Derived { source, .. } => yarumi_vector::recolor(source, |v| c.color(v)),
            LayerKind::Fill(v) => one(v),
            LayerKind::Gradient(g) => {
                one(&mut g.start);
                one(&mut g.end);
            }
            LayerKind::Group(v) => v.iter_mut().for_each(|l| recolor(l, c)),
            _ => {}
        }
    }
    let mut plain = doc.clone();
    plain.layers.iter_mut().for_each(|l| recolor(l, &c));
    // Pictures come from the layers as they are, one at a time.
    let picture = |l: &Layer| {
        let own = doc
            .layer(l.id)
            .filter(|l| !matches!(l.kind, LayerKind::Adjustment(_)))?;
        let mut alone = Document::new(doc.width, doc.height, doc.depth);
        alone.color = doc.color.clone();
        alone.layers = vec![Arc::new(Layer {
            visible: true,
            clip: false,
            ..own.clone()
        })];
        let area = edit::layer_bounds(own, doc.canvas()).grow(64).intersect(&doc.canvas());
        if area.is_empty() {
            return None;
        }
        let mut r = flatten_area(&alone, area);
        c.pixels(&mut r.data);
        let px: Vec<u8> = r
            .data
            .iter()
            .flat_map(|p| p.map(|v| (v.clamp(0.0, 1.0) * 255.0 + 0.5) as u8))
            .collect();
        let png = yarumi_formats::motion::write_png(r.width, r.height, &px).ok()?;
        Some(yarumi_vector::svg::Pixels { png, area })
    };
    Ok(yarumi_vector::svg::write(
        &plain,
        &yarumi_vector::svg::Options {
            digits,
            editable,
            outlines,
            pixels: if pixels { Some(&picture) } else { None },
            nets,
            ..Default::default()
        },
    ))
}

fn recent_thumb(f: &Path) -> Option<(u32, u32, Vec<u8>)> {
    // Large files would take long; their name is enough.
    if std::fs::metadata(f).ok()?.len() > 60_000_000 && !yarumi_develop::is_raw(f) {
        return None;
    }
    crate::jobs::guarded(|| {
        let (r, c) = match ext(f).as_str() {
            EXTENSION => {
                let mut d = yarumi_project::load(f).ok()?;
                yarumi_document::effects::refresh(&mut d);
                (flatten(&d), d.color)
            }
            "svg" | "svgz" => (
                yarumi_vector::svg::rasterize(&std::fs::read(f).ok()?, Some(320))
                    .ok()?
                    .0,
                ColorSpace::Srgb,
            ),
            "pdf" | "ai" => {
                let p = yarumi_formats::vector_pdf::Pages::open(std::fs::read(f).ok()?).ok()?;
                let r = yarumi_vector::svg::rasterize(p.svg(0).0.as_bytes(), Some(320)).ok()?.0;
                (r, ColorSpace::Srgb)
            }
            _ if yarumi_develop::is_raw(f) => (yarumi_develop::photo::embedded_preview(f)?, ColorSpace::Srgb),
            _ => {
                let l = yarumi_formats::load(f).ok()?;
                (l.raster, l.color)
            }
        };
        yarumi_formats::thumbnail(&r, &c, 320).ok()
    })
    .ok()
    .flatten()
}

/// Systems change the colour of transparent pixels and some drop transparency, so only opaque ones count.
fn same_picture(own: &[u8], got: &[u8]) -> bool {
    let near = |(a, b): (&[u8; 4], &[u8; 4])| a[3] < 255 || (0..3).all(|i| a[i].abs_diff(b[i]) <= 1);
    own.len() == got.len() && own.as_chunks().0.iter().zip(got.as_chunks().0).all(near)
}
pub fn same_file(a: &Path, b: &Path) -> bool {
    a == b || matches!((a.canonicalize(), b.canonicalize()), (Ok(a), Ok(b)) if a == b)
}
pub fn bytes(n: u64) -> String {
    match n {
        0..1024 => format!("{n} bytes"),
        1024..1_048_576 => format!("{:.0} KB", n as f64 / 1024.0),
        1_048_576..1_073_741_824 => format!("{:.1} MB", n as f64 / 1_048_576.0),
        _ => format!("{:.2} GB", n as f64 / 1_073_741_824.0),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn export_choices_survive_the_dialog() {
        for (name, o) in ExportOptions::presets() {
            let v = export_params(&o, None);
            let back = read_export(&Values(&v), &o);
            assert_eq!(
                serde_json::to_string(&back).unwrap(),
                serde_json::to_string(&o).unwrap(),
                "{name}"
            );
        }
        // Changing the format gives a depth it can write.
        let mut v = export_params(&ExportOptions::default(), None);
        v[0].value = FORMATS
            .iter()
            .filter(|f| !f.write.is_empty())
            .position(|f| f.name == "OpenEXR")
            .unwrap() as f32;
        assert_eq!(read_export(&Values(&v), &ExportOptions::default()).depth, Depth::F32);
    }
}
