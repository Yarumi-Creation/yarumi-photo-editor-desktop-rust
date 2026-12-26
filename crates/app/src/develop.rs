//! Developing photographs: the photo layer, its controls, local masks, presets.

use crate::params::{self as p, Param};
use crate::state::{App, Preview};
use crate::tools::Frame;
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};
use std::sync::atomic::AtomicBool;
use std::sync::{Arc, Mutex};
use yarumi_develop::settings::{GROUPS, LOCAL, PROFILES, spec};
use yarumi_develop::{Geometry, Join, Local, Output, Photo, Settings, Shape};
use yarumi_document::layer::{Drawn, Source};
use yarumi_document::transform::{Mat3, warp};
use yarumi_document::{ColorSpace, Depth, Document, Layer, LayerId, LayerKind, Plane, Rect, TileMap};
use yarumi_formats::color::{Converter, Rendering};
use yarumi_ui::SideRow;

/// Name of the renderer for photo layers.
pub const PHOTO: &str = "photo";
/// Longest edge of the picture shown while a control moves.
const PROXY: u32 = 1800;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Spec {
    pub path: PathBuf,
    pub settings: Settings,
    pub space: Output,
}

pub struct Opened {
    pub full: Photo,
    pub proxy: Photo,
}

/// Decoded photographs, most recent last.
pub type Cache = Arc<Mutex<Vec<(PathBuf, Arc<Opened>)>>>;

pub fn open_photo(cache: &Cache, path: &Path) -> Result<Arc<Opened>, String> {
    let find = || {
        let mut c = cache.lock().unwrap_or_else(|e| e.into_inner());
        let i = c.iter().position(|e| e.0 == path)?;
        let e = c.remove(i);
        c.push(e.clone());
        Some(e.1)
    };
    if let Some(p) = find() {
        return Ok(p);
    }
    let full = Photo::open(path).map_err(|e| format!("{}: {e}", path.display()))?;
    let o = Arc::new(Opened {
        proxy: full.proxy(PROXY),
        full,
    });
    let mut c = cache.lock().unwrap_or_else(|e| e.into_inner());
    c.push((path.to_path_buf(), o.clone()));
    if c.len() > 3 {
        c.remove(0);
    }
    Ok(o)
}

#[derive(Default)]
pub struct State {
    pub cache: Cache,
    pub local: usize,
    pub show_mask: bool,
    pub before: Option<(u64, Preview)>,
    pub copied: Option<Settings>,
    pub presets: Vec<Preset>,
    /// What the full render last could not do, so it is said once.
    pub complained: Option<(u64, String)>,
}

/// A photo layer's document: 16 bits in the chosen space, sized by the photo's crop.
pub fn photo_document(o: &Opened, path: &Path, settings: Settings, space: Output) -> Document {
    let g = Geometry::new(&settings, o.full.width, o.full.height);
    let mut d = Document::new(g.out.0, g.out.1, Depth::U16);
    d.color = space.space();
    d.exif = o.full.exif.clone().map(Into::into);
    let spec = Spec {
        path: path.to_path_buf(),
        settings,
        space,
    };
    let name = path.file_stem().unwrap_or_default().to_string_lossy();
    d.push(Layer::new(
        name,
        LayerKind::Derived {
            source: Source {
                kind: PHOTO.into(),
                spec: serde_json::to_value(spec).unwrap_or_default(),
                xform: Mat3::IDENTITY,
                stale: true,
                art: None,
                drawn: Default::default(),
            },
            tiles: TileMap::default(),
        },
    ));
    d
}

/// Fresh pixels for a derived layer.
#[derive(Default)]
pub struct Fresh {
    tiles: TileMap,
    /// Of an uncropped photo result.
    size: Option<(u32, u32)>,
    drawn: Drawn,
}

pub fn render_layer(doc: &Document, l: &Layer, cache: &Cache, stop: &AtomicBool) -> Result<Option<Fresh>, String> {
    let LayerKind::Derived { source, tiles } = &l.kind else {
        return Ok(None);
    };
    let of = |tiles| Fresh {
        tiles,
        ..Default::default()
    };
    if source.kind != PHOTO {
        let clip = doc.canvas().grow(2048).offset(-l.offset.0, -l.offset.1);
        if let Some(art) = &source.art {
            let c = Converter::new(&ColorSpace::Srgb, &doc.color, Rendering::RelativeColorimetric)
                .map_err(|e| e.to_string())?;
            let (tiles, drawn) = yarumi_vector::scene::render(source, art, tiles, clip, doc.depth, &|p| c.pixels(p));
            return Ok(Some(Fresh { drawn, ..of(tiles) }));
        }
        return yarumi_vector::render(source, clip, doc.depth).map(|t| Some(of(t)));
    }
    let s: Spec = serde_json::from_value(source.spec.clone()).map_err(|e| format!("Photo layer: {e}"))?;
    let o = open_photo(cache, &s.path)?;
    let Some(mut r) = yarumi_develop::render(&o.full, &s.settings, s.space, stop) else {
        return Ok(None);
    };
    Converter::new(&s.space.space(), &doc.color, Rendering::RelativeColorimetric)
        .map_err(|e| e.to_string())?
        .pixels(&mut r.data);
    let t = TileMap::from_raster(doc.depth, &r);
    if source.xform == Mat3::IDENTITY {
        return Ok(Some(Fresh {
            size: Some((r.width, r.height)),
            ..of(t)
        }));
    }
    let t = warp(&t, &source.xform, doc.depth, None).ok_or("The photo layer's transform cannot be applied")?;
    Ok(Some(of(t)))
}

/// Bring every computed layer up to date, for saving and exporting. Returns what could not be renewed.
pub fn finish(doc: &mut Document, cache: &Cache) -> Vec<String> {
    let ids: Vec<LayerId> = stale(doc);
    let mut notes = Vec::new();
    for id in ids {
        let Some(l) = doc.layer(id).cloned() else { continue };
        match render_layer(doc, &l, cache, &AtomicBool::new(false)) {
            Ok(Some(f)) => put(doc, id, f, true),
            Ok(None) => {}
            Err(e) => notes.push(e),
        }
    }
    yarumi_document::effects::refresh(doc);
    notes
}

fn stale(doc: &Document) -> Vec<LayerId> {
    let is = |l: &Layer| matches!(&l.kind, LayerKind::Derived { source, .. } if source.stale);
    doc.walk().iter().filter(|(_, l)| is(l)).map(|(_, l)| l.id).collect()
}

fn put(doc: &mut Document, id: LayerId, new: Fresh, last: bool) {
    if let Some((w, h)) = new.size.filter(|_| App::photo_only(doc)) {
        (doc.width, doc.height) = (w, h);
    }
    if let Some(LayerKind::Derived { source, tiles }) = doc.layer_mut(id).map(|l| &mut l.kind) {
        *tiles = new.tiles;
        source.drawn = new.drawn;
        source.stale = !last;
    }
}

impl App {
    /// The photo layer being developed: the selected one, or the lowest.
    pub fn photo_layer(&self) -> Option<LayerId> {
        let d = self.d()?;
        let is = |l: &Layer| matches!(&l.kind, LayerKind::Derived { source, .. } if source.kind == PHOTO);
        if let Some(l) = d.layer().filter(|l| is(l)) {
            return Some(l.id);
        }
        d.doc().walk().iter().rev().find(|(_, l)| is(l)).map(|(_, l)| l.id)
    }
    pub fn photo_spec(&self) -> Option<Spec> {
        let id = self.photo_layer()?;
        match &self.d()?.doc().layer(id)?.kind {
            LayerKind::Derived { source, .. } => serde_json::from_value(source.spec.clone()).ok(),
            _ => None,
        }
    }
    /// Change develop settings; one undo step per finished change.
    pub fn develop(&mut self, name: &str, done: bool, f: impl FnOnce(&mut Settings)) {
        let (Some(id), Some(mut s)) = (self.photo_layer(), self.photo_spec()) else {
            return;
        };
        f(&mut s.settings);
        let Ok(v) = serde_json::to_value(&s) else { return };
        let Some(d) = self.dm() else { return };
        d.ed.edit_live(|doc| {
            if let Some(LayerKind::Derived { source, .. }) = doc.layer_mut(id).map(|l| &mut l.kind)
                && source.spec != v
            {
                source.spec = v;
                source.stale = true;
            }
        });
        if done {
            d.ed.commit(name);
        }
        self.dirty.panels = true;
    }

    /// Original size of the photo, needed to place masks and crops.
    pub fn photo_size(&self) -> Option<(u32, u32)> {
        let s = self.photo_spec()?;
        let c = self.dev.cache.lock().ok()?;
        c.iter()
            .find(|e| e.0 == s.path)
            .map(|e| (e.1.full.width, e.1.full.height))
    }
    pub fn photo_geometry(&self) -> Option<Geometry> {
        let (w, h) = self.photo_size()?;
        Some(Geometry::new(&self.shown_settings()?, w, h))
    }
    /// Settings as shown: without the crop while it is being changed.
    fn shown_settings(&self) -> Option<Settings> {
        let mut s = self.photo_spec()?.settings;
        if matches!(self.tool.frame, Some(Frame { develop: true, .. })) {
            s.crop = [0.0, 0.0, 1.0, 1.0];
        }
        Some(s)
    }

    /// Render computed layers whose source changed: a quick stand-in first, then the real thing.
    pub fn refresh_sources(&mut self) {
        let Some(d) = self.d() else { return };
        let (uid, doc) = (d.uid, d.doc().clone());
        let live = d.ed.is_live();
        let only = App::photo_only(&doc);
        let cropping = matches!(self.tool.frame, Some(Frame { develop: true, .. }));
        let ids = stale(&doc);
        if ids.is_empty() && !cropping && !self.dev.show_mask {
            if let Some(d) = self.dm()
                && d.preview.take().is_some()
            {
                self.dirty.canvas = true;
            }
            return;
        }
        if only {
            self.quick_photo();
        }
        if live && only || ids.is_empty() {
            return;
        }
        self.stop_full();
        let (cache, stop) = (self.dev.cache.clone(), self.full_stop.clone());
        let name = if only { "photo" } else { "sources" };
        self.quiet(
            name,
            move || {
                let r: Vec<_> = ids
                    .into_iter()
                    .filter_map(|id| Some((id, doc.layer(id)?.clone())))
                    .map(|(id, l)| (id, render_layer(&doc, &l, &cache, &stop), l))
                    .collect();
                r
            },
            move |a, list| {
                let mut trouble = None;
                let Some(d) = a.by_uid(uid) else { return };
                d.ed.patch(|doc| {
                    for (id, r, was) in list {
                        // Changed again in the meantime? Then another run is on its way.
                        let now = doc.layer(id);
                        let (same, near) = match (now.map(|l| &l.kind), &was.kind) {
                            (Some(LayerKind::Derived { source: a, .. }), LayerKind::Derived { source: b, .. }) => {
                                let art = match (&a.art, &b.art) {
                                    (Some(x), Some(y)) => Arc::ptr_eq(x, y),
                                    (x, y) => x.is_none() && y.is_none(),
                                };
                                let still = a.xform == b.xform && now.is_some_and(|l| l.offset == was.offset);
                                (
                                    (&a.spec, &a.xform) == (&b.spec, &b.xform) && art,
                                    still && a.art.is_some(),
                                )
                            }
                            _ => (false, false),
                        };
                        match r {
                            // A drawing that is being dragged shows every step that was ready in time.
                            Ok(Some(f)) if same || near => put(doc, id, f, same),
                            Ok(_) => {}
                            Err(e) => {
                                if let Some(LayerKind::Derived { source, .. }) = doc.layer_mut(id).map(|l| &mut l.kind)
                                {
                                    source.stale = false;
                                }
                                trouble = Some(e);
                            }
                        }
                    }
                });
                if let Some(e) = trouble.filter(|e| a.dev.complained.as_ref() != Some(&(uid, e.clone()))) {
                    a.dev.complained = Some((uid, e.clone()));
                    a.fail(&format!("{e}\nThe last rendered picture stays visible."));
                }
            },
        );
    }

    /// Reduced render for immediate feedback; also draws the mask tint and the uncropped photo.
    fn quick_photo(&mut self) {
        let (Some(d), Some(spec), Some(settings)) = (self.d(), self.photo_spec(), self.shown_settings()) else {
            return;
        };
        let (uid, color) = (d.uid, d.doc().color.clone());
        let cache = self.dev.cache.clone();
        let mask = self.dev.show_mask.then_some(self.dev.local);
        self.quiet(
            "proxy",
            move || -> Option<Preview> {
                let o = open_photo(&cache, &spec.path).ok()?;
                let mut r = yarumi_develop::render(&o.proxy, &settings, spec.space, &AtomicBool::new(false))?;
                Converter::new(&spec.space.space(), &color, Rendering::RelativeColorimetric)
                    .ok()?
                    .pixels(&mut r.data);
                let mut doc = Document::from_raster("Preview", &r, Depth::U16);
                doc.color = color;
                if let Some((w, h, m)) = mask.and_then(|i| yarumi_develop::mask_overlay(&o.proxy, &settings, i)) {
                    // The canvas tints what is not selected.
                    let v: Vec<f32> = m.iter().map(|v| 1.0 - v).collect();
                    doc.selection = Some(Plane::from_vec(Rect::new(0, 0, w as i32, h as i32), &v));
                }
                let g = Geometry::new(&settings, o.full.width, o.full.height);
                Some(Preview {
                    doc: Arc::new(doc),
                    size: (g.out.0 as f64, g.out.1 as f64),
                })
            },
            move |a, p| {
                let Some(p) = p else { return };
                let keep = a.dev.show_mask || matches!(a.tool.frame, Some(Frame { develop: true, .. }));
                let Some(d) = a.by_uid(uid) else { return };
                // The full picture may have been faster.
                if keep || !stale(d.doc()).is_empty() {
                    d.preview = Some(p);
                    a.dirty.canvas = true;
                    a.dirty.overlay = true;
                }
            },
        );
    }

    /// Render the photo with only its geometry applied, for the comparison.
    pub fn toggle_before(&mut self) {
        if self.split < 1.0 {
            (self.split, self.dev.before) = (1.0, None);
            self.dirty.canvas = true;
            return;
        }
        let (Some(d), Some(spec)) = (self.d(), self.photo_spec()) else {
            return;
        };
        let (uid, color, cache) = (d.uid, d.doc().color.clone(), self.dev.cache.clone());
        self.split = 0.5;
        self.job(
            "Rendering the original",
            move |_| {
                let mut s = Settings::default();
                s.paste(&spec.settings, &["Geometry", "Optics"]);
                let o = open_photo(&cache, &spec.path)?;
                let mut r =
                    yarumi_develop::render(&o.proxy, &s, spec.space, &AtomicBool::new(false)).ok_or("Stopped")?;
                Converter::new(&spec.space.space(), &color, Rendering::RelativeColorimetric)
                    .map_err(|e| e.to_string())?
                    .pixels(&mut r.data);
                let mut doc = Document::from_raster("Before", &r, Depth::U16);
                doc.color = color;
                let g = Geometry::new(&s, o.full.width, o.full.height);
                Ok(Preview {
                    doc: Arc::new(doc),
                    size: (g.out.0 as f64, g.out.1 as f64),
                })
            },
            move |a, p| {
                a.dev.before = Some((uid, p));
                a.dirty.canvas = true;
            },
        );
    }

    /// Remember develop settings in the catalog.
    pub fn keep_settings(&mut self) {
        let Some(d) = self.d() else { return };
        let Some(id) = d.photo_id.filter(|_| !d.ed.is_live()) else {
            return;
        };
        let Some(s) = self.photo_spec() else { return };
        let json = (!s.settings.is_default()).then(|| serde_json::to_string(&s.settings).unwrap_or_default());
        let old = self.lib.photo(id).and_then(|p| p.settings);
        if old != json {
            self.lib.edit(|l| l.set_settings(&[id], json.as_deref()));
            self.lib_changed(&[id]);
        }
    }

    // ---- Controls ---------------------------------------------------------------------------------------------

    pub fn develop_params(&self) -> Vec<Param> {
        let Some(s) = self.photo_spec().map(|s| s.settings) else {
            return Vec::new();
        };
        let mut v = vec![
            p::button("auto", "Automatic adjustment"),
            p::choice(
                "profile",
                "Profile",
                ["By file type"].iter().chain(&PROFILES),
                s.profile.map_or(0, |i| i + 1),
            ),
        ];
        for g in GROUPS {
            let open = self.open_groups.contains(g.name);
            v.push(p::header(&format!("group:{}", g.name), g.name, open));
            if !open {
                continue;
            }
            if g.name == "Tone curve" {
                let c = self.global(|g| g.get_curve_channel()).unwrap_or(0) as usize & 3;
                v.push(p::curve("curve", &s.curves[c], |x| {
                    yarumi_document::adjust::curve_eval(&s.curves[c], x)
                }));
            }
            for sp in g.specs {
                if let Some(zone) = sp.id.strip_prefix("grade_").and_then(|z| z.strip_suffix("_hue")) {
                    let sat = s.get(&format!("grade_{zone}_sat")) / 100.0;
                    v.push(p::wheel(&format!("wheel:{zone}"), sp.label, s.get(sp.id), sat));
                } else if !(sp.id.starts_with("grade_") && sp.id.ends_with("_sat")) {
                    v.push(p::slider(
                        sp.id,
                        sp.label,
                        s.get(sp.id),
                        sp.min,
                        sp.max,
                        sp.default,
                        sp.decimals,
                    ));
                }
            }
            if g.name == "Effects" {
                match &s.lut {
                    Some(l) => {
                        v.push(p::note(&format!("LUT: {}", l.name)));
                        v.push(p::button("lut-remove", "Remove the LUT"));
                    }
                    None => v.push(p::button("lut-load", "Load a LUT (.cube)…")),
                }
            }
        }
        v
    }

    pub fn develop_param(&mut self, id: &str, v: f32, t: &str, done: bool) {
        if let Some(g) = id.strip_prefix("group:") {
            if !self.open_groups.remove(g) {
                self.open_groups.insert(g.into());
            }
            self.dirty.panels = true;
            return;
        }
        match id {
            "auto" => {
                let Some(s) = self.photo_spec() else { return };
                let cache = self.dev.cache.clone();
                self.job(
                    "Analysing the photo",
                    move |_| Ok(yarumi_develop::auto(&open_photo(&cache, &s.path)?.proxy)),
                    |a, new| {
                        a.develop("Automatic adjustment", true, |s| {
                            for id in ["temp", "tint", "exposure", "highlights", "shadows"] {
                                s.set(id, new.get(id));
                            }
                        })
                    },
                );
            }
            "profile" => self.develop("Profile", true, |s| s.profile = (v as usize).checked_sub(1)),
            "lut-load" => self.load_lut(|a, c| a.develop("LUT", true, |s| s.lut = Some(c.into()))),
            "lut-remove" => self.develop("Remove LUT", true, |s| s.lut = None),
            "curve" => self.dirty.panels = true,
            _ => {
                if let Some(zone) = id.strip_prefix("wheel:") {
                    let y: f32 = t.parse().unwrap_or(0.0);
                    let (hue, sat) = (y.atan2(v).to_degrees().rem_euclid(360.0), v.hypot(y).min(1.0));
                    self.develop("Colour grading", done, |s| {
                        s.set(&format!("grade_{zone}_hue"), hue);
                        s.set(&format!("grade_{zone}_sat"), sat * 100.0);
                    });
                } else if let Some(sp) = spec(id) {
                    self.develop(sp.label, done, |s| s.set(id, v));
                }
            }
        }
    }

    pub fn mask_rows(&self) -> Vec<SideRow> {
        let s = self.photo_spec().map(|s| s.settings.locals).unwrap_or_default();
        s.iter()
            .enumerate()
            .map(|(i, l)| SideRow {
                id: i.to_string().into(),
                label: l.name.as_str().into(),
                count: if l.enabled { "" } else { "off" }.into(),
                selected: i == self.dev.local,
                ..Default::default()
            })
            .collect()
    }

    pub fn local_params(&self) -> Vec<Param> {
        let Some(s) = self.photo_spec().map(|s| s.settings) else {
            return Vec::new();
        };
        let Some(l) = s.locals.get(self.dev.local) else {
            return vec![p::note(
                "Add a mask with one of the buttons above, then drag on the photo. Its settings apply only there.",
            )];
        };
        let mut v = vec![
            p::toggle("show", "Show the mask in red", self.dev.show_mask),
            p::toggle("enabled", "Active", l.enabled),
            p::toggle("invert", "Invert", l.invert),
        ];
        for id in LOCAL {
            if let Some(sp) = spec(id) {
                let now = l.values.get(id).copied().unwrap_or(0.0);
                v.push(p::slider(id, sp.label, now, sp.min, sp.max, 0.0, sp.decimals));
            }
        }
        for (i, (join, shape)) in l.parts.iter().enumerate() {
            let kind = match shape {
                Shape::Linear { .. } => "Linear gradient",
                Shape::Radial { .. } => "Radial gradient",
                Shape::Brush { .. } => "Brush",
                Shape::Range { .. } => "Range",
            };
            v.push(p::title(&format!("Part {}: {kind}", i + 1)));
            v.push(p::choice(
                &format!("join:{i}"),
                "Combine",
                ["Add", "Subtract", "Intersect"],
                *join as usize,
            ));
            match shape {
                Shape::Radial { angle, feather, .. } => {
                    v.push(p::slider(&format!("angle:{i}"), "Angle", *angle, -180.0, 180.0, 0.0, 0));
                    v.push(p::slider(
                        &format!("feather:{i}"),
                        "Feather",
                        feather * 100.0,
                        0.0,
                        100.0,
                        50.0,
                        0,
                    ));
                }
                Shape::Brush { hardness, .. } => {
                    v.push(p::slider(
                        &format!("hardness:{i}"),
                        "Hardness",
                        hardness * 100.0,
                        0.0,
                        100.0,
                        50.0,
                        0,
                    ));
                }
                Shape::Range {
                    low,
                    high,
                    soft,
                    hue,
                    hue_width,
                } => {
                    v.push(p::slider(
                        &format!("low:{i}"),
                        "Darkest",
                        low * 100.0,
                        0.0,
                        100.0,
                        0.0,
                        0,
                    ));
                    v.push(p::slider(
                        &format!("high:{i}"),
                        "Brightest",
                        high * 100.0,
                        0.0,
                        100.0,
                        100.0,
                        0,
                    ));
                    v.push(p::slider(
                        &format!("soft:{i}"),
                        "Softness",
                        soft * 100.0,
                        0.0,
                        100.0,
                        10.0,
                        0,
                    ));
                    v.push(p::slider(&format!("hue:{i}"), "Hue", *hue, 0.0, 360.0, 0.0, 0));
                    v.push(p::slider(
                        &format!("huew:{i}"),
                        "Hue width",
                        *hue_width,
                        5.0,
                        180.0,
                        180.0,
                        0,
                    ));
                }
                Shape::Linear { .. } => {}
            }
            if l.parts.len() > 1 {
                v.push(p::button(&format!("remove:{i}"), "Remove this part"));
            }
        }
        v.push(p::toggle(
            "extend",
            "New shapes extend this mask",
            self.tool.extend_mask,
        ));
        v.push(p::button("delete", "Delete this mask"));
        v
    }

    pub fn local_param(&mut self, id: &str, v: f32, done: bool) {
        let k = self.dev.local;
        match id {
            "show" => {
                self.dev.show_mask = v > 0.5;
                self.refresh_sources();
                self.dirty.panels = true;
                return;
            }
            "extend" => {
                self.tool.extend_mask = v > 0.5;
                self.dirty.panels = true;
                return;
            }
            "delete" => {
                self.develop("Delete mask", true, |s| {
                    if k < s.locals.len() {
                        s.locals.remove(k);
                    }
                });
                self.dev.local = k.saturating_sub(1);
                return;
            }
            _ => {}
        }
        let id = id.to_string();
        self.develop("Mask", done, move |s| {
            let Some(l) = s.locals.get_mut(k) else { return };
            match id.as_str() {
                "enabled" => l.enabled = v > 0.5,
                "invert" => l.invert = v > 0.5,
                _ => {
                    if let Some((what, i)) = id
                        .split_once(':')
                        .and_then(|(w, i)| Some((w, i.parse::<usize>().ok()?)))
                    {
                        if what == "remove" && i < l.parts.len() && l.parts.len() > 1 {
                            l.parts.remove(i);
                            return;
                        }
                        let Some((join, shape)) = l.parts.get_mut(i) else {
                            return;
                        };
                        match (what, shape) {
                            ("join", _) => *join = [Join::Add, Join::Subtract, Join::Intersect][(v as usize).min(2)],
                            ("angle", Shape::Radial { angle, .. }) => *angle = v,
                            ("feather", Shape::Radial { feather, .. }) => *feather = v / 100.0,
                            ("hardness", Shape::Brush { hardness, .. }) => *hardness = v / 100.0,
                            ("low", Shape::Range { low, .. }) => *low = v / 100.0,
                            ("high", Shape::Range { high, .. }) => *high = v / 100.0,
                            ("soft", Shape::Range { soft, .. }) => *soft = v / 100.0,
                            ("hue", Shape::Range { hue, .. }) => *hue = v,
                            ("huew", Shape::Range { hue_width, .. }) => *hue_width = v,
                            _ => {}
                        }
                    } else if let Some(sp) = spec(&id) {
                        l.values.insert(id.clone(), v.clamp(sp.min, sp.max));
                    }
                }
            }
        });
    }

    /// Put a shape into the current mask or a new one, replacing the shape of the drag in progress.
    pub fn place_shape(&mut self, shape: Shape, first: bool, done: bool) {
        let extend = self.tool.extend_mask;
        let mut at = self.dev.local;
        self.develop("Mask", done, |s| {
            if first {
                if !(extend && at < s.locals.len()) {
                    let name = match shape {
                        Shape::Linear { .. } => "Linear",
                        Shape::Radial { .. } => "Radial",
                        Shape::Brush { .. } => "Brush",
                        Shape::Range { .. } => "Range",
                    };
                    s.locals.push(Local {
                        name: format!("{name} {}", s.locals.len() + 1),
                        enabled: true,
                        invert: false,
                        parts: Vec::new(),
                        values: Default::default(),
                    });
                    at = s.locals.len() - 1;
                }
                s.locals[at].parts.push((Join::Add, shape));
            } else if let Some(p) = s.locals.get_mut(at).and_then(|l| l.parts.last_mut()) {
                p.1 = shape;
            }
        });
        self.dev.local = at;
    }

    pub fn develop_reset(&mut self) {
        self.develop("Reset", true, |s| *s = Settings::default());
    }
}

// ---- Presets --------------------------------------------------------------------------------------------------

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Preset {
    pub name: String,
    pub groups: Vec<String>,
    pub settings: Settings,
    #[serde(skip)]
    pub file: Option<PathBuf>,
}

/// Looks made for this program.
pub fn built_in() -> Vec<Preset> {
    let make = |name: &str, groups: &[&str], v: &[(&str, f32)], profile: Option<usize>| {
        let mut settings = Settings {
            profile,
            ..Default::default()
        };
        v.iter().for_each(|(k, x)| settings.set(k, *x));
        Preset {
            name: name.into(),
            groups: groups.iter().map(|g| g.to_string()).collect(),
            settings,
            file: None,
        }
    };
    vec![
        make(
            "Clear day",
            &["Basic"],
            &[
                ("contrast", 12.0),
                ("highlights", -30.0),
                ("shadows", 25.0),
                ("clarity", 12.0),
                ("vibrance", 20.0),
            ],
            None,
        ),
        make(
            "Warm evening",
            &["Basic", "Colour grading"],
            &[
                ("temp", 22.0),
                ("highlights", -20.0),
                ("vibrance", 12.0),
                ("grade_sh_hue", 265.0),
                ("grade_sh_sat", 12.0),
                ("grade_hi_hue", 40.0),
                ("grade_hi_sat", 18.0),
            ],
            None,
        ),
        make(
            "Violet night",
            &["Basic", "Colour grading"],
            &[
                ("contrast", 20.0),
                ("temp", -15.0),
                ("saturation", -10.0),
                ("grade_sh_hue", 262.0),
                ("grade_sh_sat", 34.0),
                ("grade_mid_hue", 285.0),
                ("grade_mid_sat", 10.0),
            ],
            None,
        ),
        make(
            "Soft portrait",
            &["Basic", "Colour mixer"],
            &[
                ("contrast", -8.0),
                ("highlights", -18.0),
                ("shadows", 18.0),
                ("clarity", -14.0),
                ("lum1", 8.0),
                ("sat1", -6.0),
            ],
            Some(3),
        ),
        make(
            "Faded print",
            &["Basic", "Tone curve", "Effects"],
            &[
                ("contrast", -15.0),
                ("blacks", 35.0),
                ("saturation", -18.0),
                ("grain", 22.0),
            ],
            None,
        ),
        make(
            "Strong black and white",
            &["Basic", "Effects"],
            &[("contrast", 35.0), ("clarity", 25.0), ("vignette", -18.0)],
            Some(4),
        ),
        make(
            "Quiet black and white",
            &["Basic", "Effects"],
            &[("contrast", -5.0), ("shadows", 20.0), ("grain", 14.0)],
            Some(4),
        ),
        make(
            "Clean up noise",
            &["Detail"],
            &[("nr_luma", 35.0), ("nr_color", 45.0), ("hot_pixels", 30.0)],
            None,
        ),
        make(
            "Crisp detail",
            &["Detail"],
            &[("sharpen", 70.0), ("sharpen_radius", 0.8), ("sharpen_mask", 30.0)],
            None,
        ),
    ]
}

pub fn load_presets(dir: &Path) -> Vec<Preset> {
    let mut v = built_in();
    let mut files: Vec<PathBuf> = std::fs::read_dir(dir)
        .into_iter()
        .flatten()
        .flatten()
        .map(|e| e.path())
        .collect();
    files.sort();
    for f in files.into_iter().filter(|f| f.extension().is_some_and(|e| e == "json")) {
        match read_preset(&f) {
            Ok(x) => v.push(Preset { file: Some(f), ..x }),
            Err(e) => tracing::warn!("{}: {e}", f.display()),
        }
    }
    v
}

pub fn read_preset(f: &Path) -> Result<Preset, String> {
    let t = std::fs::read_to_string(f).map_err(|e| e.to_string())?;
    let mut x: Preset = serde_json::from_str(&t).map_err(|e| format!("Not a preset of this program: {e}"))?;
    // Go through `set`, which knows the valid range of every value.
    for (k, v) in std::mem::take(&mut x.settings.values) {
        x.settings.set(&k, v);
    }
    Ok(x)
}

impl App {
    pub fn preset_rows(&self) -> Vec<SideRow> {
        let mut v = Vec::new();
        for (own, title) in [(true, "YOURS"), (false, "INCLUDED")] {
            let list: Vec<_> = self
                .dev
                .presets
                .iter()
                .enumerate()
                .filter(|(_, x)| x.file.is_some() == own)
                .collect();
            if !list.is_empty() {
                v.push(SideRow {
                    label: title.into(),
                    header: true,
                    ..Default::default()
                });
            }
            v.extend(list.into_iter().map(|(i, x)| SideRow {
                id: i.to_string().into(),
                label: x.name.as_str().into(),
                ..Default::default()
            }));
        }
        v
    }
    pub fn apply_preset(&mut self, i: usize) {
        let Some(x) = self.dev.presets.get(i).cloned() else {
            return;
        };
        let groups: Vec<&str> = x.groups.iter().map(String::as_str).collect();
        self.develop(&format!("Preset: {}", x.name), true, |s| s.paste(&x.settings, &groups));
    }
    pub fn save_preset(&mut self) {
        let Some(s) = self.photo_spec().map(|s| s.settings) else {
            return;
        };
        let used = |g: &yarumi_develop::settings::Group| g.specs.iter().any(|x| s.values.contains_key(x.id));
        let mut v = vec![p::text("name", "Name", "My preset"), p::title("Include")];
        v.extend(GROUPS.iter().map(|g| p::toggle(g.name, g.name, used(g))));
        self.ask("Save as preset", "Save", v, move |a, v| {
            let name = v.text("name").trim().to_string();
            let groups: Vec<String> = GROUPS
                .iter()
                .filter(|g| v.on(g.name))
                .map(|g| g.name.to_string())
                .collect();
            if name.is_empty() || groups.is_empty() {
                return Err("Enter a name and choose at least one group".into());
            }
            let mut settings = Settings::default();
            settings.paste(&s, &groups.iter().map(String::as_str).collect::<Vec<_>>());
            let x = Preset {
                name: name.clone(),
                groups,
                settings,
                file: None,
            };
            let file: String = name
                .chars()
                .map(|c| {
                    if c.is_alphanumeric() || " -_".contains(c) {
                        c
                    } else {
                        '_'
                    }
                })
                .collect();
            let to = yarumi_library::ingest::free_name(a.folders.dir("presets").join(format!("{file}.json")));
            std::fs::write(&to, serde_json::to_vec_pretty(&x).map_err(|e| e.to_string())?)
                .map_err(|e| e.to_string())?;
            a.dev.presets = load_presets(&a.folders.dir("presets"));
            a.dirty.panels = true;
            Ok(())
        });
    }
}

#[test]
fn photo_layers_render_and_follow_the_crop() {
    let dir = std::env::temp_dir().join(format!("yarumi-dev-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let file = dir.join("a.png");
    let r = yarumi_document::Raster {
        width: 80,
        height: 60,
        data: vec![[0.5, 0.4, 0.3, 1.0]; 4800],
    };
    let d = Document::from_raster("a", &r, Depth::U8);
    yarumi_formats::export(&d, &Default::default(), &file, false).unwrap();
    let cache = Cache::default();
    let o = open_photo(&cache, &file).unwrap();
    let mut s = Settings {
        crop: [0.25, 0.0, 0.75, 0.5],
        ..Default::default()
    };
    s.set("exposure", 1.0);
    let mut doc = photo_document(&o, &file, s, Output::Srgb);
    assert_eq!((doc.width, doc.height), (40, 30));
    assert!(App::photo_only(&doc) && stale(&doc).len() == 1);
    assert!(finish(&mut doc, &cache).is_empty() && stale(&doc).is_empty());
    let c = yarumi_document::composite::flatten(&doc);
    assert!(c.data[600][0] > 0.6 && c.data[600][3] == 1.0, "{:?}", c.data[600]);
    std::fs::remove_dir_all(dir).unwrap();
}
