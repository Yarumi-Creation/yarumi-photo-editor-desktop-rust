//! Converting many files: format, size, colour, develop settings and names, several at a time.

use crate::params::{self as p, Param, Values};
use crate::state::{App, with};
use crate::{develop, files, panels};
use rayon::prelude::*;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering::Relaxed};
use yarumi_develop::{Output, Settings};
use yarumi_formats::ExportOptions;
use yarumi_library::ingest;
use yarumi_ui::SideRow;

#[derive(Clone, PartialEq)]
enum Status {
    Waiting,
    Running,
    Done(PathBuf, u64),
    Failed(String),
}
struct Item {
    path: PathBuf,
    settings: Option<Settings>,
    status: Status,
}

pub struct State {
    items: Vec<Item>,
    options: ExportOptions,
    preset: usize,
    look: usize,
    names: String,
    at_once: usize,
    /// Raised when the list is replaced, so late results are not put on the wrong row.
    round: u64,
    running: bool,
}
impl Default for State {
    fn default() -> Self {
        let cores = std::thread::available_parallelism().map_or(4, |n| n.get());
        Self {
            items: Vec::new(),
            options: ExportOptions::default(),
            preset: 0,
            look: 0,
            names: "{name}".into(),
            at_once: (cores / 3).clamp(1, 4),
            round: 0,
            running: false,
        }
    }
}

/// Everything one file needs.
#[derive(Clone)]
struct Plan {
    options: ExportOptions,
    look: Option<(Settings, Vec<String>)>,
    names: String,
    to: PathBuf,
    space: Output,
}

fn convert(f: &Path, own: Option<&Settings>, plan: &Plan, counter: usize) -> Result<(PathBuf, u64), String> {
    let o = &plan.options;
    let e = |e: yarumi_formats::FormatError| e.to_string();
    let develop = own.is_some() || plan.look.is_some() || yarumi_develop::is_raw(f);
    let kind = f.extension().map(|x| x.to_string_lossy().to_lowercase());
    let kind = kind.unwrap_or_default();
    let mut info = Default::default();
    let (r, space, exif, dpi) = if kind == "svg" || kind == "svgz" {
        // Straight to pixels: this also draws filters and patterns, which cannot be edited here.
        let data = std::fs::read(f).map_err(|e| e.to_string())?;
        let (r, _) = yarumi_vector::svg::rasterize(&data, None)?;
        let (r, c) = yarumi_formats::prepare(r, &yarumi_document::ColorSpace::Srgb, o).map_err(e)?;
        (r, c, None, 96.0)
    } else if kind == yarumi_project::EXTENSION {
        let cache = Default::default();
        let files::Opened::Doc { mut doc, .. } = files::read(f, false, &cache, plan.space)? else {
            return Err("Not a document".into());
        };
        let notes = develop::finish(&mut doc, &cache);
        if !notes.is_empty() {
            return Err(notes.join(" "));
        }
        let (r, c) = yarumi_formats::render(&doc, o).map_err(e)?;
        (r, c, doc.exif.as_ref().map(|e| e.to_vec()), doc.dpi)
    } else if develop {
        let x = yarumi_develop::Photo::open(f).map_err(|e| e.to_string())?;
        let mut s = own.cloned().unwrap_or_default();
        if let Some((look, groups)) = &plan.look {
            let g: Vec<&str> = groups.iter().map(String::as_str).collect();
            s.paste(look, &g);
        }
        let r = yarumi_develop::render(&x, &s, plan.space, &Default::default()).ok_or("Stopped")?;
        info = x.info.clone();
        let (r, c) = yarumi_formats::prepare(r, &plan.space.space(), o).map_err(e)?;
        (r, c, x.exif.clone(), 72.0)
    } else {
        let l = yarumi_formats::load(f).map_err(e)?;
        info = yarumi_develop::photo::read_info(f).unwrap_or_default();
        let (r, c) = yarumi_formats::prepare(l.raster, &l.color, o).map_err(e)?;
        (r, c, l.exif, l.dpi)
    };
    let data = yarumi_formats::encode(&r, &space, exif.as_deref(), dpi, o).map_err(e)?;
    let name = ingest::template(&plan.names, f, &info, 0, counter)?;
    let ext = o.info().map_err(e)?.ext[0];
    let want = plan.to.join(format!("{name}.{ext}"));
    if let Some(d) = want.parent() {
        std::fs::create_dir_all(d).map_err(|e| format!("{}: {e}", d.display()))?;
    }
    // Two files with one name can arrive here together; the loser takes the next free name.
    for _ in 0..50 {
        let to = ingest::free_name(want.clone());
        match yarumi_formats::write_file(&to, &data, false) {
            Ok(()) => return Ok((to, data.len() as u64)),
            Err(_) if to.exists() => {}
            Err(x) => return Err(e(x)),
        }
    }
    Err(format!("No free name for {}", want.display()))
}

impl App {
    pub fn convert_list(&mut self, v: Vec<(PathBuf, Option<Settings>)>) {
        let mut n = 0;
        for (path, settings) in v {
            // The same picture may be there twice with different settings (virtual copies).
            if !self.conv.items.iter().any(|i| i.path == path && i.settings == settings) {
                self.conv.items.push(Item {
                    path,
                    settings,
                    status: Status::Waiting,
                });
                n += 1;
            }
        }
        self.set_workspace("convert");
        self.say(&format!("{n} files added"));
    }

    pub fn convert_command(&mut self, id: &str) {
        self.dirty.panels = true;
        match id {
            "convert-add" => {
                let e = files::picture_extensions();
                let mut e: Vec<&str> = e.iter().map(String::as_str).collect();
                e.extend([yarumi_project::EXTENSION, "svg", "svgz"]);
                self.pick_files(
                    "Add files to convert",
                    &[("Pictures and projects", &e)],
                    true,
                    |a, f| a.convert_list(f.into_iter().map(|f| (f, None)).collect()),
                );
            }
            "convert-folder" => self.pick_folder("Add a folder to convert", |a, d| {
                a.job(
                    "Looking for pictures",
                    move |_| Ok(yarumi_library::find_photos(&d, true)),
                    |a, f| a.convert_list(f.into_iter().map(|f| (f, None)).collect()),
                );
            }),
            "convert-clear" if self.conv.running => self.say("Stop the conversion first"),
            "convert-clear" => {
                self.conv.items.clear();
                self.conv.round += 1;
            }
            _ => {
                for i in self
                    .conv
                    .items
                    .iter_mut()
                    .filter(|i| matches!(i.status, Status::Failed(_)))
                {
                    i.status = Status::Waiting;
                }
                self.convert_start();
            }
        }
    }
    pub fn convert_remove(&mut self, n: usize) {
        if self.conv.running {
            return self.say("Stop the conversion first");
        }
        if n < self.conv.items.len() {
            self.conv.items.remove(n);
            self.conv.round += 1;
        }
    }

    pub fn convert_panels(&mut self) {
        let c = &self.conv;
        let rows = c
            .items
            .iter()
            .enumerate()
            .map(|(i, x)| SideRow {
                id: i.to_string().into(),
                label: match &x.status {
                    Status::Failed(e) => format!("{}: {e}", x.path.file_name().unwrap_or_default().to_string_lossy()),
                    Status::Done(to, _) => format!(
                        "{}  →  {}",
                        x.path.display(),
                        to.file_name().unwrap_or_default().to_string_lossy()
                    ),
                    _ => x.path.display().to_string(),
                }
                .into(),
                count: match &x.status {
                    Status::Waiting => "waiting".into(),
                    Status::Running => "working…".into(),
                    Status::Done(_, n) => format!("done, {}", files::bytes(*n)).into(),
                    Status::Failed(_) => "failed".into(),
                },
                selected: x.status == Status::Running,
                ..Default::default()
            })
            .collect();
        let mut v = vec![p::title("Output")];
        v.push(Param {
            value: c.preset as f32,
            ..files::preset_choice(self)
        });
        v.extend(files::export_params(&c.options, None));
        let looks = ["None".to_string()]
            .into_iter()
            .chain(self.dev.presets.iter().map(|x| x.name.clone()));
        v.push(p::choice("look", "Develop preset", looks, c.look));
        v.push(p::title("Files"));
        v.push(p::hinted("names", "Names", &c.names, "{name}"));
        v.push(p::note("{name} {date} {year} {month} {day} {camera} {iso} {counter:4}. A slash makes a folder. Files that exist are kept; the new one gets a number."));
        v.push(p::hinted(
            "to",
            "Folder",
            &self.settings.convert_to,
            "Choose where results go",
        ));
        v.push(p::button("folder", "Choose folder…"));
        v.push(p::slider(
            "at-once",
            "At the same time",
            c.at_once as f32,
            1.0,
            8.0,
            2.0,
            0,
        ));
        let left = c.items.iter().filter(|i| i.status == Status::Waiting).count();
        v.push(if c.running {
            p::button("stop", "Stop")
        } else {
            let b = p::primary("start", &format!("Convert {left} files"));
            if left == 0 { p::disabled(b) } else { b }
        });
        self.global(|g| {
            panels::sync(&g.get_queue(), rows);
            panels::sync(&g.get_convert_params(), v);
        });
    }

    pub fn convert_param(&mut self, id: &str, v: f32, t: &str) {
        self.dirty.panels = true;
        let i = v.max(0.0) as usize;
        match id {
            "preset" => {
                self.conv.preset = i;
                if let Some(o) = files::preset_at(self, i) {
                    self.conv.options = o;
                }
            }
            "look" => self.conv.look = i,
            "names" => match ingest::template(t, Path::new("a.jpg"), &Default::default(), 0, 1) {
                Ok(_) => self.conv.names = t.into(),
                Err(e) => self.say(&e),
            },
            "to" => self.settings.convert_to = t.trim().into(),
            "folder" => self.pick_folder("Put results in", |a, d| {
                a.settings.convert_to = d.to_string_lossy().into_owned();
                a.settings.save(&a.folders);
                a.dirty.panels = true;
            }),
            "at-once" => self.conv.at_once = (v.round() as usize).clamp(1, 8),
            "start" => self.convert_start(),
            "stop" => {
                for j in self.jobs.iter().filter(|j| j.name == "Converting") {
                    j.progress.stop.store(true, Relaxed);
                }
            }
            "matte" if t == "pick" => {
                let c = self.conv.options.matte;
                self.pick_color("Behind transparency", c, |a, c, _| {
                    a.conv.options.matte = c;
                    a.dirty.panels = true;
                });
            }
            _ => {
                let mut all = files::export_params(&self.conv.options, None);
                if let Some(x) = all.iter_mut().find(|x| x.id == id) {
                    (x.value, x.text) = (v, t.into());
                }
                self.conv.options = files::read_export(&Values(&all), &self.conv.options);
                self.conv.preset = 0;
            }
        }
    }

    fn convert_start(&mut self) {
        if self.conv.running {
            return;
        }
        let to = PathBuf::from(self.settings.convert_to.trim());
        if !to.is_absolute() {
            return self.fail("Choose the folder for the results first");
        }
        let list: Vec<(usize, PathBuf, Option<Settings>)> = self
            .conv
            .items
            .iter()
            .enumerate()
            .filter(|(_, x)| x.status == Status::Waiting)
            .map(|(i, x)| (i, x.path.clone(), x.settings.clone()))
            .collect();
        if list.is_empty() {
            return self.say("Nothing is waiting to be converted");
        }
        let plan = Plan {
            options: self.conv.options.clone(),
            look: self
                .conv
                .look
                .checked_sub(1)
                .and_then(|i| self.dev.presets.get(i))
                .map(|x| (x.settings.clone(), x.groups.clone())),
            names: self.conv.names.clone(),
            to,
            space: self.settings.photo_space,
        };
        let pool = match rayon::ThreadPoolBuilder::new().num_threads(self.conv.at_once).build() {
            Ok(p) => p,
            Err(e) => return self.fail(&e.to_string()),
        };
        let round = self.conv.round;
        self.conv.running = true;
        self.settings.save(&self.folders);
        let set = move |i: usize, s: Status| {
            let _ = slint::invoke_from_event_loop(move || {
                with(|a| {
                    if a.conv.round == round
                        && let Some(x) = a.conv.items.get_mut(i)
                    {
                        x.status = s;
                        a.dirty.panels = true;
                    }
                })
            });
        };
        self.job(
            "Converting",
            move |w| {
                let (total, seen, bad) = (list.len(), AtomicUsize::new(0), AtomicUsize::new(0));
                pool.install(|| {
                    list.into_par_iter().with_max_len(1).for_each(|(i, f, s)| {
                        if w.stopped() {
                            return;
                        }
                        set(i, Status::Running);
                        let r = crate::jobs::guarded(|| convert(&f, s.as_ref(), &plan, i + 1)).and_then(|r| r);
                        set(
                            i,
                            r.map_or_else(
                                |e| {
                                    bad.fetch_add(1, Relaxed);
                                    Status::Failed(e)
                                },
                                |(p, n)| Status::Done(p, n),
                            ),
                        );
                        w.set((seen.fetch_add(1, Relaxed) + 1) as f32 / total as f32);
                    })
                });
                Ok((seen.into_inner(), bad.into_inner()))
            },
            |a, (n, bad)| {
                a.conv.running = false;
                a.dirty.panels = true;
                a.say(&if bad > 0 {
                    format!("{} converted, {bad} failed; the list says why", n - bad)
                } else {
                    format!("{n} files converted")
                });
            },
        );
    }
}

#[test]
fn files_convert_without_touching_anything() {
    let d = std::env::temp_dir().join(format!("yarumi-convert-{}", std::process::id()));
    std::fs::create_dir_all(&d).unwrap();
    let data = vec![[0.6, 0.3, 0.1, 0.5]; 80 * 40];
    let r = yarumi_document::Raster {
        width: 80,
        height: 40,
        data,
    };
    let doc = yarumi_document::Document::from_raster("a", &r, yarumi_document::Depth::U16);
    let src = d.join("a.png");
    yarumi_formats::export(&doc, &Default::default(), &src, false).unwrap();
    let before = std::fs::read(&src).unwrap();
    let plan = |names: &str, format: &str| Plan {
        options: ExportOptions {
            format: format.into(),
            long_edge: Some(20),
            ..Default::default()
        },
        look: None,
        names: names.into(),
        to: d.clone(),
        space: Output::Srgb,
    };
    // The result would have the source's own name.
    let (a, _) = convert(&src, None, &plan("{name}", "PNG"), 1).unwrap();
    let (b, _) = convert(&src, None, &plan("sub/{name}-{counter:3}", "JPEG"), 7).unwrap();
    assert_ne!(a, src);
    assert_eq!(std::fs::read(&src).unwrap(), before);
    assert!(b.ends_with("sub/a-007.jpg"));
    assert_eq!(yarumi_formats::dimensions(&a), Some((20, 10)));
    let mut s = Settings::default();
    s.values.insert("exposure".into(), 2.0);
    let (c, _) = convert(&src, Some(&s), &plan("bright", "PNG"), 1).unwrap();
    let px = |f: &Path| yarumi_formats::load(f).unwrap().raster.data[50][0];
    assert!(px(&c) > px(&a) + 0.1);
    std::fs::remove_dir_all(d).unwrap();
}
