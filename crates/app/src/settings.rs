//! User settings and the folders the program writes to.

use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use yarumi_develop::Output;
use yarumi_document::paint::Brush;
use yarumi_formats::ExportOptions;

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    pub theme: usize,
    pub accent: usize,
    pub font_size: f32,
    /// Name of the graphics card to use; empty picks the best.
    pub gpu: String,
    pub use_gpu: bool,
    pub vram_mb: u32,
    pub history_steps: usize,
    pub history_mb: usize,
    /// Minutes between recovery copies; 0 turns them off.
    pub autosave: u32,
    /// 0 sRGB, 1 Display P3, 2 the ICC file in `monitor_icc`.
    pub monitor: usize,
    pub monitor_icc: String,
    pub canvas_color: [f32; 3],
    pub light_checks: bool,
    pub grid: f32,
    pub photo_space: Output,
    pub photo_sidecars: bool,
    /// Command name to key; only the ones changed.
    pub shortcuts: BTreeMap<String, String>,
    pub recent: Vec<PathBuf>,
    pub swatches: Vec<[f32; 3]>,
    /// From versions without a brush library; moved into files at the start.
    #[serde(skip_serializing)]
    pub brushes: BTreeMap<String, Brush>,
    pub brush_folders: Vec<PathBuf>,
    pub brush_favourites: Vec<String>,
    pub brush_recent: Vec<String>,
    pub color_history: Vec<[f32; 3]>,
    pub wheel_filled: bool,
    pub pen: crate::stylus::Settings,
    /// Tools of the Painting Studio; empty for the usual ones.
    pub paint_tools: Vec<String>,
    /// Seconds between time-lapse pictures, 0 for every change.
    pub lapse_every: u64,
    pub lapse_edge: u32,
    pub lapse_auto: bool,
    pub layout: Layout,
    pub layouts: BTreeMap<String, Layout>,
    pub exports: BTreeMap<String, ExportOptions>,
    /// Sets of outputs for objects and artboards.
    pub outputs: BTreeMap<String, Vec<yarumi_document::kit::Output>>,
    pub svg_tidy: yarumi_vector::svg::tidy::Settings,
    pub catalog: Option<PathBuf>,
    pub import_to: String,
    pub import_names: String,
    pub convert_to: String,
    pub rulers: bool,
    pub panels: bool,
    pub snapping: bool,
    /// Distance on the screen from which things snap.
    pub snap_reach: f32,
    pub debug_log: bool,
}

/// How the Painting Studio is arranged.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Layout {
    pub tools: bool,
    pub left: bool,
    pub right: bool,
    /// Brushes on the right, colours and layers on the left.
    pub swap: bool,
    pub left_width: f32,
    pub right_width: f32,
}
impl Default for Layout {
    fn default() -> Self {
        Self {
            tools: true,
            left: true,
            right: true,
            swap: false,
            left_width: 250.0,
            right_width: 292.0,
        }
    }
}

impl Default for Settings {
    fn default() -> Self {
        let grey = [0.0, 0.15, 0.3, 0.5, 0.7, 1.0].map(|v| [v; 3]);
        let hues = (0..18).map(|i| {
            let v = if i % 2 == 0 { 0.95 } else { 0.55 };
            crate::params::from_hsv([(i / 2) as f32 * 40.0, 0.8, v])
        });
        Self {
            theme: 0,
            accent: 0,
            font_size: 12.0,
            gpu: String::new(),
            use_gpu: true,
            vram_mb: 1024,
            history_steps: 200,
            history_mb: 4096,
            autosave: 3,
            monitor: 0,
            monitor_icc: String::new(),
            canvas_color: [0.0; 3],
            light_checks: false,
            grid: 50.0,
            photo_space: Output::DisplayP3,
            photo_sidecars: false,
            shortcuts: BTreeMap::new(),
            recent: Vec::new(),
            swatches: grey.into_iter().chain(hues).collect(),
            brushes: BTreeMap::new(),
            brush_folders: Vec::new(),
            brush_favourites: Vec::new(),
            brush_recent: Vec::new(),
            color_history: Vec::new(),
            wheel_filled: false,
            pen: Default::default(),
            paint_tools: Vec::new(),
            lapse_every: 0,
            lapse_edge: 1080,
            lapse_auto: false,
            outputs: BTreeMap::new(),
            svg_tidy: Default::default(),
            layout: Layout::default(),
            layouts: BTreeMap::new(),
            exports: BTreeMap::new(),
            catalog: None,
            import_to: String::new(),
            import_names: "{year}/{date}/{name}".into(),
            convert_to: String::new(),
            rulers: true,
            panels: true,
            snapping: true,
            snap_reach: 6.0,
            debug_log: false,
        }
    }
}

/// Where settings, catalog, presets and recovery copies live.
#[derive(Debug, Clone)]
pub struct Folders {
    pub data: PathBuf,
}

impl Folders {
    /// `YARUMI_PHOTO_DATA`, a `data` folder beside a portable copy, or the platform's usual place.
    pub fn find() -> Self {
        let portable = std::env::current_exe().ok().and_then(|e| {
            let d = e.parent()?.to_path_buf();
            d.join("portable.txt").exists().then(|| d.join("data"))
        });
        let usual = || directories::ProjectDirs::from("", "Yarumi", "Yarumi Photo").map(|d| d.data_dir().to_path_buf());
        let data = std::env::var_os("YARUMI_PHOTO_DATA")
            .map(PathBuf::from)
            .or(portable)
            .or_else(usual)
            .unwrap_or_else(|| std::env::temp_dir().join("yarumi-photo"));
        Self { data }
    }
    pub fn dir(&self, name: &str) -> PathBuf {
        let d = self.data.join(name);
        let _ = std::fs::create_dir_all(&d);
        d
    }
    fn file(&self) -> PathBuf {
        self.data.join("settings.json")
    }
}

pub fn read(path: &Path) -> Result<Settings, String> {
    let t = std::fs::read_to_string(path).map_err(|e| e.to_string())?;
    let mut s: Settings = serde_json::from_str(&t).map_err(|e| format!("Not a settings file: {e}"))?;
    s.history_steps = s.history_steps.clamp(5, 10_000);
    s.history_mb = s.history_mb.clamp(128, 1 << 20);
    s.vram_mb = s.vram_mb.clamp(128, 1 << 20);
    Ok(s)
}

impl Settings {
    pub fn load(f: &Folders) -> Self {
        let p = f.file();
        read(&p).unwrap_or_else(|e| {
            if p.exists() {
                // Keep the unreadable file for the user instead of overwriting it.
                tracing::warn!("settings could not be read ({e}); starting with defaults");
                let _ = std::fs::rename(&p, p.with_extension("broken.json"));
            }
            Self::default()
        })
    }
    pub fn save(&self, f: &Folders) {
        let write = || -> std::io::Result<()> {
            std::fs::create_dir_all(&f.data)?;
            let tmp = f.data.join("settings.tmp");
            std::fs::write(&tmp, serde_json::to_vec_pretty(self)?)?;
            std::fs::rename(tmp, f.file())
        };
        if let Err(e) = write() {
            tracing::error!("settings could not be saved: {e}");
        }
    }
    pub fn remember(&mut self, p: &Path) {
        self.recent.retain(|r| r != p);
        self.recent.insert(0, p.to_path_buf());
        self.recent.truncate(24);
    }
}

#[test]
fn settings_survive_damage() {
    let d = std::env::temp_dir().join(format!("yarumi-settings-{}", std::process::id()));
    let f = Folders { data: d.clone() };
    let s = Settings {
        accent: 3,
        ..Default::default()
    };
    s.save(&f);
    assert_eq!(Settings::load(&f).accent, 3);
    std::fs::write(f.file(), "{ not json").unwrap();
    assert_eq!(Settings::load(&f).accent, 0);
    assert!(d.join("settings.broken.json").exists());
    std::fs::remove_dir_all(d).unwrap();
}
