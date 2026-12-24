//! The photo library: grid, places, filters, importing and what can be done with photos.

use crate::dialogs::Dialog;
use crate::jobs::Progress;
use crate::params::{self as p, Param};
use crate::state::{App, with};
use crate::{develop, files, panels};
use rayon::prelude::*;
use slint::{Color, Image, Model, ModelNotify, ModelRc, ModelTracker};
use std::cell::RefCell;
use std::collections::{HashMap, HashSet};
use std::hash::{DefaultHasher, Hash, Hasher};
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering::Relaxed};
use yarumi_document::ColorSpace;
use yarumi_formats::exif_info::{PhotoInfo, shutter_text};
use yarumi_formats::{ExportOptions, color::Named};
use yarumi_library::xmp::{self, LABELS, Sidecar};
use yarumi_library::{Filter, Library, Photo, Scanned, Sort, ingest};
use yarumi_ui::{PhotoRow, SideRow};

/// Longest edge of stored thumbnails.
const THUMB: u32 = 400;
const LABEL_COLORS: [u32; 6] = [0, 0xe5484d, 0xe5c33a, 0x46a758, 0x3b82f6, 0xa855f7];
const SORTS: [(&str, Sort); 6] = [
    ("Date taken", Sort::Taken),
    ("Name", Sort::Name),
    ("Imported", Sort::Imported),
    ("Rating", Sort::Rating),
    ("Edited", Sort::Edited),
    ("File size", Sort::Size),
];

/// What the grid needs while it draws, outside the application state.
#[derive(Default)]
struct Shared {
    lib: Option<Library>,
    ids: Vec<i64>,
    columns: usize,
    selected: HashSet<i64>,
    photos: HashMap<i64, (Photo, bool)>,
    thumbs: HashMap<i64, Image>,
    wanted: Vec<i64>,
    failed: HashSet<i64>,
    /// Kept, so that a change to a photo updates its cell: a new cell would forget the first half of a double click.
    rows: HashMap<usize, ModelRc<PhotoRow>>,
}

#[derive(Default)]
struct Grid {
    s: RefCell<Shared>,
    notify: ModelNotify,
}
/// Rows of photos, made only when they come into view.
struct Rows(Rc<Grid>);

impl Model for Rows {
    type Data = ModelRc<PhotoRow>;
    fn row_count(&self) -> usize {
        let s = self.0.s.borrow();
        s.ids.len().div_ceil(s.columns.max(1))
    }
    fn row_data(&self, row: usize) -> Option<Self::Data> {
        let mut s = self.0.s.borrow_mut();
        let n = s.columns.max(1);
        let ids: Vec<i64> = s.ids.iter().skip(row * n).take(n).copied().collect();
        if ids.is_empty() {
            return None;
        }
        let cells: Vec<PhotoRow> = ids.into_iter().map(|id| s.row(id)).collect();
        if s.rows.len() > 500 {
            s.rows.clear();
        }
        let m = s.rows.entry(row).or_insert_with(|| p::model(Vec::new())).clone();
        drop(s);
        panels::sync(&m, cells);
        Some(m)
    }
    fn model_tracker(&self) -> &dyn ModelTracker {
        &self.0.notify
    }
}

fn stamp(p: &Photo) -> String {
    let mut h = DefaultHasher::new();
    (&p.settings, p.size, 2u8).hash(&mut h);
    format!("{:016x}", h.finish())
}

impl Shared {
    fn photo(&mut self, id: i64) -> Option<(Photo, bool)> {
        if let Some(p) = self.photos.get(&id) {
            return Some(p.clone());
        }
        let x = self.lib.as_ref()?.get(id).ok()??;
        let missing = !x.path.exists();
        if self.photos.len() > 20_000 {
            self.photos.clear();
        }
        self.photos.insert(id, (x.clone(), missing));
        Some((x, missing))
    }
    fn thumb(&mut self, x: &Photo, missing: bool) -> Image {
        if let Some(i) = self.thumbs.get(&x.id) {
            return i.clone();
        }
        let stored = self.lib.as_ref().and_then(|l| l.thumb(x.id, &stamp(x)).ok().flatten());
        let img = stored.and_then(|d| yarumi_formats::load_bytes(&d).ok()).map(|l| {
            let px: Vec<u8> = l
                .raster
                .data
                .iter()
                .flat_map(|p| p.map(|v| (v * 255.0 + 0.5) as u8))
                .collect();
            crate::state::image(&px, l.raster.width, l.raster.height)
        });
        match img {
            Some(i) => {
                if self.thumbs.len() > 3000 {
                    self.thumbs.clear();
                }
                self.thumbs.insert(x.id, i.clone());
                i
            }
            None => {
                if !missing && !self.failed.contains(&x.id) && !self.wanted.contains(&x.id) {
                    if self.wanted.is_empty() {
                        slint::Timer::single_shot(std::time::Duration::from_millis(5), || with(|a| a.lib_thumbs()));
                    }
                    self.wanted.push(x.id);
                }
                Image::default()
            }
        }
    }
    fn row(&mut self, id: i64) -> PhotoRow {
        let Some((x, missing)) = self.photo(id) else {
            return PhotoRow {
                id: id as i32,
                ..Default::default()
            };
        };
        let l = LABEL_COLORS[x.label.clamp(0, 5) as usize];
        let mut info = vec![x.format.clone()];
        if x.width > 0 {
            info.push(format!("{} × {}", x.width, x.height));
        }
        info.extend(x.info.taken.clone());
        PhotoRow {
            id: id as i32,
            name: if x.copy_of.is_some() {
                format!("{} (copy)", x.name).into()
            } else {
                x.name.as_str().into()
            },
            info: info.join("  ").into(),
            thumb: self.thumb(&x, missing),
            rating: x.rating as i32,
            flag: x.flag as i32,
            label: if l == 0 {
                Color::default()
            } else {
                Color::from_argb_encoded(0xff00_0000 | l)
            },
            selected: self.selected.contains(&id),
            missing,
            edited: x.settings.is_some(),
        }
    }
}

#[derive(Default)]
pub struct State {
    grid: Rc<Grid>,
    installed: bool,
    filter: Filter,
    place: String,
    anchor: Option<i64>,
    width: f32,
    /// Facts shown on the left; read again after changes.
    places: Option<Vec<SideRow>>,
    choices: [Vec<String>; 3],
}

impl State {
    pub fn open(&mut self, file: &Path) -> Result<(), String> {
        let l = Library::open(file).map_err(|e| format!("{}: {e}", file.display()))?;
        *self.grid.s.borrow_mut() = Shared {
            lib: Some(l),
            columns: 5,
            ..Default::default()
        };
        self.place = "all".into();
        self.places = None;
        Ok(())
    }
    pub fn photo(&self, id: i64) -> Option<Photo> {
        self.grid.s.borrow().lib.as_ref()?.get(id).ok()?
    }
    pub fn by_path(&self, f: &Path) -> Option<i64> {
        self.read(|l| l.by_path(f)).flatten().map(|p| p.id)
    }
    fn read<T>(&self, f: impl FnOnce(&Library) -> Result<T, yarumi_library::LibraryError>) -> Option<T> {
        let s = self.grid.s.borrow();
        match f(s.lib.as_ref()?) {
            Ok(v) => Some(v),
            Err(e) => {
                tracing::error!("library: {e}");
                None
            }
        }
    }
    /// Change the catalog; trouble is logged and reported as `false`.
    pub fn edit<T>(&self, f: impl FnOnce(&mut Library) -> Result<T, yarumi_library::LibraryError>) -> Option<T> {
        let mut s = self.grid.s.borrow_mut();
        match f(s.lib.as_mut()?) {
            Ok(v) => Some(v),
            Err(e) => {
                tracing::error!("library: {e}");
                None
            }
        }
    }
    /// Selected photos in the order shown.
    fn chosen(&self) -> Vec<i64> {
        let s = self.grid.s.borrow();
        s.ids.iter().filter(|i| s.selected.contains(i)).copied().collect()
    }
    fn album(&self) -> Option<i64> {
        self.place.strip_prefix("album:")?.parse().ok()
    }
}

/// Camera facts as lines of text; absent ones are left out.
pub fn facts(i: &PhotoInfo) -> Vec<String> {
    let mut v = Vec::new();
    v.extend(match (&i.make, &i.model) {
        (Some(a), Some(b)) if !b.starts_with(a.as_str()) => Some(format!("{a} {b}")),
        (_, Some(b)) => Some(b.clone()),
        (a, None) => a.clone(),
    });
    v.extend(i.lens.clone());
    let mut e = Vec::new();
    e.extend(i.shutter.map(shutter_text));
    e.extend(i.aperture.map(|a| format!("f/{a:.1}")));
    e.extend(i.iso.map(|n| format!("ISO {n}")));
    e.extend(i.focal.map(|f| format!("{f:.0} mm")));
    if !e.is_empty() {
        v.push(e.join("  "));
    }
    v.extend(i.taken.clone());
    v.extend(i.gps.map(|(a, b)| format!("{a:.5}, {b:.5}")));
    v
}

/// A small finished JPEG of a photo as it is developed now, and its look for finding similar ones.
fn make_thumb(x: &Photo) -> Result<(Vec<u8>, u64), String> {
    let settings: Option<yarumi_develop::Settings> = x.settings.as_deref().and_then(|s| serde_json::from_str(s).ok());
    let quick = if settings.is_none() && yarumi_develop::is_raw(&x.path) {
        yarumi_develop::photo::embedded_preview(&x.path)
    } else {
        None
    };
    let r = match quick {
        Some(r) => r,
        None => {
            let photo = yarumi_develop::Photo::open(&x.path)
                .map_err(|e| e.to_string())?
                .proxy(THUMB * 2);
            yarumi_develop::render(
                &photo,
                &settings.unwrap_or_default(),
                yarumi_develop::Output::Srgb,
                &AtomicBool::new(false),
            )
            .ok_or("Stopped")?
        }
    };
    let o = ExportOptions {
        format: "JPEG".into(),
        quality: 82,
        long_edge: Some(THUMB),
        profile: Some(Named::Srgb),
        embed_profile: false,
        metadata: false,
        matte: [0.1; 3],
        ..Default::default()
    };
    let e = |e: yarumi_formats::FormatError| e.to_string();
    let (r, c) = yarumi_formats::prepare(r, &ColorSpace::Srgb, &o).map_err(e)?;
    Ok((
        yarumi_formats::encode(&r, &c, None, 72.0, &o).map_err(e)?,
        yarumi_library::look(&r),
    ))
}

impl App {
    /// Run the current filter again.
    pub fn lib_refresh(&mut self) {
        let ids = self.lib.read(|l| l.ids(&self.lib.filter)).unwrap_or_default();
        let g = self.lib.grid.clone();
        {
            let mut s = g.s.borrow_mut();
            let keep: HashSet<i64> = ids.iter().copied().collect();
            s.selected.retain(|i| keep.contains(i));
            s.ids = ids;
        }
        g.notify.reset();
        self.dirty.panels = true;
    }
    /// These photos changed; show them anew.
    pub fn lib_changed(&mut self, ids: &[i64]) {
        {
            let mut s = self.lib.grid.s.borrow_mut();
            for i in ids {
                s.photos.remove(i);
                s.thumbs.remove(i);
                s.failed.remove(i);
            }
        }
        self.redraw(ids);
        self.lib.places = None;
        self.dirty.panels = true;
    }
    fn redraw(&self, ids: &[i64]) {
        let rows: std::collections::BTreeSet<usize> = {
            let s = self.lib.grid.s.borrow();
            let n = s.columns.max(1);
            if ids.len() > 200 {
                (0..s.ids.len().div_ceil(n)).collect()
            } else {
                ids.iter()
                    .filter_map(|i| s.ids.iter().position(|x| x == i))
                    .map(|i| i / n)
                    .collect()
            }
        };
        rows.into_iter().for_each(|r| self.lib.grid.notify.row_changed(r));
    }

    /// Make the thumbnails the grid asked for, newest wishes first.
    pub fn lib_thumbs(&mut self) {
        if self.running.contains("thumbs") {
            return;
        }
        let list: Vec<Photo> = {
            let mut s = self.lib.grid.s.borrow_mut();
            let from = s.wanted.len().saturating_sub(16);
            let ids = s.wanted.split_off(from);
            ids.into_iter().filter_map(|i| s.photo(i)).map(|p| p.0).collect()
        };
        if list.is_empty() {
            return;
        }
        self.quiet(
            "thumbs",
            move || {
                let make = |x: Photo| (crate::jobs::guarded(|| make_thumb(&x)).and_then(|r| r), x);
                list.into_par_iter().with_max_len(1).map(make).collect::<Vec<_>>()
            },
            |a, v| {
                let ids: Vec<i64> = v.iter().map(|x| x.1.id).collect();
                for (r, x) in v {
                    match r {
                        Ok((data, look)) => drop(a.lib.edit(|l| l.set_thumb(x.id, &stamp(&x), &data, look))),
                        Err(e) => {
                            tracing::warn!("{}: {e}", x.path.display());
                            a.lib.grid.s.borrow_mut().failed.insert(x.id);
                        }
                    }
                }
                a.redraw(&ids);
                a.dirty.panels = true;
                if !a.lib.grid.s.borrow().wanted.is_empty() {
                    slint::Timer::single_shot(std::time::Duration::ZERO, || with(|a| a.lib_thumbs()));
                }
            },
        );
    }

    pub fn library_width(&mut self, w: f32) {
        self.lib.width = w;
        let size = self.global(|g| g.get_thumb_size()).unwrap_or(170.0);
        let n = (((w - 24.0) / (size + 6.0)) as usize).max(1);
        if self.lib.grid.s.borrow().columns != n {
            self.lib.grid.s.borrow_mut().columns = n;
            self.lib.grid.notify.reset();
        }
    }

    // ---- Panels -------------------------------------------------------------------------------------------------

    fn place_rows(&self) -> Vec<SideRow> {
        let count = |f: Filter| self.lib.read(|l| l.count(&f)).unwrap_or(0).to_string();
        let row = |id: &str, label: &str, count: String, level: i32| SideRow {
            id: id.into(),
            label: label.into(),
            count: count.into(),
            level,
            ..Default::default()
        };
        let head = |t: &str| SideRow {
            label: t.into(),
            header: true,
            ..Default::default()
        };
        let mut v = vec![head("LIBRARY")];
        for (id, label) in [
            ("all", "All photos"),
            ("recent", "Recently edited"),
            ("picked", "Picked"),
            ("rejected", "Rejected"),
            ("edited", "Developed"),
            ("gps", "With a location"),
            ("duplicates", "Duplicates"),
        ] {
            v.push(row(id, label, count(place(id)), 0));
        }
        let folders = self.lib.read(|l| l.folders()).unwrap_or_default();
        if !folders.is_empty() {
            v.push(head("FOLDERS"));
        }
        for (f, n) in &folders {
            // Indented below the closest parent that also holds photos.
            let level = folders
                .iter()
                .filter(|(g, _)| f.len() > g.len() && f.starts_with(&format!("{g}/")))
                .count();
            let name = f.rsplit('/').find(|p| !p.is_empty()).unwrap_or(f);
            v.push(row(&format!("folder:{f}"), name, n.to_string(), level as i32));
        }
        let albums = self.lib.read(|l| l.albums()).unwrap_or_default();
        for (smart, title) in [(false, "ALBUMS"), (true, "SMART ALBUMS")] {
            let list: Vec<_> = albums.iter().filter(|a| a.smart.is_some() == smart).collect();
            if !list.is_empty() {
                v.push(head(title));
            }
            for x in list {
                let n = x.smart.clone().map_or(x.count.to_string(), count);
                v.push(row(&format!("album:{}", x.id), &x.name, n, 0));
            }
        }
        let imports = self.lib.read(|l| l.imports()).unwrap_or_default();
        if !imports.is_empty() {
            v.push(head("IMPORTS"));
        }
        for (id, _, source, n) in imports.iter().take(8) {
            v.push(row(&format!("import:{id}"), source, n.to_string(), 0));
        }
        v
    }

    pub fn lib_panels(&mut self) {
        if !self.lib.installed {
            self.lib.installed = true;
            let rows = ModelRc::new(Rows(self.lib.grid.clone()));
            self.global(|g| g.set_photo_rows(rows));
        }
        if self.lib.places.is_none() {
            self.lib.places = Some(self.place_rows());
            self.lib.choices =
                ["camera", "lens", "format"].map(|c| self.lib.read(|l| l.distinct(c)).unwrap_or_default());
        }
        let mut places = self.lib.places.clone().unwrap_or_default();
        places
            .iter_mut()
            .for_each(|r| r.selected = !r.header && r.id == self.lib.place.as_str());
        let (n, sel) = {
            let s = self.lib.grid.s.borrow();
            (s.ids.len(), s.selected.len())
        };
        let info = if sel > 0 {
            format!("{n} photos, {sel} selected")
        } else {
            format!("{n} photos")
        };
        let (mut filters, params) = (self.filter_params(), self.photo_params());
        let order = filters.split_off(6);
        self.global(|g| {
            panels::sync(&g.get_places(), places);
            panels::sync(&g.get_filter_params(), filters);
            panels::sync(&g.get_order_params(), order);
            panels::sync(&g.get_library_params(), params);
            g.set_library_info(info.into());
            g.set_has_photos(n > 0);
        });
    }

    fn filter_params(&self) -> Vec<Param> {
        let f = &self.lib.filter;
        let pick = |id: &str, all: &str, list: &[String], now: &Option<String>| {
            let i = now
                .as_ref()
                .and_then(|n| list.iter().position(|x| x == n))
                .map_or(0, |i| i + 1);
            p::choice(id, "", [all.to_string()].into_iter().chain(list.iter().cloned()), i)
        };
        let [cameras, lenses, formats] = &self.lib.choices;
        vec![
            Param {
                kind: "search".into(),
                ..p::hinted("text", "", &f.text, "Search name, keyword, camera")
            },
            p::choice(
                "rating",
                "",
                [
                    "Any rating",
                    "1 star +",
                    "2 stars +",
                    "3 stars +",
                    "4 stars +",
                    "5 stars",
                ],
                f.min_rating as usize,
            ),
            p::choice(
                "label",
                "",
                ["Any label"].iter().chain(&LABELS[1..]),
                f.label.unwrap_or(0) as usize,
            ),
            pick("format", "Any type", formats, &f.format),
            pick("camera", "Any camera", cameras, &f.camera),
            pick("lens", "Any lens", lenses, &f.lens),
            p::hinted("from", "", f.from.as_deref().unwrap_or(""), "From 2025-01-31"),
            p::hinted("to", "", f.to.as_deref().unwrap_or(""), "To 2025-12-31"),
            p::choice(
                "sort",
                "Sort",
                SORTS.iter().map(|s| s.0),
                SORTS.iter().position(|s| s.1 == f.sort).unwrap_or(0),
            ),
            p::toggle("up", "Ascending", f.ascending),
            p::slider(
                "size",
                "Size",
                self.global(|g| g.get_thumb_size()).unwrap_or(170.0),
                100.0,
                380.0,
                170.0,
                0,
            ),
            p::button("save", "Save as smart album…"),
        ]
    }
    pub fn filter_param(&mut self, id: &str, v: f32, t: &str) {
        self.dirty.panels = true;
        let i = v.max(0.0) as usize;
        let choice = |k: usize| i.checked_sub(1).and_then(|i| self.lib.choices[k].get(i).cloned());
        let day = |t: &str| -> Result<Option<String>, ()> {
            let t = t.trim();
            let ok = t.len() == 10
                && t.char_indices()
                    .all(|(i, c)| if i == 4 || i == 7 { c == '-' } else { c.is_ascii_digit() });
            if t.is_empty() {
                Ok(None)
            } else if ok {
                Ok(Some(t.into()))
            } else {
                Err(())
            }
        };
        let (format, camera, lens) = (choice(2), choice(0), choice(1));
        let f = &mut self.lib.filter;
        match id {
            "text" => f.text = t.into(),
            "rating" => f.min_rating = i as i64,
            "label" => f.label = (i > 0).then_some(i as i64),
            "format" => f.format = format,
            "camera" => f.camera = camera,
            "lens" => f.lens = lens,
            "from" | "to" => match day(t) {
                Ok(d) if id == "from" => f.from = d,
                // The whole last day counts.
                Ok(d) => f.to = d,
                Err(()) => return self.say("Write dates like 2025-01-31"),
            },
            "sort" => f.sort = SORTS[i.min(SORTS.len() - 1)].1,
            "up" => f.ascending = v > 0.5,
            "size" => {
                self.global(|g| g.set_thumb_size(v));
                self.library_width(self.lib.width);
                return;
            }
            "save" => {
                self.ask(
                    "New smart album",
                    "Save",
                    vec![
                        p::text("name", "Name", "My search"),
                        p::note("The album always shows the photos that match the current filter."),
                    ],
                    |a, v| {
                        let n = v.text("name").trim().to_string();
                        if n.is_empty() {
                            return Err("Enter a name".into());
                        }
                        a.lib.edit(|l| l.new_album(&n, None, Some(&a.lib.filter)));
                        a.lib.places = None;
                        a.dirty.panels = true;
                        Ok(())
                    },
                );
                return;
            }
            _ => return,
        }
        self.lib_refresh();
    }

    fn photo_params(&self) -> Vec<Param> {
        let ids = self.lib.chosen();
        let Some(first) = ids.last().and_then(|i| self.lib.photo(*i)) else {
            return vec![p::note(
                "Click a photo to see its details. Ctrl and Shift select several; double-click develops. 0 to 5 rate, P picks, X rejects, U clears.",
            )];
        };
        let one = ids.len() == 1;
        let mut v = Vec::new();
        if one {
            v.push(p::title(&first.name));
            let mut t = vec![first.path.display().to_string()];
            if first.width > 0 {
                t.push(format!(
                    "{} × {}, {}, {}",
                    first.width,
                    first.height,
                    first.format,
                    files::bytes(first.size as u64)
                ));
            } else {
                t.push(format!("{}, {}", first.format, files::bytes(first.size as u64)));
            }
            t.extend(facts(&first.info));
            v.push(p::note(&t.join("\n")));
        } else {
            v.push(p::title(&format!("{} photos", ids.len())));
        }
        v.push(p::slider("rate", "Rating", first.rating as f32, 0.0, 5.0, 0.0, 0));
        v.push(p::choice(
            "flag",
            "Flag",
            ["None", "Picked", "Rejected"],
            [0, 1, 2][first.flag.rem_euclid(3) as usize],
        ));
        v.push(p::choice(
            "label",
            "Label",
            ["None"].iter().chain(&LABELS[1..]),
            first.label as usize,
        ));
        if one {
            v.push(p::text("title", "Title", &first.title));
            let words = self.lib.read(|l| l.keywords(first.id)).unwrap_or_default().join(", ");
            v.push(p::hinted("words", "Keywords", &words, "separated by commas"));
        } else {
            v.push(p::hinted("add-words", "Add keywords", "", "separated by commas"));
        }
        v.push(p::title("Develop"));
        if one {
            v.push(p::primary("develop", "Develop"));
            v.push(p::button("studio", "Open as a picture in the Image Studio"));
        }
        v.push(p::button("copy-look", "Copy settings"));
        if self.dev.copied.is_some() {
            v.push(p::button("paste-look", "Paste settings"));
        }
        let names: Vec<String> = ["Apply a preset…".to_string()]
            .into_iter()
            .chain(self.dev.presets.iter().map(|x| x.name.clone()))
            .collect();
        v.push(p::choice("preset", "Preset", names, 0));
        v.push(p::button("reset", "Reset settings"));
        v.push(p::title("Organise"));
        let albums: Vec<_> = self
            .lib
            .read(|l| l.albums())
            .unwrap_or_default()
            .into_iter()
            .filter(|a| a.smart.is_none())
            .collect();
        if !albums.is_empty() {
            v.push(p::choice(
                "album",
                "Album",
                ["Add to album…".to_string()]
                    .into_iter()
                    .chain(albums.into_iter().map(|a| a.name)),
                0,
            ));
        }
        if self.lib.album().is_some() {
            v.push(p::button("album-remove", "Take out of this album"));
        }
        v.push(p::button("copy", "Make a virtual copy"));
        if one {
            v.push(p::button("similar", "Find similar photos"));
            v.push(p::button("reveal", "Show in its folder"));
            if !first.path.exists() {
                v.push(p::button("relink", "Find the missing file…"));
                v.push(p::button("relink-folder", "Its folder has moved…"));
            }
        }
        v.push(p::button("sidecar", "Write XMP sidecar"));
        v.push(p::button("convert", "Export…"));
        v.push(p::button("remove", "Remove from the library…"));
        if !one {
            v.push(p::title("Combine"));
            for (id, t) in [
                ("hdr", "Merge exposures to HDR"),
                ("panorama", "Stitch a panorama"),
                ("focus", "Stack for focus"),
                ("average", "Average against noise"),
            ] {
                v.push(p::button(id, &format!("{t}…")));
            }
        }
        v
    }

    pub fn photo_param(&mut self, id: &str, v: f32, t: &str) {
        self.dirty.panels = true;
        let ids = self.lib.chosen();
        let Some(first) = ids.last().and_then(|i| self.lib.photo(*i)) else {
            return;
        };
        let i = v.max(0.0) as usize;
        let words = |t: &str| {
            t.split(',')
                .map(|w| w.trim().to_string())
                .filter(|w| !w.is_empty())
                .collect::<Vec<_>>()
        };
        let done = match id {
            "rate" => self.lib.edit(|l| l.set_rating(&ids, v.round() as i64)),
            "flag" => self.lib.edit(|l| l.set_flag(&ids, [0, 1, -1][i.min(2)])),
            "label" => self.lib.edit(|l| l.set_label(&ids, i as i64)),
            "title" => self.lib.edit(|l| l.set_title(&ids, t)),
            "words" => self.lib.edit(|l| l.set_keywords(&ids, &words(t))),
            "add-words" => self.lib.edit(|l| l.add_keywords(&ids, &words(t))),
            "develop" => return self.develop_photo(first.id),
            "studio" => return self.open_paths(vec![first.path], false),
            "copy-look" => {
                self.dev.copied = Some(
                    first
                        .settings
                        .as_deref()
                        .and_then(|s| serde_json::from_str(s).ok())
                        .unwrap_or_default(),
                );
                return self.say("Develop settings copied");
            }
            "paste-look" => {
                let Some(c) = self.dev.copied.clone() else { return };
                self.set_looks(&ids, |s| {
                    *s = yarumi_develop::Settings {
                        crop: s.crop,
                        ..c.clone()
                    }
                })
            }
            "preset" => {
                let Some(x) = i.checked_sub(1).and_then(|i| self.dev.presets.get(i)).cloned() else {
                    return;
                };
                let groups: Vec<&str> = x.groups.iter().map(String::as_str).collect();
                self.set_looks(&ids, |s| s.paste(&x.settings, &groups))
            }
            "reset" => self.set_looks(&ids, |s| *s = Default::default()),
            "album" => {
                let albums: Vec<_> = self
                    .lib
                    .read(|l| l.albums())
                    .unwrap_or_default()
                    .into_iter()
                    .filter(|a| a.smart.is_none())
                    .collect();
                let Some(x) = i.checked_sub(1).and_then(|i| albums.get(i)) else {
                    return;
                };
                let r = self.lib.edit(|l| l.album_add(x.id, &ids));
                self.say(&format!("Added to {}", x.name));
                r
            }
            "album-remove" => {
                let Some(x) = self.lib.album() else { return };
                let r = self.lib.edit(|l| l.album_remove(x, &ids));
                self.lib_refresh();
                r
            }
            "copy" => {
                let r = self
                    .lib
                    .edit(|l| ids.iter().try_for_each(|i| l.virtual_copy(*i).map(drop)));
                self.lib_refresh();
                r
            }
            "similar" => {
                let found = self.lib.read(|l| l.similar(first.id)).unwrap_or_default();
                if found.len() < 2 {
                    return self.say("No similar photos found among those with a thumbnail");
                }
                self.lib.place = "similar".into();
                self.lib.grid.s.borrow_mut().ids = found;
                self.lib.grid.notify.reset();
                return;
            }
            "reveal" => {
                let d = first
                    .path
                    .parent()
                    .unwrap_or(&first.path)
                    .to_string_lossy()
                    .into_owned();
                return self.browse(&d);
            }
            "relink" => {
                return self.pick_files("Find the file", &[("All files", &["*"])], false, move |a, f| {
                    a.lib.edit(|l| l.relink(first.id, &f[0]));
                    a.lib_changed(&[first.id]);
                });
            }
            "relink-folder" => {
                return self.pick_folder("Where is this folder now?", move |a, to| {
                    let old = first
                        .path
                        .parent()
                        .unwrap_or(&first.path)
                        .to_string_lossy()
                        .replace('\\', "/");
                    let n = a.lib.edit(|l| l.relink_folder(&old, &to)).unwrap_or(0);
                    let mut s = a.lib.grid.s.borrow_mut();
                    s.photos.clear();
                    drop(s);
                    a.lib.places = None;
                    a.lib_refresh();
                    a.say(&format!("{n} photos found again"));
                });
            }
            "sidecar" => return self.write_sidecars(&ids),
            "convert" => {
                let list = ids
                    .iter()
                    .filter_map(|i| self.lib.photo(*i))
                    .map(|x| (x.path, x.settings.and_then(|s| serde_json::from_str(&s).ok())))
                    .collect();
                return self.convert_list(list);
            }
            "remove" => {
                let q = format!(
                    "Remove {} from the library? The files stay where they are; ratings, keywords and develop settings kept here are lost.",
                    if ids.len() == 1 {
                        first.name.clone()
                    } else {
                        format!("{} photos", ids.len())
                    }
                );
                return self.show(
                    Dialog::new("Remove from the library", "Remove", vec![p::note(&q)], move |a, _| {
                        a.lib
                            .edit(|l| l.remove(&ids))
                            .ok_or("The catalog could not be changed")?;
                        a.lib.places = None;
                        a.lib_refresh();
                        Ok(())
                    })
                    .danger(),
                );
            }
            "hdr" | "panorama" | "focus" | "average" => {
                let files = ids.iter().filter_map(|i| self.lib.photo(*i)).map(|x| x.path).collect();
                return self.merge(id, files);
            }
            _ => return,
        };
        if done.is_none() {
            self.fail("The catalog could not be changed");
        }
        self.lib_changed(&ids);
    }

    fn set_looks(&mut self, ids: &[i64], f: impl Fn(&mut yarumi_develop::Settings)) -> Option<()> {
        for i in ids {
            let mut s: yarumi_develop::Settings = self
                .lib
                .photo(*i)
                .and_then(|p| p.settings)
                .and_then(|s| serde_json::from_str(&s).ok())
                .unwrap_or_default();
            f(&mut s);
            let json = (!s.is_default()).then(|| serde_json::to_string(&s).unwrap_or_default());
            self.lib.edit(|l| l.set_settings(&[*i], json.as_deref()))?;
            // An open copy of the photo must not bring the old settings back.
            if let Some(d) = self.docs.iter().position(|d| d.photo_id == Some(*i)) {
                let was = std::mem::replace(&mut self.cur, d);
                self.develop("Library settings", true, |x| *x = s);
                self.cur = was;
            }
        }
        Some(())
    }

    fn write_sidecars(&mut self, ids: &[i64]) {
        let (mut n, mut kept, mut bad) = (0, 0, None);
        for x in ids.iter().filter_map(|i| self.lib.photo(*i)) {
            let keywords = self.lib.read(|l| l.keywords(x.id)).unwrap_or_default();
            match xmp::write(
                &x.path,
                &Sidecar {
                    rating: x.rating,
                    label: x.label,
                    title: x.title,
                    keywords,
                },
            ) {
                Ok(true) => n += 1,
                Ok(false) => kept += 1,
                Err(e) => bad = Some(format!("{}: {e}", x.path.display())),
            }
        }
        match bad {
            Some(e) => self.fail(&e),
            None if kept > 0 => self.say(&format!(
                "{n} written; {kept} already have a sidecar, which is left as it is"
            )),
            None => self.say(&format!("{n} sidecars written")),
        }
    }

    // ---- Selecting and opening ----------------------------------------------------------------------------------

    pub fn photo_action(&mut self, id: i32, what: &str) {
        let id = id as i64;
        if let Some(n) = what.strip_prefix("rate").and_then(|n| n.parse().ok()) {
            self.lib.edit(|l| l.set_rating(&[id], n));
            return self.lib_changed(&[id]);
        }
        if what == "open" || self.workspace() == "develop" {
            return self.develop_photo(id);
        }
        {
            let mut s = self.lib.grid.s.borrow_mut();
            match what {
                "toggle" => {
                    if !s.selected.remove(&id) {
                        s.selected.insert(id);
                    }
                }
                "range" => {
                    let at = |i: i64| s.ids.iter().position(|x| *x == i);
                    if let (Some(a), Some(b)) = (self.lib.anchor.and_then(at), at(id)) {
                        let new: Vec<i64> = s.ids[a.min(b)..=a.max(b)].to_vec();
                        s.selected.extend(new);
                    }
                }
                _ => s.selected = [id].into(),
            }
        }
        if what != "range" {
            self.lib.anchor = Some(id);
        }
        self.redraw_visible();
        self.dirty.panels = true;
    }
    fn redraw_visible(&self) {
        let n = Rows(self.lib.grid.clone()).row_count();
        // Only rows that exist on screen are read again.
        (0..n).for_each(|r| self.lib.grid.notify.row_changed(r));
    }

    pub fn library_key(&mut self, k: &str) -> bool {
        let ids = self.lib.chosen();
        let (list, columns) = {
            let s = self.lib.grid.s.borrow();
            (s.ids.clone(), s.columns.max(1))
        };
        let step: isize = match k {
            "Left" => -1,
            "Right" => 1,
            "Up" => -(columns as isize),
            "Down" => columns as isize,
            _ => 0,
        };
        if step != 0 {
            let at = self
                .lib
                .anchor
                .and_then(|x| list.iter().position(|i| *i == x))
                .map_or(0, |i| i as isize + step);
            if let Some(i) = list.get(at.clamp(0, list.len().max(1) as isize - 1) as usize) {
                self.photo_action(*i as i32, "select");
            }
            return true;
        }
        if k == "Ctrl+A" {
            self.lib.grid.s.borrow_mut().selected = list.into_iter().collect();
            self.redraw_visible();
            self.dirty.panels = true;
            return true;
        }
        if ids.is_empty() {
            return false;
        }
        let r = match k {
            "0" | "1" | "2" | "3" | "4" | "5" => self.lib.edit(|l| l.set_rating(&ids, k.parse().unwrap_or(0))),
            "P" | "X" | "U" => self.lib.edit(|l| {
                l.set_flag(
                    &ids,
                    if k == "P" {
                        1
                    } else if k == "X" {
                        -1
                    } else {
                        0
                    },
                )
            }),
            "6" | "7" | "8" | "9" => self.lib.edit(|l| l.set_label(&ids, k.parse::<i64>().unwrap_or(5) - 5)),
            "Enter" => {
                self.develop_photo(ids[ids.len() - 1]);
                return true;
            }
            "Delete" => {
                self.photo_param("remove", 1.0, "");
                return true;
            }
            _ => return false,
        };
        if r.is_some() {
            self.lib_changed(&ids);
        }
        true
    }

    pub fn develop_photo(&mut self, id: i64) {
        if let Some(i) = self.docs.iter().position(|d| d.photo_id == Some(id)) {
            self.cur = i;
            return self.set_workspace("develop");
        }
        let Some(x) = self.lib.photo(id) else { return };
        if !x.path.exists() {
            return self.fail(&format!(
                "{} is not there any more. Use \"Find the missing file\" on the right.",
                x.path.display()
            ));
        }
        // Going from photo to photo would otherwise pile up open documents.
        if let Some(d) = self.d().filter(|d| d.photo_id.is_some() && App::photo_only(d.doc())) {
            let _ = d;
            self.close(self.cur);
        }
        let (cache, space) = (self.dev.cache.clone(), self.settings.photo_space);
        let settings = x
            .settings
            .as_deref()
            .and_then(|s| serde_json::from_str(s).ok())
            .unwrap_or_default();
        let path = x.path.clone();
        self.job(
            format!("Opening {}", x.name),
            move |_| {
                Ok(develop::photo_document(
                    &*develop::open_photo(&cache, &path)?,
                    &path,
                    settings,
                    space,
                ))
            },
            move |a, doc| {
                let d = a.add_doc(doc, &x.name);
                d.ed.mark_saved();
                (d.photo_id, d.origin) = (Some(id), Some(x.path));
                a.set_workspace("develop");
                a.set_tool("hand");
                a.show_strip(id);
            },
        );
    }

    /// The photos around the open one.
    fn show_strip(&mut self, id: i64) {
        let rows: Vec<PhotoRow> = {
            let mut s = self.lib.grid.s.borrow_mut();
            let at = s.ids.iter().position(|i| *i == id).unwrap_or(0);
            // shortcut: the strip holds 60 photos around the current one; make it lazy like the grid if that is too few
            let ids: Vec<i64> = s.ids.iter().skip(at.saturating_sub(20)).take(60).copied().collect();
            ids.into_iter()
                .map(|i| PhotoRow {
                    selected: i == id,
                    ..s.row(i)
                })
                .collect()
        };
        self.global(|g| panels::sync(&g.get_strip(), rows));
    }

    pub fn lib_place(&mut self, id: &str, what: &str) {
        if what == "menu" {
            return self.album_menu(id);
        }
        let keep = (self.lib.filter.sort, self.lib.filter.ascending);
        let mut f = match id.strip_prefix("album:").and_then(|i| i.parse::<i64>().ok()) {
            Some(n) => match self
                .lib
                .read(|l| l.albums())
                .unwrap_or_default()
                .into_iter()
                .find(|a| a.id == n)
            {
                Some(yarumi_library::Album { smart: Some(f), .. }) => f,
                _ => Filter {
                    album: Some(n),
                    ..Default::default()
                },
            },
            None => place(id),
        };
        (f.sort, f.ascending) = keep;
        self.lib.filter = f;
        self.lib.place = id.into();
        self.lib_refresh();
    }

    fn album_menu(&mut self, id: &str) {
        let Some(n) = id.strip_prefix("album:").and_then(|i| i.parse::<i64>().ok()) else {
            return;
        };
        let name = self
            .lib
            .read(|l| l.albums())
            .unwrap_or_default()
            .into_iter()
            .find(|a| a.id == n)
            .map(|a| a.name)
            .unwrap_or_default();
        let d = Dialog::new(
            "Album",
            "Rename",
            vec![
                p::text("name", "Name", &name),
                p::note("Deleting an album keeps its photos in the library."),
            ],
            move |a, v| {
                let t = v.text("name").trim().to_string();
                if t.is_empty() {
                    return Err("Enter a name".into());
                }
                a.lib.edit(|l| l.rename_album(n, &t));
                a.lib.places = None;
                a.dirty.panels = true;
                Ok(())
            },
        )
        .other("Delete album", move |a| {
            a.lib.edit(|l| l.delete_album(n));
            a.lib.places = None;
            a.lib_place("all", "click");
        });
        self.show(d);
    }
    pub fn new_album(&mut self) {
        let n = self.lib.chosen().len();
        let mut v = vec![p::text("name", "Name", "New album")];
        if n > 0 {
            v.push(p::toggle("add", &format!("Put the {n} selected in it"), true));
        }
        self.ask("New album", "Create", v, |a, v| {
            let t = v.text("name").trim().to_string();
            if t.is_empty() {
                return Err("Enter a name".into());
            }
            let ids = if v.on("add") { a.lib.chosen() } else { Vec::new() };
            a.lib
                .edit(|l| {
                    let id = l.new_album(&t, None, None)?;
                    l.album_add(id, &ids)
                })
                .ok_or("The album could not be made")?;
            a.lib.places = None;
            a.dirty.panels = true;
            Ok(())
        });
    }

    // ---- Importing ----------------------------------------------------------------------------------------------

    pub fn import_dialog(&mut self) {
        let v = vec![
            p::choice("what", "Import", ["A folder", "Single files"], 0),
            p::toggle("deep", "Include folders inside", true),
            p::choice("how", "Photos", ["Stay where they are", "Are copied to a folder"], 0),
            p::hinted("names", "Copy as", &self.settings.import_names, "{year}/{date}/{name}"),
            p::note(
                "Placeholders: {name} {year} {month} {day} {date} {time} {camera} {lens} {iso} {counter:4}. A slash makes a folder.",
            ),
            p::toggle("skip", "Skip files that are already here", true),
            p::hinted("words", "Keywords", "", "separated by commas"),
            p::choice(
                "preset",
                "Develop preset",
                ["None".to_string()]
                    .into_iter()
                    .chain(self.dev.presets.iter().map(|x| x.name.clone())),
                0,
            ),
            p::toggle("backup", "Also copy to a second folder", false),
        ];
        self.ask("Import photos", "Choose…", v, |a, v| {
            let (copy, names, backup) = (v.on("how"), v.text("names"), v.on("backup"));
            if copy {
                ingest::template(&names, Path::new("test.jpg"), &Default::default(), 0, 1)?;
                a.settings.import_names = names.clone();
            }
            let plan = Plan {
                deep: v.on("deep"),
                skip: v.on("skip"),
                words: v
                    .text("words")
                    .split(',')
                    .map(|w| w.trim().to_string())
                    .filter(|w| !w.is_empty())
                    .collect(),
                preset: v.index("preset").checked_sub(1),
                copy: None,
            };
            let go = move |a: &mut App, from: Vec<PathBuf>| {
                if !copy {
                    return a.import(from, plan);
                }
                a.pick_folder("Copy the photos to", move |a, to| {
                    let start = move |a: &mut App, second: Option<PathBuf>| {
                        a.settings.import_to = to.to_string_lossy().into_owned();
                        a.settings.save(&a.folders);
                        let copy = Some(ingest::Options {
                            to,
                            names,
                            backup: second,
                            remove_source: false,
                        });
                        a.import(from, Plan { copy, ..plan });
                    };
                    if backup {
                        a.pick_folder("Second copy goes to", move |a, d| start(a, Some(d)));
                    } else {
                        start(a, None);
                    }
                });
            };
            if v.on("what") {
                let e = files::picture_extensions();
                let e: Vec<&str> = e.iter().map(String::as_str).collect();
                a.pick_files("Import photos", &[("Pictures", &e)], true, go);
            } else {
                a.pick_folder("Import a folder", move |a, d| go(a, vec![d]));
            }
            Ok(())
        });
    }

    /// Files and folders dropped on the window: added to the converter or the library, or opened.
    pub fn drop_files(&mut self) {
        let files = std::mem::take(&mut self.dropped);
        let place = self.global(|g| (!g.get_dialog_open()).then(|| g.get_workspace().to_string()));
        match place.flatten().as_deref() {
            None => {}
            Some("convert") => self.job(
                "Looking for pictures",
                move |_| {
                    let all = files.into_iter().flat_map(|f| match f.is_dir() {
                        true => yarumi_library::find_photos(&f, true),
                        false => vec![f],
                    });
                    Ok(all.map(|f| (f, None)).collect())
                },
                |a, f| a.convert_list(f),
            ),
            Some(w) if w == "library" || files.iter().any(|f| f.is_dir()) => {
                self.set_workspace("library");
                self.import(
                    files,
                    Plan {
                        deep: true,
                        skip: true,
                        words: Vec::new(),
                        preset: None,
                        copy: None,
                    },
                );
            }
            Some(w) => self.open_paths(files, w == "develop"),
        }
    }

    fn import(&mut self, from: Vec<PathBuf>, plan: Plan) {
        let source = from
            .first()
            .map(|f| {
                if f.is_dir() { f } else { f.parent().unwrap_or(f) }
                    .file_name()
                    .unwrap_or(f.as_os_str())
                    .to_string_lossy()
                    .into_owned()
            })
            .unwrap_or_default();
        let (skip, words, preset) = (plan.skip, plan.words.clone(), plan.preset);
        // Asked before copying, so that nothing is copied twice.
        let known = self.folders_catalog();
        self.job(
            "Importing",
            move |w| run_import(&from, &plan, &known, w),
            move |a, (list, bad)| {
                let fresh: Vec<Scanned> = list
                    .into_iter()
                    .filter(|s| !skip || !a.lib.read(|l| l.has_hash(&s.hash)).unwrap_or(false))
                    .collect();
                let Some(ids) = a.lib.edit(|l| l.add_many(&fresh, &source)) else {
                    return a.fail("The photos could not be added to the catalog");
                };
                if !words.is_empty() {
                    a.lib.edit(|l| l.add_keywords(&ids, &words));
                }
                if let Some(x) = preset.and_then(|i| a.dev.presets.get(i)).cloned() {
                    let g: Vec<&str> = x.groups.iter().map(String::as_str).collect();
                    a.set_looks(&ids, |s| s.paste(&x.settings, &g));
                }
                a.lib.places = None;
                a.set_workspace("library");
                a.lib_place("all", "click");
                let mut t = format!("{} photos imported", ids.len());
                if fresh.len() > ids.len() {
                    t += &format!(", {} were already in the library", fresh.len() - ids.len());
                }
                a.say(&t);
                if !bad.is_empty() {
                    a.message(
                        "Some files could not be imported",
                        &bad.iter().take(12).cloned().collect::<Vec<_>>().join("\n"),
                    );
                }
            },
        );
    }

    pub fn folders_catalog(&self) -> PathBuf {
        self.settings
            .catalog
            .clone()
            .unwrap_or_else(|| self.folders.data.join("library.yarumicatalog"))
    }
    pub fn backup_catalog(&mut self) {
        self.pick_target(
            "Back up the photo catalog",
            "library-backup.yarumicatalog",
            "yarumicatalog",
            |a, f| {
                if files::same_file(&f, &a.folders_catalog()) {
                    return a.fail("That is the catalog itself; choose another name");
                }
                match a.lib.read(|l| l.backup(&f)) {
                    Some(()) => a.say(&format!("Catalog copied to {}", f.display())),
                    None => a.fail("The catalog could not be backed up; the log has the reason"),
                }
            },
        );
    }
}

struct Plan {
    deep: bool,
    skip: bool,
    words: Vec<String>,
    preset: Option<usize>,
    copy: Option<ingest::Options>,
}

fn run_import(
    from: &[PathBuf],
    plan: &Plan,
    catalog: &Path,
    w: &Progress,
) -> Result<(Vec<Scanned>, Vec<String>), String> {
    let known = Library::open(catalog).map_err(|e| e.to_string())?;
    let mut all = Vec::new();
    for f in from {
        if f.is_dir() {
            all.extend(yarumi_library::find_photos(f, plan.deep));
        } else if yarumi_library::supported(f) {
            all.push(f.clone());
        }
    }
    if all.is_empty() {
        return Err("No pictures were found there".into());
    }
    let (n, seen) = (all.len(), AtomicUsize::new(0));
    let results: Vec<Result<Scanned, String>> = all
        .par_iter()
        .map(|f| {
            if w.stopped() {
                return Err(String::new());
            }
            let r = crate::jobs::guarded(|| yarumi_library::scan(f)).and_then(|r| r.map_err(|e| e.to_string()));
            w.set((seen.fetch_add(1, Relaxed) + 1) as f32 / n as f32 * if plan.copy.is_some() { 0.4 } else { 1.0 });
            r.map_err(|e| format!("{}: {e}", f.display()))
        })
        .collect();
    let (mut ok, mut bad) = (Vec::new(), Vec::new());
    for r in results {
        match r {
            Ok(s) => ok.push(s),
            Err(e) => bad.push(e),
        }
    }
    if let Some(o) = &plan.copy {
        let mut out = Vec::new();
        let total = ok.len();
        for (i, s) in ok.into_iter().enumerate() {
            if w.stopped() {
                break;
            }
            if plan.skip && known.has_hash(&s.hash).unwrap_or(false) {
                continue;
            }
            match ingest::ingest(&s, o, i + 1) {
                Ok(s) => out.push(s),
                Err(e) => bad.push(format!("{}: {e}", s.path.display())),
            }
            w.set(0.4 + 0.6 * (i + 1) as f32 / total as f32);
        }
        // What has been copied is added even when the rest was stopped.
        return Ok((out, bad));
    }
    if w.stopped() {
        Err("Stopped".into())
    } else {
        Ok((ok, bad))
    }
}

fn place(id: &str) -> Filter {
    let mut f = Filter::default();
    match id.split_once(':') {
        Some(("folder", p)) => f.folder = Some(p.into()),
        Some(("import", n)) => f.import = n.parse().ok(),
        _ => match id {
            "recent" => f.recent = true,
            "picked" => f.flag = Some(1),
            "rejected" => f.flag = Some(-1),
            "edited" => f.edited = Some(true),
            "gps" => f.gps = Some(true),
            "duplicates" => f.duplicates = true,
            _ => {}
        },
    }
    f
}

#[test]
fn importing_scans_copies_and_makes_thumbnails() {
    let dir = std::env::temp_dir().join(format!("yarumi-import-{}", std::process::id()));
    let (src, to) = (dir.join("card/a"), dir.join("photos"));
    std::fs::create_dir_all(&src).unwrap();
    let r = yarumi_document::Raster {
        width: 600,
        height: 300,
        data: vec![[0.8, 0.2, 0.1, 1.0]; 180_000],
    };
    let d = yarumi_document::Document::from_raster("a", &r, yarumi_document::Depth::U8);
    yarumi_formats::export(&d, &Default::default(), &src.join("one.png"), false).unwrap();
    std::fs::write(src.join("broken.png"), b"nothing").unwrap();
    std::fs::write(src.join("notes.txt"), b"x").unwrap();
    let copy = ingest::Options {
        to: to.clone(),
        names: "{year}/{name}".into(),
        backup: None,
        remove_source: false,
    };
    let plan = Plan {
        deep: true,
        skip: true,
        words: vec![],
        preset: None,
        copy: Some(copy),
    };
    let cat = dir.join("c.yarumicatalog");
    let (ok, _) = run_import(&[dir.join("card")], &plan, &cat, &Progress::default()).unwrap();
    let one = ok.iter().find(|s| s.path.ends_with("undated/one.png")).unwrap();
    let mut l = State::default();
    l.open(&cat).unwrap();
    let ids = l.edit(|l| l.add_many(std::slice::from_ref(one), "card")).unwrap();
    let (jpeg, _) = make_thumb(&l.photo(ids[0]).unwrap()).unwrap();
    let t = yarumi_formats::load_bytes(&jpeg).unwrap().raster;
    assert_eq!((t.width, t.height), (400, 200));
    // A second import of the same card copies nothing.
    let (again, _) = run_import(&[dir.join("card")], &plan, &cat, &Progress::default()).unwrap();
    assert!(again.iter().all(|s| s.hash != one.hash));
    drop(l);
    std::fs::remove_dir_all(dir).unwrap();
}
