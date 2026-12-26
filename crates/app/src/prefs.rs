//! The settings pages.

use crate::commands::{COMMANDS, tidy};
use crate::params::{self as p, Param};
use crate::settings::Settings;
use crate::state::App;
use crate::{panels, theme};
use yarumi_develop::Output;
use yarumi_ui::SideRow;

const PAGES: [&str; 10] = [
    "Appearance",
    "Performance",
    "Colour",
    "Files",
    "Canvas",
    "Drawing tablet",
    "Shortcuts",
    "Plugins",
    "AI models",
    "About",
];
const SPACES: [(Output, &str); 3] = [
    (Output::Srgb, "sRGB"),
    (Output::DisplayP3, "Display P3"),
    (Output::AdobeRgb, "Adobe RGB"),
];

impl App {
    fn page(&self, page: &str) -> Vec<Param> {
        let s = &self.settings;
        let n = Settings::default();
        match page {
            "Appearance" => vec![
                p::choice("theme", "Theme", theme::THEMES, s.theme),
                p::choice("accent", "Accent colour", theme::ACCENTS.iter().map(|a| a.0), s.accent),
                p::slider("font", "Text size", s.font_size, 10.0, 18.0, n.font_size, 0),
                p::toggle("panels", "Show panels", s.panels),
            ],
            "Performance" => {
                let cards = yarumi_gpu::adapters();
                let names: Vec<String> = ["Best one".into()]
                    .into_iter()
                    .chain(cards.iter().map(|c| format!("{} ({:?})", c.name, c.backend)))
                    .collect();
                let at = cards.iter().position(|c| c.name == s.gpu).map_or(0, |i| i + 1);
                vec![
                    p::note(&format!("Drawing with: {}", self.backend())),
                    p::toggle("use-gpu", "Use the graphics card", s.use_gpu),
                    p::choice("gpu", "Graphics card", names, at),
                    p::note(
                        "Both apply after a restart. The canvas uses the card; developing, filters and exports run on the processor.",
                    ),
                    p::slider(
                        "vram",
                        "Graphics memory for pictures (MB)",
                        s.vram_mb as f32,
                        256.0,
                        8192.0,
                        n.vram_mb as f32,
                        0,
                    ),
                    p::slider(
                        "steps",
                        "Undo steps",
                        s.history_steps as f32,
                        10.0,
                        1000.0,
                        n.history_steps as f32,
                        0,
                    ),
                    p::slider(
                        "undo-mb",
                        "Memory for undo (MB)",
                        s.history_mb as f32,
                        256.0,
                        32768.0,
                        n.history_mb as f32,
                        0,
                    ),
                ]
            }
            "Colour" => vec![
                p::choice(
                    "monitor",
                    "This screen shows",
                    ["sRGB", "Display P3", "What an ICC file says"],
                    s.monitor,
                ),
                p::hinted("icc", "Screen profile", &s.monitor_icc, "Path of an .icc or .icm file"),
                p::button("icc-pick", "Choose profile…"),
                p::note("The program does not read the profile set in the operating system; choose it here."),
                p::choice(
                    "space",
                    "Developed photos use",
                    SPACES.iter().map(|x| x.1),
                    SPACES.iter().position(|x| x.0 == s.photo_space).unwrap_or(1),
                ),
            ],
            "Files" => vec![
                p::slider(
                    "autosave",
                    "Recovery copy every (minutes, 0 is never)",
                    s.autosave as f32,
                    0.0,
                    30.0,
                    n.autosave as f32,
                    0,
                ),
                p::toggle(
                    "sidecars",
                    "Write ratings and keywords to XMP sidecars",
                    s.photo_sidecars,
                ),
                p::title("Photo library"),
                p::note(&format!("Catalog: {}", self.folders_catalog().display())),
                p::button("backup", "Back up the catalog…"),
                p::button("recent-clear", "Forget recent files"),
                p::button("folder", "Open the data folder"),
                p::title("Settings"),
                p::button("save-as", "Save these settings to a file…"),
                p::button("load", "Load settings from a file…"),
                p::button("reset", "Reset all settings…"),
            ],
            "Canvas" => vec![
                p::color("back", "Around the picture", s.canvas_color),
                p::toggle("checks", "Light transparency pattern", s.light_checks),
                p::slider("grid", "Grid spacing (pixels)", s.grid, 2.0, 500.0, n.grid, 0),
                p::toggle("rulers", "Rulers", s.rulers),
                p::toggle("snapping", "Snap to edges and guides", s.snapping),
                p::slider(
                    "snap-reach",
                    "Snapping distance (vector)",
                    s.snap_reach,
                    1.0,
                    30.0,
                    n.snap_reach,
                    0,
                ),
            ],
            "Drawing tablet" => self.pen_params(),
            "Shortcuts" => {
                let mut v = vec![
                    p::note("Write keys like Ctrl+Shift+S, F6 or B. Empty removes a shortcut."),
                    p::button("keys-reset", "Reset all shortcuts"),
                ];
                let mut menu = "";
                for c in COMMANDS.iter().filter(|c| !c.id.is_empty()) {
                    if c.menu != menu || v.len() == 2 {
                        menu = c.menu;
                        v.push(p::title(if menu.is_empty() { "Other" } else { menu }));
                    }
                    v.push(p::hinted(&format!("key:{}", c.id), c.label, &self.keys_of(c), "none"));
                }
                v
            }
            "Plugins" => {
                let mut v = vec![p::note(
                    "Plugins are written as WebAssembly. They see only the pixels, objects or file they are given: no other files, no network. Filters appear in the Filter menu, those for drawings under Object, and those for other file formats under File.",
                )];
                for x in &self.plugins {
                    v.push(p::title(&format!("{} {}", x.name, x.version)));
                    v.push(p::note(&format!(
                        "{}\nBy {}",
                        x.description,
                        if x.author.is_empty() {
                            "an unnamed author"
                        } else {
                            &x.author
                        }
                    )));
                }
                v.extend([
                    p::button("add-plugin", "Add a plugin…"),
                    p::button("open-plugins", "Open the plugin folder"),
                    p::button("rescan", "Look again"),
                ]);
                v
            }
            "AI models" => {
                let mut v = vec![p::note(
                    "No AI model comes with the program and none is downloaded. You can add ONNX models you have; they run on this computer's processor, and pictures never leave it. They appear in the Models menu.",
                )];
                for x in &self.models {
                    v.push(p::title(&x.name));
                    let task = if x.task == yarumi_extend::model::Task::Select {
                        "Makes a selection"
                    } else {
                        "Makes a picture"
                    };
                    let or = |t: &str| {
                        if t.is_empty() {
                            "not stated".to_string()
                        } else {
                            t.to_string()
                        }
                    };
                    v.push(p::note(&format!(
                        "{task}. Licence: {}. Source: {}",
                        or(&x.license),
                        or(&x.source)
                    )));
                }
                v.extend([
                    p::button("add-model", "Add a model…"),
                    p::button("open-models", "Open the model folder"),
                    p::button("rescan", "Look again"),
                ]);
                v
            }
            _ => vec![
                p::title(&format!("Yarumi Photo {}", env!("CARGO_PKG_VERSION"))),
                p::note(&self.report()),
                p::toggle("log", "Detailed log (after a restart)", s.debug_log),
                p::button("diagnostics", "Save a diagnostic report…"),
                p::button("updates", "Look for a newer version"),
                p::button("website", "Project page"),
                p::note("The program contacts the internet only when you press one of the last two buttons."),
                p::note(
                    "Under the MIT licence. Made with Rust and Slint (https://slint.dev). The licences of everything inside are in THIRD_PARTY_LICENSES.html.",
                ),
            ],
        }
    }

    pub fn settings_panels(&mut self) {
        let find = self.page_search.to_lowercase();
        let rows = PAGES
            .iter()
            .map(|t| SideRow {
                id: (*t).into(),
                label: (*t).into(),
                selected: find.is_empty() && *t == self.page,
                ..Default::default()
            })
            .collect();
        let v = if find.is_empty() {
            let mut v = vec![p::title(&self.page)];
            v.extend(self.page(&self.page));
            v
        } else {
            let mut v = Vec::new();
            for t in PAGES {
                let hits: Vec<Param> = self
                    .page(t)
                    .into_iter()
                    .filter(|x| {
                        !["note", "title"].contains(&x.kind.as_str())
                            && (x.label.to_lowercase().contains(&find) || t.to_lowercase().contains(&find))
                    })
                    .collect();
                if !hits.is_empty() {
                    v.push(p::title(t));
                    v.extend(hits);
                }
            }
            if v.is_empty() {
                v.push(p::note("No setting has that name"));
            }
            v
        };
        self.global(|g| {
            panels::sync(&g.get_settings_pages(), rows);
            panels::sync(&g.get_settings_params(), v);
        });
    }

    /// Everything that depends on settings and can change while running.
    pub fn apply_settings(&mut self) {
        let s = self.settings.clone();
        if let Some(ui) = self.ui.upgrade() {
            theme::apply(&ui, s.theme, s.accent, s.font_size);
        }
        for d in &mut self.docs {
            d.ed.max_steps = s.history_steps;
            d.ed.max_bytes = s.history_mb << 20;
        }
        for c in [Some(&mut self.canvas), self.canvas_b.as_mut()].into_iter().flatten() {
            if let crate::state::Canvas::Gpu(c) = c {
                c.vram_limit = (s.vram_mb as u64) << 20;
            }
        }
        self.look += 1;
        self.dirty = crate::state::Dirty {
            canvas: true,
            panels: true,
            overlay: true,
        };
    }

    pub fn setting(&mut self, id: &str, v: f32, t: &str, done: bool) {
        let on = v > 0.5;
        let i = v.max(0.0) as usize;
        let s = &mut self.settings;
        match id {
            "theme" => s.theme = i,
            "accent" => s.accent = i,
            "font" => s.font_size = v.round(),
            "panels" => s.panels = on,
            "use-gpu" => s.use_gpu = on,
            "gpu" => {
                s.gpu = i
                    .checked_sub(1)
                    .and_then(|i| yarumi_gpu::adapters().get(i).map(|c| c.name.clone()))
                    .unwrap_or_default()
            }
            "vram" => s.vram_mb = v as u32,
            "steps" => s.history_steps = i,
            "undo-mb" => s.history_mb = i,
            "monitor" => {
                if i == 2 && s.monitor_icc.is_empty() {
                    return self.setting("icc-pick", 1.0, "", true);
                }
                s.monitor = i;
            }
            "icc" => {
                s.monitor_icc = t.trim().into();
                s.monitor = if s.monitor_icc.is_empty() { 0 } else { 2 };
            }
            "icc-pick" => {
                return self.pick_files(
                    "Choose the screen's profile",
                    &[("ICC profiles", &["icc", "icm"])],
                    false,
                    |a, f| a.setting("icc", 0.0, &f[0].to_string_lossy(), true),
                );
            }
            "space" => s.photo_space = SPACES[i.min(2)].0,
            "autosave" => s.autosave = v.round() as u32,
            "sidecars" => s.photo_sidecars = on,
            "recent-clear" => s.recent.clear(),
            "back" => {
                let c = s.canvas_color;
                return self.pick_color("Around the picture", c, |a, c, done| {
                    a.settings.canvas_color = c;
                    a.dirty.canvas = true;
                    a.dirty.panels = true;
                    if done {
                        a.settings.save(&a.folders);
                    }
                });
            }
            "checks" => s.light_checks = on,
            "grid" => s.grid = v.max(1.0),
            "rulers" => s.rulers = on,
            "snapping" => s.snapping = on,
            "snap-reach" => s.snap_reach = v.clamp(1.0, 30.0),
            "log" => s.debug_log = on,
            "keys-reset" => s.shortcuts.clear(),
            "backup" => return self.command("backup-catalog"),
            "folder" => return self.command("data-folder"),
            "diagnostics" | "updates" => return self.command(id),
            "website" => return self.browse(env!("CARGO_PKG_REPOSITORY")),
            "add-plugin" => return self.add_extension("plugin"),
            "add-model" => return self.add_extension("model"),
            "open-plugins" | "open-models" => {
                let d = self.folders.dir(&id[5..]);
                return self.browse(&d.to_string_lossy());
            }
            "rescan" => return self.rescan(),
            "save-as" => {
                return self.pick_target("Save settings", "yarumi-photo-settings.json", "json", |a, f| {
                    let r = serde_json::to_vec_pretty(&a.settings).map_err(|e| e.to_string());
                    match r.and_then(|t| std::fs::write(&f, t).map_err(|e| e.to_string())) {
                        Ok(()) => a.say("Settings saved"),
                        Err(e) => a.fail(&e),
                    }
                });
            }
            "load" => {
                return self.pick_files("Load settings", &[("Settings", &["json"])], false, |a, f| {
                    match crate::settings::read(&f[0]) {
                        Ok(s) => a.take_settings(s),
                        Err(e) => a.fail(&format!("{}: {e}", f[0].display())),
                    }
                });
            }
            "reset" => {
                return self.ask("Reset all settings?", "Reset", vec![p::note("Shortcuts, export presets, swatches and brushes go back to how they came. Photos and the library are not touched.")], |a, _| {
                    a.take_settings(Settings::default());
                    Ok(())
                });
            }
            _ if id.starts_with("pen-") => self.pen_setting(&id[4..], v),
            _ => match id.strip_prefix("key:") {
                Some(c) => return self.set_key(c, t),
                None => return,
            },
        }
        if done {
            self.settings.save(&self.folders);
        }
        self.apply_settings();
    }

    /// The catalog and recent files belong to this computer, not to a settings file.
    fn take_settings(&mut self, s: Settings) {
        let old = std::mem::replace(&mut self.settings, s);
        (self.settings.catalog, self.settings.recent) = (old.catalog, old.recent);
        self.settings.save(&self.folders);
        self.apply_settings();
        self.say("Settings loaded");
    }

    fn set_key(&mut self, id: &str, keys: &str) {
        let keys = tidy(keys);
        self.dirty.panels = true;
        let Some(c) = COMMANDS.iter().find(|c| c.id == id) else {
            return;
        };
        if !keys.is_empty()
            && let Some(o) = COMMANDS
                .iter()
                .find(|o| o.id != id && !o.id.is_empty() && self.keys_of(o) == keys)
        {
            return self.fail(&format!("{keys} already belongs to \"{}\"", o.label));
        }
        if keys == tidy(c.keys) {
            self.settings.shortcuts.remove(id);
        } else {
            self.settings.shortcuts.insert(id.into(), keys);
        }
        self.settings.save(&self.folders);
    }

    pub fn backend(&self) -> String {
        match (&self.gpu, &self.canvas) {
            (Some(g), crate::state::Canvas::Gpu(_)) => g.label(),
            _ => "the processor (no graphics card in use)".into(),
        }
    }
    /// Facts for a problem report. File names and folders are left out on purpose.
    pub fn report(&self) -> String {
        let mut v = vec![
            format!(
                "Version {} for {} {}",
                env!("CARGO_PKG_VERSION"),
                std::env::consts::OS,
                std::env::consts::ARCH
            ),
            format!("Drawing with {}", self.backend()),
        ];
        v.extend(yarumi_gpu::adapters().iter().map(|a| {
            format!(
                "Card: {} ({:?}, driver {} {})",
                a.name, a.backend, a.driver, a.driver_info
            )
        }));
        v.push(format!(
            "Processor threads: {}",
            std::thread::available_parallelism().map_or(0, |n| n.get())
        ));
        v.push(format!("Window scale: {}", self.scale));
        for d in &self.docs {
            let doc = d.doc();
            v.push(format!(
                "Document: {} × {}, {}, {} layers, history {} MB",
                doc.width,
                doc.height,
                doc.depth.label(),
                doc.walk().len(),
                d.ed.bytes() >> 20
            ));
        }
        v.push(format!(
            "Plugins: {}, models: {}",
            self.plugins.len(),
            self.models.len()
        ));
        v.join("\n")
    }
}
