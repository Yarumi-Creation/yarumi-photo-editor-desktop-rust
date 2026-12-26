//! Every command by name: its menu entry, its key, when it is available, and what it does.

use crate::dialogs::Dialog;
use crate::params as p;
use crate::state::{App, Doc};
use crate::{panels, tools};
use slint::ComponentHandle;
use slint::platform::Key;
use std::hash::{DefaultHasher, Hash, Hasher};
use yarumi_document::effects::{Effect, EffectKind};
use yarumi_document::select::{self, Combine};
use yarumi_document::transform::Mat3;
use yarumi_document::{
    AdjustKind, Adjustment, ColorSpace, Command, Depth, Document, Layer, LayerId, LayerKind, Mask, Plane, Rect,
    TileMap, edit,
};
use yarumi_formats::color::{Named, Rendering, convert_document, describe};
use yarumi_ui::{Menu, MenuEntry};

/// What must be there for a command to make sense.
#[derive(Clone, Copy, PartialEq)]
pub enum Need {
    Nothing,
    Doc,
    Layer,
    Pixels,
    Selection,
    Photo,
    Undo,
    Redo,
    Several,
    Film,
    Pages,
    Lapse,
    /// Chosen objects in the Vector Studio.
    Objects,
    Drawing,
}
use Need::*;

pub struct Cmd {
    pub id: &'static str,
    pub label: &'static str,
    pub menu: &'static str,
    pub keys: &'static str,
    pub need: Need,
}

macro_rules! cmds {
    ($($menu:literal { $($id:literal $label:literal $keys:literal $need:ident)* })*) => {
        &[$($(Cmd { id: $id, label: $label, menu: $menu, keys: $keys, need: $need },)*)*]
    };
}

/// An empty label is a separator.
pub const COMMANDS: &[Cmd] = cmds! {
    "File" {
        "new" "New…" "Ctrl+N" Nothing
        "new-icon" "New icon or logo…" "" Nothing
        "open" "Open…" "Ctrl+O" Nothing
        "open-develop" "Open photo to develop…" "" Nothing
        "place" "Place as layer…" "" Doc
        "" "" "" Nothing
        "save" "Save project" "Ctrl+S" Doc
        "save-as" "Save project as…" "Ctrl+Shift+S" Doc
        "revert" "Revert to last saved" "" Doc
        "export" "Export…" "Ctrl+Shift+E" Doc
        "export-again" "Export again with the last settings" "Ctrl+Alt+E" Doc
        "export-svg" "Export as SVG…" "" Doc
        "export-pdf" "Export as PDF…" "" Doc
        "export-ora" "Export as OpenRaster…" "" Doc
        "export-parts" "Export parts for video…" "" Doc
        "assets-export" "Export assets…" "" Doc
        "assets-again" "Export assets again" "" Doc
        "svg-tidy" "Export small SVG…" "" Doc
        "svg-tidy-file" "Make an SVG file smaller…" "" Nothing
        "" "" "" Nothing
        "merge-hdr" "Merge exposures to HDR…" "" Nothing
        "merge-panorama" "Stitch a panorama…" "" Nothing
        "merge-focus" "Stack for focus…" "" Nothing
        "merge-average" "Average against noise…" "" Nothing
        "" "" "" Nothing
        "info" "Document information…" "" Doc
        "close" "Close" "Ctrl+W" Doc
        "quit" "Quit" "Ctrl+Q" Nothing
    }
    "Edit" {
        "undo" "Undo" "Ctrl+Z" Undo
        "redo" "Redo" "Ctrl+Shift+Z" Redo
        "" "" "" Nothing
        "cut" "Cut" "Ctrl+X" Pixels
        "copy" "Copy" "Ctrl+C" Layer
        "copy-merged" "Copy everything visible" "Ctrl+Shift+C" Doc
        "paste" "Paste" "Ctrl+V" Nothing
        "paste-new" "Paste as new document" "Ctrl+Shift+V" Nothing
        "clear" "Clear" "Delete" Layer
        "" "" "" Nothing
        "fill-foreground" "Fill with the foreground colour" "Alt+Backspace" Doc
        "fill-background" "Fill with the background colour" "Ctrl+Backspace" Doc
        "fill-surroundings" "Fill from surroundings" "Shift+Backspace" Selection
        "stroke-selection" "Draw along the selection…" "" Selection
        "" "" "" Nothing
        "transform" "Transform" "Ctrl+T" Layer
        "transform-numbers" "Transform by numbers…" "" Layer
        "" "" "" Nothing
        "swap-colors" "Swap colours" "X" Nothing
        "default-colors" "Black and white" "D" Nothing
        "pick-foreground" "Choose the foreground colour…" "" Nothing
        "commands" "Search commands…" "Ctrl+K" Nothing
        "ws-settings" "Settings…" "Ctrl+," Nothing
    }
    "Image" {
        "depth-8" "8 bits per channel" "" Doc
        "depth-16" "16 bits per channel" "" Doc
        "depth-32" "32 bits per channel, linear" "" Doc
        "" "" "" Nothing
        "profile-assign" "Assign profile…" "" Doc
        "profile-convert" "Convert to profile…" "" Doc
        "" "" "" Nothing
        "resize" "Image size…" "Ctrl+Alt+I" Doc
        "canvas-size" "Canvas size…" "Ctrl+Alt+C" Doc
        "crop-selection" "Crop to the selection" "" Selection
        "trim" "Trim transparent edges" "" Doc
        "reveal" "Enlarge to show everything" "" Doc
        "" "" "" Nothing
        "rotate-right" "Turn right" "" Doc
        "rotate-left" "Turn left" "" Doc
        "rotate-half" "Turn upside down" "" Doc
        "rotate-by" "Turn by an angle…" "" Doc
        "flip-h" "Mirror across" "" Doc
        "flip-v" "Mirror upright" "" Doc
        "" "" "" Nothing
        "flatten" "Merge all layers" "" Doc
    }
    "Layer" {
        "layer-new" "New layer" "Ctrl+Shift+N" Doc
        "layer-fill" "New colour layer" "" Doc
        "layer-gradient" "New gradient layer" "" Doc
        "layer-group" "Group" "Ctrl+G" Layer
        "layer-ungroup" "Ungroup" "Ctrl+Shift+G" Layer
        "layer-copy" "New layer from the selection" "Ctrl+J" Layer
        "layer-cut" "Cut the selection to a new layer" "Ctrl+Shift+J" Pixels
        "layer-duplicate" "Duplicate" "" Layer
        "layer-delete" "Delete" "" Layer
        "" "" "" Nothing
        "mask-add" "Add mask" "" Layer
        "mask-hide" "Add mask hiding everything" "" Layer
        "mask-delete" "Delete mask" "" Layer
        "clip" "Clip to the layer below" "Ctrl+Alt+G" Layer
        "isolate" "Show only this layer" "" Layer
        "" "" "" Nothing
        "layer-up" "Move up" "Ctrl+]" Layer
        "layer-down" "Move down" "Ctrl+[" Layer
        "align-left" "Align left edges" "" Layer
        "align-center" "Align centres" "" Layer
        "align-right" "Align right edges" "" Layer
        "align-top" "Align top edges" "" Layer
        "align-middle" "Align middles" "" Layer
        "align-bottom" "Align bottom edges" "" Layer
        "spread-h" "Spread evenly across" "" Several
        "spread-v" "Spread evenly down" "" Several
        "" "" "" Nothing
        "layer-flip-h" "Mirror layer across" "" Layer
        "layer-flip-v" "Mirror layer upright" "" Layer
        "rasterize" "Rasterize" "" Layer
        "merge-down" "Merge down" "Ctrl+E" Layer
    }
    "Object" {
        "vec-layer" "New drawing" "" Doc
        "vec-adopt" "Turn layers into objects" "" Layer
        "vec-picture" "Put a picture into the drawing…" "" Doc
        "" "" "" Nothing
        "vec-duplicate" "Duplicate objects" "" Objects
        "vec-delete" "Delete objects" "" Objects
        "vec-group" "Group objects" "" Objects
        "vec-ungroup" "Ungroup objects" "" Objects
        "" "" "" Nothing
        "vec-front" "Bring to front" "Ctrl+Shift+]" Objects
        "vec-forward" "Bring forward" "" Objects
        "vec-backward" "Send backward" "" Objects
        "vec-back" "Send to back" "Ctrl+Shift+[" Objects
        "" "" "" Nothing
        "vec-blend" "Blend" "Ctrl+Alt+B" Objects
        "vec-repeat-grid" "Repeat in rows and columns" "" Objects
        "vec-repeat-ring" "Repeat in a ring" "" Objects
        "vec-repeat-mirror" "Repeat mirrored" "" Objects
        "vec-repeat-line" "Repeat along the top object" "" Objects
        "vec-warp" "Warp" "" Objects
        "vec-perspective" "Perspective" "" Objects
        "vec-make-expand" "Expand blends, copies and warps" "" Objects
        "" "" "" Nothing
        "vec-flip-h" "Mirror objects across" "" Objects
        "vec-flip-v" "Mirror objects upright" "" Objects
        "vec-turn-right" "Turn objects right" "" Objects
        "vec-turn-left" "Turn objects left" "" Objects
        "" "" "" Nothing
        "vec-path" "Convert to paths" "Ctrl+Shift+O" Objects
        "vec-clip" "Clip with the top object" "" Objects
        "vec-unclip" "Release the clipping" "" Objects
        "vec-selection" "Select the area of the objects" "" Objects
        "vec-source" "SVG source" "Ctrl+Shift+U" Doc
        "" "" "" Nothing
        "copy-as-svg" "Copy as SVG source" "" Drawing
        "copy-as-path" "Copy as path data" "" Drawing
        "copy-as-css" "Copy as address for style sheets" "" Drawing
        "copy-as-base64" "Copy as Base64" "" Drawing
        "copy-as-react" "Copy as React component" "" Drawing
        "copy-as-slint" "Copy as Slint component" "" Drawing
        "" "" "" Nothing
        "vec-trace" "Trace a picture…" "" Doc
        "vec-pattern" "New pattern" "" Objects
        "vec-chart" "New chart or diagram…" "" Doc
        "vec-brush" "New brush" "" Objects
        "vec-tip" "Arrowhead from the top object" "" Objects
        "" "" "" Nothing
        "vec-text-path" "Text along a path" "" Objects
        "vec-text-free" "Text off the path" "" Objects
        "vec-expand" "Outline strokes" "" Objects
        "vec-appearance" "Expand appearance" "" Objects
        "" "" "" Nothing
        "vec-pixels" "Align to whole pixels" "" Objects
        "icon-guides" "Icon guides" "" Doc
        "vec-same-look" "Choose all that look the same" "" Objects
        "vec-same-fill" "Choose all with this fill" "" Objects
        "vec-same-stroke" "Choose all with this stroke" "" Objects
        "vec-same-kind" "Choose all of this kind" "" Objects
        "" "" "" Nothing
        "vec-lock" "Lock objects" "Ctrl+2" Objects
        "vec-unlock" "Unlock all objects" "Ctrl+Alt+2" Drawing
        "vec-hide" "Hide objects" "Ctrl+3" Objects
        "vec-show" "Show all objects" "Ctrl+Alt+3" Drawing
    }
    "Arrange" {
        "vec-align-left" "Align left edges" "" Objects
        "vec-align-middle" "Align middles across" "" Objects
        "vec-align-right" "Align right edges" "" Objects
        "vec-align-top" "Align upper edges" "" Objects
        "vec-align-center" "Align middles upright" "" Objects
        "vec-align-bottom" "Align lower edges" "" Objects
        "" "" "" Nothing
        "vec-spread-across" "Equal gaps across" "" Objects
        "vec-spread-down" "Equal gaps down" "" Objects
        "vec-spread" "Space out…" "" Objects
        "" "" "" Nothing
        "vec-iso-top" "Lay on the upper isometric plane" "" Objects
        "vec-iso-left" "Lay on the left isometric plane" "" Objects
        "vec-iso-right" "Lay on the right isometric plane" "" Objects
        "vec-guide-iso" "Isometric grid" "" Doc
        "vec-guide-one" "Perspective grid, one point" "" Doc
        "vec-guide-two" "Perspective grid, two points" "" Doc
        "vec-guide-three" "Perspective grid, three points" "" Doc
        "" "" "" Nothing
        "vec-symbol" "New symbol" "" Objects
        "vec-detach" "Detach from symbol" "" Objects
        "vec-style" "New style" "" Objects
        "vec-swatches" "Paints to swatches" "" Objects
        "vec-assets" "Take assets from a project…" "" Doc
        "" "" "" Nothing
        "sheet-tool" "Artboard tool" "" Doc
        "sheet-canvas" "Artboard as large as the canvas" "" Doc
        "sheet-duplicate" "Duplicate artboard" "" Doc
        "sheet-arrange" "Arrange artboards…" "" Doc
        "sheet-room" "Fit the canvas to artboards" "" Doc
        "sheet-export" "Export artboards…" "" Doc
    }
    "Path" {
        "vec-unite" "Unite" "" Objects
        "vec-subtract" "Subtract from the lowest" "" Objects
        "vec-intersect" "Keep the overlap" "" Objects
        "vec-exclude" "Remove the overlap" "" Objects
        "vec-live" "Combine and keep the parts" "" Objects
        "" "" "" Nothing
        "vec-divide" "Divide into areas" "" Objects
        "vec-trim" "Remove what is hidden" "" Objects
        "vec-merge" "Remove hidden and merge equal" "" Objects
        "vec-crop" "Crop with the top object" "" Objects
        "vec-compound" "Join as one path" "" Objects
        "vec-release" "Take path apart" "" Objects
        "" "" "" Nothing
        "node-corner" "Corner points" "" Objects
        "node-smooth" "Smooth points" "" Objects
        "node-mirror" "Mirrored points" "" Objects
        "node-auto" "Automatic points" "" Objects
        "node-sharp" "Remove handles" "" Objects
        "node-add" "Add points between" "" Objects
        "node-delete" "Delete points" "" Objects
        "" "" "" Nothing
        "node-cut" "Cut at points" "" Objects
        "node-join" "Join ends" "Ctrl+Alt+J" Objects
        "node-close" "Close or open path" "" Objects
        "node-reverse" "Reverse direction" "" Objects
        "node-simplify" "Simplify" "" Objects
    }
    "Select" {
        "select-all" "All" "Ctrl+A" Doc
        "deselect" "Nothing" "Ctrl+D" Selection
        "reselect" "Again" "Ctrl+Shift+D" Doc
        "select-invert" "Invert" "Ctrl+Shift+I" Selection
        "select-layer" "Contents of the layer" "" Layer
        "" "" "" Nothing
        "select-color" "Colour range…" "" Doc
        "select-light" "Brightness range…" "" Doc
        "" "" "" Nothing
        "select-feather" "Soften edges…" "Shift+F6" Selection
        "select-smooth" "Smooth…" "" Selection
        "select-grow" "Grow…" "" Selection
        "select-shrink" "Shrink…" "" Selection
        "select-border" "Border…" "" Selection
        "" "" "" Nothing
        "select-save" "Save selection…" "" Selection
        "quick-mask" "Paint the selection" "Q" Doc
    }
    "Paint" {
        "quick-menu" "Quick menu at the pointer" "F7" Doc
        "paint-tools" "Choose the painting tools…" "" Nothing
        "paint-layout" "Arrange the Painting Studio…" "" Nothing
        "" "" "" Nothing
        "brush-save" "Keep the present brush as a preset…" "" Nothing
        "brush-duplicate" "Duplicate the brush preset…" "" Nothing
        "brush-edit" "Name, category and tags of the brush…" "" Nothing
        "brush-delete" "Delete the brush preset…" "" Nothing
        "brush-import" "Import brushes…" "" Nothing
        "brush-export" "Export the shown brushes…" "" Nothing
        "brush-folder" "Add a folder with brushes…" "" Nothing
        "" "" "" Nothing
        "resize-hard" "Change the size without blur…" "" Doc
        "lapse-on" "Record a time-lapse" "" Doc
        "lapse-export" "Export the time-lapse…" "" Lapse
    }
    "Animation" {
        "anim-show" "Timeline" "" Doc
        "" "" "" Nothing
        "anim-track" "New track" "" Doc
        "anim-from-layers" "Turn the layers into frames" "" Doc
        "anim-import" "Import pictures as frames…" "" Nothing
        "" "" "" Nothing
        "anim-play" "Play or stop" "F8" Film
        "anim-prev" "Previous frame" "," Film
        "anim-next" "Next frame" "." Film
        "" "" "" Nothing
        "anim-draw" "New drawing" "" Film
        "anim-copy" "Copy the drawing" "" Film
        "anim-remove" "Remove the drawing" "" Film
        "anim-insert" "Insert a frame" "" Film
        "anim-cut" "Remove the frame" "" Film
        "" "" "" Nothing
        "anim-export" "Export the animation…" "" Film
    }
    "Pages" {
        "page-new" "New comic…" "" Nothing
        "page-show" "Page strip" "" Doc
        "page-add" "Add a page…" "" Doc
        "page-earlier" "Move the page earlier" "" Pages
        "page-later" "Move the page later" "" Pages
        "page-remove" "Delete the page" "" Pages
        "page-setup" "Page setup…" "" Pages
        "" "" "" Nothing
        "comic-panels" "Add panels…" "" Doc
        "comic-focus" "Focus lines" "" Doc
        "comic-speed" "Speed lines" "" Doc
        "comic-tone" "Screentone" "" Doc
        "" "" "" Nothing
        "page-pdf" "Export as PDF…" "" Doc
        "page-cbz" "Export as CBZ…" "" Doc
    }
    "View" {
        "zoom-in" "Enlarge" "Ctrl++" Doc
        "zoom-out" "Reduce" "Ctrl+-" Doc
        "zoom-fit" "Fit to window" "Ctrl+0" Doc
        "zoom-100" "Actual pixels" "Ctrl+1" Doc
        "view-straight" "Undo view rotation" "" Doc
        "view-mirror" "Mirrored view" "" Doc
        "view-grey" "Brightness only" "" Nothing
        "before-after" "Before / after" "Y" Photo
        "" "" "" Nothing
        "grid" "Grid" "Ctrl+'" Doc
        "rulers" "Rulers" "Ctrl+R" Nothing
        "snapping" "Snap" "" Nothing
        "guide-h" "New horizontal guide" "" Doc
        "guide-v" "New vertical guide" "" Doc
        "guides-clear" "Remove all guides" "" Doc
        "" "" "" Nothing
        "clipping" "Mark clipped tones" "" Doc
        "proof" "Soft proof…" "" Doc
        "" "" "" Nothing
        "panels" "Panels" "Tab" Nothing
        "canvas-only" "Only the canvas" "Shift+Tab" Nothing
        "fullscreen" "Full screen" "F11" Nothing
    }
    "Help" {
        "shortcuts" "Keyboard shortcuts…" "F1" Nothing
        "guide" "Documentation" "" Nothing
        "updates" "Look for a newer version" "" Nothing
        "data-folder" "Open the data folder" "" Nothing
        "about" "About Yarumi Photo" "" Nothing
    }
    // Not in a menu; found through the command search and buttons.
    "" {
        "ws-home" "Go to Home" "" Nothing
        "ws-library" "Go to the library" "F2" Nothing
        "ws-develop" "Go to Develop" "F3" Nothing
        "ws-edit" "Go to the Image Studio" "F4" Nothing
        "ws-paint" "Go to the Painting Studio" "F6" Nothing
        "ws-vector" "Go to the Vector Studio" "F9" Nothing
        "ws-convert" "Go to the converter" "F5" Nothing

        "snapshot" "New snapshot" "" Doc
        "to-studio" "Edit the photo in the Image Studio" "" Photo
        "develop-copy" "Copy develop settings" "Ctrl+Alt+Shift+C" Photo
        "develop-paste" "Paste develop settings" "Ctrl+Alt+Shift+V" Photo
        "develop-reset" "Reset develop settings" "" Photo
        "preset-save" "Save develop settings as preset…" "" Photo
        "preset-import" "Import presets or a LUT…" "" Nothing
        "local-linear" "Add a linear mask" "" Photo
        "local-radial" "Add a radial mask" "" Photo
        "local-brush" "Add a brushed mask" "" Photo
        "local-range" "Add a range mask" "" Photo
        "import" "Import photos…" "" Nothing
        "album-new" "New album…" "" Nothing
        "convert-add" "Add files to convert…" "" Nothing
        "convert-folder" "Add a folder to convert…" "" Nothing
        "convert-clear" "Clear the conversion list" "" Nothing
        "convert-retry" "Retry failed conversions" "" Nothing
        "adjust-menu" "Add an adjustment layer…" "" Doc
        "effect-menu" "Add a filter or layer style…" "" Layer
        "brush-larger" "Larger brush" "]" Nothing
        "brush-smaller" "Smaller brush" "[" Nothing
        "backup-catalog" "Back up the photo catalog…" "" Nothing
        "diagnostics" "Save a diagnostic report…" "" Nothing
    }
};

/// The key as shown in menus, from what the window reports.
pub fn chord(text: &str, shift: bool, ctrl: bool, alt: bool) -> Option<String> {
    let c = text.chars().next()?;
    let named: [(Key, &str); 27] = [
        (Key::Return, "Enter"),
        (Key::Escape, "Escape"),
        (Key::Delete, "Delete"),
        (Key::Backspace, "Backspace"),
        (Key::Tab, "Tab"),
        (Key::Backtab, "Tab"),
        (Key::Space, "Space"),
        (Key::LeftArrow, "Left"),
        (Key::RightArrow, "Right"),
        (Key::UpArrow, "Up"),
        (Key::DownArrow, "Down"),
        (Key::Home, "Home"),
        (Key::End, "End"),
        (Key::PageUp, "PageUp"),
        (Key::PageDown, "PageDown"),
        (Key::F1, "F1"),
        (Key::F2, "F2"),
        (Key::F3, "F3"),
        (Key::F4, "F4"),
        (Key::F5, "F5"),
        (Key::F6, "F6"),
        (Key::F7, "F7"),
        (Key::F8, "F8"),
        (Key::F9, "F9"),
        (Key::F10, "F10"),
        (Key::F11, "F11"),
        (Key::F12, "F12"),
    ];
    let name = named.iter().find(|(k, _)| char::from(*k) == c).map(|n| n.1.to_string());
    let (mut shift, mut ctrl, mut alt) = (shift, ctrl, alt);
    let name = match name {
        Some(n) => n,
        None if c.is_control() || ('\u{f700}'..='\u{f8ff}').contains(&c) => return None,
        None => {
            if !c.is_alphanumeric() {
                // The character already says that Shift or AltGr was held.
                shift = false;
                if ctrl && alt {
                    (ctrl, alt) = (false, false);
                }
            }
            c.to_uppercase().collect()
        }
    };
    let mut s = String::new();
    for (on, n) in [(ctrl, "Ctrl+"), (alt, "Alt+"), (shift, "Shift+")] {
        if on {
            s.push_str(n);
        }
    }
    Some(s + &name)
}
/// Bring a key written by a person or in the table into the order `chord` uses.
pub fn tidy(keys: &str) -> String {
    let t = keys.trim();
    let (mods, key) = match t.strip_suffix('+') {
        Some(m) if !t.is_empty() => (m, "+"),
        _ => t.rsplit_once('+').map_or(("", t), |(m, k)| (m, k)),
    };
    let has = |m: &str| mods.split('+').any(|x| x.trim().eq_ignore_ascii_case(m));
    let mut s = String::new();
    for m in ["Ctrl", "Alt", "Shift"] {
        if has(m) {
            s = s + m + "+";
        }
    }
    let key = key.trim();
    s + &if key.chars().count() == 1 {
        key.to_uppercase()
    } else {
        key.to_string()
    }
}

/// Adjustments, filters and styles as commands: id, label, menu.
fn dynamic(a: &App) -> Vec<(String, String, &'static str)> {
    let mut v: Vec<(String, String, &'static str)> = AdjustKind::ALL
        .iter()
        .enumerate()
        .map(|(i, k)| (format!("adjust:{i}"), k.label().into(), "Adjust"))
        .collect();
    v.extend(
        EffectKind::FILTERS
            .iter()
            .enumerate()
            .map(|(i, k)| (format!("filter:{i}"), k.label().into(), "Filter")),
    );
    v.extend(a.plugins.iter().enumerate().map(|(i, x)| {
        use yarumi_extend::plugin::Does::*;
        let menu = match x.kind {
            Filter => "Filter",
            Objects | Shapes => "Object",
            Import | Export => "File",
        };
        (format!("plugin:{i}"), format!("{}…", x.name), menu)
    }));
    v.extend(
        EffectKind::STYLES
            .iter()
            .enumerate()
            .map(|(i, k)| (format!("style:{i}"), k.label().into(), "Styles")),
    );
    v.extend(
        a.models
            .iter()
            .enumerate()
            .map(|(i, x)| (format!("model:{i}"), x.name.clone(), "Models")),
    );
    v.extend(
        tools::TOOLS
            .iter()
            .map(|t| (format!("tool-{}", t.id), format!("Tool: {}", t.label), "")),
    );
    v
}

pub fn menus(a: &App) -> Option<Vec<Menu>> {
    thread_local!(static LAST: std::cell::Cell<u64> = const { std::cell::Cell::new(0) });
    let mut out: Vec<(&str, Vec<MenuEntry>)> = [
        "File",
        "Edit",
        "Image",
        "Adjust",
        "Layer",
        "Object",
        "Path",
        "Arrange",
        "Select",
        "Filter",
        "Styles",
        "Models",
        "Paint",
        "Animation",
        "Pages",
        "View",
        "Help",
    ]
    .map(|t| (t, Vec::new()))
    .into();
    let mut put = |menu: &str, e: MenuEntry| {
        if let Some(m) = out.iter_mut().find(|m| m.0 == menu) {
            m.1.push(e);
        }
    };
    for c in COMMANDS {
        put(c.menu, a.entry(c));
    }
    for (id, label, menu) in dynamic(a) {
        put(
            menu,
            MenuEntry {
                enabled: a.can(&id),
                id: id.into(),
                label: label.into(),
                ..Default::default()
            },
        );
    }
    // Menus about nothing that can be done here would only crowd the others out.
    let vector = a.in_vector();
    out.retain(|m| match m.0 {
        _ if m.1.is_empty() => false,
        "Path" | "Arrange" => vector,
        "Paint" => !vector,
        _ => true,
    });
    // Entries are rebuilt often and rarely differ; an open menu must not flicker.
    let mut h = DefaultHasher::new();
    out.iter().flat_map(|m| &m.1).for_each(|e| {
        (
            e.id.as_str(),
            e.label.as_str(),
            e.shortcut.as_str(),
            e.enabled,
            e.checked,
        )
            .hash(&mut h)
    });
    let h = h.finish();
    (LAST.replace(h) != h).then(|| {
        out.into_iter()
            .map(|(t, e)| Menu {
                title: t.into(),
                entries: p::model(e),
            })
            .collect()
    })
}

const SAME_KEYS: [(&str, &str); 6] = [
    ("vec-duplicate", "layer-copy"),
    ("vec-delete", "clear"),
    ("vec-group", "layer-group"),
    ("vec-ungroup", "layer-ungroup"),
    ("vec-forward", "layer-up"),
    ("vec-backward", "layer-down"),
];

impl App {
    pub fn keys_of(&self, c: &Cmd) -> String {
        // In the Vector Studio the keys for layers work on objects.
        if let Some((_, l)) = SAME_KEYS.iter().find(|s| s.0 == c.id)
            && let Some(l) = COMMANDS.iter().find(|x| x.id == *l)
        {
            return self.keys_of(l);
        }
        self.settings
            .shortcuts
            .get(c.id)
            .cloned()
            .unwrap_or_else(|| tidy(c.keys))
    }
    fn entry(&self, c: &Cmd) -> MenuEntry {
        MenuEntry {
            id: c.id.into(),
            label: c.label.into(),
            shortcut: self.keys_of(c).into(),
            enabled: self.can(c.id),
            checked: self.checked(c.id),
            separator: c.label.is_empty(),
        }
    }
    fn checked(&self, id: &str) -> bool {
        let depth = self.d().map(|d| d.doc().depth);
        match id {
            "depth-8" => depth == Some(Depth::U8),
            "depth-16" => depth == Some(Depth::U16),
            "depth-32" => depth == Some(Depth::F32),
            "grid" => self.tool.grid,
            "icon-guides" => self.tool.opt("icon-guides") > 0.5,
            "rulers" => self.settings.rulers,
            "snapping" => self.settings.snapping,
            "clipping" => self.tool.clipping,
            "proof" => self.proof.is_some(),
            "panels" => self.settings.panels,
            "quick-mask" => self.tool.quick_mask,
            "lapse-on" => self.recording(),
            "anim-show" => self.below == "film",
            "page-show" => self.below == "pages",
            "view-mirror" => self.d().is_some_and(|d| d.view.mirror),
            "view-grey" => self.tool.grey,
            "before-after" => self.split < 1.0,
            "clip" => self.d().and_then(Doc::layer).is_some_and(|l| l.clip),
            _ => false,
        }
    }
    pub fn can(&self, id: &str) -> bool {
        if self.takes(id) {
            return true;
        }
        let need = COMMANDS.iter().find(|c| c.id == id).map(|c| c.need).unwrap_or_else(|| {
            let prefix = |x: &str| id.starts_with(x);
            if prefix("adjust:") || prefix("model:") || prefix("tool-") {
                Doc
            } else if prefix("filter:") || prefix("style:") {
                Layer
            } else if prefix("plugin:") {
                use yarumi_extend::plugin::Does::*;
                let x = id[7..].parse().ok().and_then(|i: usize| self.plugins.get(i));
                match x.map_or(Filter, |x| x.kind) {
                    Filter => Pixels,
                    Objects => Need::Objects,
                    Shapes | Export => Doc,
                    Import => Nothing,
                }
            } else {
                Nothing
            }
        });
        let d = self.d();
        match need {
            Nothing => true,
            Need::Doc => d.is_some(),
            Need::Layer => d.is_some_and(|d| d.active().is_some()),
            Pixels => d
                .and_then(Doc::layer)
                .is_some_and(|l| matches!(l.kind, LayerKind::Raster(_)) && !l.locked),
            Selection => d.is_some_and(|d| d.doc().selection.is_some()),
            Photo => self.photo_layer().is_some(),
            Undo => d.is_some_and(|d| d.ed.position() > 0 || d.ed.is_live()),
            Redo => d.is_some_and(|d| d.ed.position() + 1 < d.ed.steps().len()),
            Film => d.is_some_and(|d| d.doc().anim.is_some()),
            Pages => d.is_some_and(|d| d.doc().book.is_some()),
            Need::Lapse => self.recorded(),
            Objects => self.in_vector() && d.is_some_and(|d| !d.objects.is_empty()),
            Drawing => self.in_vector() && self.board_here().is_some(),
            Several => d.is_some_and(|d| d.selected.len() > 2),
        }
    }

    pub fn key(&mut self, text: &str, shift: bool, ctrl: bool, alt: bool) -> bool {
        let Some(k) = chord(text, shift, ctrl, alt) else {
            return false;
        };
        if self.dialog.is_some() {
            return false;
        }
        let canvas = (self.studio() || self.workspace() == "develop") && self.d().is_some();
        if self.workspace() == "library" && self.library_key(&k) {
            return true;
        }
        if canvas {
            match k.as_str() {
                "Escape" => {
                    if self.global(|g| g.get_radial_open()) == Some(true) {
                        self.global(|g| g.set_radial_open(false));
                    } else {
                        self.escape();
                    }
                    return true;
                }
                "Enter" => {
                    self.tool_apply();
                    return true;
                }
                "Space" => {
                    self.hold_hand(true);
                    return true;
                }
                "Backspace" if self.pop_point() => return true,
                "Backspace" => {
                    self.command("clear");
                    return true;
                }
                _ => {}
            }
            let step = if shift { 10 } else { 1 };
            let by = match k.rsplit('+').next() {
                Some("Left") => Some((-step, 0)),
                Some("Right") => Some((step, 0)),
                Some("Up") => Some((0, -step)),
                Some("Down") => Some((0, step)),
                _ => None,
            };
            if let Some((x, y)) = by {
                self.nudge(x, y);
                return true;
            }
        }
        // The commands that share the keys of others come up only here.
        let shared = |c: &&Cmd| SAME_KEYS.iter().any(|s| s.0 == c.id);
        let mut fit = COMMANDS.iter().filter(|c| !c.id.is_empty() && self.keys_of(c) == k);
        let c = if canvas && self.in_vector() {
            fit.clone().find(shared).or(fit.next())
        } else {
            fit.find(|c| !shared(c))
        };
        if let Some(c) = c {
            // While editing points the Delete key is about those.
            let points = c.id == "vec-delete" && self.tool.id == "node" && self.takes("clear");
            let id = if points { "clear" } else { c.id };
            self.command(id);
            return true;
        }
        if canvas && self.studio() {
            // A letter picks its tool; pressed again, the next one with that letter.
            let ws = self.workspace();
            let fits = |t: &&tools::Tool| t.key == k && tools::fits(&ws, t.id);
            let same: Vec<&str> = tools::TOOLS.iter().filter(fits).map(|t| t.id).collect();
            if !same.is_empty() {
                let i = same
                    .iter()
                    .position(|t| *t == self.tool.id)
                    .map_or(0, |i| (i + 1) % same.len());
                self.set_tool(same[i]);
                return true;
            }
        }
        false
    }

    pub fn search(&mut self, text: &str) {
        let words: Vec<String> = text
            .replace("...", "…")
            .to_lowercase()
            .split_whitespace()
            .map(String::from)
            .collect();
        let fits = |label: &str, menu: &str| {
            let l = format!("{label} {menu}").to_lowercase();
            words.iter().all(|w| l.contains(w))
        };
        let only = self.palette_of;
        let mut v = Vec::new();
        if only.is_none() {
            v.extend(
                COMMANDS
                    .iter()
                    .filter(|c| !c.label.is_empty() && fits(c.label, c.menu))
                    .map(|c| MenuEntry {
                        checked: false,
                        ..self.entry(c)
                    }),
            );
        }
        for (id, label, menu) in dynamic(self) {
            let shown = match only {
                Some("adjust") => menu == "Adjust",
                Some(_) => menu == "Filter" || menu == "Styles",
                None => true,
            };
            if shown && fits(&label, menu) {
                v.push(MenuEntry {
                    enabled: self.can(&id),
                    id: id.into(),
                    label: label.into(),
                    shortcut: menu.into(),
                    ..Default::default()
                });
            }
        }
        // What cannot be used now goes last, what starts with the text first.
        let start = text.trim().to_lowercase();
        let ws = self.workspace();
        v.sort_by_key(|e| {
            let label = e.label.to_lowercase();
            let elsewhere = e.id.strip_prefix("tool-").is_some_and(|t| !tools::fits(&ws, t));
            (!e.enabled, label != start, !label.starts_with(&start), elsewhere)
        });
        self.global(|g| panels::sync(&g.get_palette(), v));
    }
    fn palette(&mut self, of: Option<&'static str>) {
        self.palette_of = of;
        self.global(|g| g.set_palette_open(true));
    }

    pub fn command(&mut self, id: &str) {
        if !self.can(id) {
            self.say("That is not possible here");
            return;
        }
        self.dirty.panels = true;
        if let Some((kind, i)) = id
            .split_once(':')
            .and_then(|(k, i)| Some((k, i.parse::<usize>().ok()?)))
        {
            match kind {
                "adjust" => self.add_adjustment(AdjustKind::ALL[i]),
                "filter" => self.add_effect(EffectKind::FILTERS[i]),
                "style" => self.add_effect(EffectKind::STYLES[i]),
                "plugin" => self.run_plugin(i),
                "model" => self.run_model(i),
                _ => {}
            }
            return;
        }
        if let Some(w) = id.strip_prefix("ws-") {
            self.set_workspace(w);
            return;
        }
        if let Some(t) = id.strip_prefix("tool-") {
            let dev = self.workspace() == "develop";
            if !dev {
                self.open_studio();
                if !tools::fits(&self.workspace(), t) {
                    self.set_workspace(if tools::fits("edit", t) { "edit" } else { "vector" });
                }
            }
            // The button also puts the tool away again.
            let t = if dev && self.tool.id == t { "hand" } else { t };
            self.set_tool(t);
            return;
        }
        if self.takes(id) {
            return self.edit_objects(id);
        }
        if self.code_command(id) || self.deliver_command(id) || self.shape_command(id) || self.exchange_command(id) {
            return;
        }
        if id.starts_with("vec-") || id.starts_with("node-") {
            return self.vector_command(id);
        }
        if id.starts_with("sheet-") {
            return self.sheet_command(id);
        }
        let layer = self.d().and_then(Doc::active);
        match id {
            "commands" => self.palette(None),
            "adjust-menu" => self.palette(Some("adjust")),
            "effect-menu" => self.palette(Some("effect")),

            "undo" => {
                self.tool_cancel();
                if let Some(d) = self.dm()
                    && !d.ed.undo()
                {
                    self.say("Nothing left to undo");
                }
            }
            "redo" => {
                self.tool_cancel();
                if let Some(d) = self.dm() {
                    d.ed.redo();
                }
            }
            "transform" => self.set_tool("transform"),
            "transform-numbers" => self.transform_numbers(),
            "swap-colors" => {
                let (f, b) = (self.fg, self.bg);
                self.bg = f;
                self.set_fg(b);
            }
            "default-colors" => {
                self.bg = [1.0; 3];
                self.set_fg([0.0; 3]);
            }
            "pick-foreground" => {
                let c = self.fg;
                self.pick_color("Foreground colour", c, |a, c, _| a.set_fg(c));
            }
            "clear" => self.clear(),
            "fill-foreground" => self.fill(self.fg),
            "fill-background" => self.fill(self.bg),
            "fill-surroundings" => self.fill_from_surroundings(),
            "stroke-selection" => self.stroke_selection(),

            "depth-8" => self.set_depth(Depth::U8),
            "depth-16" => self.set_depth(Depth::U16),
            "depth-32" => self.set_depth(Depth::F32),
            "profile-assign" => self.profile(false),
            "profile-convert" => self.profile(true),
            "resize" => self.resize(),
            "canvas-size" => self.canvas_size(),
            "crop-selection" => {
                let r = self.d().and_then(|d| d.doc().selection.as_ref().map(Plane::bounds));
                if let Some(r) = r {
                    self.exec(Command::Crop(r));
                    self.fit_view();
                }
            }
            "trim" | "reveal" => {
                let Some(d) = self.d() else { return };
                let doc = d.doc();
                let none = Rect::new(0, 0, 0, 0);
                let all = doc
                    .layers
                    .iter()
                    .filter(|l| l.visible && l.tiles().is_some())
                    .fold(none, |r, l| r.union(&edit::layer_bounds(l, doc.canvas())));
                let r = if id == "trim" {
                    all.intersect(&doc.canvas())
                } else {
                    all.union(&doc.canvas())
                };
                if r.is_empty() {
                    self.say("The picture is empty");
                } else if r != doc.canvas() {
                    self.exec(Command::Crop(r));
                    self.fit_view();
                }
            }
            "rotate-right" => self.turn(1),
            "rotate-half" => self.turn(2),
            "rotate-left" => self.turn(3),
            "rotate-by" => self.ask(
                "Turn by an angle",
                "Turn",
                vec![p::slider("a", "Degrees", 0.0, -180.0, 180.0, 0.0, 1)],
                |a, v| {
                    let Some(doc) = a.d().map(|d| d.doc().clone()) else {
                        return Ok(());
                    };
                    let m = Mat3::rotate(v.num("a") as f64);
                    let b = m.bounds(doc.canvas());
                    let m = Mat3::translate(-b.x0 as f64, -b.y0 as f64).then_after(&m);
                    a.exec(Command::WarpCanvas {
                        matrix: m,
                        width: b.width() as u32,
                        height: b.height() as u32,
                    });
                    a.fit_view();
                    Ok(())
                },
            ),
            "flip-h" | "flip-v" => drop(self.exec(Command::FlipCanvas {
                horizontal: id == "flip-h",
            })),
            "flatten" => drop(self.exec(Command::Flatten)),

            "layer-new" => {
                let l = Layer::new(self.free_layer_name("Layer"), LayerKind::Raster(TileMap::default()));
                self.exec(Command::Add {
                    layer: Box::new(l),
                    above: layer,
                });
            }
            "layer-fill" | "layer-gradient" => {
                let (f, b) = (self.to_doc(self.fg), self.to_doc(self.bg));
                let c = |c: [f32; 3]| [c[0], c[1], c[2], 1.0];
                let h = self.d().map_or(1.0, |d| d.doc().height as f32);
                let kind = if id == "layer-fill" {
                    LayerKind::Fill(c(f))
                } else {
                    LayerKind::Gradient(edit::linear_gradient([0.0, 0.0], [0.0, h], c(f), c(b), false))
                };
                let mut l = Layer::new(if id == "layer-fill" { "Colour" } else { "Gradient" }, kind);
                l.mask = self.d().and_then(|d| d.doc().selection.clone()).map(Mask::new);
                self.exec(Command::Add {
                    layer: Box::new(l),
                    above: layer,
                });
            }
            "layer-group" => {
                let ids = self.d().map(|d| d.selected.clone()).unwrap_or_default();
                self.exec(Command::Group(ids));
            }
            "layer-delete" => {
                let ids = self.d().map(|d| d.selected.clone()).unwrap_or_default();
                self.tool_cancel();
                self.exec(Command::Delete(ids));
            }
            "layer-copy" => self.layer_from_selection(false),
            "layer-cut" => self.layer_from_selection(true),
            "layer-ungroup" | "layer-duplicate" | "layer-up" | "layer-down" | "merge-down" | "rasterize"
            | "isolate" | "layer-flip-h" | "layer-flip-v" | "mask-delete" | "clip" | "mask-add" | "mask-hide" => {
                let Some(l) = layer else { return };
                self.tool_cancel();
                let clip = self.d().and_then(Doc::layer).is_some_and(|l| l.clip);
                let c = match id {
                    "layer-ungroup" => Command::Ungroup(l),
                    "layer-duplicate" => Command::Duplicate(l),
                    "layer-up" => Command::Shift(l, true),
                    "layer-down" => Command::Shift(l, false),
                    "merge-down" => Command::MergeDown(l),
                    "rasterize" => Command::Rasterize(l),
                    "isolate" => Command::Isolate(l),
                    "layer-flip-h" => Command::FlipLayer {
                        id: l,
                        horizontal: true,
                    },
                    "layer-flip-v" => Command::FlipLayer {
                        id: l,
                        horizontal: false,
                    },
                    "mask-delete" => Command::SetMask(l, None),
                    "clip" => Command::SetClip(l, !clip),
                    _ => {
                        let off = self.d().and_then(Doc::layer).map_or((0, 0), |l| l.offset);
                        let sel = self
                            .d()
                            .and_then(|d| d.doc().selection.clone().map(|s| (s, d.doc().canvas())));
                        let plane = match sel {
                            _ if id == "mask-hide" => Plane::default(),
                            None => Plane::solid(1.0),
                            Some((s, c)) => {
                                Plane::generate(c.offset(-off.0, -off.1), |x, y| s.get(x + off.0, y + off.1))
                            }
                        };
                        Command::SetMask(l, Some(Mask::new(plane)))
                    }
                };
                self.exec(c);
                if let Some(d) = self.dm().filter(|_| id.starts_with("mask-") && id != "mask-delete") {
                    d.mask_active = d.layer().is_some_and(|l| l.mask.is_some());
                }
            }
            "align-left" | "align-center" | "align-right" | "align-top" | "align-middle" | "align-bottom" => {
                self.align(id)
            }
            "spread-h" | "spread-v" => self.spread(id == "spread-v"),

            "select-all" => drop(self.exec(Command::Select {
                name: "Select all",
                plane: self.d().map(|d| select::rect(d.doc().canvas(), d.doc().canvas())),
            })),
            "deselect" => {
                self.files.last_selection = self.d().and_then(|d| d.doc().selection.clone());
                self.exec(Command::Select {
                    name: "Deselect",
                    plane: None,
                });
            }
            "reselect" => match self.files.last_selection.clone() {
                Some(s) => drop(self.exec(Command::Select {
                    name: "Reselect",
                    plane: Some(s),
                })),
                None => self.say("There was no selection before"),
            },
            "select-invert" => self.reshape("Invert selection", select::invert),
            "select-layer" => {
                let Some((d, l)) = self.d().and_then(|d| Some((d, d.layer()?))) else {
                    return;
                };
                let Some(t) = l.tiles().cloned() else {
                    return self.say("This layer has no pixels of its own");
                };
                let off = l.offset;
                let plane = Plane::generate(d.doc().canvas(), |x, y| t.get(x - off.0, y - off.1)[3]);
                self.exec(Command::Select {
                    name: "Contents of the layer",
                    plane: Some(plane),
                });
            }
            "select-color" => {
                let v = vec![
                    p::color("c", "Colour", self.fg),
                    p::slider("f", "Tolerance", 20.0, 1.0, 100.0, 20.0, 0),
                ];
                self.ask("Select a colour range", "Select", v, |a, v| {
                    let (c, f) = (a.to_doc(v.color("c")), v.num("f") / 100.0);
                    a.select_by("Colour range", move |r| select::color_range(r, c, f));
                    Ok(())
                });
            }
            "select-light" => {
                let v = vec![
                    p::slider("lo", "Darkest", 60.0, 0.0, 100.0, 60.0, 0),
                    p::slider("hi", "Brightest", 100.0, 0.0, 100.0, 100.0, 0),
                    p::slider("s", "Softness", 10.0, 0.0, 50.0, 10.0, 0),
                ];
                self.ask("Select by brightness", "Select", v, |a, v| {
                    let (lo, hi, s) = (v.num("lo") / 100.0, v.num("hi") / 100.0, v.num("s") / 100.0);
                    if lo > hi {
                        return Err("The darkest value must not be above the brightest".into());
                    }
                    a.select_by("Brightness range", move |r| select::luminosity(r, lo, hi, s));
                    Ok(())
                });
            }
            "select-feather" => self.reshape_by("Soften selection", select::feather),
            "select-smooth" => self.reshape_by("Smooth selection", select::smooth),
            "select-grow" => self.reshape_by("Grow selection", select::grow),
            "select-shrink" => self.reshape_by("Shrink selection", |p, c, r| select::grow(p, c, -r)),
            "select-border" => self.reshape_by("Selection border", band),
            "select-save" => self.ask(
                "Save selection",
                "Save",
                vec![p::text("name", "Name", "Selection")],
                |a, v| {
                    let n = v.text("name").trim().to_string();
                    if n.is_empty() {
                        return Err("Enter a name".into());
                    }
                    a.exec(Command::SaveSelection(n));
                    Ok(())
                },
            ),
            "quick-mask" => {
                self.tool.quick_mask = !self.tool.quick_mask;
                self.dirty.canvas = true;
                self.say(if self.tool.quick_mask {
                    "Paint with the brush to select, with the eraser to deselect; Q ends this"
                } else {
                    ""
                });
            }

            "zoom-in" | "zoom-out" | "zoom-100" => {
                let c = (self.size.0 * self.scale / 2.0, self.size.1 * self.scale / 2.0);
                if let Some(d) = self.dm() {
                    let k = match id {
                        "zoom-in" => 1.5,
                        "zoom-out" => 1.0 / 1.5,
                        _ => 1.0 / d.view.zoom,
                    };
                    d.view.zoom_at(c.0, c.1, k);
                }
                self.dirty.canvas = true;
                self.dirty.overlay = true;
            }
            "zoom-fit" => self.fit_view(),
            "view-straight" => {
                if let Some(d) = self.dm() {
                    d.view.angle = 0.0;
                }
                self.dirty.canvas = true;
            }
            "view-mirror" => {
                if let Some(d) = self.dm() {
                    d.view.mirror = !d.view.mirror;
                }
                self.dirty.canvas = true;
                self.dirty.overlay = true;
            }
            "view-grey" => {
                self.tool.grey = !self.tool.grey;
                self.look += 1;
                self.dirty.canvas = true;
            }
            "canvas-only" => {
                let full = self.global(|g| g.get_fullscreen()).unwrap_or(false);
                self.global(|g| g.set_fullscreen(!full));
                self.settings.panels = full;
                self.dirty.overlay = true;
                self.say("Shift+Tab brings everything back");
            }
            "quick-menu" => {
                let at = self.tool.at.unwrap_or((self.size.0 / 2.0, self.size.1 / 2.0));
                self.open_radial(at.0, at.1);
            }
            "paint-tools" => self.choose_tools(),
            "paint-layout" => self.arrange(),
            "before-after" => self.toggle_before(),
            "grid" => {
                self.tool.grid = !self.tool.grid;
                self.dirty.canvas = true;
            }
            "clipping" => {
                self.tool.clipping = !self.tool.clipping;
                self.dirty.canvas = true;
            }
            "rulers" | "snapping" | "panels" => {
                let s = &mut self.settings;
                let v = match id {
                    "rulers" => &mut s.rulers,
                    "panels" => &mut s.panels,
                    _ => &mut s.snapping,
                };
                *v = !*v;
                self.settings.save(&self.folders);
                self.dirty.overlay = true;
            }
            "guide-h" | "guide-v" => {
                if let Some(d) = self.dm() {
                    let c = d.view.center;
                    d.guides.push(if id == "guide-h" {
                        (true, c.1.round())
                    } else {
                        (false, c.0.round())
                    });
                }
                self.dirty.overlay = true;
                self.say("Move guides with the Move tool; drag one off the picture to remove it");
            }
            "guides-clear" => {
                if let Some(d) = self.dm() {
                    d.guides.clear();
                }
                self.dirty.overlay = true;
            }
            "proof" => self.proof_dialog(),
            "fullscreen" => drop(self.global(|g| g.set_fullscreen(!g.get_fullscreen()))),

            "snapshot" => {
                if let Some(d) = self.dm() {
                    let n = d.ed.snapshots.len() + 1;
                    d.ed.snapshot(format!("Snapshot {n}"));
                }
            }
            "to-studio" => self.open_studio(),
            "develop-copy" => {
                self.dev.copied = self.photo_spec().map(|s| s.settings);
                self.say("Develop settings copied");
            }
            "develop-paste" => match self.dev.copied.clone() {
                // The crop belongs to one photo.
                Some(c) => self.develop("Paste settings", true, |s| {
                    *s = yarumi_develop::Settings { crop: s.crop, ..c }
                }),
                None => self.say("Copy the settings of another photo first"),
            },
            "develop-reset" => self.develop_reset(),
            "preset-save" => self.save_preset(),
            "local-linear" | "local-radial" | "local-brush" => {
                if id == "local-brush" && !self.tool.extend_mask {
                    // Start a new mask; painting then adds to it.
                    let hardness = 0.4;
                    self.place_shape(
                        yarumi_develop::Shape::Brush {
                            dabs: Vec::new(),
                            hardness,
                        },
                        true,
                        true,
                    );
                }
                self.set_tool(id);
            }
            "local-range" => {
                let s = yarumi_develop::Shape::Range {
                    low: 0.5,
                    high: 1.0,
                    soft: 0.15,
                    hue: 0.0,
                    hue_width: 180.0,
                };
                self.place_shape(s, true, true);
            }
            "brush-larger" => self.brush_size(1.15),
            "brush-smaller" => self.brush_size(1.0 / 1.15),
            _ if id.starts_with("brush-") => self.brush_command(id),
            _ if id.starts_with("anim-") => self.film_command(id),
            _ if id.starts_with("page-") || id.starts_with("comic-") => self.page_command(id),
            "resize-hard" => self.resize_hard(),
            "lapse-on" => self.record(!self.recording()),
            "lapse-export" => self.export_lapse(),
            "shortcuts" => {
                self.page = "Shortcuts".into();
                self.set_workspace("settings");
            }
            "about" => {
                self.page = "About".into();
                self.set_workspace("settings");
            }
            "guide" => self.browse(&format!("{}#readme", env!("CARGO_PKG_REPOSITORY"))),
            "updates" => self.check_updates(),
            "data-folder" => {
                let d = self.folders.data.clone();
                self.browse(&d.to_string_lossy());
            }
            "import" => self.import_dialog(),
            "album-new" => self.new_album(),
            "backup-catalog" => self.backup_catalog(),
            _ if id.starts_with("convert-") => self.convert_command(id),
            _ if id.starts_with("merge-") => self.merge_command(&id[6..]),
            _ => self.file_command(id),
        }
    }

    pub fn browse(&mut self, what: &str) {
        if let Err(e) = open::that_detached(what) {
            self.fail(&format!("{what} could not be opened: {e}"));
        }
    }

    // ---- Layers and pixels --------------------------------------------------------------------------------------

    fn free_layer_name(&self, base: &str) -> String {
        let n = self.d().map_or(0, |d| {
            d.doc().walk().iter().filter(|(_, l)| l.name.starts_with(base)).count()
        });
        format!("{base} {}", n + 1)
    }

    fn add_adjustment(&mut self, kind: AdjustKind) {
        let above = self.d().and_then(Doc::active);
        let mut l = Layer::new(kind.label(), LayerKind::Adjustment(Adjustment::new(kind)));
        l.mask = self.d().and_then(|d| d.doc().selection.clone()).map(Mask::new);
        self.open_studio();
        self.exec(Command::Add {
            layer: Box::new(l),
            above,
        });
        if kind == AdjustKind::Lut {
            self.property("lut", 1.0, "", true);
        }
    }

    fn add_effect(&mut self, kind: EffectKind) {
        self.open_studio();
        let Some(l) = self.d().and_then(Doc::layer) else { return };
        if matches!(l.kind, LayerKind::Group(_) | LayerKind::Adjustment(_)) {
            self.say("Filters and styles go on layers with content");
            return;
        }
        let (id, mut list) = (l.id, l.effects.clone());
        list.push(Effect::new(kind));
        self.exec(Command::SetEffects(id, list));
        self.say("Its settings are in the Properties panel");
    }

    /// Copy (or cut) the selected pixels to a layer of their own; without a selection, the whole layer.
    pub fn layer_from_selection(&mut self, cut: bool) {
        let Some((d, l)) = self.d().and_then(|d| Some((d, d.layer()?))) else {
            return;
        };
        let (id, off) = (l.id, l.offset);
        let doc = d.doc().clone();
        let Some(sel) = &doc.selection else {
            self.exec(Command::Duplicate(id));
            return;
        };
        let Some(t) = l.tiles() else {
            self.say("This layer has no pixels of its own");
            return;
        };
        let area = sel.bounds().offset(-off.0, -off.1).intersect(&t.tile_bounds());
        let tiles = TileMap::generate(doc.depth, area, |x, y| {
            let c = t.get(x, y);
            [c[0], c[1], c[2], c[3] * sel.get(x + off.0, y + off.1)]
        });
        if tiles.bounds().is_empty() {
            self.say("The selection is empty on this layer");
            return;
        }
        let rest = if cut { edit::clear_pixels(&doc, id, sel) } else { None };
        let mut new = Layer::new(format!("{} part", l.name), LayerKind::Raster(tiles));
        new.offset = off;
        let Some(d) = self.dm() else { return };
        let mut made = None;
        d.ed.edit_live(|x| {
            if let (Some(rest), Some(l)) = (rest, x.layer_mut(id)) {
                l.kind = LayerKind::Raster(rest);
            }
            made = edit::apply(
                x,
                Command::Add {
                    layer: Box::new(new),
                    above: Some(id),
                },
            )
            .ok()
            .flatten();
            x.selection = None;
        });
        d.ed.commit(if cut { "Cut to new layer" } else { "Copy to new layer" });
        d.selected.clear();
        d.selected.extend(made);
        self.dirty.panels = true;
    }

    fn clear(&mut self) {
        let Some(d) = self.d() else { return };
        let Some(l) = d.layer() else { return };
        if d.doc().selection.is_none() {
            self.command("layer-delete");
            return;
        }
        if d.mask_active {
            return self.fill([0.0; 3]);
        }
        if l.locked {
            return self.say("This layer is locked");
        }
        let id = l.id;
        let area = self.area();
        match edit::clear_pixels(d.doc(), id, &area) {
            Some(tiles) => drop(self.exec(Command::SetPixels {
                id,
                name: "Clear",
                tiles,
            })),
            None => self.say("Only pixel layers can be cleared; rasterize this one first"),
        }
    }

    fn fill(&mut self, c: [f32; 3]) {
        let Some(d) = self.d() else { return };
        if let (true, Some(l)) = (d.mask_active, d.layer())
            && let Some(m) = &l.mask
        {
            let (area, off) = (self.area(), l.offset);
            let v = yarumi_document::blend::lum(c);
            let canvas = d.doc().canvas().offset(-off.0, -off.1);
            let mut m = m.clone();
            let n = yarumi_document::TILE as i32;
            let tiles = canvas.tiles().map(|c| {
                let mut t = m.plane.tile_f32(c);
                for (i, p) in t.iter_mut().enumerate() {
                    let k = area.get(c.0 * n + i as i32 % n + off.0, c.1 * n + i as i32 / n + off.1);
                    *p = *p * (1.0 - k) + v * k;
                }
                (c, t)
            });
            let tiles = tiles.collect();
            m.plane.set(tiles);
            let id = l.id;
            self.exec(Command::SetMask(id, Some(m)));
            return;
        }
        let c = self.to_doc(c);
        let Some(l) = d.layer() else { return };
        let id = l.id;
        if let LayerKind::Fill(_) = l.kind {
            self.exec(Command::SetFill(id, [c[0], c[1], c[2], 1.0]));
            return;
        }
        let area = self.area();
        match edit::fill_pixels(d.doc(), id, &area, |_, _| [c[0], c[1], c[2], 1.0]) {
            Some(tiles) => drop(self.exec(Command::SetPixels {
                id,
                name: "Fill",
                tiles,
            })),
            None => self.say("Only pixel layers can be filled; add one, or rasterize this one"),
        }
    }

    fn stroke_selection(&mut self) {
        let v = vec![
            p::slider("w", "Width", 4.0, 1.0, 200.0, 4.0, 0),
            p::color("c", "Colour", self.fg),
        ];
        self.ask("Draw along the selection", "Draw", v, |a, v| {
            let Some(doc) = a.d().map(|d| d.doc().clone()) else {
                return Ok(());
            };
            let Some(s) = &doc.selection else { return Ok(()) };
            let area = band(s, doc.canvas(), v.num("w"));
            let above = a.d().and_then(Doc::active);
            let c = a.to_doc(v.color("c"));
            let tiles = TileMap::generate(doc.depth, doc.canvas(), |x, y| [c[0], c[1], c[2], area.get(x, y)]);
            a.exec(Command::Add {
                layer: Box::new(Layer::new("Outline", LayerKind::Raster(tiles))),
                above,
            });
            Ok(())
        });
    }

    fn align(&mut self, how: &str) {
        let Some(d) = self.d() else { return };
        let doc = d.doc().clone();
        let boxes: Vec<(LayerId, Rect)> = d
            .selected
            .iter()
            .filter_map(|i| Some((*i, edit::layer_bounds(doc.layer(*i)?, doc.canvas()))))
            .filter(|b| !b.1.is_empty())
            .collect();
        // One layer aligns to the canvas or selection, several to each other.
        let to = match &boxes[..] {
            [] => return,
            [_] => doc.selection.as_ref().map_or(doc.canvas(), Plane::bounds),
            v => v.iter().skip(1).fold(v[0].1, |r, b| r.union(&b.1)),
        };
        let moves = boxes
            .into_iter()
            .map(|(id, b)| {
                let (dx, dy) = match how {
                    "align-left" => (to.x0 - b.x0, 0),
                    "align-right" => (to.x1 - b.x1, 0),
                    "align-center" => ((to.x0 + to.x1 - b.x0 - b.x1) / 2, 0),
                    "align-top" => (0, to.y0 - b.y0),
                    "align-bottom" => (0, to.y1 - b.y1),
                    _ => (0, (to.y0 + to.y1 - b.y0 - b.y1) / 2),
                };
                (id, dx, dy)
            })
            .collect();
        self.move_all("Align", moves);
    }
    fn spread(&mut self, down: bool) {
        let Some(d) = self.d() else { return };
        let doc = d.doc().clone();
        let mid = |r: &Rect| if down { r.y0 + r.y1 } else { r.x0 + r.x1 } as f64 / 2.0;
        let mut v: Vec<(LayerId, f64)> = d
            .selected
            .iter()
            .filter_map(|i| Some((*i, mid(&edit::layer_bounds(doc.layer(*i)?, doc.canvas())))))
            .collect();
        v.sort_by(|a, b| a.1.total_cmp(&b.1));
        let (Some(first), Some(last)) = (v.first().copied(), v.last().copied()) else {
            return;
        };
        let step = (last.1 - first.1) / (v.len() - 1).max(1) as f64;
        let moves = v
            .iter()
            .enumerate()
            .map(|(i, (id, at))| {
                let by = (first.1 + step * i as f64 - at).round() as i32;
                if down { (*id, 0, by) } else { (*id, by, 0) }
            })
            .collect();
        self.move_all("Spread", moves);
    }
    fn move_all(&mut self, name: &str, moves: Vec<(LayerId, i32, i32)>) {
        let Some(d) = self.dm() else { return };
        let mut error = None;
        d.ed.edit_live(|doc| {
            for (id, dx, dy) in moves {
                if let Err(e) = edit::apply(doc, Command::Move { id, dx, dy }) {
                    error = Some(e.to_string());
                }
            }
        });
        match error {
            None => d.ed.commit(name),
            Some(e) => {
                d.ed.cancel_live();
                self.fail(&e);
            }
        }
    }

    fn transform_numbers(&mut self) {
        let v = vec![
            p::slider("sx", "Width %", 100.0, 1.0, 400.0, 100.0, 1),
            p::slider("sy", "Height %", 100.0, 1.0, 400.0, 100.0, 1),
            p::slider("r", "Rotate", 0.0, -180.0, 180.0, 0.0, 1),
            p::slider("kx", "Skew across", 0.0, -80.0, 80.0, 0.0, 1),
            p::slider("ky", "Skew upright", 0.0, -80.0, 80.0, 0.0, 1),
            p::number("dx", "Move right", 0),
            p::number("dy", "Move down", 0),
        ];
        self.ask("Transform by numbers", "Apply", v, |a, v| {
            let Some(d) = a.d() else { return Ok(()) };
            let Some(l) = d.layer() else { return Ok(()) };
            let (id, b) = (l.id, edit::layer_bounds(l, d.doc().canvas()));
            let n = |k: &str| v.num(k) as f64;
            let m = Mat3::rotate(n("r"))
                .then_after(&Mat3::skew(n("kx"), n("ky")))
                .then_after(&Mat3::scale(n("sx") / 100.0, n("sy") / 100.0));
            let m = Mat3::translate(n("dx"), n("dy"))
                .then_after(&m.about((b.x0 + b.x1) as f64 / 2.0, (b.y0 + b.y1) as f64 / 2.0));
            a.exec(Command::Transform { id, matrix: m });
            Ok(())
        });
    }

    // ---- Selections ---------------------------------------------------------------------------------------------

    fn select_by(&mut self, name: &'static str, f: impl FnOnce(&yarumi_document::Raster) -> Plane + Send + 'static) {
        let Some(doc) = self.d().map(|d| d.seen()) else {
            return;
        };
        self.job(
            "Selecting",
            move |_| Ok(f(&yarumi_document::composite::flatten(&doc))),
            move |a, plane| a.select(name, plane, Combine::New),
        );
    }
    fn reshape(&mut self, name: &'static str, f: impl FnOnce(&Plane, Rect) -> Plane + Send + 'static) {
        let Some(doc) = self.d().map(|d| d.doc().clone()) else {
            return;
        };
        self.job(
            name,
            move |_| Ok(doc.selection.as_ref().map(|s| f(s, doc.canvas()))),
            move |a, plane| {
                a.exec(Command::Select {
                    name,
                    plane: plane.filter(|p| !p.is_empty()),
                });
            },
        );
    }
    fn reshape_by(&mut self, name: &'static str, f: fn(&Plane, Rect, f32) -> Plane) {
        self.ask(
            name,
            "OK",
            vec![p::slider("r", "Pixels", 5.0, 0.5, 250.0, 5.0, 1)],
            move |a, v| {
                let r = v.num("r");
                a.reshape(name, move |p, c| f(p, c, r));
                Ok(())
            },
        );
    }

    // ---- The whole picture --------------------------------------------------------------------------------------

    fn turn(&mut self, quarters: u8) {
        self.exec(Command::RotateCanvas(quarters));
        self.fit_view();
    }

    /// Apply a change that touches every stored colour, including those of text and shapes.
    fn recolored(
        &mut self,
        name: &'static str,
        f: impl FnOnce(&Document) -> Result<Document, String> + Send + 'static,
    ) {
        let Some(d) = self.d() else { return };
        let (uid, doc) = (d.uid, d.doc().clone());
        self.job(
            name,
            move |_| {
                let mut new = f(&doc)?;
                let k = yarumi_formats::color::Converter::new(&doc.color, &new.color, Rendering::RelativeColorimetric)
                    .map_err(|e| e.to_string())?;
                new.kit.recolor(&|c| k.color(c));
                let ids: Vec<LayerId> = new.walk().iter().map(|(_, l)| l.id).collect();
                for id in ids {
                    if let Some(LayerKind::Derived { source, .. }) = new.layer_mut(id).map(|l| &mut l.kind)
                        && source.kind != crate::develop::PHOTO
                    {
                        yarumi_vector::recolor(source, |c| k.color(c));
                    }
                }
                Ok(new)
            },
            move |a, new| {
                if a.d().is_some_and(|d| d.uid == uid) {
                    a.exec(Command::Converted {
                        space: new.color.clone(),
                        doc: Box::new(new),
                    });
                }
            },
        );
    }

    fn set_depth(&mut self, to: Depth) {
        let Some(now) = self.d().map(|d| d.doc().depth) else {
            return;
        };
        if now == to {
            return;
        }
        let go = move |a: &mut App| match (now == Depth::F32) != (to == Depth::F32) {
            false => drop(a.exec(Command::SetDepth(to))),
            // 32-bit documents are linear, the others are not.
            true => a.recolored("Changing the bit depth", move |doc| {
                let space = if to == Depth::F32 {
                    ColorSpace::LinearSrgb
                } else {
                    ColorSpace::Srgb
                };
                let mut doc = doc.clone();
                let err = |e: yarumi_document::EditError| e.to_string();
                if to == Depth::F32 {
                    edit::apply(&mut doc, Command::SetDepth(to)).map_err(err)?;
                }
                let mut doc =
                    convert_document(&doc, space, Rendering::RelativeColorimetric).map_err(|e| e.to_string())?;
                if to != Depth::F32 {
                    edit::apply(&mut doc, Command::SetDepth(to)).map_err(err)?;
                }
                Ok(doc)
            }),
        };
        if to.bytes_per_pixel() < now.bytes_per_pixel() {
            let t = format!(
                "This reduces every layer from {} to {}. Finer tones are lost; undo brings them back.",
                now.label(),
                to.label()
            );
            self.ask("Reduce the bit depth", "Reduce", vec![p::note(&t)], move |a, _| {
                go(a);
                Ok(())
            });
        } else {
            go(self);
        }
    }

    fn profile(&mut self, convert: bool) {
        let Some(doc) = self.d().map(|d| d.doc().clone()) else {
            return;
        };
        if doc.depth == Depth::F32 {
            return self.message(
                "Colour profile",
                "32-bit documents always use linear sRGB. Choose the profile when exporting.",
            );
        }
        let names: Vec<Named> = Named::ALL.into_iter().filter(|n| *n != Named::LinearSrgb).collect();
        let mut v = vec![
            p::note(&format!("Now: {}", describe(&doc.color))),
            p::choice("to", "Profile", names.iter().map(|n| n.label()).chain(["ICC file…"]), 0),
        ];
        if convert {
            v.push(p::choice(
                "intent",
                "Rendering",
                Rendering::ALL.iter().map(|r| r.label()),
                1,
            ));
            v.push(p::note("The look stays the same; the stored numbers change."));
        } else {
            v.push(p::note(
                "The stored numbers stay the same; the look changes. Use this when a picture was tagged wrongly.",
            ));
        }
        let title = if convert {
            "Convert to profile"
        } else {
            "Assign profile"
        };
        self.ask(title, "OK", v, move |a, v| {
            let intent = Rendering::ALL[v.index("intent").min(Rendering::ALL.len() - 1)];
            let apply = move |a: &mut App, space: ColorSpace| {
                if convert {
                    a.recolored("Converting colours", move |d| {
                        convert_document(d, space, intent).map_err(|e| e.to_string())
                    });
                } else {
                    a.exec(Command::AssignProfile(space));
                }
            };
            match names.get(v.index("to")) {
                Some(n) => apply(a, n.space().map_err(|e| e.to_string())?),
                None => a.pick_profile(move |a, icc| apply(a, ColorSpace::Icc(icc.into()))),
            }
            Ok(())
        });
    }

    /// Ask for an ICC file and check that it can be used.
    pub fn pick_profile(&mut self, then: impl FnOnce(&mut App, Vec<u8>) + 'static) {
        self.pick_files(
            "Choose a colour profile",
            &[("ICC profiles", &["icc", "icm"])],
            false,
            |a, f| {
                let r = std::fs::read(&f[0]).map_err(|e| e.to_string());
                match r.and_then(|d| yarumi_formats::color::usable_rgb(&d).map_err(String::from).map(|_| d)) {
                    Ok(d) => then(a, d),
                    Err(e) => a.fail(&format!("{} cannot be used: {e}", f[0].display())),
                }
            },
        );
    }

    fn proof_dialog(&mut self) {
        if self.proof.take().is_some() {
            self.look += 1;
            self.dirty.canvas = true;
            return self.say("Soft proof off");
        }
        let v = vec![
            p::note(
                "Shows on screen how the picture will look in another colour space. The picture itself is not changed.",
            ),
            p::choice(
                "to",
                "Simulate",
                Named::ALL.iter().map(|n| n.label()).chain(["ICC file…"]),
                0,
            ),
            p::choice("intent", "Rendering", Rendering::ALL.iter().map(|r| r.label()), 1),
            p::toggle("gamut", "Mark colours that do not fit", false),
        ];
        self.ask("Soft proof", "Show", v, |a, v| {
            let intent = Rendering::ALL[v.index("intent").min(Rendering::ALL.len() - 1)];
            let gamut = v.on("gamut");
            let set = move |a: &mut App, icc: Vec<u8>| {
                a.proof = Some((icc, intent, gamut));
                a.look += 1;
                a.dirty.canvas = true;
                a.dirty.panels = true;
            };
            match Named::ALL.get(v.index("to")) {
                Some(n) => set(
                    a,
                    n.profile()
                        .map_err(|e| e.to_string())?
                        .icc()
                        .map_err(|e| e.to_string())?,
                ),
                None => a.pick_profile(set),
            }
            Ok(())
        });
    }

    fn resize(&mut self) {
        let Some(doc) = self.d().map(|d| d.doc().clone()) else {
            return;
        };
        if App::photo_only(&doc) {
            return self.message(
                "Image size",
                "A developed photo keeps its full size. Choose the size when exporting, or rasterize the layer first.",
            );
        }
        let (w, h) = (doc.width, doc.height);
        let v = vec![
            p::note(&format!("Now {w} × {h} pixels")),
            p::number("w", "Width", w),
            p::number("h", "Height", h),
            p::toggle("keep", "Keep proportions", true),
            p::number("dpi", "Pixels per inch", doc.dpi),
        ];
        let d = Dialog::new("Image size", "Resize", v, move |a, v| {
            let (nw, nh) = size(v)?;
            if (nw, nh) != (w, h) {
                a.exec(Command::ResizeImage(nw, nh));
                a.fit_view();
            }
            if v.num("dpi") >= 1.0 && a.d().is_some_and(|d| d.doc().dpi != v.num("dpi")) {
                a.exec(Command::SetDpi(v.num("dpi")));
            }
            Ok(())
        })
        .changing(move |_, id, v| {
            let mut n = v.0.to_vec();
            if v.on("keep") && (id == "w" || id == "h") {
                let (of, to, k) = if id == "w" {
                    ("w", 2, h as f64 / w as f64)
                } else {
                    ("h", 1, w as f64 / h as f64)
                };
                let s = (v.num(of) as f64 * k).round().max(1.0);
                (n[to].value, n[to].text) = (s as f32, format!("{s}").into());
            }
            Some(n)
        });
        self.show(d);
    }

    fn canvas_size(&mut self) {
        let Some(doc) = self.d().map(|d| d.doc().clone()) else {
            return;
        };
        let spots = [
            "Top left",
            "Top",
            "Top right",
            "Left",
            "Centre",
            "Right",
            "Bottom left",
            "Bottom",
            "Bottom right",
        ];
        let v = vec![
            p::number("w", "Width", doc.width),
            p::number("h", "Height", doc.height),
            p::choice("at", "Keep in place", spots, 4),
        ];
        self.ask("Canvas size", "OK", v, move |a, v| {
            let (w, h) = size(v)?;
            let (fx, fy) = ((v.index("at") % 3) as i64, (v.index("at") / 3) as i64);
            let x = ((doc.width as i64 - w as i64) * fx / 2) as i32;
            let y = ((doc.height as i64 - h as i64) * fy / 2) as i32;
            a.exec(Command::Crop(Rect::new(x, y, x + w as i32, y + h as i32)));
            a.fit_view();
            Ok(())
        });
    }
}

/// Width and height typed into a dialog.
pub fn size(v: &p::Values) -> Result<(u32, u32), String> {
    let max = yarumi_document::layer::MAX_EDGE as f32;
    let (w, h) = (v.num("w").round(), v.num("h").round());
    if !(w >= 1.0 && h >= 1.0 && w <= max && h <= max) {
        return Err(format!("Width and height must be between 1 and {max} pixels"));
    }
    Ok((w as u32, h as u32))
}

/// A band of the given width along the edge of a selection.
fn band(p: &Plane, canvas: Rect, width: f32) -> Plane {
    let (big, small) = (
        select::grow(p, canvas, width / 2.0),
        select::grow(p, canvas, -width / 2.0),
    );
    select::combine(Some(&big), small, Combine::Subtract, canvas)
}

pub fn connect(ui: &yarumi_ui::MainWindow) {
    use crate::state::{ask, with};
    let g = ui.global::<yarumi_ui::App>();
    g.on_command(|id| with(|a| a.command(&id)));
    g.on_key(|t, s, c, a| ask(|x| x.key(&t, s, c, a)));
    g.on_key_up(|t| {
        if t == " " {
            with(|a| a.hold_hand(false));
        }
    });
    g.on_palette_search(|t| with(|a| a.search(&t)));
    g.on_param(|scope, id, v, t, done| {
        with(|a| {
            if a.letters_param(&id, v, &t) {
                return;
            }
            if id.starts_with("fold-") {
                if !a.open_groups.remove(id.as_str()) {
                    a.open_groups.insert(id.into());
                }
                a.dirty.panels = true;
                return;
            }
            // Only colour fields in panels send "pick"; each scope opens its own picker.
            match scope.as_str() {
                "layer" => a.layer_param(&id, v, done),
                "prop" => a.property(&id, v, &t, done),
                "object" => a.object_param(&id, v, &t, done),
                "brushes" => a.brush_filter_param(&id, &t),
                "brush" => a.brush_param(&id, v, &t),
                "colour" => a.colour_param(&id, v, &t, done),
                "assets" => a.asset_param(&id, v, &t, done),
                "guides" => a.guide_param(&id, v, done),
                "studio" => a.studio_side(&id, v, &t, done),
                "film" => a.film_param(&id, v, &t, done),
                "pages" => a.page_param(&id, v),
                "board" => a.board_param(&id, v, done),
                "radial" => a.radial_param(&id),
                "source" => a.code_param(&id, v, &t),
                "tool" => a.tool_param(&id, v, &t),
                "dialog" => a.dialog_param(&id, v, &t, done),
                "develop" => a.develop_param(&id, v, &t, done),
                "local" => a.local_param(&id, v, done),
                "filter" => a.filter_param(&id, v, &t),
                "photo" => a.photo_param(&id, v, &t),
                "convert" => a.convert_param(&id, v, &t),
                "settings" => a.setting(&id, v, &t, done),
                s => tracing::error!("unknown panel {s}"),
            }
        })
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keys_are_unique_and_written_alike() {
        let mut seen = std::collections::HashMap::new();
        for c in COMMANDS.iter().filter(|c| !c.keys.is_empty()) {
            assert_eq!(seen.insert(tidy(c.keys), c.id), None, "{} is used twice", c.keys);
        }
        // No single letter belongs to both a command and a tool.
        for t in tools::TOOLS.iter().filter(|t| !t.key.is_empty()) {
            assert!(!seen.contains_key(t.key), "{} is a tool and a command", t.key);
        }
        let mut ids: Vec<_> = COMMANDS.iter().filter(|c| !c.id.is_empty()).map(|c| c.id).collect();
        ids.sort();
        let n = ids.len();
        ids.dedup();
        assert_eq!(n, ids.len());
    }

    #[test]
    fn chords() {
        assert_eq!(chord("s", true, true, false).as_deref(), Some("Ctrl+Shift+S"));
        assert_eq!(chord("+", true, true, false).as_deref(), Some("Ctrl++"));
        assert_eq!(chord("[", false, true, true).as_deref(), Some("["));
        assert_eq!(chord("", false, false, false), None);
        assert_eq!(tidy("ctrl + shift + s"), "Ctrl+Shift+S");
        assert_eq!(tidy("Ctrl++"), "Ctrl++");
        assert_eq!(tidy("Shift+F6"), "Shift+F6");
        let del: slint::SharedString = Key::Delete.into();
        assert_eq!(chord(&del, false, false, false).as_deref(), Some("Delete"));
    }
}
