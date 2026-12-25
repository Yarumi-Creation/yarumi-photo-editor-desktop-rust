//! Time-lapse recording. It keeps small pictures of the document, never of the window, and works on a thread of its own.

use crate::jobs::Progress;
use crate::params::{self as p, Param};
use crate::state::App;
use rayon::prelude::*;
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Instant;
use yarumi_document::composite::Compositor;
use yarumi_document::layer::{Dirty, diff};
use yarumi_document::{Document, TILE};
use yarumi_formats::motion::{self, Movie};

#[derive(Default)]
pub struct State {
    /// By document.
    of: HashMap<u64, Lapse>,
}
impl State {
    /// The document was closed. Its pictures stay on the disk.
    pub fn forget(&mut self, uid: u64) {
        self.of.remove(&uid);
    }
}
struct Lapse {
    dir: PathBuf,
    on: bool,
    frames: usize,
    bytes: u64,
    /// The project this belongs to, once saved.
    project: Option<PathBuf>,
    last: Option<Arc<Document>>,
    at: Instant,
    /// Away while a picture is being made.
    small: Option<Small>,
}

/// A reduced copy of the document that is kept up to date tile by tile.
#[derive(Default)]
pub struct Small {
    pub width: u32,
    pub height: u32,
    /// How many pixels become one; a power of two, so tiles stay whole.
    by: usize,
    pub px: Vec<[f32; 4]>,
    of: Option<Arc<Document>>,
}

impl Small {
    /// Bring the copy up to `doc`. Only tiles that changed are drawn. Returns whether anything did.
    pub fn update(&mut self, doc: &Arc<Document>, edge: u32) -> bool {
        let by = (doc.width.max(doc.height).div_ceil(edge.max(16)) as usize)
            .next_power_of_two()
            .min(TILE);
        let size = (doc.width.div_ceil(by as u32), doc.height.div_ceil(by as u32));
        let fresh = self.by != by || (self.width, self.height) != size;
        if fresh {
            (self.by, self.width, self.height) = (by, size.0, size.1);
            self.px = vec![[0.0; 4]; (size.0 * size.1) as usize];
        }
        let changed: Vec<_> = match self.of.as_ref().filter(|_| !fresh).map(|o| diff(o, doc)) {
            Some(Dirty::Tiles(t)) => t.into_iter().filter(|t| t.0 >= 0 && t.1 >= 0).collect(),
            _ => doc.canvas().tiles().collect(),
        };
        self.of = Some(doc.clone());
        let c = Compositor::new(&doc.layers, doc.hdr());
        let n = TILE / by;
        let (w, h) = (self.width as usize, self.height as usize);
        let parts: Vec<_> = changed
            .par_iter()
            .map(|t| {
                let px = c.tile(*t);
                let mut small = vec![[0.0f32; 4]; n * n];
                for (i, p) in px.iter().enumerate() {
                    let o = &mut small[i / TILE / by * n + i % TILE / by];
                    (0..4).for_each(|k| o[k] += p[k]);
                }
                (*t, small)
            })
            .collect();
        for (t, small) in &parts {
            for (i, p) in small.iter().enumerate() {
                let (x, y) = (t.0 as usize * n + i % n, t.1 as usize * n + i / n);
                if x < w && y < h {
                    self.px[y * w + x] = yarumi_document::composite::unpremultiply(p.map(|v| v / (by * by) as f32));
                }
            }
        }
        !parts.is_empty()
    }
}

const EVERY: [(&str, u64); 5] = [
    ("Every change", 0),
    ("Every 2 seconds", 2),
    ("Every 5 seconds", 5),
    ("Every 15 seconds", 15),
    ("Every minute", 60),
];
const EDGES: [u32; 4] = [720, 1080, 1440, 2160];

/// The recording that belongs to a project, or a new place for one.
fn place(root: &Path, project: Option<&Path>) -> Result<(PathBuf, usize, u64), String> {
    if let Some(f) = project {
        for d in std::fs::read_dir(root)
            .into_iter()
            .flatten()
            .flatten()
            .map(|d| d.path())
        {
            let same = std::fs::read_to_string(d.join("project.txt")).is_ok_and(|t| Path::new(t.trim()) == f);
            if same {
                let list = frames(&d);
                let bytes = list.iter().filter_map(|f| f.metadata().ok()).map(|m| m.len()).sum();
                return Ok((d, list.len(), bytes));
            }
        }
    }
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_millis());
    let dir = root.join(format!("{now}"));
    std::fs::create_dir_all(&dir).map_err(|e| format!("{}: {e}", dir.display()))?;
    Ok((dir, 0, 0))
}
fn frames(dir: &Path) -> Vec<PathBuf> {
    let mut v: Vec<PathBuf> = std::fs::read_dir(dir)
        .into_iter()
        .flatten()
        .flatten()
        .map(|f| f.path())
        .filter(|f| f.extension().is_some_and(|e| e == "png"))
        .collect();
    v.sort();
    v
}

impl App {
    fn lapse_of(&self) -> Option<&Lapse> {
        self.lapse.of.get(&self.d()?.uid)
    }
    pub fn recording(&self) -> bool {
        self.lapse_of().is_some_and(|l| l.on)
    }
    pub fn recorded(&self) -> bool {
        self.lapse_of().is_some_and(|l| l.frames > 0)
    }
    pub fn lapse_params(&self) -> Vec<Param> {
        let s = &self.settings;
        let mut v = vec![p::title("Time-lapse")];
        let l = self.lapse_of();
        v.push(p::toggle("l-on", "Record this document", l.is_some_and(|l| l.on)));
        let i = EVERY.iter().position(|e| e.1 == s.lapse_every).unwrap_or(0);
        v.push(p::choice("l-every", "Picture", EVERY.iter().map(|e| e.0), i));
        let i = EDGES.iter().position(|e| *e == s.lapse_edge).unwrap_or(1);
        v.push(p::choice(
            "l-edge",
            "At most",
            EDGES.iter().map(|e| format!("{e} pixels")),
            i,
        ));
        v.push(p::toggle("l-auto", "Record every new document", s.lapse_auto));
        match l.filter(|l| l.frames > 0) {
            Some(l) => {
                v.push(p::note(&format!(
                    "{} pictures, {}{}",
                    l.frames,
                    crate::files::bytes(l.bytes),
                    if l.on { "" } else { ", paused" }
                )));
                v.push(p::button("l-export", "Export the time-lapse…"));
                v.push(p::button("l-delete", "Delete the recording…"));
            }
            None => v.push(p::note("The picture itself is recorded, without the window around it.")),
        }
        v
    }
    pub fn lapse_param(&mut self, id: &str, v: f32) {
        self.dirty.panels = true;
        match id {
            "l-on" => return self.record(v > 0.5),
            "l-every" => self.settings.lapse_every = EVERY[(v as usize).min(EVERY.len() - 1)].1,
            "l-edge" => self.settings.lapse_edge = EDGES[(v as usize).min(EDGES.len() - 1)],
            "l-auto" => self.settings.lapse_auto = v > 0.5,
            "l-export" => return self.export_lapse(),
            "l-delete" => {
                let Some((uid, dir)) = self.d().map(|d| d.uid).zip(self.lapse_of().map(|l| l.dir.clone())) else {
                    return;
                };
                let d = crate::dialogs::Dialog::new(
                    "Delete the recording?",
                    "Delete",
                    vec![p::note(
                        "The time-lapse pictures of this document are deleted. The document stays.",
                    )],
                    move |a, _| {
                        a.lapse.of.remove(&uid);
                        // Only the pictures made here, not the folder tree around them.
                        for f in frames(&dir) {
                            std::fs::remove_file(&f).map_err(|e| format!("{}: {e}", f.display()))?;
                        }
                        let _ = std::fs::remove_file(dir.join("project.txt"));
                        let _ = std::fs::remove_dir(&dir);
                        a.dirty.panels = true;
                        Ok(())
                    },
                )
                .danger();
                return self.show(d);
            }
            _ => return,
        }
        self.settings.save(&self.folders);
    }
    pub fn record(&mut self, on: bool) {
        self.dirty.panels = true;
        let Some((uid, path)) = self.d().map(|d| (d.uid, d.path.clone())) else {
            return;
        };
        if let Some(l) = self.lapse.of.get_mut(&uid) {
            l.on = on;
            return;
        }
        if !on {
            return;
        }
        let root = self.folders.dir("time-lapse");
        match place(&root, path.as_deref()) {
            Ok((dir, frames, bytes)) => {
                self.lapse.of.insert(
                    uid,
                    Lapse {
                        dir,
                        on,
                        frames,
                        bytes,
                        project: None,
                        last: None,
                        at: Instant::now(),
                        small: Some(Small::default()),
                    },
                );
            }
            Err(e) => self.fail(&format!("The time-lapse cannot be recorded: {e}")),
        }
    }

    /// Called often; takes a picture when one is due.
    pub fn lapse_tick(&mut self) {
        let Some((uid, doc, path, live)) = self.d().map(|d| {
            (
                d.uid,
                d.ed.committed().clone(),
                d.path.clone(),
                d.ed.is_live() || d.ed.steps().len() < 2,
            )
        }) else {
            return;
        };
        let (every, edge) = (self.settings.lapse_every, self.settings.lapse_edge);
        if live || self.film.playing() || self.running.contains("lapse") {
            return;
        }
        if self.settings.lapse_auto && !self.lapse.of.contains_key(&uid) {
            self.record(true);
        }
        let frame = self.d().map_or(0, |d| d.frame);
        let Some(l) = self.lapse.of.get_mut(&uid) else { return };
        if !l.on
            || l.last.as_ref().is_some_and(|o| Arc::ptr_eq(o, &doc))
            || l.last.is_some() && l.at.elapsed().as_secs() < every
        {
            return;
        }
        let Some(mut small) = l.small.take() else { return };
        l.last = Some(doc.clone());
        l.at = Instant::now();
        if path.is_some() && l.project != path {
            if let Some(f) = &path {
                let _ = std::fs::write(l.dir.join("project.txt"), f.to_string_lossy().as_bytes());
            }
            l.project = path;
        }
        let file = l.dir.join(format!("{:06}.png", l.frames + 1));
        self.quiet(
            "lapse",
            move || {
                let seen = if doc.anim.is_some() {
                    Arc::new(yarumi_document::anim::at(&doc, frame, false))
                } else {
                    doc
                };
                if !small.update(&seen, edge) {
                    return (small, Ok(None));
                }
                let r = yarumi_document::Raster {
                    width: small.width,
                    height: small.height,
                    data: small.px.clone(),
                };
                let done = crate::film::srgb(&r, &seen.color)
                    .and_then(|px| motion::write_png(r.width, r.height, &px))
                    .and_then(|d| std::fs::write(&file, &d).map(|_| d.len()).map_err(|e| e.to_string()));
                (small, done.map(Some))
            },
            move |a, (small, done)| {
                let Some(l) = a.lapse.of.get_mut(&uid) else { return };
                l.small = Some(small);
                match done {
                    Ok(Some(n)) => {
                        l.frames += 1;
                        l.bytes += n as u64;
                        a.dirty.panels = true;
                    }
                    Ok(None) => {}
                    Err(e) => {
                        l.on = false;
                        a.fail(&format!("The time-lapse stopped: {e}"));
                    }
                }
            },
        );
    }

    pub fn export_lapse(&mut self) {
        let Some(dir) = self.lapse_of().map(|l| l.dir.clone()) else {
            return;
        };
        let name = self.d().map_or("picture".into(), |d| d.name.clone());
        const KINDS: [(&str, &str); 4] = [
            ("GIF", "gif"),
            ("Animated WebP", "webp"),
            ("MP4 video", "mp4"),
            ("WebM video", "webm"),
        ];
        let ffmpeg = motion::has_ffmpeg();
        let n = if ffmpeg { 4 } else { 2 };
        let count = frames(&dir).len();
        let v = vec![
            p::choice(
                "kind",
                "Format",
                KINDS[..n].iter().map(|k| k.0),
                if ffmpeg { 2 } else { 0 },
            ),
            p::slider("fps", "Pictures per second", 24.0, 1.0, 60.0, 24.0, 0),
            p::slider("skip", "Use every … picture", 1.0, 1.0, 50.0, 1.0, 0),
            p::slider("hold", "Hold the last one, seconds", 2.0, 0.0, 10.0, 2.0, 0),
            p::slider("size", "Size, percent", 100.0, 10.0, 100.0, 100.0, 0),
            p::note(&format!(
                "{count} pictures were recorded.{}",
                if ffmpeg {
                    ""
                } else {
                    " Videos need FFmpeg, which was not found on this computer."
                }
            )),
        ];
        self.ask("Export the time-lapse", "Export…", v, move |a, v| {
            let k = v.index("kind").min(n - 1);
            let o = Out {
                kind: k,
                fps: v.num("fps") as f64,
                skip: v.num("skip").max(1.0) as usize,
                hold: v.num("hold"),
                scale: v.num("size") / 100.0,
            };
            let dir = dir.clone();
            a.pick_target(
                "Export the time-lapse",
                &format!("{name} time-lapse.{}", KINDS[k].1),
                KINDS[k].1,
                move |a, f| {
                    let to = f.clone();
                    a.job(
                        "Exporting the time-lapse",
                        move |w| write(&dir, &o, &to, w),
                        move |a, ()| a.say(&format!("Written to {}", f.display())),
                    );
                },
            );
            Ok(())
        });
    }
}

struct Out {
    kind: usize,
    fps: f64,
    skip: usize,
    hold: f32,
    scale: f32,
}

fn write(dir: &Path, o: &Out, to: &Path, w: &Progress) -> Result<(), String> {
    let all = frames(dir);
    let last = all.last().ok_or("Nothing was recorded")?.clone();
    let mut list: Vec<PathBuf> = all.into_iter().step_by(o.skip).collect();
    if list.last() != Some(&last) {
        list.push(last.clone());
    }
    for _ in 0..(o.hold as f64 * o.fps) as usize {
        list.push(last.clone());
    }
    let open = |f: &Path| yarumi_formats::load(f).map_err(|e| format!("{}: {e}", f.display()));
    // Everything is shown at the size the picture has in the end.
    let end = crate::film::scaled(open(&last)?.raster, o.scale, false);
    let (width, height) = (end.width, end.height);
    let n = list.len();
    let mut held: Option<(PathBuf, Vec<u8>)> = None;
    let mut frame = |i: u32| -> Result<Vec<u8>, String> {
        if w.stopped() {
            return Err("Stopped".into());
        }
        w.set(i as f32 / n as f32);
        let f = &list[i as usize];
        if let Some((k, px)) = &held
            && k == f
        {
            return Ok(px.clone());
        }
        let r = open(f)?.raster;
        let k = (width as f32 / r.width as f32).min(height as f32 / r.height as f32);
        let r = crate::film::scaled(r, k, false);
        let mut px = vec![255u8; width as usize * height as usize * 4];
        let (x0, y0) = (
            width.saturating_sub(r.width) as usize / 2,
            height.saturating_sub(r.height) as usize / 2,
        );
        for (i, p) in r.data.iter().enumerate() {
            let (x, y) = (x0 + i % r.width as usize, y0 + i / r.width as usize);
            if x < width as usize && y < height as usize {
                let q = (y * width as usize + x) * 4;
                // On white paper, so that all formats look alike.
                (0..3).for_each(|c| px[q + c] = ((p[c] * p[3] + 1.0 - p[3]).clamp(0.0, 1.0) * 255.0 + 0.5) as u8);
            }
        }
        held = Some((f.clone(), px.clone()));
        Ok(px)
    };
    let mut m = Movie {
        width,
        height,
        fps: o.fps,
        count: n as u32,
        frame: &mut frame,
    };
    match o.kind {
        0 => {
            let mut out = Vec::new();
            motion::write_gif(&mut m, true, &mut out)?;
            std::fs::write(to, out).map_err(|e| e.to_string())
        }
        1 => std::fs::write(to, motion::write_webp(&mut m, true)?).map_err(|e| e.to_string()),
        _ => motion::video(&mut m, to, [255; 3]),
    }
}

#[test]
fn small_copies_follow_the_document_and_leave_as_a_film() {
    use yarumi_document::{Depth, Editor, Layer, LayerKind, Rect, TileMap};
    let mut d = Document::new(700, 300, Depth::U8);
    d.push(Layer::new("w", LayerKind::Fill([1.0; 4])));
    let id = d.push(Layer::new("a", LayerKind::Raster(TileMap::default())));
    let mut ed = Editor::new(d, "x");
    let mut s = Small::default();
    assert!(s.update(ed.doc(), 200));
    assert_eq!((s.width, s.height, s.by), (175, 75, 4));
    assert!(!s.update(ed.doc(), 200), "nothing changed");
    let dir = std::env::temp_dir().join(format!("yarumi-lapse-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    for i in 0..4 {
        ed.edit_live(|d| {
            let red = |_, _| [1.0, 0.0, 0.0, 1.0];
            let t = TileMap::generate(Depth::U8, Rect::new(0, 0, 200 * (i + 1), 300), red);
            d.layer_mut(id).unwrap().kind = LayerKind::Raster(t);
        });
        ed.commit("x");
        assert!(s.update(ed.doc(), 200));
        let mut whole = Small::default();
        whole.update(ed.doc(), 200);
        assert!(s.px == whole.px, "tile by tile equals all at once");
        let r = yarumi_document::Raster {
            width: s.width,
            height: s.height,
            data: s.px.clone(),
        };
        let png = crate::pixels::png(&r, &yarumi_document::ColorSpace::Srgb).unwrap();
        std::fs::write(dir.join(format!("{i:06}.png")), png).unwrap();
    }
    let o = Out {
        kind: 0,
        fps: 10.0,
        skip: 3,
        hold: 0.5,
        scale: 1.0,
    };
    let to = dir.join("out.gif");
    write(&dir, &o, &to, &Progress::default()).unwrap();
    let g = image::codecs::gif::GifDecoder::new(std::io::BufReader::new(std::fs::File::open(&to).unwrap())).unwrap();
    let f = image::AnimationDecoder::into_frames(g).collect_frames().unwrap();
    // The first, the last, and five more of it.
    assert_eq!(f.len(), 7);
    assert_eq!((f[0].buffer().width(), f[0].buffer().height()), (175, 75));
    assert!(f[0].buffer().get_pixel(100, 30)[1] > 200 && f[6].buffer().get_pixel(100, 30)[1] < 60);
    std::fs::write(dir.join("project.txt"), "C:/a/b.yphoto").unwrap();
    let (again, n, _) = place(dir.parent().unwrap(), Some(Path::new("C:/a/b.yphoto"))).unwrap();
    assert_eq!((again, n), (dir.clone(), 4));
    std::fs::remove_dir_all(dir).unwrap();
}

/// `cargo test --release -p yarumi-photo speed_of -- --ignored --nocapture`
#[test]
#[ignore = "a measurement"]
fn speed_of_recording_and_playing() {
    use yarumi_document::{Depth, Layer, LayerKind, Rect, TileMap, anim};
    let noise = |x: i32, y: i32| [(x % 251) as f32 / 251.0, (y % 241) as f32 / 241.0, 0.4, 1.0];
    let mut d = Document::new(8000, 6000, Depth::U16);
    let area = d.canvas();
    d.push(Layer::new(
        "paper",
        LayerKind::Raster(TileMap::generate(Depth::U16, area, noise)),
    ));
    let id = d.push(Layer::new("ink", LayerKind::Raster(TileMap::default())));
    let mut s = Small::default();
    let t = Instant::now();
    s.update(&Arc::new(d.clone()), 1080);
    println!("first picture of 8000 x 6000: {:?}", t.elapsed());
    let stroke = Rect::new(1000, 1000, 2500, 1100);
    d.layer_mut(id).unwrap().kind = LayerKind::Raster(TileMap::generate(Depth::U16, stroke, noise));
    let t = Instant::now();
    s.update(&Arc::new(d), 1080);
    println!("after a stroke of 1500 x 100: {:?}", t.elapsed());

    let mut d = Document::new(1920, 1080, Depth::U8);
    let area = d.canvas();
    d.push(Layer::new(
        "back",
        LayerKind::Raster(TileMap::generate(Depth::U8, area, noise)),
    ));
    anim::add_track(&mut d, "a", 0);
    let mut worst = std::time::Duration::ZERO;
    for f in 0..48 {
        let id = anim::add_cel(&mut d, 0, f, false).unwrap_or_default();
        if let Some(l) = d.layer_mut(id) {
            l.kind = LayerKind::Raster(TileMap::generate(Depth::U8, Rect::new(300, 200, 1100, 900), noise));
        }
    }
    let t = Instant::now();
    for f in 0..48 {
        let t = Instant::now();
        let r = yarumi_document::composite::flatten(&anim::at(&d, f, false));
        assert_eq!(r.width, 1920);
        worst = worst.max(t.elapsed());
    }
    println!(
        "48 frames of 1920 x 1080 on the processor: {:?} each, worst {worst:?}",
        t.elapsed() / 48
    );
}
