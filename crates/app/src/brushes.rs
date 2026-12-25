//! The brush library of the Painting Studio and every setting of the present brush.

use crate::params::{self as p, Param};
use crate::state::{App, image};
use rayon::prelude::*;
use slint::Image;
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use yarumi_document::BlendMode;
use yarumi_document::brush::{Engine, Grain, Link, Sensor, Stamp, Steady, Target, Tip};
use yarumi_document::paint::{Brush, Symmetry};
use yarumi_document::presets::{self, Bundle, Preset};
use yarumi_ui::{BrushRow, RadialRow};

#[derive(Clone)]
pub struct Entry {
    pub key: String,
    pub preset: Preset,
    /// Files of one's own; what comes with the program or from other folders cannot be changed.
    pub file: Option<PathBuf>,
}

#[derive(Default)]
pub struct State {
    pub all: Vec<Entry>,
    search: String,
    category: String,
    /// Which preset each tool's brush came from.
    pub chosen: BTreeMap<String, String>,
    pictures: BTreeMap<(String, u32), Image>,
}

const PICTURE: (u32, u32) = (216, 72);
const EVERY: &str = "All brushes";
const FAVOURITES: &str = "Favourites";
const RECENT: &str = "Recently used";
const TOOLS: [(&str, &str); 4] = [
    ("brush", "Brush"),
    ("eraser", "Eraser"),
    ("smudge", "Smudge"),
    ("mixer", "Mixer brush"),
];

/// Every file in `dir` that holds brushes. Unreadable ones are reported and left alone.
fn read_folder(dir: &Path, own: bool, out: &mut Vec<Entry>, bad: &mut Vec<String>) {
    let mut files: Vec<PathBuf> = std::fs::read_dir(dir)
        .map(|r| r.flatten().map(|e| e.path()).filter(|p| p.is_file()).collect())
        .unwrap_or_default();
    files.sort();
    for f in files {
        match read_file(&f) {
            Ok(None) => {}
            Ok(Some((v, _))) => {
                for (i, preset) in v.into_iter().enumerate() {
                    out.push(Entry {
                        key: format!("{}#{i}", f.display()),
                        preset,
                        file: own.then(|| f.clone()),
                    });
                }
            }
            Err(e) => bad.push(format!("{}: {e}", f.display())),
        }
    }
}

/// The presets of a brush file and what could not be taken over; `None` for other files.
#[allow(clippy::type_complexity)]
fn read_file(f: &Path) -> Result<Option<(Vec<Preset>, Vec<String>)>, String> {
    let ext = f.extension().and_then(|e| e.to_str()).unwrap_or("").to_lowercase();
    if !["json", "ybrushes", "myb", "gbr", "png"].contains(&ext.as_str()) {
        return Ok(None);
    }
    // MyPaint puts a preview beside each brush; pictures are only read when asked for.
    if ext == "png" {
        return Ok(None);
    }
    let data = std::fs::read(f).map_err(|e| e.to_string())?;
    let name = crate::files::stem(f);
    match ext.as_str() {
        "myb" => {
            let (p, notes) = presets::from_mypaint(&name, &String::from_utf8_lossy(&data))?;
            Ok(Some((vec![p], notes)))
        }
        "gbr" => Ok(Some((vec![presets::from_gbr(&data)?], Vec::new()))),
        _ => Ok(Some((Bundle::read(&data)?, Vec::new()))),
    }
}

/// A picture as brush tip: where it is dark, or where it is opaque if it has transparency. `colored` keeps its colours.
pub fn stamp_from(f: &Path, colored: bool, invert: bool) -> Result<Stamp, String> {
    let l = yarumi_formats::load(f).map_err(|e| e.to_string())?;
    let (w, h, px) = yarumi_formats::thumbnail(&l.raster, &l.color, 512).map_err(|e| e.to_string())?;
    let data = if colored {
        px
    } else {
        let clear = px.as_chunks::<4>().0.iter().any(|p| p[3] < 250);
        px.as_chunks::<4>()
            .0
            .iter()
            .map(|p| {
                let light = (p[0] as u32 * 54 + p[1] as u32 * 183 + p[2] as u32 * 19) / 256;
                if clear {
                    p[3]
                } else if invert {
                    light as u8
                } else {
                    255 - light as u8
                }
            })
            .collect()
    };
    Stamp::new(w, h, data).ok_or("This picture cannot be used as a brush".into())
}

impl App {
    /// Read the collection, the user's own brushes and the extra folders again.
    pub fn load_brushes(&mut self) {
        let mut v: Vec<Entry> = presets::collection()
            .into_iter()
            .map(|preset| Entry {
                key: preset.name.clone(),
                preset,
                file: None,
            })
            .collect();
        let mut bad = Vec::new();
        read_folder(&self.folders.dir("brushes"), true, &mut v, &mut bad);
        for d in &self.settings.brush_folders {
            read_folder(d, false, &mut v, &mut bad);
        }
        self.brushes.all = v;
        // Brushes named in an earlier version lived in the settings.
        for (name, brush) in std::mem::take(&mut self.settings.brushes) {
            let _ = self.keep_brush(Preset {
                name,
                brush,
                ..Default::default()
            });
        }
        for b in bad {
            tracing::warn!("brush not read: {b}");
        }
    }

    /// Write a new preset of one's own and return its key.
    pub fn keep_brush(&mut self, preset: Preset) -> Result<String, String> {
        let dir = self.folders.dir("brushes");
        let safe: String = preset
            .name
            .chars()
            .map(|c| {
                if c.is_alphanumeric() || c == ' ' || c == '-' {
                    c
                } else {
                    '_'
                }
            })
            .take(60)
            .collect();
        let safe = if safe.trim().is_empty() { "Brush" } else { safe.trim() };
        let f = (1..)
            .map(|i| {
                dir.join(if i == 1 {
                    format!("{safe}.json")
                } else {
                    format!("{safe} {i}.json")
                })
            })
            .find(|f| !f.exists())
            .ok_or("No free file name")?;
        let key = format!("{}#0", f.display());
        yarumi_formats::write_file(&f, &Bundle::write(vec![preset.clone()]), false).map_err(|e| e.to_string())?;
        self.brushes.all.push(Entry {
            key: key.clone(),
            preset,
            file: Some(f),
        });
        self.dirty.panels = true;
        Ok(key)
    }
    fn chosen_brush(&self) -> Option<usize> {
        let k = self.brushes.chosen.get(&self.tool.id)?;
        self.brushes.all.iter().position(|e| e.key == *k)
    }
    /// Change a preset of one's own on disk and in the list.
    fn change_preset(&mut self, i: usize, f: impl FnOnce(&mut Preset)) -> Result<(), String> {
        let e = self.brushes.all.get_mut(i).ok_or("The preset is gone")?;
        let file = e
            .file
            .clone()
            .ok_or("This brush comes with the program; duplicate it first")?;
        let mut new = e.preset.clone();
        f(&mut new);
        yarumi_formats::write_file(&file, &Bundle::write(vec![new.clone()]), true).map_err(|e| e.to_string())?;
        // Its picture is known by the version, and a restored brush has a new one too.
        e.preset = new;
        self.dirty.panels = true;
        Ok(())
    }

    fn shown_brushes(&self) -> Vec<usize> {
        let s = &self.brushes;
        let known = |k: &String| s.all.iter().position(|e| e.key == *k);
        let v: Vec<usize> = match s.category.as_str() {
            RECENT => self.settings.brush_recent.iter().filter_map(known).collect(),
            FAVOURITES => self.settings.brush_favourites.iter().filter_map(known).collect(),
            c => (0..s.all.len())
                .filter(|i| c.is_empty() || c == EVERY || s.all[*i].preset.category == c)
                .collect(),
        };
        v.into_iter().filter(|i| s.all[*i].preset.matches(&s.search)).collect()
    }
    fn categories(&self) -> Vec<String> {
        let mut v: Vec<String> = [EVERY, FAVOURITES, RECENT].map(String::from).into();
        for e in &self.brushes.all {
            if !v.contains(&e.preset.category) {
                v.push(e.preset.category.clone());
            }
        }
        v
    }
    pub fn brush_filter(&self) -> Vec<Param> {
        let c = self.categories();
        let at = c.iter().position(|x| *x == self.brushes.category).unwrap_or(0);
        let mut find = p::hinted("search", "", &self.brushes.search, "Search name, category or tag");
        find.kind = "search".into();
        vec![find, p::choice("category", "", c, at)]
    }
    pub fn brush_rows(&mut self) -> Vec<BrushRow> {
        let shown = self.shown_brushes();
        let now = self.brushes.chosen.get(&self.tool.id).cloned();
        let rows = shown
            .iter()
            .map(|i| {
                let e = &self.brushes.all[*i];
                BrushRow {
                    id: e.key.as_str().into(),
                    name: e.preset.name.as_str().into(),
                    info: e.preset.category.as_str().into(),
                    picture: self.brush_picture(e),
                    selected: now.as_ref() == Some(&e.key),
                    favourite: self.settings.brush_favourites.contains(&e.key),
                }
            })
            .collect();
        self.paint_pictures(&shown);
        rows
    }
    fn brush_picture(&self, e: &Entry) -> Image {
        let k = (e.key.clone(), e.preset.version);
        self.brushes.pictures.get(&k).cloned().unwrap_or_default()
    }
    /// Draw missing preview strokes, a few at a time so the first ones show soon.
    fn paint_pictures(&mut self, of: &[usize]) {
        let todo: Vec<(String, Preset)> = of
            .iter()
            .map(|i| &self.brushes.all[*i])
            .filter(|e| !self.brushes.pictures.contains_key(&(e.key.clone(), e.preset.version)))
            .take(12)
            .map(|e| (e.key.clone(), e.preset.clone()))
            .collect();
        if todo.is_empty() {
            return;
        }
        self.quiet(
            "strokes",
            move || {
                todo.into_par_iter()
                    .map(|(k, x)| {
                        let r = presets::preview(&x, PICTURE.0, PICTURE.1, [0.13, 0.12, 0.2], [0.957, 0.945, 0.918]);
                        let px: Vec<u8> = r
                            .data
                            .iter()
                            .flat_map(|c| c.map(|v| (v.clamp(0.0, 1.0) * 255.0 + 0.5) as u8))
                            .collect();
                        ((k, x.version), px)
                    })
                    .collect::<Vec<_>>()
            },
            |a, v| {
                for (k, px) in v {
                    a.brushes.pictures.insert(k, image(&px, PICTURE.0, PICTURE.1));
                }
                a.dirty.panels = true;
            },
        );
    }

    pub fn pick_brush(&mut self, key: &str) {
        let Some(e) = self.brushes.all.iter().find(|e| e.key == key) else {
            return;
        };
        let (tool, brush) = (e.preset.tool.clone(), e.preset.brush.clone());
        self.set_tool(&tool);
        self.tool.brushes.insert(tool.clone(), brush);
        self.brushes.chosen.insert(tool, key.into());
        let r = &mut self.settings.brush_recent;
        r.retain(|k| k != key);
        r.insert(0, key.into());
        r.truncate(16);
        self.dirty.panels = true;
        self.dirty.overlay = true;
    }
    pub fn brush_action(&mut self, key: &str, what: &str) {
        self.dirty.panels = true;
        match what {
            "click" => self.pick_brush(key),
            "star" => {
                let f = &mut self.settings.brush_favourites;
                match f.iter().position(|k| k == key) {
                    Some(i) => drop(f.remove(i)),
                    None => f.push(key.into()),
                }
                self.settings.save(&self.folders);
            }
            "menu" | "double" => {
                self.pick_brush(key);
                self.brush_command("brush-edit");
            }
            _ => {}
        }
    }
    pub fn brush_filter_param(&mut self, id: &str, t: &str) {
        match id {
            "search" => self.brushes.search = t.trim().into(),
            _ => self.brushes.category = t.into(),
        }
        self.dirty.panels = true;
    }

    pub fn brush_command(&mut self, id: &str) {
        let now = self.chosen_brush();
        let need = "Choose a brush in the list first";
        match id {
            "brush-save" => {
                let tool = self.tool.id.clone();
                let tool = TOOLS.iter().find(|t| t.0 == tool).map_or("brush", |t| t.0).to_string();
                let preset = Preset {
                    name: String::new(),
                    tool,
                    brush: self.tool.brush(),
                    ..Default::default()
                };
                self.preset_dialog("Keep this brush", preset, None);
            }
            "brush-duplicate" | "brush-edit" => {
                let Some(i) = now else { return self.say(need) };
                let mut x = self.brushes.all[i].preset.clone();
                if id == "brush-edit" && self.brushes.all[i].file.is_some() {
                    self.preset_dialog("Brush preset", x, Some(i));
                } else {
                    x.name = format!("{} copy", x.name);
                    x.older.clear();
                    x.version = 1;
                    self.preset_dialog("Copy of the brush", x, None);
                }
            }
            "brush-delete" => {
                let Some(i) = now else { return self.say(need) };
                let e = &self.brushes.all[i];
                let Some(f) = e.file.clone() else {
                    return self.say("This brush comes with the program or from a brush folder and stays there");
                };
                let q = format!("Delete the brush \"{}\"? Its file is removed.", e.preset.name);
                let key = e.key.clone();
                self.show(
                    crate::dialogs::Dialog::new("Delete brush", "Delete", vec![p::note(&q)], move |a, _| {
                        std::fs::remove_file(&f).map_err(|e| e.to_string())?;
                        a.brushes.all.retain(|e| e.key != key);
                        a.settings.brush_favourites.retain(|k| *k != key);
                        a.settings.brush_recent.retain(|k| *k != key);
                        a.dirty.panels = true;
                        Ok(())
                    })
                    .danger(),
                );
            }
            "brush-import" => self.pick_files(
                "Import brushes",
                &[
                    ("Brushes", &["ybrushes", "json", "myb", "gbr"]),
                    (
                        "Pictures as brush tips",
                        &["png", "jpg", "jpeg", "webp", "tif", "tiff", "bmp"],
                    ),
                ],
                true,
                |a, files| a.import_brushes(files),
            ),
            "brush-export" => {
                let v: Vec<Preset> = self
                    .shown_brushes()
                    .into_iter()
                    .map(|i| self.brushes.all[i].preset.clone())
                    .collect();
                if v.is_empty() {
                    return self.say("No brush is shown");
                }
                let n = v.len();
                self.pick_target(
                    "Export the shown brushes",
                    "Brushes.ybrushes",
                    "ybrushes",
                    move |a, f| match yarumi_formats::write_file(&f, &Bundle::write(v), true) {
                        Ok(()) => a.say(&format!("{n} brushes written to {}", f.display())),
                        Err(e) => a.fail(&e.to_string()),
                    },
                );
            }
            "brush-folder" => self.pick_folder("A folder with brushes", |a, f| {
                if !a.settings.brush_folders.contains(&f) {
                    a.settings.brush_folders.push(f);
                    a.settings.save(&a.folders);
                }
                a.load_brushes();
                a.dirty.panels = true;
            }),
            _ => {}
        }
    }

    pub fn import_brushes(&mut self, files: Vec<PathBuf>) {
        let (mut n, mut bad, mut notes) = (0, Vec::new(), Vec::new());
        let mut last = None;
        for f in files {
            let r = match read_file(&f) {
                Ok(None) => stamp_from(&f, false, false).map(|s| {
                    let brush = Brush {
                        size: s.width.max(s.height) as f32,
                        tip: Tip::Image,
                        tip_image: Some(s),
                        hardness: 1.0,
                        spacing: 0.15,
                        ..Default::default()
                    };
                    let x = Preset {
                        name: crate::files::stem(&f),
                        brush,
                        ..Default::default()
                    };
                    (vec![x], Vec::new())
                }),
                Ok(Some(v)) => Ok(v),
                Err(e) => Err(e),
            };
            match r {
                Ok((v, more)) => {
                    for x in v {
                        match self.keep_brush(x) {
                            Ok(k) => {
                                n += 1;
                                last = Some(k);
                            }
                            Err(e) => bad.push(e),
                        }
                    }
                    notes.extend(more);
                }
                Err(e) => bad.push(format!("{}: {e}", f.display())),
            }
        }
        if let Some(k) = last {
            self.brushes.category = self
                .brushes
                .all
                .iter()
                .find(|e| e.key == k)
                .map_or(String::new(), |e| e.preset.category.clone());
            self.brushes.search.clear();
            self.pick_brush(&k);
        }
        notes.sort();
        notes.dedup();
        if !notes.is_empty() {
            let t = format!(
                "{n} brushes imported. Not everything has a counterpart here:\n{}",
                notes.join("\n")
            );
            self.message("Brushes imported", &t);
        } else if bad.is_empty() {
            self.say(&format!("{n} brushes imported"));
        }
        if !bad.is_empty() {
            self.fail(&bad.join("\n"));
        }
    }

    /// Name, category and tags; `at` is the preset to change, otherwise a new one is made.
    fn preset_dialog(&mut self, title: &str, x: Preset, at: Option<usize>) {
        let kinds: Vec<&str> = TOOLS.iter().map(|t| t.1).collect();
        let tool = TOOLS.iter().position(|t| t.0 == x.tool).unwrap_or(0);
        let mut v = vec![
            p::hinted("name", "Name", &x.name, "Name of the brush"),
            p::text("category", "Category", &x.category),
            p::hinted("tags", "Tags", &x.tags.join(" "), "Words to find it by"),
            p::choice("tool", "Used by", kinds, tool),
        ];
        if at.is_some() {
            let old = (0..x.older.len()).map(|i| format!("Version {}", x.version as usize - x.older.len() + i));
            v.push(p::choice(
                "older",
                "Go back to",
                ["Present version".to_string()]
                    .into_iter()
                    .chain(old.collect::<Vec<_>>().into_iter().rev()),
                0,
            ));
        }
        self.ask(title, "Keep", v, move |a, v| {
            let name = v.text("name").trim().to_string();
            if name.is_empty() {
                return Err("Give the brush a name".into());
            }
            let set = {
                let (category, tags) = (v.text("category").trim().to_string(), v.text("tags"));
                let tool = TOOLS[v.index("tool").min(3)].0;
                move |x: &mut Preset| {
                    x.name = name.clone();
                    x.category = if category.is_empty() {
                        "My brushes".into()
                    } else {
                        category.clone()
                    };
                    x.tags = tags.split_whitespace().map(String::from).collect();
                    x.tool = tool.into();
                }
            };
            let key = match at {
                Some(i) => {
                    let back = v.index("older");
                    a.change_preset(i, |x| {
                        set(x);
                        if back > 0 {
                            x.restore(x.older.len() - back);
                        }
                    })?;
                    a.brushes.all[i].key.clone()
                }
                None => {
                    let mut x = x.clone();
                    set(&mut x);
                    a.keep_brush(x)?
                }
            };
            a.pick_brush(&key);
            Ok(())
        });
    }

    // ---- Settings of the present brush --------------------------------------------------------------------------

    pub fn brush_params(&self) -> Vec<Param> {
        if !self.tool.uses_brush() {
            return vec![p::note("Choose a painting tool or a brush to see its settings.")];
        }
        let b = self.tool.brush();
        let simple = !["brush", "eraser", "mixer", "smudge", "pencil"].contains(&self.tool.id.as_str());
        let pc = |id: &str, l: &str, v: f32, reset: f32| p::slider(id, l, v * 100.0, 0.0, 100.0, reset, 0);
        let mut v = Vec::new();
        if let Some(i) = self.chosen_brush() {
            let e = &self.brushes.all[i];
            let same = e.preset.brush == b;
            let state = if same { "" } else { " (changed)" };
            v.push(p::title(&format!("{}{state}", e.preset.name)));
            if !same {
                if e.file.is_some() {
                    v.push(p::primary("store", "Save the changes"));
                } else {
                    v.push(p::primary("keep", "Keep as a new preset…"));
                }
                v.push(p::button("reset", "Undo the changes"));
            }
        } else {
            v.push(p::button("keep", "Keep as a preset…"));
        }
        let group = |v: &mut Vec<Param>, name: &str| {
            let open = self.open_groups.contains(&format!("brush {name}"));
            v.push(p::header(&format!("fold:{name}"), name, open));
            open
        };
        v.push(p::slider("size", "Size", b.size, 1.0, 1000.0, 40.0, 0));
        v.push(pc("opacity", "Opacity", b.opacity, 100.0));
        v.push(p::slider("flow", "Flow", b.flow * 100.0, 1.0, 100.0, 100.0, 0));
        v.push(pc("hardness", "Hardness", b.hardness, 80.0));
        if group(&mut v, "Tip") {
            v.push(p::choice(
                "tip",
                "Shape",
                Tip::ALL.iter().map(|t| t.label()),
                Tip::ALL.iter().position(|t| *t == b.tip).unwrap_or(0),
            ));
            v.push(p::button("tip-load", "Load a picture as tip…"));
            v.push(p::button("tip-take", "Take the selected area as tip"));
            v.push(p::slider(
                "roundness",
                "Roundness",
                b.roundness * 100.0,
                2.0,
                100.0,
                100.0,
                0,
            ));
            v.push(p::slider("angle", "Angle", b.angle, -180.0, 180.0, 0.0, 0));
            v.push(p::toggle("pencil", "Hard, stepped edges", b.pencil));
            let second = ["None".to_string()].into_iter().chain(
                Tip::ALL
                    .iter()
                    .filter(|t| **t != Tip::Image)
                    .map(|t| t.label().to_string()),
            );
            let at = b
                .second
                .and_then(|s| Tip::ALL.iter().position(|t| *t == s.0))
                .map_or(0, |i| i + 1);
            v.push(p::choice("second", "Second tip", second, at));
            if let Some(s) = b.second {
                v.push(p::slider("second-size", "Its size", s.1 * 100.0, 5.0, 300.0, 50.0, 0));
            }
        }
        if group(&mut v, "Stroke") {
            v.push(p::slider("spacing", "Spacing", b.spacing * 100.0, 1.0, 400.0, 10.0, 0));
            v.push(p::slider("scatter", "Scatter", b.scatter * 100.0, 0.0, 400.0, 0.0, 0));
            v.push(p::slider(
                "particles",
                "Particles",
                b.particles as f32,
                0.0,
                200.0,
                0.0,
                0,
            ));
            if b.particles > 0 {
                v.push(p::slider(
                    "particle-size",
                    "Their size",
                    b.particle_size * 100.0,
                    1.0,
                    100.0,
                    10.0,
                    0,
                ));
            }
            v.push(p::slider("taper-in", "Thin start", b.taper_in, 0.0, 1000.0, 0.0, 0));
            v.push(p::slider("taper-out", "Thin end", b.taper_out, 0.0, 1000.0, 0.0, 0));
            v.push(p::toggle("airbrush", "Goes on spraying while held still", b.airbrush));
        }
        if group(&mut v, "Steady line") {
            v.push(p::choice(
                "steady",
                "Way",
                Steady::ALL.iter().map(|t| t.label()),
                Steady::ALL.iter().position(|t| *t == b.steady).unwrap_or(0),
            ));
            v.push(pc("smoothing", "Strength", b.smoothing, 0.0));
            v.push(p::toggle("corners", "Keep sharp corners", b.corners));
            v.push(p::note(
                "More strength is calmer but follows later. Curve fitting redraws the line when it ends.",
            ));
        }
        if group(&mut v, "Pen and hand") {
            if self.tool.id != "pencil" {
                v.push(p::toggle("pressure-size", "Pressure changes the size", b.pressure_size));
                v.push(p::toggle(
                    "pressure-opacity",
                    "Pressure changes the flow",
                    b.pressure_opacity,
                ));
            }
            for (i, l) in b.links.iter().enumerate() {
                let name = format!("{} → {}", l.sensor.label(), l.target.label());
                let open = self.open_groups.contains(&format!("brush link{i}"));
                v.push(p::header(&format!("fold:link{i}"), &name, open));
                if !open {
                    continue;
                }
                let at = Sensor::ALL.iter().position(|s| *s == l.sensor).unwrap_or(0);
                v.push(p::choice(
                    &format!("l{i}:sensor"),
                    "Sensor",
                    Sensor::ALL.iter().map(|s| s.label()),
                    at,
                ));
                let at = Target::ALL.iter().position(|s| *s == l.target).unwrap_or(0);
                v.push(p::choice(
                    &format!("l{i}:target"),
                    "Changes",
                    Target::ALL.iter().map(|s| s.label()),
                    at,
                ));
                v.push(p::slider(
                    &format!("l{i}:amount"),
                    "Amount",
                    l.amount * 100.0,
                    -100.0,
                    100.0,
                    100.0,
                    0,
                ));
                for (k, n) in ["At a quarter", "At half", "At three quarters"].iter().enumerate() {
                    let reset = (k + 1) as f32 * 25.0;
                    v.push(p::slider(
                        &format!("l{i}:c{k}"),
                        n,
                        l.curve[k] * 100.0,
                        0.0,
                        100.0,
                        reset,
                        0,
                    ));
                }
                v.push(p::button(&format!("l{i}:remove"), "Remove this"));
            }
            v.push(p::button("link-add", "Add a sensor"));
        }
        if !simple && group(&mut v, "Grain") {
            v.push(pc("texture", "Strength", b.texture, 0.0));
            v.push(p::choice(
                "grain",
                "Surface",
                Grain::ALL.iter().map(|t| t.label()),
                Grain::ALL.iter().position(|t| *t == b.grain).unwrap_or(0),
            ));
            v.push(p::slider(
                "grain-scale",
                "Scale",
                b.grain_scale * 100.0,
                10.0,
                1000.0,
                100.0,
                0,
            ));
            v.push(p::button("grain-load", "Load a picture as surface…"));
        }
        if !simple && group(&mut v, "Paint") {
            v.push(p::choice(
                "engine",
                "Paint",
                Engine::ALL.iter().map(|t| t.label()),
                Engine::ALL.iter().position(|t| *t == b.engine).unwrap_or(0),
            ));
            if b.engine != Engine::Stamp && b.engine != Engine::Pixel {
                let wet = if b.engine == Engine::Wash {
                    "Spreads"
                } else {
                    "Takes up colour"
                };
                v.push(pc("wetness", wet, b.wetness, 50.0));
                v.push(pc("load", "Paint load", b.load, 100.0));
            }
            v.push(p::toggle("pigment", "Mix like pigments", b.pigment));
            v.push(p::choice(
                "blend",
                "Blend",
                BlendMode::ALL.iter().map(|m| m.label()),
                BlendMode::ALL.iter().position(|m| *m == b.blend).unwrap_or(0),
            ));
            v.push(p::button(
                "pattern-load",
                if b.pattern.is_some() {
                    "Load another pattern…"
                } else {
                    "Paint with a pattern…"
                },
            ));
            if b.pattern.is_some() {
                v.push(p::button("pattern-off", "Paint with the colour again"));
            }
        }
        if !simple && group(&mut v, "Chance") {
            v.push(pc("size-jitter", "Size", b.size_jitter, 0.0));
            v.push(pc("angle-jitter", "Angle", b.angle_jitter, 0.0));
            v.push(pc("opacity-jitter", "Opacity", b.opacity_jitter, 0.0));
            v.push(pc("hue-jitter", "Hue", b.hue_jitter, 0.0));
            v.push(pc("light-jitter", "Lightness", b.light_jitter, 0.0));
        }
        if !simple && group(&mut v, "Symmetry") {
            let (kind, n) = match b.symmetry {
                Symmetry::None => (0, 0),
                Symmetry::Vertical => (1, 0),
                Symmetry::Horizontal => (2, 0),
                Symmetry::Both => (3, 0),
                Symmetry::Radial(n) => (4, n),
                Symmetry::Kaleidoscope(n) => (5, n),
            };
            let all = [
                "None",
                "Left / right",
                "Top / bottom",
                "Four ways",
                "Radial",
                "Kaleidoscope",
            ];
            v.push(p::choice("symmetry", "Kind", all, kind));
            if n > 0 {
                v.push(p::slider("copies", "Copies", n as f32, 2.0, 32.0, 6.0, 0));
            }
            v.push(p::note(
                "The middle is the middle of the picture, or a Mirror guide where there is one.",
            ));
        }
        v
    }

    pub fn brush_param(&mut self, id: &str, v: f32, _t: &str) {
        self.dirty.panels = true;
        self.dirty.overlay = true;
        if let Some(g) = id.strip_prefix("fold:") {
            let k = format!("brush {g}");
            if !self.open_groups.remove(&k) {
                self.open_groups.insert(k);
            }
            return;
        }
        let i = v.max(0.0) as usize;
        let mut b = self.tool.brush();
        let (on, f) = (v > 0.5, v / 100.0);
        match id {
            "keep" => return self.brush_command("brush-save"),
            "store" => {
                if let Some(i) = self.chosen_brush()
                    && let Err(e) = self.change_preset(i, |x| x.change(b))
                {
                    self.fail(&e);
                }
                return;
            }
            "reset" => {
                if let Some(e) = self.chosen_brush().map(|i| &self.brushes.all[i]) {
                    b = e.preset.brush.clone();
                }
            }
            "size" => b.size = v,
            "opacity" => b.opacity = f,
            "flow" => b.flow = f,
            "hardness" => b.hardness = f,
            "tip" => {
                b.tip = Tip::ALL[i.min(Tip::ALL.len() - 1)];
                if b.tip == Tip::Image && b.tip_image.is_none() {
                    return self.brush_picture_file("tip-load");
                }
            }
            "tip-load" | "grain-load" | "pattern-load" => return self.brush_picture_file(id),
            "tip-take" => return self.tip_from_canvas(),
            "roundness" => b.roundness = f,
            "angle" => b.angle = v,
            "pencil" => b.pencil = on,
            "second" => {
                b.second = i
                    .checked_sub(1)
                    .map(|i| (Tip::ALL[i.min(4)], b.second.map_or(0.5, |s| s.1)))
            }
            "second-size" => b.second = b.second.map(|s| (s.0, f)),
            "spacing" => b.spacing = f,
            "scatter" => b.scatter = f,
            "particles" => b.particles = i as u16,
            "particle-size" => b.particle_size = f,
            "taper-in" => b.taper_in = v,
            "taper-out" => b.taper_out = v,
            "airbrush" => b.airbrush = on,
            "steady" => b.steady = Steady::ALL[i.min(Steady::ALL.len() - 1)],
            "smoothing" => b.smoothing = f,
            "corners" => b.corners = on,
            "pressure-size" => b.pressure_size = on,
            "pressure-opacity" => b.pressure_opacity = on,
            "link-add" => {
                self.open_groups.insert(format!("brush link{}", b.links.len()));
                b.links.push(Link::new(Sensor::Pressure, Target::Size, 1.0));
            }
            "texture" => b.texture = f,
            "grain" => {
                b.grain = Grain::ALL[i.min(Grain::ALL.len() - 1)];
                if b.grain == Grain::Image && b.grain_image.is_none() {
                    return self.brush_picture_file("grain-load");
                }
            }
            "grain-scale" => b.grain_scale = f,
            "engine" => b.engine = Engine::ALL[i.min(3)],
            "wetness" => b.wetness = f,
            "load" => b.load = f,
            "pigment" => b.pigment = on,
            "blend" => b.blend = BlendMode::ALL[i.min(BlendMode::ALL.len() - 1)],
            "pattern-off" => b.pattern = None,
            "size-jitter" => b.size_jitter = f,
            "angle-jitter" => b.angle_jitter = f,
            "opacity-jitter" => b.opacity_jitter = f,
            "hue-jitter" => b.hue_jitter = f,
            "light-jitter" => b.light_jitter = f,
            "symmetry" => {
                b.symmetry = [
                    Symmetry::None,
                    Symmetry::Vertical,
                    Symmetry::Horizontal,
                    Symmetry::Both,
                    Symmetry::Radial(6),
                    Symmetry::Kaleidoscope(6),
                ][i.min(5)]
            }
            "copies" => {
                let n = (i as u8).clamp(2, 32);
                b.symmetry = match b.symmetry {
                    Symmetry::Kaleidoscope(_) => Symmetry::Kaleidoscope(n),
                    _ => Symmetry::Radial(n),
                }
            }
            _ => {
                let Some((k, what)) = id
                    .strip_prefix('l')
                    .and_then(|r| r.split_once(':'))
                    .and_then(|(k, w)| Some((k.parse::<usize>().ok()?, w)))
                    .filter(|(k, _)| *k < b.links.len())
                else {
                    return;
                };
                let l = &mut b.links[k];
                match what {
                    "sensor" => l.sensor = Sensor::ALL[i.min(Sensor::ALL.len() - 1)],
                    "target" => l.target = Target::ALL[i.min(Target::ALL.len() - 1)],
                    "amount" => l.amount = f,
                    "remove" => drop(b.links.remove(k)),
                    c => {
                        if let Some(p) = c
                            .strip_prefix('c')
                            .and_then(|c| c.parse::<usize>().ok())
                            .and_then(|c| l.curve.get_mut(c))
                        {
                            *p = f;
                        }
                    }
                }
            }
        }
        self.tool.brushes.insert(self.tool.id.clone(), b);
    }

    fn brush_picture_file(&mut self, id: &str) {
        let what = id.trim_end_matches("-load").to_string();
        self.pick_files(
            "Choose a picture",
            &[("Pictures", &["png", "jpg", "jpeg", "webp", "tif", "tiff", "bmp", "gif"])],
            false,
            move |a, f| match stamp_from(&f[0], what == "pattern", what == "grain") {
                Ok(s) => a.set_brush_picture(&what, s),
                Err(e) => a.fail(&e),
            },
        );
    }
    fn set_brush_picture(&mut self, what: &str, s: Stamp) {
        let mut b = self.tool.brush();
        match what {
            "tip" => (b.tip, b.tip_image) = (Tip::Image, Some(s)),
            "grain" => {
                (b.grain, b.grain_image) = (Grain::Image, Some(s));
                b.texture = if b.texture == 0.0 { 0.7 } else { b.texture };
            }
            _ => b.pattern = Some(s),
        }
        self.tool.brushes.insert(self.tool.id.clone(), b);
        self.dirty.panels = true;
    }
    /// What is selected on the visible picture becomes the tip: dark paints, light does not.
    fn tip_from_canvas(&mut self) {
        let Some(doc) = self.d().map(|d| d.doc().clone()) else {
            return;
        };
        let Some(sel) = &doc.selection else {
            return self.say("Select the area to use first");
        };
        let r = sel.bounds().intersect(&doc.canvas());
        let px = yarumi_document::composite::flatten_area(&doc, r);
        let mut px = px;
        for (i, c) in px.data.iter_mut().enumerate() {
            let (x, y) = (r.x0 + i as i32 % r.width(), r.y0 + i as i32 / r.width());
            let ink = c[3] * (1.0 - yarumi_document::blend::lum([c[0], c[1], c[2]])) * sel.get(x, y);
            *c = [0.0, 0.0, 0.0, ink];
        }
        let k = 512.0 / px.width.max(px.height) as f32;
        if k < 1.0 {
            let (w, h) = (
                (px.width as f32 * k).max(1.0) as u32,
                (px.height as f32 * k).max(1.0) as u32,
            );
            px = yarumi_document::transform::resize(&px, w, h);
        }
        let data = px
            .data
            .iter()
            .map(|c| (c[3].clamp(0.0, 1.0) * 255.0 + 0.5) as u8)
            .collect();
        match Stamp::new(px.width, px.height, data) {
            Some(s) => {
                self.set_brush_picture("tip", s);
                self.say("The tip is what was dark in the selection");
            }
            None => self.say("The selection is empty"),
        }
    }

    // ---- Quick menu ---------------------------------------------------------------------------------------------

    /// Favourite and recent brushes in a ring around the pointer, recent colours inside.
    pub fn open_radial(&mut self, x: f64, y: f64) {
        let c = (
            x.clamp(150.0, (self.size.0 - 150.0).max(150.0)),
            y.clamp(150.0, (self.size.1 - 150.0).max(150.0)),
        );
        let mut keys = self.settings.brush_favourites.clone();
        for k in &self.settings.brush_recent {
            if !keys.contains(k) {
                keys.push(k.clone());
            }
        }
        for e in &self.brushes.all {
            if keys.len() < 10 && e.preset.tool == "brush" && !keys.contains(&e.key) {
                keys.push(e.key.clone());
            }
        }
        let shown: Vec<usize> = keys
            .iter()
            .filter_map(|k| self.brushes.all.iter().position(|e| e.key == *k))
            .take(10)
            .collect();
        self.paint_pictures(&shown);
        let place = |i: usize, n: usize, r: f64| {
            let (s, k) = (i as f64 * std::f64::consts::TAU / n.max(1) as f64 - std::f64::consts::FRAC_PI_2).sin_cos();
            ((c.0 + k * r) as f32, (c.1 + s * r) as f32)
        };
        let mut v: Vec<RadialRow> = shown
            .iter()
            .enumerate()
            .map(|(i, b)| {
                let e = &self.brushes.all[*b];
                let (x, y) = place(i, shown.len(), 112.0);
                RadialRow {
                    id: format!("brush:{}", e.key).into(),
                    label: e.preset.name.as_str().into(),
                    x,
                    y,
                    size: 58.0,
                    picture: self.brush_picture(e),
                    brush: true,
                    ..Default::default()
                }
            })
            .collect();
        let colors: Vec<[f32; 3]> = self.recent_colors().into_iter().take(10).collect();
        for (i, k) in colors.iter().enumerate() {
            let (x, y) = place(i, colors.len(), 58.0);
            v.push(RadialRow {
                id: format!("color:{}", p::to_hex(*k)).into(),
                label: format!("Colour {}", p::to_hex(*k)).into(),
                x,
                y,
                size: 26.0,
                color: p::to_color(*k),
                ..Default::default()
            });
        }
        v.push(RadialRow {
            id: "eraser".into(),
            label: "Eraser, or back to the brush".into(),
            x: c.0 as f32,
            y: c.1 as f32,
            size: 40.0,
            color: p::to_color(self.fg),
            ..Default::default()
        });
        self.global(|g| {
            crate::panels::sync(&g.get_radial(), v);
            g.set_radial_open(true);
        });
    }
    pub fn radial_param(&mut self, id: &str) {
        match id.split_once(':') {
            Some(("brush", k)) => self.pick_brush(k),
            Some(("color", c)) => {
                if let Some(c) = p::from_hex(c) {
                    self.set_fg(c);
                }
            }
            _ => self.set_tool(if self.tool.id == "eraser" { "brush" } else { "eraser" }),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn brush_files_of_every_kind_are_read() {
        let d = std::env::temp_dir().join(format!("yarumi-brushes-{}", std::process::id()));
        std::fs::create_dir_all(&d).unwrap();
        let mine = Preset {
            name: "Mine".into(),
            ..Default::default()
        };
        std::fs::write(d.join("a.json"), Bundle::write(vec![mine.clone(), mine])).unwrap();
        std::fs::write(
            d.join("b.myb"),
            r#"{"version":3,"settings":{"radius_logarithmic":{"base_value":2.0,"inputs":{}}}}"#,
        )
        .unwrap();
        std::fs::write(d.join("c.gbr"), "nonsense").unwrap();
        std::fs::write(d.join("notes.txt"), "x").unwrap();
        let (mut v, mut bad) = (Vec::new(), Vec::new());
        read_folder(&d, true, &mut v, &mut bad);
        assert_eq!((v.len(), bad.len()), (3, 1), "{bad:?}");
        assert_eq!(v[2].preset.name, "b");
        std::fs::remove_dir_all(d).unwrap();
    }
}
