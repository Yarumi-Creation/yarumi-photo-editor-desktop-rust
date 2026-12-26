//! Yarumi Photo: start-up and wiring of the window to the application state.
#![cfg_attr(all(windows, not(debug_assertions)), windows_subsystem = "windows")]

mod art;
mod assets;
mod board;
mod brushes;
mod code;
mod colour;
mod comic;
mod commands;
mod convert;
mod deliver;
mod develop;
mod dialogs;
mod exchange;
mod extensions;
mod files;
mod fills;
mod film;
mod guides;
mod jobs;
mod lapse;
mod letters;
mod library;
mod looks;
mod merge;
mod nodes;
mod paint;
mod panels;
mod params;
mod pixels;
mod prefs;
mod print;
mod settings;
mod shaping;
mod sharp;
mod sheets;
mod state;
mod stylus;
mod theme;
mod tools;
mod update;

use slint::ComponentHandle;
use slint::winit_030::{EventResult, WinitWindowAccessor, winit::event::WindowEvent};
use state::{App, with};
use std::path::PathBuf;
use std::time::Duration;
use yarumi_gpu::Gpu;
use yarumi_ui::MainWindow;

const HELP: &str = "Yarumi Photo

Usage: yarumi-photo [--develop] [FILE]...

  FILE         pictures, camera RAW files or .yphoto projects to open
  --develop    open pictures as photos to develop
  --software   do not use the graphics card
  --version    show the version
  --help       show this text

YARUMI_PHOTO_DATA=<folder> keeps settings, catalog and logs in another place.
";

fn start_log(f: &settings::Folders, detailed: bool) {
    use tracing_subscriber::prelude::*;
    use tracing_subscriber::{EnvFilter, fmt};
    let filter = || {
        EnvFilter::try_from_env("YARUMI_LOG").unwrap_or_else(|_| {
            EnvFilter::new(if detailed {
                "warn,yarumi=debug,yarumi_photo=debug"
            } else {
                "error,yarumi=info,yarumi_photo=info"
            })
        })
    };
    let path = f.dir("logs").join("yarumi-photo.log");
    // One older log is kept, so a crash can still be looked at after a restart.
    let _ = std::fs::rename(&path, path.with_extension("old.log"));
    let file = std::fs::File::create(&path)
        .ok()
        .map(|f| fmt::layer().with_ansi(false).with_writer(std::sync::Mutex::new(f)));
    tracing_subscriber::registry()
        .with(filter())
        .with(file)
        .with(fmt::layer().with_writer(std::io::stderr))
        .init();
    let usual = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |p| {
        tracing::error!("{p}\n{}", std::backtrace::Backtrace::force_capture());
        usual(p);
    }));
}

/// The colour wheel picture for tints: hue around, saturation outwards.
fn wheel() -> slint::Image {
    const N: i32 = 168;
    let px: Vec<u8> = (0..N * N)
        .flat_map(|i| {
            let (x, y) = (
                (i % N) as f32 + 0.5 - N as f32 / 2.0,
                N as f32 / 2.0 - (i / N) as f32 - 0.5,
            );
            let r = x.hypot(y) / (N as f32 / 2.0);
            let c = params::from_hsv([y.atan2(x).to_degrees().rem_euclid(360.0), r.min(1.0) * 0.75, 0.8]);
            // One pixel of softness at the rim.
            let a = ((1.0 - r) * N as f32 / 2.0).clamp(0.0, 1.0);
            [c[0], c[1], c[2], a].map(|v| (v * 255.0) as u8)
        })
        .collect();
    state::image(&px, N as u32, N as u32)
}

fn connect(ui: &MainWindow) {
    commands::connect(ui);
    let g = ui.global::<yarumi_ui::App>();
    g.on_canvas_size(|w, h| {
        with(|a| {
            a.size = (w as f64, h as f64);
            a.scale = a.ui.upgrade().map_or(1.0, |ui| ui.window().scale_factor() as f64);
            a.dirty.canvas = true;
            a.dirty.overlay = true;
        })
    });
    g.on_pointer(|kind, button, x, y, s, c, t| with(|a| a.pointer(&kind, &button, x, y, s, c, t)));
    g.on_wheel(|x, y, dx, dy, s, c, t| with(|a| a.wheel(x, y, dx, dy, s, c, t)));
    g.on_select_tab(|i| {
        with(|a| {
            if (i as usize) < a.docs.len() {
                a.tool_cancel();
                a.cur = i as usize;
                let photo = a.d().is_some_and(|d| App::photo_only(d.doc()));
                if photo && a.workspace() != "paint" {
                    a.set_workspace("develop");
                } else {
                    a.open_studio();
                    a.dirty.canvas = true;
                    a.dirty.panels = true;
                    a.dirty.overlay = true;
                }
            }
        })
    });
    g.on_film(|what, track, cel, n| with(|a| a.film_action(&what, track, cel, n)));
    g.on_brush(|key, what| with(|a| a.brush_action(&key, &what)));
    g.on_close_tab(|i| with(|a| a.close(i as usize)));
    g.on_select_tool(|t| with(|a| a.set_tool(&t)));
    g.on_layer(|what, id, extra| with(|a| a.layer_action(&what, id, extra)));
    g.on_object(|what, id, extra| with(|a| a.object_action(&what, id, extra)));
    g.on_source_edit(|t| with(|a| a.code_edit(&t)));
    g.on_source_caret(|from, to, inside| with(|a| a.code_caret(from.max(0) as usize, to.max(0) as usize, inside)));
    g.on_source_view(|line, lines, col, cols| {
        with(|a| {
            let n = |v: i32| v.max(0) as usize;
            a.code.view = [n(line), n(lines), n(col), n(cols)];
            a.code_rows();
        })
    });
    g.on_object_name(|id, t| with(|a| a.rename_object(id, &t)));
    g.on_layer_name(|id, t| {
        with(|a| {
            if !t.trim().is_empty() {
                a.exec(yarumi_document::Command::Rename(id as _, t.trim().into()));
            }
        })
    });
    g.on_history_go(|i| {
        with(|a| {
            if let Some(d) = a.dm() {
                d.ed.go_to(i.max(0) as usize);
            }
            a.dirty.panels = true;
        })
    });
    g.on_side(|list, id, what| with(|a| a.side_action(&list, &id, &what)));
    g.on_navigate(|fx, fy| {
        with(|a| {
            if let Some(d) = a.dm() {
                let (w, h) = d.shown_size();
                d.view.center = (fx.clamp(0.0, 1.0) as f64 * w, fy.clamp(0.0, 1.0) as f64 * h);
            }
            a.dirty.canvas = true;
            a.dirty.overlay = true;
        })
    });
    g.on_pick_color(|h, s, v| {
        with(|a| {
            a.hsv = [h, s, v];
            a.fg = params::from_hsv([h, s, v]);
            a.dirty.panels = true;
        })
    });
    g.on_pick_hex(|t| {
        with(|a| match params::from_hex(&t) {
            Some(c) => a.set_fg(c),
            None => a.say("Write a colour like 8b5cf6"),
        })
    });
    g.on_pick_swatch(|i| {
        with(|a| {
            if let Some(c) = a.settings.swatches.get(i as usize).copied() {
                a.set_fg(c);
            }
        })
    });
    g.on_curve(|scope, _, kind, x, y| with(|a| a.curve(&scope, &kind, x, y)));
    g.on_dialog_done(|how| with(|a| a.dialog_done(&how)));
    g.on_cancel_job(|| with(|a| a.cancel_job()));
    g.on_open_recent(|i| with(|a| a.open_recent(i as usize)));
    g.on_recover(|i, open| with(|a| a.recover(i as usize, open)));
    g.on_library_width(|w| with(|a| a.library_width(w)));
    g.on_photo(|id, what| with(|a| a.photo_action(id, &what)));
    g.on_place(|id| with(|a| a.lib_place(&id, "click")));
    g.on_settings_search(|t| {
        with(|a| {
            a.page_search = t.trim().into();
            a.dirty.panels = true;
        })
    });
    ui.window().on_winit_window_event(|_, e| {
        match e {
            WindowEvent::Touch(t) => with(|a| a.pressure = t.force.map_or(1.0, |f| f.normalized() as f32)),
            WindowEvent::CursorMoved { .. } => with(|a| a.pressure = 1.0),
            WindowEvent::DroppedFile(f) => with(|a| {
                if a.dropped.is_empty() {
                    slint::Timer::single_shot(Duration::from_millis(50), || with(|a| a.drop_files()));
                }
                a.dropped.push(f.clone());
            }),
            _ => {}
        }
        EventResult::Propagate
    });
    ui.window().on_close_requested(|| {
        // Asked outside this callback: questions about unsaved work need the window.
        slint::Timer::single_shot(Duration::ZERO, || with(|a| a.quit()));
        slint::CloseRequestResponse::KeepWindowShown
    });
}

fn run() -> Result<(), String> {
    let (mut open, mut photo, mut software) = (Vec::new(), false, false);
    for x in std::env::args_os().skip(1) {
        match x.to_str() {
            Some("--version" | "-V") => {
                println!("yarumi-photo {}", env!("CARGO_PKG_VERSION"));
                return Ok(());
            }
            Some("--help" | "-h") => {
                print!("{HELP}");
                return Ok(());
            }
            Some("--develop") => photo = true,
            Some("--software") => software = true,
            _ => open.push(PathBuf::from(x)),
        }
    }
    let folders = settings::Folders::find();
    std::fs::create_dir_all(&folders.data).map_err(|e| format!("{}: {e}", folders.data.display()))?;
    let settings = settings::Settings::load(&folders);
    start_log(&folders, settings.debug_log);
    tracing::info!("Yarumi Photo {}", env!("CARGO_PKG_VERSION"));

    let gpu = if software || !settings.use_gpu {
        None
    } else {
        let name = (!settings.gpu.is_empty()).then_some(settings.gpu.as_str());
        Gpu::open(name, false)
            .inspect_err(|e| tracing::warn!("no graphics card can be used: {e}"))
            .ok()
    };
    let mut error = None;
    // The window draws with the canvas' own device, so pictures never travel through main memory.
    let gpu = gpu.filter(|g| {
        let c = slint::wgpu_30::WGPUConfiguration::Manual {
            instance: g.instance.clone(),
            adapter: g.adapter.clone(),
            device: g.device.clone(),
            queue: g.queue.clone(),
        };
        match slint::BackendSelector::new().require_wgpu_30(c).select() {
            Ok(()) => true,
            Err(e) => {
                error = Some(format!("The graphics card cannot be shared with the window: {e}"));
                false
            }
        }
    });
    let ui = MainWindow::new().map_err(|e| e.to_string())?;
    let g = ui.global::<yarumi_ui::App>();
    panels::install(&g);

    g.set_version(env!("CARGO_PKG_VERSION").into());
    g.set_wheel_image(wheel());

    let mut a = App::new(&ui, folders, settings, gpu);
    g.set_backend(a.backend().into());
    tracing::info!("drawing with {}", a.backend());
    a.apply_settings();
    a.dev.presets = develop::load_presets(&a.folders.dir("presets"));
    a.load_brushes();
    a.find_extensions();
    let catalog = a.folders_catalog();
    if let Err(e) = a.lib.open(&catalog) {
        a.fail(&format!("The photo library could not be opened: {e}"));
    }
    a.start_recovery();
    if let Some(e) = error {
        tracing::warn!("{e}");
    }
    if let Ok(e) = std::env::var("YARUMI_UPDATE_FAILED") {
        a.fail(&format!("The update was not installed: {e}"));
    }
    state::install(a);
    connect(&ui);

    let every = |ms: u64, f: fn(&mut App)| {
        let t = slint::Timer::default();
        t.start(slint::TimerMode::Repeated, Duration::from_millis(ms), move || with(f));
        t
    };
    let _tick = every(120, App::tick);
    let _spray = every(33, App::hold_stroke);
    let _minute = every(60_000, |a| {
        a.minutes += 1;
        if a.settings.autosave > 0 && a.minutes % a.settings.autosave == 0 {
            a.autosave();
        }
    });
    with(|a| {
        a.dirty.panels = true;
        yarumi_pen::reject_palms(a.settings.pen.palms);
        let t = slint::Timer::default();
        t.start(slint::TimerMode::Repeated, Duration::from_millis(100), || {
            with(|a| {
                if a.attach_pen() {
                    a.timers.clear();
                }
            })
        });
        a.timers.push(t);
        if !open.is_empty() {
            a.open_paths(open, photo);
        }
    });
    ui.show().map_err(|e| e.to_string())?;
    slint::run_event_loop().map_err(|e| e.to_string())
}

fn main() -> std::process::ExitCode {
    match run() {
        Ok(()) => std::process::ExitCode::SUCCESS,
        Err(e) => {
            tracing::error!("{e}");
            eprintln!("yarumi-photo: {e}");
            rfd::MessageDialog::new()
                .set_title("Yarumi Photo cannot start")
                .set_description(&e)
                .set_level(rfd::MessageLevel::Error)
                .show();
            std::process::ExitCode::FAILURE
        }
    }
}
