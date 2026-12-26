//! What the panels show, and what their controls do.

use crate::params::{self as p, Param, from_hex};
use crate::state::{App, Doc, image};
use crate::{commands, tools};
use rayon::prelude::*;
use slint::{Image, Model, ModelRc, VecModel};
use std::hash::{Hash, Hasher};
use std::sync::Arc;
use yarumi_document::composite::Compositor;
use yarumi_document::edit::linear_to_srgb;
use yarumi_document::effects::Effect;
use yarumi_document::layer::{Gradient, GradientShape, Source};
use yarumi_document::{
    AdjustKind, BlendMode, Command, Document, Layer, LayerId, LayerKind, Mask, TILE, adjust, select,
};
use yarumi_gpu::view::DisplayLut;
use yarumi_ui::{LayerRow, SideRow, Tab};
use yarumi_vector::shape::{Figure, ShapeSpec};
use yarumi_vector::text::{Align, TextSpec};
use yarumi_vector::{Paint, SHAPE, Stroke, TEXT};

/// Make a list equal to `new`, touching only rows that differ: replacing the list would interrupt a drag.
pub fn sync<T: Clone + PartialEq + 'static>(m: &ModelRc<T>, new: Vec<T>) {
    let Some(v) = m.as_any().downcast_ref::<VecModel<T>>() else {
        tracing::error!("a list was not set up");
        return;
    };
    let keep = new.len().min(v.row_count());
    while v.row_count() > new.len() {
        v.remove(v.row_count() - 1);
    }
    for (i, n) in new.into_iter().enumerate() {
        if i >= keep {
            v.push(n);
        } else if v.row_data(i).as_ref() != Some(&n) {
            v.set_row_data(i, n);
        }
    }
}

pub fn install(g: &yarumi_ui::App) {
    fn m<T: Clone + 'static>() -> ModelRc<T> {
        ModelRc::new(VecModel::default())
    }
    g.set_menus(m());
    g.set_labels(m());
    g.set_ruler_x(m());
    g.set_ruler_y(m());
    g.set_tabs(m());
    g.set_tools(m());
    g.set_tool_params(m());
    g.set_layers(m());
    g.set_layer_params(m());
    g.set_properties(m());
    g.set_objects(m());
    g.set_object_params(m());
    g.set_history(m());
    g.set_channels(m());
    g.set_snapshots(m());
    g.set_swatches(m());
    g.set_dialog_params(m());
    g.set_palette(m());
    g.set_recent(m());
    g.set_recovered(m());
    g.set_places(m());
    g.set_strip(m());
    g.set_library_params(m());
    g.set_filter_params(m());
    g.set_order_params(m());
    g.set_develop_params(m());
    g.set_presets(m());
    g.set_local_masks(m());
    g.set_local_params(m());
    g.set_queue(m());
    g.set_convert_params(m());
    g.set_settings_pages(m());
    g.set_settings_params(m());
    g.set_brush_filter(m());
    g.set_brushes(m());
    g.set_brush_params(m());
    g.set_colour_params(m());
    g.set_guide_params(m());
    g.set_board_params(m());
    g.set_studio_params(m());
    g.set_film_params(m());
    g.set_tracks(m());
    g.set_page_params(m());
    g.set_pages(m());
    g.set_board(m());
    g.set_radial(m());
}

pub fn refresh(a: &mut App) {
    if let Some(d) = a.dm() {
        d.check_selection();
    }
    let ws = a.workspace();
    let studio = a.studio();
    if ws == "paint" {
        a.paint_panels();
    }
    let shown = a.settings.paint_tools.clone();
    let tool_rows = tools::rows(|t| tools::fits(&ws, t) && (ws != "paint" || tools::shown_in_paint(&shown, t)));
    if ws == "vector" {
        let (rows, (title, params)) = (a.object_rows(), a.object_params());
        a.global(|g| {
            sync(&g.get_objects(), rows);
            sync(&g.get_object_params(), params);
            g.set_object_title(title.into());
        });
    }
    let layers = if studio { layer_rows(a) } else { Vec::new() };
    let layer_params = if studio { layer_params(a) } else { Vec::new() };
    let (title, props) = if studio { properties(a) } else { Default::default() };
    let tool_params = tools::params(a);
    let menus = commands::menus(a);
    let tabs: Vec<Tab> = a
        .docs
        .iter()
        .map(|d| Tab {
            title: d.name.as_str().into(),
            modified: d.ed.is_modified(),
        })
        .collect();
    let (dev, masks, local) = if ws == "develop" {
        (a.develop_params(), a.mask_rows(), a.local_params())
    } else {
        Default::default()
    };
    let presets = if ws == "develop" { a.preset_rows() } else { Vec::new() };
    let side = |id: usize, label: &str, count: &str, selected| SideRow {
        id: id.to_string().into(),
        label: label.into(),
        count: count.into(),
        selected,
        ..Default::default()
    };
    let (mut history, mut pos, mut snaps, mut channels) = (Vec::new(), 0, Vec::new(), Vec::new());
    let mut info = String::new();
    if let Some(d) = a.d() {
        history = d.ed.steps().iter().map(|s| s.name.as_str().into()).collect();
        pos = d.ed.position() as i32;
        snaps =
            d.ed.snapshots
                .iter()
                .enumerate()
                .map(|(i, s)| side(i, &s.0, "", false))
                .collect();
        for (i, n) in ["Red", "Green", "Blue", "Transparency"].iter().enumerate() {
            channels.push(side(i, n, "as selection", false));
        }
        if !d.doc().saved_selections.is_empty() {
            channels.push(SideRow {
                label: "SAVED SELECTIONS".into(),
                header: true,
                ..Default::default()
            });
        }
        channels.extend(
            d.doc()
                .saved_selections
                .iter()
                .enumerate()
                .map(|(i, s)| side(i + 10, &s.0, "", false)),
        );
        let doc = d.doc();
        info = format!(
            "{} × {}  ·  {}  ·  {}",
            doc.width,
            doc.height,
            doc.depth.label(),
            yarumi_formats::color::describe(&doc.color)
        );
    }
    let can = a.photo_layer().is_some();
    if ws == "library" {
        a.lib_panels();
    }
    if ws == "convert" {
        a.convert_panels();
    }
    if ws == "settings" {
        a.settings_panels();
    }
    if ws == "home" {
        a.home_panels();
    }
    let (fg, bg, hsv) = (a.fg, a.bg, a.hsv);
    let swatches = a.settings.swatches.iter().map(|c| p::to_color(*c)).collect();
    let (has, tool) = (a.d().is_some(), a.tool.id.clone());
    let (rulers, panels) = (a.settings.rulers, a.settings.panels);
    let tab = a.cur as i32;
    a.global(|g| {
        if let Some(m) = menus {
            sync(&g.get_menus(), m);
        }
        sync(&g.get_tabs(), tabs);
        g.set_tab(tab);
        g.set_has_document(has);
        g.set_rulers(rulers);
        g.set_panels(panels);
        g.set_tool(tool.into());
        sync(&g.get_tools(), tool_rows);
        sync(&g.get_tool_params(), tool_params);
        sync(&g.get_layers(), layers);
        sync(&g.get_layer_params(), layer_params);
        g.set_properties_title(title.into());
        sync(&g.get_properties(), props);
        sync(&g.get_history(), history);
        g.set_history_pos(pos);
        sync(&g.get_snapshots(), snaps);
        sync(&g.get_channels(), channels);
        g.set_can_develop(can);
        sync(&g.get_develop_params(), dev);
        sync(&g.get_local_masks(), masks);
        sync(&g.get_local_params(), local);
        sync(&g.get_presets(), presets);
        g.set_doc_info(info.into());
        g.set_foreground(p::to_color(fg));
        g.set_background(p::to_color(bg));
        g.set_hue(hsv[0]);
        g.set_sat(hsv[1]);
        g.set_val(hsv[2]);
        g.set_hex(p::to_hex(fg).into());
        sync(&g.get_swatches(), swatches);
        g.set_develop_note(
            if has {
                "Only photos opened for developing have these controls. Layers of this document are edited in the Image Studio."
            } else {
                "Open a picture or a camera RAW file, or pick one in the library."
            }
            .into(),
        );
    });
}

// ---- Layers ---------------------------------------------------------------------------------------------------

fn kind_of(l: &Layer) -> &'static str {
    match &l.kind {
        LayerKind::Raster(_) => "raster",
        LayerKind::Fill(_) => "fill",
        LayerKind::Gradient(_) => "gradient",
        LayerKind::Adjustment(_) => "adjustment",
        LayerKind::Group(_) => "group",
        LayerKind::Derived { .. } => "derived",
    }
}

/// A 28-pixel picture of a layer or its mask, sampled from its tiles.
fn thumb(doc: &Document, l: &Layer, lut: Option<&DisplayLut>, mask: bool) -> Image {
    let n = 28usize;
    let e = doc.width.max(doc.height) as f64 / n as f64;
    let (ox, oy) = (
        (doc.width as f64 - e * n as f64) / 2.0,
        (doc.height as f64 - e * n as f64) / 2.0,
    );
    let mut px = Vec::with_capacity(n * n * 4);
    for i in 0..n * n {
        let x = (ox + (i % n) as f64 * e + e / 2.0) as i32;
        let y = (oy + (i / n) as f64 * e + e / 2.0) as i32;
        if !doc.canvas().contains(x, y) {
            px.extend([0u8; 4]);
            continue;
        }
        let (lx, ly) = (x - l.offset.0, y - l.offset.1);
        if mask {
            let v = l.mask.as_ref().map_or(0.0, |m| m.plane.get(lx, ly));
            let v = (v * 255.0) as u8;
            px.extend([v, v, v, 255]);
            continue;
        }
        let c = match &l.kind {
            LayerKind::Fill(c) => *c,
            LayerKind::Gradient(g) => g.eval(x as f32, y as f32),
            _ => l.tiles().map_or([0.0; 4], |t| t.get(lx, ly)),
        };
        let s = lut.map_or([c[0], c[1], c[2]], |t| {
            yarumi_gpu::software::show(t, [c[0], c[1], c[2]])
        });
        px.extend([s[0], s[1], s[2], c[3]].map(|v| (v.clamp(0.0, 1.0) * 255.0 + 0.5) as u8));
    }
    image(&px, n as u32, n as u32)
}

fn layer_rows(a: &mut App) -> Vec<LayerRow> {
    let Some(d) = a.docs.get(a.cur) else { return Vec::new() };
    let doc = d.doc().clone();
    let lut = d.lut.as_ref().map(|l| &l.2);
    let mut out = Vec::new();
    let mut hidden_below: Option<usize> = None;
    let mut keep = std::collections::BTreeSet::new();
    let away = App::other_pages(&doc);
    for (level, l) in doc.walk() {
        if hidden_below.is_some_and(|h| level > h) {
            continue;
        }
        hidden_below = None;
        if away.contains(&l.id) {
            hidden_below = Some(level);
            continue;
        }
        let open = !d.folded.contains(&l.id);
        if !open {
            hidden_below = Some(level);
        }
        let mut pic = |mask: bool| {
            // A tile's number changes with its contents.
            let mut h = std::hash::DefaultHasher::new();
            (
                l.offset,
                doc.width,
                doc.height,
                l.mask.as_ref().map(|m| m.plane.outside),
            )
                .hash(&mut h);
            if mask {
                l.mask
                    .iter()
                    .flat_map(|m| m.plane.tiles.iter())
                    .for_each(|(c, t)| (c, t.id).hash(&mut h));
            } else {
                l.tiles()
                    .iter()
                    .flat_map(|t| t.tiles.iter())
                    .for_each(|(c, t)| (c, t.id).hash(&mut h));
            }
            let stamp = h.finish();
            let key = (d.uid, l.id, mask);
            keep.insert(key);
            match a.thumbs.get(&key) {
                Some((s, i)) if *s == stamp && (mask || l.tiles().is_some()) => i.clone(),
                _ => {
                    let i = thumb(&doc, l, lut, mask);
                    a.thumbs.insert(key, (stamp, i.clone()));
                    i
                }
            }
        };
        let kind = kind_of(l);
        let what = match &l.kind {
            LayerKind::Derived { source, .. } => source.kind.clone(),
            LayerKind::Adjustment(x) => x.kind.label().to_lowercase(),
            k => match k {
                LayerKind::Raster(_) => "pixels".into(),
                _ => kind.into(),
            },
        };
        let mut info = what;
        if l.blend != BlendMode::Normal {
            info += &format!(", {}", l.blend.label().to_lowercase());
        }
        if l.opacity < 0.995 {
            info += &format!(", {:.0} %", l.opacity * 100.0);
        }
        out.push(LayerRow {
            id: l.id as i32,
            name: l.name.as_str().into(),
            kind: kind.into(),
            info: info.into(),
            level: level as i32,
            visible: l.visible,
            locked: l.locked,
            selected: d.selected.contains(&l.id),
            clip: l.clip,
            fx: !l.effects.is_empty(),
            open,
            thumb: if ["group", "adjustment"].contains(&kind) {
                Image::default()
            } else {
                pic(false)
            },
            has_mask: l.mask.is_some(),
            mask_enabled: l.mask.as_ref().is_some_and(|m| m.enabled),
            mask_active: d.mask_active && d.active() == Some(l.id),
            mask_thumb: if l.mask.is_some() { pic(true) } else { Image::default() },
        });
    }
    let uid = d.uid;
    a.thumbs.retain(|k, _| k.0 != uid || keep.contains(k));
    out
}

fn layer_params(a: &App) -> Vec<Param> {
    let Some(l) = a.d().and_then(Doc::layer) else {
        return Vec::new();
    };
    let i = BlendMode::ALL.iter().position(|b| *b == l.blend).unwrap_or(0);
    vec![
        p::choice("blend", "Blend", BlendMode::ALL.iter().map(|b| b.label()), i),
        p::percent("opacity", "Opacity", l.opacity),
        p::toggle("clip", "Clip to the layer below", l.clip),
    ]
}

impl App {
    pub fn layer_param(&mut self, id: &str, v: f32, done: bool) {
        let Some(l) = self.d().and_then(Doc::active) else {
            return;
        };
        match id {
            "blend" => {
                self.exec(Command::SetBlend(
                    l,
                    BlendMode::ALL[(v as usize).min(BlendMode::ALL.len() - 1)],
                ));
            }
            "opacity" => self.exec_merged(Command::SetOpacity(l, v / 100.0), &format!("opacity{l}"), done),
            "clip" => {
                self.exec(Command::SetClip(l, v > 0.5));
            }
            _ => {}
        }
    }

    pub fn layer_action(&mut self, what: &str, id: i32, extra: i32) {
        let id = id as LayerId;
        if !what.starts_with("select") {
            self.tool_cancel();
        }
        self.dirty.panels = true;
        let Some(d) = self.dm() else { return };
        let Some(l) = d.doc().layer(id) else { return };
        let (visible, locked, has_mask) = (l.visible, l.locked, l.mask.is_some());
        let alone = d.selected == [id];
        match what {
            "select" | "select-add" => {
                if what == "select" && alone {
                    return;
                }
                self.tool_cancel();
                let Some(d) = self.dm() else { return };
                d.mask_active = false;
                if what == "select-add" {
                    match d.selected.iter().position(|s| *s == id) {
                        Some(i) if d.selected.len() > 1 => drop(d.selected.remove(i)),
                        Some(_) => {}
                        None => d.selected.push(id),
                    }
                } else if extra == 1
                    && let Some(from) = d.active()
                {
                    // Everything between the last selected layer and this one.
                    let order: Vec<LayerId> = d.doc().walk().iter().map(|(_, l)| l.id).collect();
                    let at = |i| order.iter().position(|o| *o == i).unwrap_or(0);
                    let (a, b) = (at(from).min(at(id)), at(from).max(at(id)));
                    d.selected = order[a..=b].iter().copied().filter(|o| *o != id).chain([id]).collect();
                } else {
                    d.selected = vec![id];
                }
            }
            "visible" => drop(self.exec(Command::SetVisible(id, !visible))),
            "lock" => drop(self.exec(Command::SetLocked(id, !locked))),
            "fold" => {
                if !d.folded.remove(&id) {
                    d.folded.insert(id);
                }
            }
            "mask" | "pixels" => {
                d.selected = vec![id];
                d.mask_active = what == "mask" && has_mask;
            }
            "drop" => {
                // Rows hidden in closed groups are not counted by the panel.
                let rows = layer_rows(self);
                let Some(d) = self.d() else { return };
                let to = extra.clamp(0, rows.len() as i32) as usize;
                let from = rows.iter().position(|r| r.id as LayerId == id).unwrap_or(0);
                let (target, place) = match rows.get(to) {
                    Some(r) if r.kind == "group" && r.open && to != from => {
                        (r.id, yarumi_document::edit::Place::Inside)
                    }
                    Some(r) => (
                        r.id,
                        if to < from {
                            yarumi_document::edit::Place::Above
                        } else {
                            yarumi_document::edit::Place::Below
                        },
                    ),
                    None => match d.doc().layers.first() {
                        Some(l) => (l.id as i32, yarumi_document::edit::Place::Below),
                        None => return,
                    },
                };
                if target as LayerId != id {
                    self.exec(Command::Reorder {
                        id,
                        target: target as LayerId,
                        place,
                    });
                }
            }
            _ => {}
        }
    }

    pub fn side_action(&mut self, list: &str, id: &str, what: &str) {
        let n: usize = id.parse().unwrap_or(0);
        self.dirty.panels = true;
        match (list, what) {
            ("pages", _) => self.go_page(n),
            ("channels", "click") if n < 10 => {
                let Some(d) = self.d() else { return };
                let doc = d.doc().clone();
                self.job(
                    "Reading the channel",
                    move |_| Ok(select::channel(&yarumi_document::composite::flatten(&doc), n)),
                    |a, plane| {
                        a.exec(Command::Select {
                            name: "Channel as selection",
                            plane: Some(plane),
                        });
                    },
                );
            }
            ("channels", "click") => drop(self.exec(Command::LoadSelection(n - 10))),
            ("channels", "menu") if n >= 10 => drop(self.exec(Command::DeleteSelection(n - 10))),
            ("snapshots", "click") => {
                if let Some(d) = self.dm() {
                    d.ed.restore(n);
                }
            }
            ("snapshots", "menu") => {
                if let Some(d) = self.dm().filter(|d| n < d.ed.snapshots.len()) {
                    d.ed.snapshots.remove(n);
                }
            }
            ("presets", "click") => self.apply_preset(n),
            ("presets", "menu") => {
                if let Some(f) = self.dev.presets.get(n).and_then(|x| x.file.clone()) {
                    let q = format!(
                        "Delete the preset \"{}\"? Photos that use it keep their settings.",
                        self.dev.presets[n].name
                    );
                    self.show(
                        crate::dialogs::Dialog::new("Delete preset", "Delete", vec![p::note(&q)], move |a, _| {
                            std::fs::remove_file(&f).map_err(|e| e.to_string())?;
                            a.dev.presets = crate::develop::load_presets(&a.folders.dir("presets"));
                            a.dirty.panels = true;
                            Ok(())
                        })
                        .danger(),
                    );
                }
            }
            ("masks", "click") => {
                self.dev.local = n;
                if self.dev.show_mask {
                    self.refresh_sources();
                }
                self.dirty.overlay = true;
            }
            ("settings", "click") => {
                self.page = id.into();
                self.page_search.clear();
            }
            ("places", _) => self.lib_place(id, what),
            ("queue", "menu") => self.convert_remove(n),
            _ => {}
        }
    }
}

// ---- Properties -----------------------------------------------------------------------------------------------

fn decimals(min: f32, max: f32) -> i32 {
    if max - min <= 12.0 { 2 } else { 0 }
}

fn rgb(c: [f32; 4]) -> [f32; 3] {
    [c[0], c[1], c[2]]
}

/// A spec stored in a derived layer.
fn spec<T: serde::de::DeserializeOwned>(s: &Source) -> Option<T> {
    serde_json::from_value(s.spec.clone()).ok()
}

fn paint_params(a: &App, v: &mut Vec<Param>, fill: Option<&Paint>, optional: bool) {
    if optional {
        v.push(p::toggle("fill", "Fill", fill.is_some()));
    }
    match fill {
        Some(Paint::Solid(c)) => {
            v.push(p::color("color", "Colour", a.doc_to_screen(rgb(*c))));
            v.push(p::toggle("gradient", "Gradient", false));
        }
        Some(Paint::Gradient { start, end, angle }) => {
            v.push(p::color("color", "From", a.doc_to_screen(rgb(*start))));
            v.push(p::color("color2", "To", a.doc_to_screen(rgb(*end))));
            v.push(p::slider("grad-angle", "Angle", *angle, -180.0, 180.0, 0.0, 0));
            v.push(p::toggle("gradient", "Gradient", true));
        }
        None => {}
    }
}
fn stroke_params(a: &App, v: &mut Vec<Param>, s: Option<&Stroke>) {
    v.push(p::toggle("stroke", "Outline", s.is_some()));
    if let Some(s) = s {
        v.push(p::color(
            "stroke-color",
            "Outline colour",
            a.doc_to_screen(rgb(s.color)),
        ));
        v.push(p::slider("stroke-width", "Outline width", s.width, 0.5, 200.0, 3.0, 1));
        v.push(p::toggle("round", "Round corners and ends", s.round));
        v.push(p::toggle("dash", "Dashed", !s.dash.is_empty()));
    }
}
/// Returns true when the control belonged to a fill or outline.
fn set_paint(id: &str, v: f32, color: Option<[f32; 3]>, fill: &mut Option<Paint>, stroke: &mut Option<Stroke>) -> bool {
    let c = color.map(|c| [c[0], c[1], c[2], 1.0]);
    let base = match fill {
        Some(Paint::Solid(c)) | Some(Paint::Gradient { start: c, .. }) => *c,
        None => [0.5, 0.5, 0.5, 1.0],
    };
    match (id, fill.as_mut(), stroke.as_mut()) {
        ("fill", _, _) => *fill = (v > 0.5).then_some(Paint::Solid(base)),
        ("gradient", _, _) => {
            *fill = Some(if v > 0.5 {
                Paint::Gradient {
                    start: base,
                    end: [1.0; 4],
                    angle: 0.0,
                }
            } else {
                Paint::Solid(base)
            })
        }
        ("color", Some(Paint::Solid(x) | Paint::Gradient { start: x, .. }), _) => *x = c.unwrap_or(*x),
        ("color2", Some(Paint::Gradient { end, .. }), _) => *end = c.unwrap_or(*end),
        ("grad-angle", Some(Paint::Gradient { angle, .. }), _) => *angle = v,
        ("stroke", _, _) => {
            *stroke = (v > 0.5).then(|| Stroke {
                width: 3.0,
                color: [0.0, 0.0, 0.0, 1.0],
                dash: Vec::new(),
                round: false,
            })
        }
        ("stroke-color", _, Some(s)) => s.color = c.unwrap_or(s.color),
        ("stroke-width", _, Some(s)) => s.width = v,
        ("round", _, Some(s)) => s.round = v > 0.5,
        ("dash", _, Some(s)) => {
            s.dash = if v > 0.5 {
                vec![s.width * 3.0, s.width * 2.0]
            } else {
                Vec::new()
            }
        }
        _ => return false,
    }
    true
}

pub const WEIGHTS: [(&str, u16); 6] = [
    ("Thin", 100),
    ("Light", 300),
    ("Regular", 400),
    ("Medium", 500),
    ("Bold", 700),
    ("Black", 900),
];

pub fn fonts() -> &'static [String] {
    static F: std::sync::LazyLock<Vec<String>> = std::sync::LazyLock::new(|| {
        let mut v = vec!["System font".to_string()];
        v.extend(yarumi_vector::text::families());
        v
    });
    &F
}

pub fn font_choice(id: &str, font: &str) -> Param {
    let i = fonts().iter().position(|f| f.eq_ignore_ascii_case(font));
    p::choice(id, "Font", fonts(), i.unwrap_or(0))
}
pub fn font_at(v: f32) -> String {
    match v as usize {
        0 => String::new(),
        i => fonts()[i.min(fonts().len() - 1)].clone(),
    }
}

/// What a text says and how it is set, without its colours.
pub fn text_params(t: &TextSpec, v: &mut Vec<Param>) {
    v.push(p::multiline("text", "Text", &t.text));
    let i = fonts().iter().position(|f| f.eq_ignore_ascii_case(&t.font));
    if i.is_none() && !t.font.is_empty() {
        v.push(p::note(&format!(
            "\"{}\" is not installed; another font is used.",
            t.font
        )));
    }
    v.push(p::choice("font", "Font", fonts(), i.unwrap_or(0)));
    let w = WEIGHTS.iter().position(|w| w.1 >= t.weight).unwrap_or(2);
    v.push(p::choice("weight", "Weight", WEIGHTS.iter().map(|w| w.0), w));
    v.push(p::toggle("italic", "Italic", t.italic));
    v.push(p::slider("size", "Size", t.size, 4.0, 500.0, 48.0, 0));
    v.push(p::choice(
        "align",
        "Align",
        ["Left", "Centre", "Right", "Justify"],
        t.align as usize,
    ));
    v.push(p::slider(
        "tracking",
        "Letter spacing",
        t.tracking,
        -200.0,
        1000.0,
        0.0,
        0,
    ));
    v.push(p::slider("leading", "Line height", t.leading, 0.5, 4.0, 1.2, 2));
    v.push(p::slider(
        "wrap",
        "Wrap width",
        t.width.unwrap_or(0.0),
        0.0,
        4000.0,
        0.0,
        0,
    ));
}

/// The same back into the text. False when the control was not one of those.
pub fn set_text(s: &mut TextSpec, what: &str, v: f32, t: &str) -> bool {
    match what {
        "text" => s.text = t.into(),
        "font" => {
            s.font = if v < 1.0 {
                String::new()
            } else {
                fonts()[(v as usize).min(fonts().len() - 1)].clone()
            }
        }
        "weight" => s.weight = WEIGHTS[(v as usize).min(WEIGHTS.len() - 1)].1,
        "italic" => s.italic = v > 0.5,
        "size" => s.size = v,
        "align" => s.align = [Align::Left, Align::Center, Align::Right, Align::Justify][(v as usize).min(3)],
        "tracking" => s.tracking = v,
        "leading" => s.leading = v,
        "wrap" => s.width = (v >= 1.0).then_some(v),
        _ => return false,
    }
    true
}

fn properties(a: &App) -> (String, Vec<Param>) {
    let Some(d) = a.d() else { return Default::default() };
    let Some(l) = d.layer() else {
        return ("Properties".into(), Vec::new());
    };
    let mut v = Vec::new();
    let mut title = "Properties".to_string();
    match &l.kind {
        LayerKind::Adjustment(x) => {
            title = x.kind.label().into();
            if x.kind == AdjustKind::Curves {
                let c = a.global(|g| g.get_curve_channel()).unwrap_or(0) as usize & 3;
                v.push(p::curve("curve", &x.curves[c], |t| adjust::curve_eval(&x.curves[c], t)));
            }
            if x.kind == AdjustKind::Lut {
                v.push(p::note(&x.cube.as_ref().map_or("No LUT loaded yet".into(), |c| {
                    format!("{} ({}³)", c.name, c.size)
                })));
                v.push(p::button("lut", "Load a LUT (.cube)…"));
            }
            for (i, s) in x.kind.params().iter().enumerate() {
                let now = x.params.get(i).copied().unwrap_or(s.default);
                v.push(p::slider(
                    &format!("a{i}"),
                    s.name,
                    now,
                    s.min,
                    s.max,
                    s.default,
                    decimals(s.min, s.max),
                ));
            }
            if v.is_empty() {
                v.push(p::note("This adjustment has no settings."));
            } else {
                v.push(p::button("a-reset", "Reset"));
            }
        }
        LayerKind::Fill(c) => {
            v.push(p::color("fill-color", "Colour", a.doc_to_screen(rgb(*c))));
        }
        LayerKind::Gradient(g) => {
            v.push(p::choice(
                "g-shape",
                "Type",
                ["Linear", "Radial"],
                (g.shape == GradientShape::Radial) as usize,
            ));
            v.push(p::color("g-start", "From", a.doc_to_screen(rgb(g.start))));
            v.push(p::percent("g-start-a", "Opacity", g.start[3]));
            v.push(p::color("g-end", "To", a.doc_to_screen(rgb(g.end))));
            v.push(p::percent("g-end-a", "Opacity", g.end[3]));
            v.push(p::note("Drag with the Gradient tool to move it."));
        }
        LayerKind::Derived { source, .. } if App::comic_params(source).is_some() => {
            if let Some((t, list)) = App::comic_params(source) {
                title = t.into();
                v.extend(list);
            }
        }
        LayerKind::Derived { source, .. } if source.art.is_some() => {
            title = "Drawing".into();
            let n = source.art.as_ref().map_or(0, |a| a.walk().len());
            v.push(p::note(&format!("{n} vector objects")));
            if !a.in_vector() {
                v.push(p::primary("vector", "Edit in the Vector Studio"));
            }
        }
        LayerKind::Derived { source, .. } if source.kind == TEXT => {
            title = "Text".into();
            if let Some(t) = spec::<TextSpec>(source) {
                text_params(&t, &mut v);
                paint_params(a, &mut v, Some(&t.fill), false);
                stroke_params(a, &mut v, t.stroke.as_ref());
                if t.along.is_some() {
                    v.push(p::button("along-off", "Take off the path"));
                } else {
                    v.push(p::tip(
                        p::button("along", "Follow the shape below"),
                        "Uses the nearest shape layer under this one",
                    ));
                }
            }
        }
        LayerKind::Derived { source, .. } if source.kind == SHAPE => {
            title = "Shape".into();
            if let Some(s) = spec::<ShapeSpec>(source) {
                match &s.figure {
                    Figure::Rect { w, h, radius } => {
                        v.push(p::number("w", "Width", w.round()));
                        v.push(p::number("h", "Height", h.round()));
                        v.push(p::slider(
                            "radius",
                            "Corner radius",
                            *radius as f32,
                            0.0,
                            (w.min(*h) / 2.0) as f32,
                            0.0,
                            0,
                        ));
                    }
                    Figure::Ellipse { w, h } => {
                        v.push(p::number("w", "Width", w.round()));
                        v.push(p::number("h", "Height", h.round()));
                    }
                    Figure::Polygon { r, sides, inner } => {
                        v.push(p::number("r", "Radius", r.round()));
                        v.push(p::slider("sides", "Points", *sides as f32, 3.0, 24.0, 5.0, 0));
                        v.push(p::slider(
                            "inner",
                            "Star depth",
                            ((1.0 - inner) * 100.0) as f32,
                            0.0,
                            95.0,
                            0.0,
                            0,
                        ));
                    }
                    Figure::Line { .. } => {}
                    Figure::Path { closed, .. } => v.push(p::toggle("closed", "Closed", *closed)),
                    Figure::Data(_) => v.push(p::note("Imported outline")),
                }
                paint_params(a, &mut v, s.fill.as_ref(), true);
                stroke_params(a, &mut v, s.stroke.as_ref());
            }
        }
        LayerKind::Derived { source, .. } => {
            title = "Photo".into();
            if let Some(s) = a.photo_spec().filter(|_| source.kind == crate::develop::PHOTO) {
                v.push(p::note(&s.path.display().to_string()));
                v.push(p::primary("develop", "Develop…"));
                v.push(p::note(
                    "Painting on a photo needs a pixel layer: add one above, or rasterize this one.",
                ));
            }
        }
        LayerKind::Raster(_) => {
            let b = yarumi_document::edit::layer_bounds(l, d.doc().canvas());
            v.push(p::note(&format!(
                "{} × {} pixels at {}, {}",
                b.width(),
                b.height(),
                b.x0,
                b.y0
            )));
        }
        LayerKind::Group(c) => v.push(p::note(&match c.len() {
            1 => "1 layer".to_string(),
            n => format!("{n} layers"),
        })),
    }
    if let Some(m) = &l.mask {
        v.push(p::title("Mask"));
        v.push(p::toggle("m-on", "Active", m.enabled));
        v.push(p::percent("m-density", "Density", m.density));
        for (id, t) in [
            ("m-invert", "Invert"),
            ("m-feather", "Soften…"),
            ("m-select", "Load as selection"),
            ("m-apply", "Apply and remove"),
            ("m-delete", "Delete the mask"),
        ] {
            if id != "m-apply" || matches!(l.kind, LayerKind::Raster(_)) {
                v.push(p::button(id, t));
            }
        }
    }
    for (i, e) in l.effects.iter().enumerate() {
        let key = format!("fx:{}", e.kind.label());
        let open = !a.open_groups.contains(&format!("closed {key}"));
        v.push(p::header(&format!("e{i}:fold"), e.kind.label(), open));
        if !open {
            continue;
        }
        v.push(p::toggle(&format!("e{i}:on"), "Active", e.enabled));
        for (k, s) in e.kind.params().iter().enumerate() {
            let now = e.params.get(k).copied().unwrap_or(s.default);
            v.push(p::slider(
                &format!("e{i}:{k}"),
                s.name,
                now,
                s.min,
                s.max,
                s.default,
                decimals(s.min, s.max),
            ));
        }
        for c in 0..e.kind.colors() {
            v.push(p::color(
                &format!("e{i}:c{c}"),
                if c == 0 { "Colour" } else { "Second colour" },
                a.doc_to_screen(e.colors[c]),
            ));
        }
        if i > 0 {
            v.push(p::button(&format!("e{i}:up"), "Apply earlier"));
        }
        v.push(p::button(&format!("e{i}:remove"), "Remove"));
    }
    if !l.effects.is_empty() && matches!(l.kind, LayerKind::Raster(_)) {
        v.push(p::tip(
            p::button("fx-bake", "Make effects permanent"),
            "Inside the selection only, if there is one",
        ));
    }
    (title, v)
}

impl App {
    pub fn property(&mut self, id: &str, value: f32, text: &str, done: bool) {
        let Some(l) = self.d().and_then(Doc::layer).cloned() else {
            return;
        };
        self.dirty.panels = true;
        if text == "pick" {
            let start = self.global(|g| {
                g.get_properties()
                    .iter()
                    .find(|p| p.id == id)
                    .map(|p| [p.color.red(), p.color.green(), p.color.blue()].map(|v| v as f32 / 255.0))
            });
            let id = id.to_string();
            self.pick_color("Colour", start.flatten().unwrap_or([0.0; 3]), move |a, c, done| {
                a.property(&id, 0.0, &format!("#{}", p::to_hex(c)), done);
            });
            return;
        }
        let color = text
            .starts_with('#')
            .then(|| from_hex(text))
            .flatten()
            .map(|c| self.to_doc(c));
        let key = format!("{}{id}", l.id);
        if let Some((i, what)) = id
            .strip_prefix('e')
            .and_then(|s| s.split_once(':'))
            .and_then(|(i, w)| Some((i.parse::<usize>().ok()?, w)))
        {
            self.effect_param(&l, i, what, value, color, &key, done);
            return;
        }
        if id.starts_with("m-") {
            self.mask_param(&l, id, value, &key, done);
            return;
        }
        if id == "fx-bake" {
            self.bake_effects(&l);
            return;
        }
        match l.kind {
            LayerKind::Adjustment(mut x) => {
                if id == "lut" {
                    self.load_lut(move |a, c| {
                        x.cube = Some(Arc::new(c));
                        a.exec(Command::SetAdjustment(l.id, x));
                    });
                    return;
                }
                if id == "curve" {
                    return;
                }
                if id == "a-reset" {
                    let cube = x.cube.take();
                    x = yarumi_document::Adjustment {
                        cube,
                        ..yarumi_document::Adjustment::new(x.kind)
                    };
                } else if let Some(p) = id
                    .strip_prefix('a')
                    .and_then(|i| i.parse::<usize>().ok())
                    .and_then(|i| x.params.get_mut(i))
                {
                    *p = value;
                }
                self.exec_merged(Command::SetAdjustment(l.id, x), &key, done);
            }
            LayerKind::Fill(c) => {
                if let Some(n) = color {
                    self.exec_merged(Command::SetFill(l.id, [n[0], n[1], n[2], c[3]]), &key, done);
                }
            }
            LayerKind::Gradient(g) => {
                let mut g: Gradient = g;
                let set = |c: &mut [f32; 4]| {
                    if let Some(n) = color {
                        c[..3].copy_from_slice(&n);
                    }
                };
                match id {
                    "g-shape" => {
                        g.shape = if value > 0.5 {
                            GradientShape::Radial
                        } else {
                            GradientShape::Linear
                        }
                    }
                    "g-start" => set(&mut g.start),
                    "g-end" => set(&mut g.end),
                    "g-start-a" => g.start[3] = value / 100.0,
                    "g-end-a" => g.end[3] = value / 100.0,
                    _ => return,
                }
                self.exec_merged(Command::SetGradient(l.id, g), &key, done);
            }
            LayerKind::Derived { source, .. } if id.starts_with("c-") => {
                self.comic_param(l.id, source, id, value, text, color, done)
            }
            LayerKind::Derived { source, .. } if source.kind == TEXT => {
                self.text_param(l.id, source, id, value, text, color, done)
            }
            LayerKind::Derived { source, .. } if source.kind == SHAPE => {
                let Some(mut s) = spec::<ShapeSpec>(&source) else {
                    return;
                };
                let n = text
                    .trim()
                    .parse::<f64>()
                    .ok()
                    .filter(|n| n.is_finite() && *n >= 1.0 && *n < 65536.0);
                match (&mut s.figure, id) {
                    (Figure::Rect { w, .. } | Figure::Ellipse { w, .. }, "w") => *w = n.unwrap_or(*w),
                    (Figure::Rect { h, .. } | Figure::Ellipse { h, .. }, "h") => *h = n.unwrap_or(*h),
                    (Figure::Rect { radius, .. }, "radius") => *radius = value as f64,
                    (Figure::Polygon { r, .. }, "r") => *r = n.unwrap_or(*r),
                    (Figure::Polygon { sides, .. }, "sides") => *sides = value as u32,
                    (Figure::Polygon { inner, .. }, "inner") => *inner = 1.0 - value as f64 / 100.0,
                    (Figure::Path { closed, .. }, "closed") => *closed = value > 0.5,
                    _ => {
                        if !set_paint(id, value, color, &mut s.fill, &mut s.stroke) {
                            return;
                        }
                    }
                }
                self.set_spec(l.id, source, &s, done);
            }
            LayerKind::Derived { .. } if id == "vector" => self.set_workspace("vector"),
            LayerKind::Derived { .. } if id == "develop" => self.set_workspace("develop"),
            _ => {}
        }
    }

    /// Store a changed text or shape; it is drawn anew in the background.
    pub fn set_spec(&mut self, id: LayerId, mut source: Source, s: &impl serde::Serialize, done: bool) {
        source.spec = serde_json::to_value(s).unwrap_or_default();
        let name = format!("Edit {}", source.kind);
        let Some(d) = self.dm() else { return };
        d.ed.edit_live(|doc| {
            if let Some(LayerKind::Derived { source: x, .. }) = doc.layer_mut(id).map(|l| &mut l.kind) {
                x.stale = true;
                x.spec = source.spec;
                x.xform = source.xform;
            }
        });
        if done {
            d.ed.commit(&name);
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn text_param(
        &mut self,
        id: LayerId,
        source: Source,
        what: &str,
        v: f32,
        t: &str,
        color: Option<[f32; 3]>,
        done: bool,
    ) {
        let Some(mut s) = spec::<TextSpec>(&source) else { return };
        let before = s.clone();
        match what {
            _ if set_text(&mut s, what, v, t) => {}
            "along-off" => s.along = None,
            "along" => {
                let Some(d) = self.d() else { return };
                let below = d
                    .doc()
                    .walk()
                    .into_iter()
                    .skip_while(|(_, l)| l.id != id)
                    .skip(1)
                    .find_map(|(_, l)| match &l.kind {
                        LayerKind::Derived { source, .. } if source.kind == SHAPE => {
                            let off = l.offset;
                            yarumi_vector::path_of(source).map(|p| (p, off))
                        }
                        _ => None,
                    });
                let Some((path, off)) = below else {
                    self.fail("There is no shape layer below this text");
                    return;
                };
                // The path is in canvas coordinates; undo this layer's own placement.
                let me = d.doc().layer(id).map_or((0, 0), |l| l.offset);
                let m = source
                    .xform
                    .inverse()
                    .unwrap_or(yarumi_document::transform::Mat3::IDENTITY);
                let m = m.then_after(&yarumi_document::transform::Mat3::translate(
                    (off.0 - me.0) as f64,
                    (off.1 - me.1) as f64,
                ));
                s.along = Some(yarumi_vector::moved(&path, &m).to_svg());
            }
            _ => {
                let mut fill = Some(s.fill.clone());
                if !set_paint(what, v, color, &mut fill, &mut s.stroke) {
                    return;
                }
                s.fill = fill.unwrap_or(s.fill);
            }
        }
        let live = self.d().is_some_and(|d| d.ed.is_live());
        if s == before && !(done && live) {
            return;
        }
        if what == "text" {
            // The layer is called what it says.
            let name: String = s.text.lines().next().unwrap_or("Text").chars().take(32).collect();
            if let Some(d) = self.dm() {
                d.ed.edit_live(|doc| {
                    if let Some(l) = doc.layer_mut(id) {
                        l.name = if name.trim().is_empty() { "Text".into() } else { name };
                    }
                });
            }
        }
        self.set_spec(id, source, &s, done);
    }

    #[allow(clippy::too_many_arguments)]
    fn effect_param(
        &mut self,
        l: &Layer,
        i: usize,
        what: &str,
        v: f32,
        color: Option<[f32; 3]>,
        key: &str,
        done: bool,
    ) {
        let mut list: Vec<Effect> = l.effects.clone();
        let Some(e) = list.get_mut(i) else { return };
        match what {
            "fold" => {
                let k = format!("closed fx:{}", e.kind.label());
                if !self.open_groups.remove(&k) {
                    self.open_groups.insert(k);
                }
                return;
            }
            "on" => e.enabled = v > 0.5,
            "up" if i > 0 => list.swap(i, i - 1),
            "remove" => drop(list.remove(i)),
            _ => {
                if let Some(c) = what.strip_prefix('c').and_then(|c| c.parse::<usize>().ok()) {
                    if let Some(n) = color {
                        e.colors[c.min(1)] = n;
                    }
                } else if let Some(x) = what.parse::<usize>().ok().and_then(|k| e.params.get_mut(k)) {
                    *x = v;
                }
            }
        }
        self.exec_merged(Command::SetEffects(l.id, list), key, done);
    }

    fn mask_param(&mut self, l: &Layer, id: &str, v: f32, key: &str, done: bool) {
        let (Some(mut m), Some(d)) = (l.mask.clone(), self.d()) else {
            return;
        };
        let canvas = d.doc().canvas().offset(-l.offset.0, -l.offset.1);
        match id {
            "m-on" => m.enabled = v > 0.5,
            "m-density" => {
                m.density = v / 100.0;
                self.exec_merged(Command::SetMask(l.id, Some(m)), key, done);
                return;
            }
            "m-invert" => m.plane = invert_all(&m.plane, canvas),
            "m-delete" => {
                self.exec(Command::SetMask(l.id, None));
                return;
            }
            "m-select" => {
                let off = l.offset;
                let plane =
                    yarumi_document::Plane::generate(d.doc().canvas(), |x, y| m.plane.get(x - off.0, y - off.1));
                self.exec(Command::Select {
                    name: "Mask as selection",
                    plane: Some(plane),
                });
                return;
            }
            "m-apply" => {
                if let LayerKind::Raster(t) = &l.kind {
                    let r = t.bounds();
                    let tiles = yarumi_document::TileMap::generate(d.doc().depth, r, |x, y| {
                        let c = t.get(x, y);
                        [c[0], c[1], c[2], c[3] * m.effective(m.plane.get(x, y))]
                    });
                    let id = l.id;
                    if let Some(d) = self.dm() {
                        d.ed.edit_live(|doc| {
                            if let Some(l) = doc.layer_mut(id) {
                                (l.kind, l.mask) = (LayerKind::Raster(tiles), None);
                            }
                        });
                        d.ed.commit("Apply mask");
                    }
                }
                return;
            }
            "m-feather" => {
                let id = l.id;
                self.ask(
                    "Soften mask",
                    "OK",
                    vec![p::slider("r", "Radius", 10.0, 0.0, 250.0, 10.0, 1)],
                    move |a, v| {
                        let plane = select::feather(&m.plane, canvas, v.num("r"));
                        a.exec(Command::SetMask(id, Some(Mask { plane, ..m.clone() })));
                        Ok(())
                    },
                );
                return;
            }
            _ => return,
        }
        self.exec(Command::SetMask(l.id, Some(m)));
    }

    /// Turn effects into pixels, limited to the selection.
    fn bake_effects(&mut self, l: &Layer) {
        let (Some(d), LayerKind::Raster(src)) = (self.d(), l.kind.clone()) else {
            return;
        };
        let doc = d.doc().clone();
        let (id, off, uid) = (l.id, l.offset, d.uid);
        self.job(
            "Applying effects",
            move |_| {
                let mut fresh = (*doc).clone();
                yarumi_document::effects::refresh(&mut fresh);
                let done = fresh
                    .layer(id)
                    .and_then(|l| l.tiles().cloned())
                    .ok_or("The layer is gone")?;
                let Some(sel) = &doc.selection else { return Ok(done) };
                let area = done.tile_bounds().union(&src.tile_bounds());
                Ok(yarumi_document::TileMap::generate(doc.depth, area, |x, y| {
                    let k = sel.get(x + off.0, y + off.1);
                    let (a, b) = (src.get(x, y), done.get(x, y));
                    let al = a[3] + (b[3] - a[3]) * k;
                    let c = |i: usize| (a[i] * a[3] * (1.0 - k) + b[i] * b[3] * k) / al.max(1e-6);
                    [c(0), c(1), c(2), al]
                }))
            },
            move |a, tiles| {
                if let Some(d) = a.by_uid(uid) {
                    d.ed.edit_live(|doc| {
                        if let Some(l) = doc.layer_mut(id) {
                            (l.kind, l.fx) = (LayerKind::Raster(tiles), None);
                            l.effects.clear();
                        }
                    });
                    d.ed.commit("Apply effects");
                }
            },
        );
    }

    /// Curve editing for both the adjustment layer and the develop settings.
    pub fn curve(&mut self, scope: &str, kind: &str, x: f32, y: f32) {
        let ch = self.global(|g| g.get_curve_channel()).unwrap_or(0) as usize & 3;
        let layer = self.d().and_then(Doc::layer).cloned();
        let mut pts = if scope == "develop" {
            let Some(s) = self.photo_spec() else { return };
            s.settings.curves[ch].clone()
        } else {
            match layer.as_ref().map(|l| &l.kind) {
                Some(LayerKind::Adjustment(a)) => a.curves[ch].clone(),
                _ => return,
            }
        };
        let near = |pts: &[[f32; 2]]| {
            pts.iter()
                .enumerate()
                .map(|(i, q)| ((q[0] - x).hypot(q[1] - y), i))
                .min_by(|a, b| a.0.total_cmp(&b.0))
        };
        match kind {
            "down" => match near(&pts) {
                Some((dist, i)) if dist < 0.06 => self.tool.curve_point = Some(i),
                _ if pts.len() < 16 => {
                    let i = pts.iter().position(|q| q[0] > x).unwrap_or(pts.len());
                    pts.insert(i, [x, y]);
                    self.tool.curve_point = Some(i);
                }
                _ => return,
            },
            "move" | "up" => {
                let Some(i) = self.tool.curve_point.filter(|i| *i < pts.len()) else {
                    return;
                };
                let lo = if i > 0 { pts[i - 1][0] + 0.01 } else { 0.0 };
                let hi = if i + 1 < pts.len() { pts[i + 1][0] - 0.01 } else { 1.0 };
                pts[i] = [x.clamp(lo, hi.max(lo)), y];
                if kind == "up" {
                    self.tool.curve_point = None;
                }
            }
            "remove" => {
                self.tool.curve_point = None;
                match near(&pts) {
                    Some((dist, i)) if dist < 0.08 && pts.len() > 2 => drop(pts.remove(i)),
                    _ => return,
                }
            }
            _ => return,
        }
        let done = kind == "up" || kind == "remove";
        if scope == "develop" {
            self.develop("Tone curve", done, |s| s.curves[ch] = pts);
        } else if let Some(Layer {
            id,
            kind: LayerKind::Adjustment(mut a),
            ..
        }) = layer
        {
            a.curves[ch] = pts;
            self.exec_merged(Command::SetAdjustment(id, a), &format!("{id}curve"), done);
        }
        self.dirty.panels = true;
    }
}

/// Invert including the part outside the stored tiles.
pub fn invert_all(m: &yarumi_document::Plane, area: yarumi_document::Rect) -> yarumi_document::Plane {
    let mut n = yarumi_document::Plane {
        tiles: Default::default(),
        outside: 65535 - m.outside,
    };
    let tiles = m.tile_bounds().union(&area).tiles();
    n.set(
        tiles
            .map(|c| (c, m.tile_f32(c).into_iter().map(|v| 1.0 - v).collect()))
            .collect(),
    );
    n
}

// ---- Overview -------------------------------------------------------------------------------------------------

pub struct Overview {
    pub histogram: Vec<u8>,
    pub text: String,
    pub small: Vec<u8>,
    pub width: u32,
    pub height: u32,
}

/// Histogram and a small picture, computed tile by tile so that large documents need little memory.
pub fn overview(doc: &Document, lut: &DisplayLut) -> Overview {
    let c = Compositor::new(&doc.layers, doc.hdr());
    let k = (doc.width.max(doc.height) as f32 / 260.0).max(1.0);
    let (sw, sh) = (
        (doc.width as f32 / k).ceil().max(1.0) as usize,
        (doc.height as f32 / k).ceil().max(1.0) as usize,
    );
    type Part = (Box<[[u32; 256]; 4]>, Vec<(usize, [f32; 5])>, [u64; 3]);
    let tiles: Vec<_> = doc.canvas().tiles().collect();
    let parts: Vec<Part> = tiles
        .into_par_iter()
        .map(|t| {
            let px = c.tile(t);
            let mut h = Box::new([[0u32; 256]; 4]);
            let mut sums = std::collections::HashMap::new();
            let mut n = [0u64; 3];
            for (i, p) in px.iter().enumerate() {
                let (x, y) = (t.0 as usize * TILE + i % TILE, t.1 as usize * TILE + i / TILE);
                if x >= doc.width as usize || y >= doc.height as usize {
                    continue;
                }
                let s: &mut [f32; 5] = sums
                    .entry((y as f32 / k) as usize * sw + (x as f32 / k) as usize)
                    .or_default();
                (0..4).for_each(|j| s[j] += p[j]);
                s[4] += 1.0;
                if p[3] <= 0.0 {
                    continue;
                }
                let v = [0, 1, 2].map(|j| {
                    let v = p[j] / p[3];
                    if doc.hdr() { linear_to_srgb(v.max(0.0)) } else { v }
                });
                for (j, v) in v.iter().enumerate() {
                    h[j][(v.clamp(0.0, 1.0) * 255.0 + 0.5) as usize] += 1;
                }
                h[3][(yarumi_document::blend::lum(v).clamp(0.0, 1.0) * 255.0 + 0.5) as usize] += 1;
                n[0] += 1;
                n[1] += v.iter().all(|v| *v <= 0.0) as u64;
                n[2] += v.iter().any(|v| *v >= 1.0) as u64;
            }
            (h, sums.into_iter().collect(), n)
        })
        .collect();
    let (mut h, mut small, mut n) = ([[0u64; 256]; 4], vec![[0.0f32; 5]; sw * sh], [0u64; 3]);
    for (a, b, c) in parts {
        (0..4).for_each(|i| (0..256).for_each(|j| h[i][j] += a[i][j] as u64));
        (0..3).for_each(|i| n[i] += c[i]);
        for (i, s) in b {
            (0..5).for_each(|j| small[i][j] += s[j]);
        }
    }
    let mut hist = vec![0u8; 256 * 100 * 4];
    // The ends collect clipped tones and would flatten everything else.
    let top = h[..3]
        .iter()
        .flat_map(|h| &h[1..255])
        .max()
        .copied()
        .unwrap_or(1)
        .max(1) as f64;
    for x in 0..256 {
        let bar = |i: usize| ((h[i][x] as f64 / top).sqrt() * 98.0).min(100.0) as usize;
        let (r, g, b, l) = (bar(0), bar(1), bar(2), bar(3));
        for y in 0..100 {
            let up = 100 - y;
            let c = [r, g, b].map(|v| if up <= v { 200u8 } else { 30 });
            let on = up <= r.max(g).max(b);
            let c = if up == l { [235; 3] } else { c };
            if on || up == l {
                hist[(y * 256 + x) * 4..][..4].copy_from_slice(&[c[0], c[1], c[2], 255]);
            }
        }
    }
    let total = n[0].max(1) as f64;
    let mean = (0..256).map(|i| i as f64 * h[3][i] as f64).sum::<f64>() / total;
    let text = format!(
        "Average brightness {mean:.0}  ·  black {:.1} %  ·  clipped {:.1} %",
        n[1] as f64 / total * 100.0,
        n[2] as f64 / total * 100.0
    );
    let small: Vec<u8> = small
        .iter()
        .flat_map(|s| {
            let a = s[3].max(1e-6);
            let c = yarumi_gpu::software::show(lut, [s[0] / a, s[1] / a, s[2] / a]);
            [c[0], c[1], c[2], s[3] / s[4].max(1.0)].map(|v| (v.clamp(0.0, 1.0) * 255.0 + 0.5) as u8)
        })
        .collect();
    Overview {
        histogram: hist,
        text,
        small,
        width: sw as u32,
        height: sh as u32,
    }
}

#[test]
fn overview_counts_tones() {
    let mut r = yarumi_document::Raster::new(300, 200);
    r.data
        .iter_mut()
        .enumerate()
        .for_each(|(i, p)| *p = if i % 2 == 0 { [1.0; 4] } else { [0.0, 0.0, 0.0, 1.0] });
    let d = Document::from_raster("x", &r, yarumi_document::Depth::U8);
    let o = overview(&d, &DisplayLut::identity(false));
    assert!(
        o.text.contains("black 50.0 %") && o.text.contains("clipped 50.0 %"),
        "{}",
        o.text
    );
    assert_eq!(o.small.len(), (o.width * o.height * 4) as usize);
    // An even mix of black and white becomes grey in the small picture.
    assert!((o.small[0] as i32 - 128).abs() < 60, "{}", o.small[0]);
}

#[test]
fn sync_touches_only_changes() {
    let m: ModelRc<i32> = ModelRc::new(VecModel::from(vec![1, 2, 3]));
    sync(&m, vec![1, 5]);
    assert_eq!(m.iter().collect::<Vec<_>>(), [1, 5]);
    sync(&m, vec![1, 5, 6, 7]);
    assert_eq!(m.iter().collect::<Vec<_>>(), [1, 5, 6, 7]);
    assert_eq!(p::strings(["a"]).row_count(), 1);
}
