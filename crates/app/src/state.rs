//! Application state, and how changes reach the window.
//!
//! Everything happens in [`with`]: callbacks change the state, and afterwards whatever became out of date is
//! refreshed once, however many events arrived in between.

use crate::dialogs::Dialog;
use crate::jobs::Job;
use crate::params::to_hsv;
use crate::settings::{Folders, Settings};
use crate::{convert, develop, files, library, panels, tools};
use slint::{ComponentHandle, Image, Rgba8Pixel, SharedPixelBuffer};
use std::cell::RefCell;
use std::collections::{BTreeMap, HashSet};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering::Relaxed};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use yarumi_document::art::{Figure, Kind, ObjectId};
use yarumi_document::{ColorSpace, Command, Document, Editor, Layer, LayerId, LayerKind, Plane};
use yarumi_formats::color::{Converter, Named, Rendering};
use yarumi_gpu::software::SoftwareCanvas;
use yarumi_gpu::view::{DisplayLut, LUT_SIZE};
use yarumi_gpu::{Gpu, GpuCanvas, View};
use yarumi_project::Saver;
use yarumi_ui::MainWindow;

thread_local! {
    static APP: RefCell<Option<App>> = const { RefCell::new(None) };
}

pub fn install(a: App) {
    APP.with(|c| *c.borrow_mut() = Some(a));
}

/// Run something on the application state, then refresh what it changed.
pub fn with(f: impl FnOnce(&mut App)) {
    APP.with(|c| match c.try_borrow_mut() {
        Ok(mut a) => {
            if let Some(a) = a.as_mut() {
                f(a);
                a.after();
            }
        }
        Err(_) => tracing::error!("an event arrived while another was being handled and was dropped"),
    });
}

/// Like [`with`], for callbacks that need an answer.
pub fn ask<R: Default>(f: impl FnOnce(&mut App) -> R) -> R {
    let mut r = R::default();
    with(|a| r = f(a));
    r
}

/// A quick stand-in shown while the full picture is being computed.
#[derive(Clone)]
pub struct Preview {
    pub doc: Arc<Document>,
    /// Size of the canvas it stands for.
    pub size: (f64, f64),
}

/// A document, one of its frames, and how that looks.
type Frame = (Arc<Document>, u32, Arc<Document>);

pub struct Doc {
    pub uid: u64,
    pub ed: Editor,
    pub view: View,
    /// Fit the picture once the canvas size is known.
    pub fit: bool,
    pub name: String,
    /// The project file, once saved.
    pub path: Option<PathBuf>,
    /// The picture this was opened from.
    pub origin: Option<PathBuf>,
    pub saver: Arc<Mutex<Saver>>,
    pub selected: Vec<LayerId>,
    pub mask_active: bool,
    pub folded: HashSet<LayerId>,
    /// Chosen objects of the active layer's drawing, the last one leading.
    pub objects: Vec<ObjectId>,
    /// The chosen artboard.
    pub sheet: Option<usize>,
    /// Chosen points of the chosen paths.
    pub nodes: Vec<crate::nodes::NodeId>,
    /// The group whose parts are being worked on.
    pub inside: Option<ObjectId>,
    /// Groups opened in the Objects panel.
    pub unfolded: HashSet<ObjectId>,
    /// Horizontal ones first in the pair.
    pub guides: Vec<(bool, f64)>,
    pub deliver: crate::deliver::Last,
    pub samples: Vec<(i32, i32)>,
    pub photo_id: Option<i64>,
    pub preview: Option<Preview>,
    pub lut: Option<(ColorSpace, u64, DisplayLut)>,
    /// State of the last recovery copy.
    pub backed_up: Option<Arc<Document>>,
    /// The frame of the animation that is shown.
    pub frame: u32,
    now: std::cell::RefCell<Option<Frame>>,
}

impl Doc {
    pub fn doc(&self) -> &Arc<Document> {
        self.ed.doc()
    }
    /// The picture as it is now: for an animation the shown frame, without onion skins.
    pub fn seen(&self) -> Arc<Document> {
        let doc = self.ed.doc();
        if doc.anim.is_none() {
            return doc.clone();
        }
        let mut now = self.now.borrow_mut();
        match &*now {
            Some((of, f, x)) if Arc::ptr_eq(of, doc) && *f == self.frame => x.clone(),
            _ => {
                let x = Arc::new(yarumi_document::anim::at(doc, self.frame, false));
                *now = Some((doc.clone(), self.frame, x.clone()));
                x
            }
        }
    }
    pub fn active(&self) -> Option<LayerId> {
        self.selected.last().copied().filter(|i| self.doc().layer(*i).is_some())
    }
    pub fn layer(&self) -> Option<&Layer> {
        self.doc().layer(self.active()?)
    }
    /// Size of what the canvas shows, which differs from the document while a photo is being cropped.
    pub fn shown_size(&self) -> (f64, f64) {
        let d = self.doc();
        self.preview
            .as_ref()
            .map_or((d.width as f64, d.height as f64), |p| p.size)
    }
    /// Drop selected layers that no longer exist.
    pub fn check_selection(&mut self) {
        let doc = self.ed.doc().clone();
        self.selected.retain(|i| doc.layer(*i).is_some());
        if self.selected.is_empty() {
            self.selected.extend(doc.layers.last().map(|l| l.id));
        }
        // Objects may be gone after an undo, and they belong to one layer.
        let art = self.layer().and_then(|l| match &l.kind {
            LayerKind::Derived { source, .. } => source.art.clone(),
            _ => None,
        });
        let has = |i: &ObjectId| art.as_ref().is_some_and(|a| a.get(*i).is_some());
        self.objects.retain(has);
        let objects = &self.objects;
        self.nodes.retain(|n| {
            let o = art.as_ref().filter(|_| objects.contains(&n.0)).and_then(|a| a.get(n.0));
            o.is_some_and(|o| match &o.kind {
                Kind::Shape(Figure::Path(c)) => c.get(n.1).is_some_and(|c| n.2 < c.nodes.len()),
                _ => false,
            })
        });
        self.inside = self.inside.filter(has);
        if self.layer().is_none_or(|l| l.mask.is_none()) {
            self.mask_active = false;
        }
    }
}

pub enum Canvas {
    Gpu(Box<GpuCanvas>),
    Cpu(Box<SoftwareCanvas>),
}

impl Canvas {
    pub fn new(gpu: Option<&Gpu>) -> Self {
        match gpu {
            Some(g) => Canvas::Gpu(Box::new(GpuCanvas::new(g.clone()))),
            None => Canvas::Cpu(Default::default()),
        }
    }
    fn draw(&mut self, doc: &Arc<Document>, v: &View, lut: &DisplayLut) -> (Image, bool) {
        let budget = Some(Duration::from_millis(12));
        match self {
            Canvas::Gpu(c) => {
                c.set_document(doc);
                let (t, done) = c.render(v, lut, budget);
                (Image::try_from(t).unwrap_or_default(), done)
            }
            Canvas::Cpu(c) => {
                c.set_document(doc);
                let (px, done) = c.render(v, lut, budget.map(|b| b * 3));
                (image(&px, v.width, v.height), done)
            }
        }
    }
}

pub fn image(px: &[u8], w: u32, h: u32) -> Image {
    Image::from_rgba8(SharedPixelBuffer::<Rgba8Pixel>::clone_from_slice(px, w, h))
}

#[derive(Default, Clone, Copy)]
pub struct Dirty {
    pub canvas: bool,
    pub panels: bool,
    pub overlay: bool,
}

pub struct App {
    pub ui: slint::Weak<MainWindow>,
    pub folders: Folders,
    pub settings: Settings,
    /// Counts changes that affect how colours are shown.
    pub look: u64,
    pub docs: Vec<Doc>,
    pub cur: usize,
    pub uids: u64,

    pub gpu: Option<Gpu>,
    pub canvas: Canvas,
    pub canvas_b: Option<Canvas>,
    pub split: f32,
    pub size: (f64, f64),
    pub scale: f64,
    pub drawn: Instant,
    pub phase: f32,

    pub tool: tools::State,
    pub fg: [f32; 3],
    pub bg: [f32; 3],
    pub hsv: [f32; 3],
    pub brushes: crate::brushes::State,
    pub code: crate::code::State,
    pub deliver: crate::deliver::State,
    pub sharp: Option<crate::sharp::Sharp>,
    /// A document that can only be shown as it is.
    pub sharp_never: Option<std::sync::Weak<Document>>,
    pub colour: crate::colour::State,
    pub pixels: crate::pixels::State,
    pub film: crate::film::State,
    pub comic: crate::comic::State,
    pub board: crate::board::State,
    pub lapse: crate::lapse::State,
    /// What is shown under the canvas of the Painting Studio: `film`, `pages` or nothing.
    pub below: &'static str,
    pub stylus: crate::stylus::State,
    /// The studio last used: `edit`, `paint` or `vector`.
    pub last_studio: &'static str,
    pub dev: develop::State,
    pub lib: library::State,
    pub conv: convert::State,
    pub plugins: Vec<yarumi_extend::plugin::Plugin>,
    pub models: Vec<yarumi_extend::model::Model>,
    pub updater: Option<std::process::ChildStdin>,
    /// Running time, for recovery copies.
    pub minutes: u32,
    /// How hard the pen presses; 1 for a mouse.
    pub pressure: f32,
    /// Files dropped on the window; they arrive one by one.
    pub dropped: Vec<PathBuf>,
    pub files: files::State,
    pub dialog: Option<Dialog>,
    pub letters: crate::letters::Letters,
    pub open_groups: HashSet<String>,
    pub page: String,
    pub page_search: String,
    pub palette_of: Option<&'static str>,
    pub proof: Option<(Vec<u8>, Rendering, bool)>,
    pub thumbs: BTreeMap<(u64, LayerId, bool), (u64, Image)>,

    pub jobs: Vec<Job>,
    pub job_ids: u64,
    pub running: HashSet<&'static str>,
    pub again: HashSet<&'static str>,
    pub full_stop: Arc<AtomicBool>,

    pub dirty: Dirty,
    scheduled: bool,
    seen: Option<(u64, u64)>,
    settle: slint::Timer,
    pub timers: Vec<slint::Timer>,
}

impl App {
    pub fn new(ui: &MainWindow, folders: Folders, settings: Settings, gpu: Option<Gpu>) -> Self {
        Self {
            ui: ui.as_weak(),
            lib: library::State::default(),
            folders,
            settings,
            look: 0,
            docs: Vec::new(),
            cur: 0,
            uids: 0,
            canvas: Canvas::new(gpu.as_ref()),
            canvas_b: None,
            split: 1.0,
            gpu,
            size: (1.0, 1.0),
            scale: 1.0,
            drawn: Instant::now(),
            phase: 0.0,
            tool: Default::default(),
            fg: [0.0; 3],
            bg: [1.0; 3],
            hsv: [0.0; 3],
            brushes: Default::default(),
            code: Default::default(),
            deliver: Default::default(),
            sharp: None,
            sharp_never: None,
            colour: Default::default(),
            pixels: Default::default(),
            film: Default::default(),
            comic: Default::default(),
            board: Default::default(),
            lapse: Default::default(),
            below: "",
            stylus: Default::default(),
            last_studio: "edit",
            dev: Default::default(),
            conv: Default::default(),
            plugins: Vec::new(),
            models: Vec::new(),
            updater: None,
            minutes: 0,
            pressure: 1.0,
            dropped: Vec::new(),
            files: Default::default(),
            dialog: None,
            letters: Default::default(),
            open_groups: ["Basic", "Effects", "Text", "Shape", "Adjustment", "Mask"]
                .iter()
                .map(|s| s.to_string())
                .collect(),
            page: "Appearance".into(),
            page_search: String::new(),
            palette_of: None,
            proof: None,
            thumbs: BTreeMap::new(),
            jobs: Vec::new(),
            job_ids: 0,
            running: HashSet::new(),
            again: HashSet::new(),
            full_stop: Default::default(),
            dirty: Dirty {
                canvas: true,
                panels: true,
                overlay: true,
            },
            scheduled: false,
            seen: None,
            settle: Default::default(),
            timers: Vec::new(),
        }
    }

    pub fn d(&self) -> Option<&Doc> {
        self.docs.get(self.cur)
    }
    pub fn dm(&mut self) -> Option<&mut Doc> {
        self.docs.get_mut(self.cur)
    }
    pub fn by_uid(&mut self, uid: u64) -> Option<&mut Doc> {
        self.docs.iter_mut().find(|d| d.uid == uid)
    }
    pub fn global<R>(&self, f: impl FnOnce(yarumi_ui::App) -> R) -> Option<R> {
        self.ui.upgrade().map(|ui| f(ui.global::<yarumi_ui::App>()))
    }
    pub fn workspace(&self) -> String {
        self.global(|g| g.get_workspace().to_string()).unwrap_or_default()
    }
    /// Whether documents with layers are on screen, in one of the studios.
    pub fn studio(&self) -> bool {
        ["edit", "paint", "vector"].contains(&self.workspace().as_str())
    }
    /// Show a studio: the one that is open, or the one used last.
    pub fn open_studio(&mut self) {
        if !self.studio() {
            self.set_workspace(self.last_studio);
        }
    }
    /// Change the document in one undo step.
    pub fn edit_doc(&mut self, name: &str, f: impl FnOnce(&mut Document)) {
        if let Some(d) = self.dm() {
            d.ed.edit_live(f);
            d.ed.commit(name);
        }
        self.dirty.panels = true;
        self.dirty.overlay = true;
    }
    pub fn set_workspace(&mut self, w: &str) {
        match w {
            "edit" => self.last_studio = "edit",
            "paint" => self.last_studio = "paint",
            "vector" => self.last_studio = "vector",
            _ => {}
        }
        let was = self.workspace();
        if w != was && [w, was.as_str()].contains(&"vector") {
            // An unfinished path means something else in the other studio.
            self.tool_cancel();
        }
        self.global(|g| g.set_workspace(w.into()));
        if w == "vector"
            && self.board_here().is_none()
            && let Some(d) = self.dm()
            && let Some(id) = crate::art::topmost(d.doc())
        {
            d.selected = vec![id];
        }
        if self.studio() && !tools::fits(w, &self.tool.id) {
            self.set_tool(if w == "vector" { "arrow" } else { "move" });
        }
        if w != "develop" {
            self.leave_develop_tools();
        }
        self.dirty = Dirty {
            canvas: true,
            panels: true,
            overlay: true,
        };
        if w == "library" {
            self.lib_refresh();
        }
    }
    pub fn say(&self, t: &str) {
        tracing::info!("{t}");
        self.global(|g| g.set_status(t.into()));
    }
    pub fn fail(&mut self, t: &str) {
        tracing::error!("{t}");
        self.global(|g| g.set_status(t.into()));
        // A question already on screen must not be replaced; the status line still tells.
        if self.dialog.is_none() {
            self.message("Something went wrong", t);
        }
    }

    pub fn add_doc(&mut self, doc: Document, name: &str) -> &mut Doc {
        self.uids += 1;
        let mut ed = Editor::new(doc, "Open");
        ed.max_steps = self.settings.history_steps;
        ed.max_bytes = self.settings.history_mb << 20;
        let mut d = Doc {
            uid: self.uids,
            ed,
            view: View::default(),
            fit: true,
            name: name.into(),
            path: None,
            origin: None,
            saver: Default::default(),
            selected: Vec::new(),
            mask_active: false,
            folded: HashSet::new(),
            objects: Vec::new(),
            nodes: Vec::new(),
            sheet: None,
            inside: None,
            unfolded: HashSet::new(),
            guides: Vec::new(),
            deliver: Default::default(),
            samples: Vec::new(),
            photo_id: None,
            preview: None,
            lut: None,
            backed_up: None,
            frame: 0,
            now: Default::default(),
        };
        d.check_selection();
        self.tool_cancel();
        self.docs.push(d);
        self.cur = self.docs.len() - 1;
        self.dirty = Dirty {
            canvas: true,
            panels: true,
            overlay: true,
        };
        &mut self.docs[self.cur]
    }

    /// Run a command on the current document. A layer it makes becomes the selected one.
    pub fn exec(&mut self, c: Command) -> Option<LayerId> {
        let r = self.dm()?.ed.execute(c);
        self.executed(r)
    }
    pub fn exec_merged(&mut self, c: Command, key: &str, done: bool) {
        use std::hash::{DefaultHasher, Hash, Hasher};
        let mut h = DefaultHasher::new();
        key.hash(&mut h);
        let Some(d) = self.dm() else { return };
        let r = d.ed.execute_merged(c, h.finish());
        if done {
            d.ed.end_merge();
        }
        self.executed(r);
    }
    fn executed(&mut self, r: Result<Option<LayerId>, yarumi_document::EditError>) -> Option<LayerId> {
        match r {
            Ok(id) => {
                if let (Some(id), Some(d)) = (id, self.dm()) {
                    d.selected = vec![id];
                    d.mask_active = false;
                }
                id
            }
            Err(e) => {
                self.fail(&e.to_string());
                None
            }
        }
    }
    /// The selection, or everything.
    pub fn area(&self) -> Plane {
        self.d()
            .and_then(|d| d.doc().selection.clone())
            .unwrap_or_else(|| Plane::solid(1.0))
    }

    /// Screen colour to the document's numbers, and back.
    pub fn to_doc(&self, c: [f32; 3]) -> [f32; 3] {
        self.convert(c, true)
    }
    pub fn doc_to_screen(&self, c: [f32; 3]) -> [f32; 3] {
        self.convert(c, false)
    }
    fn convert(&self, c: [f32; 3], into: bool) -> [f32; 3] {
        let Some(space) = self.d().map(|d| &d.doc().color) else {
            return c;
        };
        let (a, b) = if into {
            (&ColorSpace::Srgb, space)
        } else {
            (space, &ColorSpace::Srgb)
        };
        Converter::new(a, b, Rendering::RelativeColorimetric).map_or(c, |k| k.color(c).map(|v| v.clamp(0.0, 1.0)))
    }
    pub fn set_fg(&mut self, c: [f32; 3]) {
        self.fg = c;
        let h = to_hsv(c);
        // Greys have no hue; keep the last one so the picker does not jump.
        self.hsv = if h[1] > 0.0 { h } else { [self.hsv[0], h[1], h[2]] };
        self.dirty.panels = true;
    }

    // ---- Refreshing -------------------------------------------------------------------------------------------

    fn after(&mut self) {
        let now = self.d().map(|d| (d.uid, d.ed.revision()));
        if now != self.seen {
            self.seen = now;
            self.dirty.canvas = true;
            self.dirty.overlay = true;
            self.dirty.panels |= !self.tool.stroking();
            self.refresh_sources();
            self.refresh_effects();
            self.settle
                .start(slint::TimerMode::SingleShot, Duration::from_millis(180), || {
                    with(|a| a.settled())
                });
        }
        self.schedule();
    }

    pub fn schedule(&mut self) {
        let d = self.dirty;
        if self.scheduled || !(d.canvas || d.panels || d.overlay) {
            return;
        }
        self.scheduled = true;
        // At most one picture per 7 ms, however fast the pointer reports.
        let wait = Duration::from_millis(7).saturating_sub(self.drawn.elapsed());
        slint::Timer::single_shot(wait, || with(|a| a.flush()));
    }

    fn flush(&mut self) {
        self.scheduled = false;
        let d = std::mem::take(&mut self.dirty);
        if d.panels {
            panels::refresh(self);
        }
        if d.canvas {
            self.draw();
        }
        if d.canvas || d.overlay {
            self.draw_overlay();
        }
    }

    /// The document has been still for a moment.
    fn settled(&mut self) {
        self.dirty.panels = true;
        self.overview();
        self.keep_settings();
    }

    /// Do quiet work again because things changed while it ran.
    pub fn repeat(&mut self, key: &str) {
        match key {
            "effects" => self.refresh_effects(),
            "overview" => self.overview(),
            "thumbs" => self.lib_thumbs(),
            "transform" => self.preview_transform(),
            "mesh" => self.preview_bend(),
            "trace" => self.preview_trace(),
            "source" => self.code_sync(),
            "source-apply" => self.code_apply(),
            "tidy" => self.preview_tidy(),
            "icon" => self.icon_sync(),
            "sharp" => self.dirty.canvas = true,
            "strokes" | "pages" | "seamless" | "lapse" => self.dirty.panels = true,
            _ => self.refresh_sources(),
        }
    }

    fn lut(&mut self) -> Option<DisplayLut> {
        let grey = self.tool.grey;
        let (look, monitor, icc, proof) = (
            self.look,
            self.settings.monitor,
            self.settings.monitor_icc.clone(),
            self.proof.clone(),
        );
        let d = self.dm()?;
        let space = d.doc().color.clone();
        if let Some((s, l, lut)) = &d.lut
            && *s == space
            && *l == look
        {
            return Some(lut.clone());
        }
        let linear = space == ColorSpace::LinearSrgb;
        let make = || -> Result<DisplayLut, String> {
            let e = |e: yarumi_formats::color::ColorError| e.to_string();
            let screen = match monitor {
                0 => Named::Srgb.space().map_err(e)?,
                1 => Named::DisplayP3.space().map_err(e)?,
                _ => ColorSpace::Icc(Arc::new(std::fs::read(&icc).map_err(|e| format!("{icc}: {e}"))?)),
            };
            let profile = yarumi_formats::color::profile_of;
            let c = match &proof {
                Some((via, intent, gamut)) => Converter::proof(
                    &profile(&space).map_err(e)?,
                    &profile(&ColorSpace::Icc(Arc::new(via.clone()))).map_err(e)?,
                    &profile(&screen).map_err(e)?,
                    *intent,
                    *gamut,
                ),
                None => Converter::new(&space, &screen, Rendering::RelativeColorimetric),
            };
            let mut table = c.map_err(e)?.table(LUT_SIZE, linear);
            if grey {
                table.iter_mut().for_each(|c| *c = [yarumi_document::blend::lum(*c); 3]);
            }
            Ok(DisplayLut {
                table,
                linear_input: linear,
            })
        };
        let (lut, error) = match make() {
            Ok(l) => (l, None),
            Err(e) => (DisplayLut::identity(linear), Some(e)),
        };
        d.lut = Some((space, look, lut.clone()));
        if let Some(e) = error {
            self.fail(&format!("Colours cannot be shown correctly: {e}"));
        }
        Some(lut)
    }

    fn draw(&mut self) {
        if let Canvas::Gpu(c) = &self.canvas
            && c.is_lost()
        {
            // The window draws with the same device, so only a restart brings the card back. Work continues on the CPU
            // side and can still be saved.
            self.canvas = Canvas::new(None);
            self.canvas_b = None;
            self.fail("The graphics card stopped responding. Save your work and start the program again.");
        }
        let Some(lut) = self.lut() else { return };
        self.drawn = Instant::now();
        let s = &self.settings;
        let checks = if s.light_checks {
            [[1.0; 3], [0.8; 3]]
        } else {
            [[0.16; 3], [0.11; 3]]
        };
        let (back, grid) = (s.canvas_color, s.grid);
        let (w, h) = (self.size.0 * self.scale, self.size.1 * self.scale);
        let (phase, show_grid, clipping, quick) =
            (self.phase, self.tool.grid, self.tool.clipping, self.tool.quick_mask);
        let masked = self.dev.show_mask;
        // Movement is only shown while nothing is painted: the pointer meets pixels where they are stored.
        let moving = self.tool.on("moving") && !self.tool.stroking();
        let vector = self.in_vector();
        let Some(d) = self.docs.get_mut(self.cur) else { return };
        (d.view.width, d.view.height) = ((w.round() as u32).max(1), (h.round() as u32).max(1));
        if d.fit && w > 8.0 && h > 8.0 {
            d.fit = false;
            let (a, b) = d.shown_size();
            d.view.fit(a.round() as u32, b.round() as u32);
            // Small pictures are shown at their real size; drawings such as icons need room to work.
            if !vector {
                d.view.zoom = d.view.zoom.min(1.0);
            }
            self.dirty.overlay = true;
        }
        let sharp = self.sharp();
        let Some(d) = self.docs.get_mut(self.cur) else { return };
        let v = &mut d.view;
        (v.background, v.checks, v.phase, v.clipping) = (back, checks, phase, clipping);
        v.grid = show_grid.then_some(grid.max(1.0));
        v.quick_mask = quick;
        let scaled = |v: &View, p: &Preview| {
            let k = p.doc.width as f64 / p.size.0;
            let mut v = v.clone();
            v.zoom /= k;
            v.center = (v.center.0 * k, v.center.1 * k);
            v.grid = v.grid.map(|g| g * k as f32);
            v.quick_mask = masked;
            v
        };
        let (doc, view) = match (&d.preview, sharp) {
            (Some(p), _) => (p.doc.clone(), scaled(v, p)),
            (None, Some((p, area))) => {
                let mut w = v.clone();
                w.center = (w.center.0 - area.x0 as f64, w.center.1 - area.y0 as f64);
                (p.doc.clone(), scaled(&w, &p))
            }
            (None, None) => {
                let mut v = v.clone();
                let (doc, camera) = self.film.on_screen(d, moving);
                if let Some(k) = camera {
                    let c = k
                        .matrix(doc.width as f64, doc.height as f64)
                        .apply(v.center.0, v.center.1);
                    (v.center, v.zoom, v.angle) = (c, v.zoom / k.scale, v.angle - k.angle);
                }
                (doc, v)
            }
        };
        let (img, done) = self.canvas.draw(&doc, &view, &lut);
        let before = self
            .dev
            .before
            .as_ref()
            .filter(|b| self.split < 1.0 && b.0 == d.uid)
            .map(|b| &b.1);
        let b = before.map(|p| {
            let c = self.canvas_b.get_or_insert_with(|| Canvas::new(self.gpu.as_ref()));
            c.draw(&p.doc, &scaled(&d.view, p), &lut)
        });
        let zoom = format!("{:.0} %", d.view.zoom * 100.0);
        let split = if b.is_some() { self.split } else { 1.0 };
        self.global(|g| {
            g.set_canvas(img);
            if let Some((b, _)) = &b {
                g.set_canvas_b(b.clone());
            }
            g.set_split(split);
            g.set_zoom_text(zoom.into());
        });
        if !done || b.is_some_and(|b| !b.1) {
            self.dirty.canvas = true;
        }
        if self.dirty.canvas || self.dirty.overlay {
            self.schedule();
        }
    }

    /// Marching ants and job progress.
    pub fn tick(&mut self) {
        if !self.jobs.is_empty() {
            self.show_jobs();
        }
        self.lapse_tick();
        let shown = self.studio() || self.workspace() == "develop";
        if shown
            && self
                .d()
                .is_some_and(|d| d.preview.is_none() && d.doc().selection.is_some())
            && !self.tool.quick_mask
        {
            self.phase = (self.phase + 0.125).fract();
            self.dirty.canvas = true;
        }
    }

    fn refresh_effects(&mut self) {
        let Some(d) = self.d() else { return };
        let (uid, doc) = (d.uid, d.doc().clone());
        let canvas = doc.canvas();
        let key = yarumi_document::effects::key;
        if doc
            .walk()
            .iter()
            .all(|(_, l)| l.fx.as_ref().map(|f| f.0) == key(l, canvas))
        {
            return;
        }
        self.quiet(
            "effects",
            move || {
                let mut doc = (*doc).clone();
                yarumi_document::effects::refresh(&mut doc);
                doc
            },
            move |a, fresh| {
                let Some(d) = a.by_uid(uid) else { return };
                let now = d.doc().clone();
                let new: Vec<_> = fresh
                    .walk()
                    .into_iter()
                    .filter(|(_, l)| {
                        now.layer(l.id)
                            .is_some_and(|n| key(n, now.canvas()) == l.fx.as_ref().map(|f| f.0))
                    })
                    .map(|(_, l)| (l.id, l.fx.clone()))
                    .collect();
                d.ed.patch(|doc| {
                    for (id, fx) in new {
                        if doc
                            .layer(id)
                            .is_some_and(|l| l.fx.as_ref().map(|f| f.0) != fx.as_ref().map(|f| f.0))
                            && let Some(l) = doc.layer_mut(id)
                        {
                            l.fx = fx;
                        }
                    }
                });
            },
        );
    }

    /// Histogram and navigator picture.
    fn overview(&mut self) {
        let Some(lut) = self.lut() else { return };
        let Some(d) = self.d() else { return };
        let doc = d.preview.as_ref().map_or_else(|| d.seen(), |p| p.doc.clone());
        if self.film.playing() {
            return;
        }
        self.quiet(
            "overview",
            move || panels::overview(&doc, &lut),
            |a, o| {
                a.global(|g| {
                    g.set_histogram(image(&o.histogram, 256, 100));
                    g.set_histogram_text(o.text.into());
                    g.set_navigator(image(&o.small, o.width, o.height));
                });
            },
        );
    }

    pub fn stop_full(&mut self) {
        self.full_stop.store(true, Relaxed);
        self.full_stop = Default::default();
    }
    /// Whether the document is nothing but one developed photo.
    pub fn photo_only(doc: &Document) -> bool {
        matches!(&doc.layers[..], [l] if matches!(&l.kind, LayerKind::Derived { source, .. } if source.kind == develop::PHOTO))
    }
}
