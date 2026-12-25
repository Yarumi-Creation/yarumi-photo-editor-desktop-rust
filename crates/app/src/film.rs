//! Frame-by-frame animation in the window: the timeline, playing, and files made of frames.

use crate::dialogs::Dialog;
use crate::jobs::Progress;
use crate::params::{self as p, Param};
use crate::state::{App, Doc};
use std::collections::HashMap;
use std::sync::Arc;
use std::time::{Duration, Instant};
use yarumi_document::anim::{self, Anim, Cel, Key, between, put_key};
use yarumi_document::{Document, Layer, LayerId, LayerKind, Raster, TileMap};
use yarumi_formats::color::{Converter, Rendering};
use yarumi_formats::motion::{self, Movie};
use yarumi_ui::{CelRow, TrackRow};

#[derive(Default)]
pub struct State {
    play: Option<Play>,
    timer: Option<slint::Timer>,
    /// Finished frames while playing, by what they show.
    ready: HashMap<String, Arc<Document>>,
    of: Option<Arc<Document>>,
    /// The last frame put together for editing.
    last: Option<(Arc<Document>, u32, bool, Arc<Document>)>,
    /// Frames per second reached.
    rate: Option<f32>,
}
struct Play {
    start: Instant,
    from: u32,
    drawn: u32,
    since: Instant,
}

impl State {
    pub fn playing(&self) -> bool {
        self.play.is_some()
    }
    /// What the canvas shows, and the camera to see it through.
    pub fn on_screen(&mut self, d: &Doc, moving: bool) -> (Arc<Document>, Option<Key>) {
        let doc = d.doc();
        let Some(a) = &doc.anim else {
            return (doc.clone(), None);
        };
        if self.play.is_some() {
            if !self.of.as_ref().is_some_and(|o| Arc::ptr_eq(o, doc)) || self.ready.len() > 240 {
                self.ready.clear();
                self.of = Some(doc.clone());
            }
            let one = self.ready.entry(a.look(d.frame)).or_insert_with(|| {
                let mut x = anim::at(doc, d.frame, true);
                yarumi_document::effects::refresh(&mut x);
                Arc::new(x)
            });
            return (one.clone(), Some(between(&a.camera, d.frame)));
        }
        if let Some((of, f, m, x)) = &self.last
            && Arc::ptr_eq(of, doc)
            && (*f, *m) == (d.frame, moving)
        {
            return (x.clone(), None);
        }
        let x = Arc::new(if moving {
            anim::at(doc, d.frame, true)
        } else {
            let only = d.active().and_then(|l| a.track_of(l));
            anim::with_onion(doc, d.frame, only)
        });
        self.last = Some((doc.clone(), d.frame, moving, x.clone()));
        (x, None)
    }
}

/// Eight-bit sRGB with opacity.
pub fn srgb(r: &Raster, color: &yarumi_document::ColorSpace) -> Result<Vec<u8>, String> {
    let mut px = r.data.clone();
    Converter::new(
        color,
        &yarumi_document::ColorSpace::Srgb,
        Rendering::RelativeColorimetric,
    )
    .map_err(|e| e.to_string())?
    .pixels(&mut px);
    Ok(px
        .iter()
        .flat_map(|p| p.map(|v| (v.clamp(0.0, 1.0) * 255.0 + 0.5) as u8))
        .collect())
}

/// Scale by a factor, with or without mixing pixels.
pub fn scaled(r: Raster, k: f32, hard: bool) -> Raster {
    let to = |v: u32| ((v as f32 * k).round() as u32).max(1);
    let (w, h) = (to(r.width), to(r.height));
    if (w, h) == (r.width, r.height) {
        return r;
    }
    if !hard {
        return yarumi_document::transform::resize(&r, w, h);
    }
    let mut o = Raster::new(w, h);
    for (i, p) in o.data.iter_mut().enumerate() {
        let (x, y) = (i as u64 % w as u64, i as u64 / w as u64);
        *p = r.clamped(
            (x * r.width as u64 / w as u64) as i32,
            (y * r.height as u64 / h as u64) as i32,
        );
    }
    o
}

const FORMATS: [(&str, &str); 6] = [
    ("GIF", "gif"),
    ("Animated WebP", "webp"),
    ("PNG pictures, numbered", "png"),
    ("Sprite sheet with JSON", "png"),
    ("MP4 video", "mp4"),
    ("WebM video", "webm"),
];

impl App {
    fn anim(&self) -> Option<&Anim> {
        self.d()?.doc().anim.as_ref()
    }
    /// The track the selected layer belongs to.
    fn track(&self) -> Option<usize> {
        let l = self.d()?.active()?;
        self.anim()?.track_of(l)
    }

    /// Where the camera is, while its movement is edited.
    pub fn camera_key(&self) -> Option<Key> {
        let on = self.tool.opt("camera") > 0.5 && self.tool.on("moving") && !self.film.playing();
        let a = self.anim().filter(|a| on && !a.camera.is_empty())?;
        Some(between(&a.camera, self.d()?.frame))
    }

    /// Show a frame. The drawing seen there becomes the layer to paint on.
    pub fn seek(&mut self, f: u32) {
        let track = self.track();
        let Some(d) = self.dm() else { return };
        let Some(a) = d.doc().anim.clone() else { return };
        d.frame = f.min(a.length.max(1) - 1);
        let t = track.and_then(|t| a.tracks.get(t));
        if let Some(t) = t {
            d.selected = vec![t.cel_at(d.frame).map_or(t.group, |c| c.layer)];
        }
        self.dirty.canvas = true;
        self.dirty.panels = true;
        self.dirty.overlay = true;
    }

    /// On a track, painting where nothing is drawn yet starts a new drawing.
    pub fn drawing_for_paint(&mut self) -> Option<LayerId> {
        let (t, f) = (self.track()?, self.d()?.frame);
        let a = self.anim()?;
        if let Some(c) = a.tracks[t].cel_at(f) {
            let id = c.layer;
            // Another drawing of this track may still be selected.
            if self.d()?.active() != Some(id) {
                self.dm()?.selected = vec![id];
            }
            return Some(id);
        }
        let mut new = None;
        self.edit_doc("New drawing", |d| new = anim::add_cel(d, t, f, false));
        self.dm()?.selected = vec![new?];
        new
    }

    // ---- Panel ------------------------------------------------------------------------------------------------

    pub fn film_params(&self) -> Vec<Param> {
        let (Some(d), Some(a)) = (self.d(), self.anim()) else {
            return vec![
                p::button("track", "Start an animation"),
                p::note("Layers stay as background; drawings go on tracks."),
            ];
        };
        let playing = self.film.playing();
        let mut v = vec![
            p::button("first", "|◀"),
            p::button("back", "◀"),
            p::button("play", if playing { "Stop" } else { "Play" }),
            p::button("on", "▶"),
            p::button("draw", "New drawing"),
            p::button("copy", "Copy drawing"),
            p::button("remove", "Remove drawing"),
            p::toggle("onion", "Onion skin", a.onion.on),
            p::button("export", "Export…"),
            p::note(&match self.film.rate.filter(|_| playing) {
                Some(r) => format!("{} / {}   {r:.1} of {:.0} fps", d.frame + 1, a.length, a.fps),
                None => format!("{} / {}", d.frame + 1, a.length),
            }),
        ];
        if self.track().is_none() {
            for x in v
                .iter_mut()
                .filter(|x| ["draw", "copy", "remove"].contains(&x.id.as_str()))
            {
                x.enabled = false;
            }
        }
        v
    }
    /// Onion skins and movement, for the panel at the side.
    pub fn motion_params(&self) -> Vec<Param> {
        let (Some(d), Some(a)) = (self.d(), self.anim()) else {
            return Vec::new();
        };
        let o = &a.onion;
        let mut v = vec![
            p::title("Animation"),
            p::slider("a-fps", "Per second", a.fps, 1.0, 60.0, 12.0, 0),
            p::number("a-length", "Frames", a.length),
            p::toggle("a-loop", "Play in a loop", a.looped),
            p::button("a-track", "Add a track"),
            p::title("Onion skin"),
            p::slider("o-before", "Before", o.before as f32, 0.0, 8.0, 1.0, 0),
            p::slider("o-after", "After", o.after as f32, 0.0, 8.0, 1.0, 0),
            p::percent("o-opacity", "Strength", o.opacity),
            p::toggle("o-tint", "Red before, blue after", o.tint),
            p::title("Movement"),
        ];
        let camera = self.tool.opt("camera") > 0.5;
        v.push(p::choice(
            "camera",
            "Of",
            ["The selected track", "The camera"],
            usize::from(camera),
        ));
        let keys = if camera {
            Some(&a.camera)
        } else {
            self.track().map(|t| &a.tracks[t].keys)
        };
        let Some(keys) = keys else {
            v.push(p::note("Select a track to move it."));
            return v;
        };
        let k = between(keys, d.frame);
        let (w, h) = (d.doc().width as f32, d.doc().height as f32);
        v.push(p::toggle(
            "moving",
            "Show the movement while editing",
            self.tool.on("moving"),
        ));
        v.push(p::slider("k-x", "Across", k.x as f32, -w, w, 0.0, 0));
        v.push(p::slider("k-y", "Down", k.y as f32, -h, h, 0.0, 0));
        v.push(p::slider(
            "k-scale",
            "Size",
            k.scale as f32 * 100.0,
            5.0,
            400.0,
            100.0,
            0,
        ));
        v.push(p::slider("k-angle", "Turn", k.angle as f32, -360.0, 360.0, 0.0, 0));
        if !camera {
            v.push(p::percent("k-opacity", "Opacity", k.opacity));
        }
        v.push(p::toggle("k-ease", "Start and stop gently", k.ease));
        let here = keys.iter().any(|k| k.frame == d.frame);
        v.push(if here {
            p::button("k-remove", "Remove the key at this frame")
        } else {
            p::button("k-add", "Set a key at this frame")
        });
        v.push(p::note("Changing a value sets a key at the shown frame."));
        v
    }

    pub fn track_rows(&self) -> Vec<TrackRow> {
        let (Some(d), Some(a)) = (self.d(), self.anim()) else {
            return Vec::new();
        };
        let (doc, now) = (d.doc(), d.active());
        let mine = self.track();
        // The track in front is on top, as in the layer list.
        a.tracks
            .iter()
            .enumerate()
            .rev()
            .filter_map(|(i, t)| {
                let g = doc.layer(t.group)?;
                let cels: Vec<CelRow> = t
                    .cels
                    .iter()
                    .enumerate()
                    .map(|(i, c)| CelRow {
                        index: i as i32,
                        start: c.start as i32,
                        len: c.len as i32,
                        selected: now == Some(c.layer),
                        empty: doc
                            .layer(c.layer)
                            .and_then(|l| l.tiles())
                            .is_none_or(|t| t.tiles.is_empty()),
                    })
                    .collect();
                Some(TrackRow {
                    id: t.group as i32,
                    name: g.name.as_str().into(),
                    visible: g.visible,
                    selected: mine == Some(i),
                    cels: slint::ModelRc::new(slint::VecModel::from(cels)),
                    keys: slint::ModelRc::new(slint::VecModel::from(
                        t.keys.iter().map(|k| k.frame as i32).collect::<Vec<_>>(),
                    )),
                })
            })
            .collect()
    }

    pub fn film_action(&mut self, what: &str, id: i32, cel: i32, n: i32) {
        self.dirty.panels = true;
        if what == "seek" {
            self.stop_film();
            return self.seek(n.max(0) as u32);
        }
        let Some(t) = self
            .anim()
            .and_then(|a| a.tracks.iter().position(|t| t.group == id as LayerId))
        else {
            return;
        };
        let c = cel.max(0) as usize;
        let one = self.anim().and_then(|a| a.tracks[t].cels.get(c).copied());
        match what {
            "track" => {
                let f = self.d().map_or(0, |d| d.frame);
                if let Some(d) = self.dm() {
                    d.selected = vec![id as LayerId];
                }
                self.seek(f);
            }
            "place" => {
                self.stop_film();
                if let Some(d) = self.dm() {
                    d.selected = vec![id as LayerId];
                }
                self.seek(n.max(0) as u32);
            }
            "cel" => {
                self.stop_film();
                if let (Some(c), Some(d)) = (one, self.dm()) {
                    d.selected = vec![c.layer];
                    self.seek(c.start);
                }
            }
            "slide" | "length" => {
                let Some(o) = one else { return };
                let slide = what == "slide";
                self.edit_doc(if slide { "Move drawing" } else { "Hold drawing" }, |d| {
                    let Some(a) = &mut d.anim else { return };
                    if slide {
                        a.slide(t, c, o.start.saturating_add_signed(n));
                    } else {
                        a.expose(t, c, o.len.saturating_add_signed(n).max(1));
                    }
                });
                self.dirty.canvas = true;
            }
            _ => {}
        }
    }

    pub fn film_param(&mut self, id: &str, v: f32, t: &str, done: bool) {
        let v = if id == "a-length" {
            t.trim().parse().unwrap_or(1.0)
        } else {
            v
        };
        let id = id.strip_prefix("a-").unwrap_or(id);
        self.dirty.panels = true;
        self.dirty.canvas = true;
        let f = self.d().map_or(0, |d| d.frame);
        match id {
            "track" => return self.command("anim-track"),
            "first" => return self.seek(0),
            "back" => return self.command("anim-prev"),
            "on" => return self.command("anim-next"),
            "play" => return self.command("anim-play"),
            "draw" => return self.command("anim-draw"),
            "copy" => return self.command("anim-copy"),
            "remove" => return self.command("anim-remove"),
            "export" => return self.command("anim-export"),
            "camera" | "moving" => {
                self.tool.opts.insert(id.into(), v);
                self.dirty.overlay = true;
                return;
            }
            _ => {}
        }
        let (camera, t) = (self.tool.opt("camera") > 0.5, self.track());
        let Some(d) = self.dm() else { return };
        let what = id.to_string();
        d.ed.edit_live(|doc| {
            let Some(a) = &mut doc.anim else { return };
            match what.as_str() {
                "fps" => a.fps = v.clamp(1.0, 120.0),
                "length" => a.length = (v as u32).clamp(1, anim::MAX_FRAMES),
                "loop" => a.looped = v > 0.5,
                "onion" => a.onion.on = v > 0.5,
                "o-before" => a.onion.before = v as u32,
                "o-after" => a.onion.after = v as u32,
                "o-opacity" => a.onion.opacity = v / 100.0,
                "o-tint" => a.onion.tint = v > 0.5,
                _ => {
                    let keys = match (camera, t) {
                        (true, _) => &mut a.camera,
                        (false, Some(t)) => &mut a.tracks[t].keys,
                        _ => return,
                    };
                    if what == "k-remove" {
                        keys.retain(|k| k.frame != f);
                        return;
                    }
                    let mut k = between(keys, f);
                    match what.as_str() {
                        "k-x" => k.x = v as f64,
                        "k-y" => k.y = v as f64,
                        "k-scale" => k.scale = (v as f64 / 100.0).max(0.01),
                        "k-angle" => k.angle = v as f64,
                        "k-opacity" => k.opacity = v / 100.0,
                        "k-ease" => k.ease = v > 0.5,
                        _ => {}
                    }
                    put_key(keys, k);
                }
            }
        });
        if done {
            d.ed.commit(match id {
                "fps" | "length" | "loop" => "Animation settings",
                s if s.starts_with('k') => "Movement",
                _ => "Onion skin",
            });
        }
        if id.starts_with("k-") {
            // Otherwise the change could not be seen.
            self.tool.opts.insert("moving".into(), 1.0);
            self.dirty.overlay = true;
        }
    }

    pub fn film_command(&mut self, id: &str) {
        self.dirty.canvas = true;
        self.dirty.panels = true;
        let f = self.d().map_or(0, |d| d.frame);
        let track = self.track();
        match id {
            "anim-show" => {
                self.below = if self.below == "film" { "" } else { "film" };
                self.set_workspace("paint");
            }
            "anim-track" => {
                self.below = "film";
                let mut new = 0;
                self.edit_doc("Animation track", |d| {
                    let n = d.anim.as_ref().map_or(0, |a| a.tracks.len()) + 1;
                    new = anim::add_track(d, &format!("Track {n}"), if n == 1 { 0 } else { f }).1;
                });
                if let Some(d) = self.dm() {
                    d.selected = vec![new];
                }
                self.set_workspace("paint");
                self.seek(f);
            }
            "anim-from-layers" => self.layers_to_frames(),
            "anim-import" => self.import_frames(),
            "anim-prev" | "anim-next" => {
                self.stop_film();
                let n = self.anim().map_or(1, |a| a.length.max(1));
                self.seek(if id == "anim-next" {
                    (f + 1) % n
                } else {
                    (f + n - 1) % n
                });
            }
            "anim-play" => {
                if self.film.playing() {
                    self.stop_film();
                } else {
                    self.play_film();
                }
            }
            "anim-draw" | "anim-copy" => {
                let Some(t) = track else {
                    return self.say("Select a track first");
                };
                let mut new = None;
                let copy = id == "anim-copy";
                self.edit_doc(if copy { "Copy drawing" } else { "New drawing" }, |d| {
                    new = anim::add_cel(d, t, f, copy)
                });
                let at = new.and_then(|n| Some(self.anim()?.tracks[t].cels.iter().find(|c| c.layer == n)?.start));
                if let (Some(n), Some(d), Some(at)) = (new, self.dm(), at) {
                    d.selected = vec![n];
                    self.seek(at);
                }
            }
            "anim-remove" => {
                let Some(t) = track else {
                    return self.say("Select a track first");
                };
                let Some(c) = self.anim().and_then(|a| a.tracks[t].cel_at(f).copied()) else {
                    return self.say("There is no drawing at this frame");
                };
                self.edit_doc("Remove drawing", |d| {
                    if let Some(a) = &mut d.anim {
                        a.tracks[t].cels.retain(|x| x.layer != c.layer);
                    }
                    if let Some((list, i)) = d.siblings_mut(c.layer) {
                        list.remove(i);
                    }
                });
                self.seek(f);
            }
            "anim-insert" => self.edit_doc("Insert frame", |d| {
                if let Some(a) = &mut d.anim {
                    a.insert_frame(f);
                }
            }),
            "anim-cut" => {
                self.edit_doc("Remove frame", |d| {
                    let gone = d.anim.as_mut().map(|a| a.remove_frame(f)).unwrap_or_default();
                    for id in gone {
                        if let Some((list, i)) = d.siblings_mut(id) {
                            list.remove(i);
                        }
                    }
                });
                self.seek(f);
            }
            "anim-export" => self.export_film(),
            _ => tracing::error!("command {id} is not connected"),
        }
    }

    /// Every top-level pixel layer becomes a drawing, the lowest first.
    fn layers_to_frames(&mut self) {
        let mut n = 0;
        self.edit_doc("Layers to frames", |d| {
            let is = |l: &Arc<Layer>| matches!(l.kind, LayerKind::Raster(_)) && l.visible;
            let (cels, rest): (Vec<_>, Vec<_>) = std::mem::take(&mut d.layers).into_iter().partition(is);
            d.layers = rest;
            n = cels.len();
            if n > 0 {
                track_of(d, cels.into_iter().map(|l| (*l).clone()).collect());
            }
        });
        if n == 0 {
            return self.say("There are no visible pixel layers");
        }
        self.below = "film";
        self.set_workspace("paint");
        self.seek(0);
        self.say(&format!("{n} layers are now drawings of one track"));
    }

    fn import_frames(&mut self) {
        let pics = crate::files::picture_extensions();
        let all: Vec<&str> = pics.iter().map(String::as_str).collect();
        self.pick_files(
            "Pictures, one for each frame",
            &[("Pictures", &all)],
            true,
            |a, mut f| {
                // Numbered files in the order of their names.
                f.sort();
                let to = a.d().map(|d| d.doc().clone());
                a.job(
                    "Reading frames",
                    move |w| {
                        let mut size = to.as_ref().map(|d| (d.width, d.height, d.depth, d.color.clone()));
                        let total = f.len().max(1) as f32;
                        let mut out = Vec::new();
                        for (i, f) in f.iter().enumerate() {
                            if w.stopped() {
                                return Err("Stopped".into());
                            }
                            w.set(i as f32 / total);
                            let e = |e: &dyn std::fmt::Display| format!("{}: {e}", f.display());
                            let mut l = yarumi_formats::load(f).map_err(|x| e(&x))?;
                            let s = size.get_or_insert((l.raster.width, l.raster.height, l.depth, l.color.clone()));
                            Converter::new(&l.color, &s.3, Rendering::RelativeColorimetric)
                                .map_err(|x| e(&x))?
                                .pixels(&mut l.raster.data);
                            let name = f.file_stem().unwrap_or_default().to_string_lossy().into_owned();
                            out.push(Layer::new(
                                name,
                                LayerKind::Raster(TileMap::from_raster(s.2, &l.raster)),
                            ));
                        }
                        Ok((size.ok_or("No pictures were chosen")?, out))
                    },
                    |a, ((w, h, depth, color), cels)| {
                        if a.d().is_none() {
                            let mut d = Document::new(w, h, depth);
                            d.color = color;
                            a.add_doc(d, "Animation");
                        }
                        let n = cels.len();
                        a.edit_doc("Import frames", |d| track_of(d, cels));
                        let first = a.anim().and_then(|x| Some(x.tracks.last()?.cels.first()?.layer));
                        if let (Some(l), Some(d)) = (first, a.dm()) {
                            d.selected = vec![l];
                        }
                        a.below = "film";
                        a.set_workspace("paint");
                        a.seek(0);
                        a.say(&format!("{n} frames imported"));
                    },
                );
            },
        );
    }

    // ---- Playing ----------------------------------------------------------------------------------------------

    fn play_film(&mut self) {
        let Some(a) = self.anim() else {
            return self.say("This document has no animation yet");
        };
        let (n, looped) = (a.length, a.looped);
        self.tool_cancel();
        let mut from = self.d().map_or(0, |d| d.frame);
        if !looped && from + 1 >= n {
            from = 0;
        }
        let now = Instant::now();
        self.film.play = Some(Play {
            start: now,
            from,
            drawn: 0,
            since: now,
        });
        self.film.rate = None;
        let t = slint::Timer::default();
        t.start(slint::TimerMode::Repeated, Duration::from_millis(4), || {
            crate::state::with(App::film_tick)
        });
        self.film.timer = Some(t);
        self.dirty.canvas = true;
        self.dirty.overlay = true;
    }
    pub fn stop_film(&mut self) {
        if self.film.play.take().is_some() {
            let f = self.d().map_or(0, |d| d.frame);
            self.film.timer = None;
            self.film.ready.clear();
            self.film.of = None;
            self.seek(f);
        }
    }
    /// The clock decides which frame is due. A slow computer leaves frames out, the speed stays right.
    fn film_tick(&mut self) {
        let Some((fps, n, looped)) = self.anim().map(|a| (a.fps, a.length.max(1), a.looped)) else {
            return self.stop_film();
        };
        let Some(p) = &mut self.film.play else { return };
        let due = p.from as u64 + (p.start.elapsed().as_secs_f64() * fps as f64) as u64;
        if !looped && due >= n as u64 {
            return self.stop_film();
        }
        let f = (due % n as u64) as u32;
        if self.docs.get(self.cur).is_none_or(|d| d.frame == f) {
            return;
        }
        p.drawn += 1;
        let t = p.since.elapsed().as_secs_f32();
        if t >= 1.0 {
            self.film.rate = Some(p.drawn as f32 / t);
            (p.drawn, p.since) = (0, Instant::now());
            self.dirty.panels = true;
        }
        if let Some(d) = self.docs.get_mut(self.cur) {
            d.frame = f;
        }
        self.global(|g| g.set_film_frame(f as i32));
        self.dirty.canvas = true;
        self.dirty.overlay = true;
    }

    // ---- Files ------------------------------------------------------------------------------------------------

    fn export_film(&mut self) {
        let Some((doc, name)) = self.d().map(|d| (d.doc().clone(), d.name.clone())) else {
            return;
        };
        let Some(a) = doc.anim.clone() else {
            return self.say("This document has no animation yet");
        };
        let ffmpeg = motion::has_ffmpeg();
        let n = if ffmpeg { FORMATS.len() } else { 4 };
        let mut v = vec![
            p::choice("kind", "Format", FORMATS[..n].iter().map(|f| f.0), 0),
            p::number("from", "First frame", 1),
            p::number("to", "Last frame", a.length),
            p::slider("scale", "Size, percent", 100.0, 5.0, 800.0, 100.0, 0),
            p::toggle("hard", "Keep hard pixels when scaling", false),
            p::toggle("loop", "Repeat for ever (GIF, WebP)", a.looped),
            p::slider("cols", "Sheet: frames in a row", 8.0, 1.0, 64.0, 8.0, 0),
            p::slider("gap", "Sheet: pixels between frames", 0.0, 0.0, 32.0, 0.0, 0),
        ];
        v.push(p::note(if ffmpeg {
            "MP4 has no transparency; clear areas get the background colour."
        } else {
            "MP4 and WebM need FFmpeg, which was not found on this computer. Install it and open this window again."
        }));
        let d = Dialog::new("Export the animation", "Export…", v, move |app, v| {
            let k = v.index("kind").min(n - 1);
            let (from, to) = (v.num("from") as u32, v.num("to") as u32);
            if from < 1 || to < from || to > a.length {
                return Err(format!("Frames go from 1 to {}", a.length));
            }
            let o = Export {
                kind: k,
                from: from - 1,
                count: to - from + 1,
                scale: v.num("scale") / 100.0,
                hard: v.on("hard"),
                looped: v.on("loop"),
                cols: v.num("cols") as u32,
                gap: v.num("gap") as u32,
                matte: app.bg.map(|v| (v * 255.0 + 0.5) as u8),
            };
            let doc = doc.clone();
            let base = std::path::Path::new(&name)
                .file_stem()
                .unwrap_or_default()
                .to_string_lossy()
                .into_owned();
            app.pick_target(
                "Export the animation",
                &format!("{base}.{}", FORMATS[k].1),
                FORMATS[k].1,
                move |app, f| {
                    let cache = app.dev.cache.clone();
                    let to = f.clone();
                    app.job(
                        "Exporting the animation",
                        move |w| {
                            let mut doc = (*doc).clone();
                            crate::develop::finish(&mut doc, &cache);
                            write_film(&doc, &o, &to, w)
                        },
                        move |a, ()| a.say(&format!("Written to {}", f.display())),
                    );
                },
            );
            Ok(())
        });
        self.show(d);
    }
}

/// Put layers one after another on a new track, one frame each.
fn track_of(d: &mut Document, cels: Vec<Layer>) {
    let n = cels.len() as u32;
    let (group, first) = anim::add_track(d, "Frames", 0);
    let mut ids = Vec::new();
    for mut l in cels {
        d.assign_ids(&mut l);
        ids.push(l.id);
        if let Some(LayerKind::Group(c)) = d.layer_mut(group).map(|g| &mut g.kind) {
            c.retain(|x| x.id != first);
            c.push(Arc::new(l));
        }
    }
    let fresh = d.anim.as_ref().is_some_and(|a| a.tracks.len() == 1);
    if let Some(a) = &mut d.anim {
        if let Some(t) = a.tracks.last_mut() {
            t.cels = ids
                .iter()
                .enumerate()
                .map(|(i, id)| Cel {
                    layer: *id,
                    start: i as u32,
                    len: 1,
                })
                .collect();
        }
        a.length = if fresh { n } else { a.length.max(n) };
    }
}

pub struct Export {
    kind: usize,
    from: u32,
    count: u32,
    scale: f32,
    hard: bool,
    looped: bool,
    cols: u32,
    gap: u32,
    matte: [u8; 3],
}

fn write_film(doc: &Document, o: &Export, to: &std::path::Path, w: &Progress) -> Result<(), String> {
    let a = doc.anim.clone().ok_or("There is no animation")?;
    let mut last: Option<(String, Vec<u8>)> = None;
    let mut size = scaled(Raster::new(doc.width, doc.height), o.scale, true);
    size.data.clear();
    let mut frame = |i: u32| -> Result<Vec<u8>, String> {
        if w.stopped() {
            return Err("Stopped".into());
        }
        w.set(i as f32 / o.count as f32);
        let look = a.look(o.from + i);
        if let Some((l, px)) = &last
            && *l == look
        {
            return Ok(px.clone());
        }
        let px = srgb(&scaled(anim::render(doc, o.from + i), o.scale, o.hard), &doc.color)?;
        last = Some((look, px.clone()));
        Ok(px)
    };
    let mut m = Movie {
        width: size.width,
        height: size.height,
        fps: a.fps as f64,
        count: o.count,
        frame: &mut frame,
    };
    let e = |e: std::io::Error| e.to_string();
    match o.kind {
        0 => {
            let mut out = Vec::new();
            motion::write_gif(&mut m, o.looped, &mut out)?;
            std::fs::write(to, out).map_err(e)
        }
        1 => std::fs::write(to, motion::write_webp(&mut m, o.looped)?).map_err(e),
        2 => {
            let base = to.file_stem().unwrap_or_default().to_string_lossy().into_owned();
            for i in 0..m.count {
                let px = (m.frame)(i)?;
                let f = to.with_file_name(format!("{base}_{:04}.png", i + 1));
                std::fs::write(&f, motion::write_png(m.width, m.height, &px)?)
                    .map_err(|e| format!("{}: {e}", f.display()))?;
            }
            Ok(())
        }
        3 => {
            let (sw, sh, px, json) = motion::sheet(&mut m, o.cols, o.gap)?;
            std::fs::write(to, motion::write_png(sw, sh, &px)?).map_err(e)?;
            std::fs::write(to.with_extension("json"), json).map_err(e)
        }
        _ => motion::video(&mut m, to, o.matte),
    }
}

#[test]
fn layers_become_frames_and_leave_as_a_sheet() {
    use yarumi_document::{Depth, Rect};
    let mut d = Document::new(8, 6, Depth::U8);
    let c = |v: [f32; 4]| {
        Layer::new(
            "x",
            LayerKind::Raster(TileMap::generate(Depth::U8, Rect::new(0, 0, 8, 6), move |_, _| v)),
        )
    };
    track_of(
        &mut d,
        vec![
            c([1.0, 0.0, 0.0, 1.0]),
            c([0.0, 1.0, 0.0, 1.0]),
            c([0.0, 0.0, 1.0, 1.0]),
        ],
    );
    assert_eq!(d.anim.as_ref().unwrap().length, 3);
    let dir = std::env::temp_dir().join(format!("yarumi-film-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let mut o = Export {
        kind: 3,
        from: 0,
        count: 3,
        scale: 2.0,
        hard: true,
        looped: true,
        cols: 2,
        gap: 0,
        matte: [0; 3],
    };
    write_film(&d, &o, &dir.join("a.png"), &Progress::default()).unwrap();
    let r = yarumi_formats::load(&dir.join("a.png")).unwrap().raster;
    assert_eq!((r.width, r.height), (32, 24));
    assert_eq!(r.clamped(3, 3), [1.0, 0.0, 0.0, 1.0]);
    assert_eq!(r.clamped(20, 3), [0.0, 1.0, 0.0, 1.0]);
    assert_eq!(r.clamped(3, 20), [0.0, 0.0, 1.0, 1.0]);
    assert!(std::fs::read_to_string(dir.join("a.json")).unwrap().contains("frames"));
    (o.kind, o.from, o.count) = (2, 1, 2);
    write_film(&d, &o, &dir.join("b.png"), &Progress::default()).unwrap();
    let r = yarumi_formats::load(&dir.join("b_0001.png")).unwrap().raster;
    assert_eq!(r.clamped(5, 5), [0.0, 1.0, 0.0, 1.0]);
    std::fs::remove_dir_all(dir).unwrap();
}
