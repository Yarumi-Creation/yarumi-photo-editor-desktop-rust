//! The Vector Studio: the Assets panel with the swatches, styles and symbols of the document.

use crate::art::box_of;
use crate::params::{self as p, Param};
use crate::state::App;
use std::sync::Arc;
use yarumi_document::art::{Art, Kind, Object, ObjectId, Paint};
use yarumi_document::kit::{Kit, KitId, Swatch, Symbol};
use yarumi_document::palette::{Palette, byte, float};
use yarumi_document::transform::Mat3;
use yarumi_document::{Command, Document, LayerKind, edit};
use yarumi_formats::color::{Converter, Rendering};
use yarumi_vector::geometry;
use yarumi_vector::kit;
use yarumi_vector::kurbo::Affine;

#[derive(Default)]
pub struct Assets {
    find: String,
    pub swatch: Option<KitId>,
    style: Option<KitId>,
    text: Option<KitId>,
    symbol: Option<KitId>,
    /// The picture of a symbol, and the parts it shows.
    picture: std::cell::RefCell<Option<(Vec<Arc<Object>>, slint::Image)>>,
}

/// One colour that stands for a paint in a list.
fn sample(p: &Paint) -> [f32; 3] {
    let c = crate::looks::paint_color(p);
    [c[0], c[1], c[2]]
}
fn find<T>(list: &[T], id: Option<KitId>, of: impl Fn(&T) -> KitId) -> Option<&T> {
    list.iter().find(|x| Some(of(x)) == id)
}
fn count(doc: &Document, is: &dyn Fn(&Object) -> bool) -> usize {
    let one = |l: &yarumi_document::Layer| match &l.kind {
        LayerKind::Derived { source, .. } => source
            .art
            .as_ref()
            .map_or(0, |a| a.walk().iter().filter(|(_, o)| is(o)).count()),
        _ => 0,
    };
    doc.walk().iter().map(|(_, l)| one(l)).sum()
}
/// How bright a colour is to the eye, for contrast. Takes sRGB.
fn luminance(c: [f32; 3]) -> f32 {
    let l = c.map(|v| {
        let v = v.clamp(0.0, 1.0);
        if v <= 0.04045 {
            v / 12.92
        } else {
            ((v + 0.055) / 1.055).powf(2.4)
        }
    });
    0.2126 * l[0] + 0.7152 * l[1] + 0.0722 * l[2]
}
/// The contrast of two colours after WCAG 2, 1 to 21.
fn contrast(a: [f32; 3], b: [f32; 3]) -> f32 {
    let (a, b) = (luminance(a), luminance(b));
    (a.max(b) + 0.05) / (a.min(b) + 0.05)
}

impl App {
    /// What two chosen colours are worth for people who see less contrast.
    pub fn contrast_note(&self, a: &Object, b: &Object) -> Option<Param> {
        let flat = |o: &Object| match o.looks.iter().rev().find(|l| l.on)?.paint {
            Paint::Flat(c) if c[3] >= 1.0 => Some(self.doc_to_screen([c[0], c[1], c[2]])),
            _ => None,
        };
        let c = contrast(flat(a)?, flat(b)?);
        let fit = match c {
            c if c >= 7.0 => "enough for all text (AAA)",
            c if c >= 4.5 => "enough for normal text (AA)",
            c if c >= 3.0 => "enough for large text and icons only (AA)",
            _ => "too little for text and icons",
        };
        Some(p::note(&format!("Contrast {c:.2} : 1, {fit} after WCAG 2.")))
    }

    pub fn asset_params(&self) -> Vec<Param> {
        let Some(doc) = self.d().map(|d| d.doc()) else {
            return vec![p::note("Open or start a document first.")];
        };
        let (kit, s) = (&doc.kit, &self.files.objects.assets);
        let wanted = s.find.to_lowercase();
        let fits = |t: &[&str]| t.iter().any(|t| t.to_lowercase().contains(&wanted));
        let open = |id: &str| !self.open_groups.contains(&format!("fold-{id}"));
        let mut v = vec![Param {
            kind: "search".into(),
            ..p::hinted("find", "", &s.find, "Search assets")
        }];

        v.push(p::header("fold-swatches", "Swatches", open("swatches")));
        if open("swatches") {
            let mut groups: Vec<&str> = Vec::new();
            for w in &kit.swatches {
                if !groups.contains(&w.group.as_str()) {
                    groups.push(&w.group);
                }
            }
            for g in groups {
                let list: Vec<&Swatch> = kit
                    .swatches
                    .iter()
                    .filter(|w| w.group == g && fits(&[&w.name, &w.group]))
                    .collect();
                if list.is_empty() {
                    continue;
                }
                let colors: Vec<[f32; 3]> = list.iter().map(|w| self.doc_to_screen(sample(&w.paint))).collect();
                let now = list.iter().position(|w| Some(w.id) == s.swatch);
                v.push(p::tip(
                    p::swatches(&format!("in:{g}"), g, &colors, now),
                    "Click fills the chosen objects, right click colours their stroke",
                ));
            }
            if let Some(w) = find(&kit.swatches, s.swatch, |w| w.id) {
                v.push(p::text("w-name", "Name", &w.name));
                v.push(p::text("w-group", "Group", &w.group));
                match &w.paint {
                    Paint::Flat(_) => v.push(p::color("w-color", "Colour", self.doc_to_screen(sample(&w.paint)))),
                    Paint::Ramp(r) => v.push(p::note(&format!("Gradient with {} colours", r.stops.len()))),
                    Paint::Net(n) => v.push(p::note(&format!("Mesh with {} colours", n.knots.len()))),
                    Paint::Tile(_) => v.push(p::button("w-parts", "Put the pattern on the canvas")),
                }
                let n = count(doc, &|o| o.looks.iter().any(|l| l.swatch == Some(w.id)));
                v.push(p::note(&format!("{n} objects follow this swatch.")));
                v.push(p::button("w-take", "Take the paint of the chosen object"));
                v.push(p::button("w-delete", "Delete the swatch"));
            }
            v.push(p::toggle(
                "w-link",
                "Objects follow their swatch",
                self.tool.on("swatch-link"),
            ));
            v.push(p::button("w-add", "Add the current colour"));
            v.push(p::button("w-add-object", "Add the paints of the chosen objects"));
            v.push(p::tip(
                p::button("w-pattern", "New pattern from the chosen objects"),
                "An empty rectangle below the others sets what repeats",
            ));
            v.push(p::button("w-palette", "Add the document's palette"));
            v.push(p::button("w-load", "Add a palette file…"));
            if !kit.swatches.is_empty() {
                v.push(p::button("w-save", "Export as a palette file…"));
            }
        }

        v.push(p::header("fold-styles", "Styles", open("styles")));
        if open("styles") {
            for t in kit.styles.iter().filter(|t| fits(&[&t.name])) {
                v.push(p::button(&format!("style:{}", t.id), &t.name));
            }
            if let Some(t) = find(&kit.styles, s.style, |t| t.id) {
                v.push(p::text("t-name", "Name", &t.name));
                let n = count(doc, &|o| o.style == Some(t.id));
                v.push(p::note(&format!("{n} objects have this style and change with it.")));
                v.push(p::button("t-update", "Change it to look like the chosen object"));
                v.push(p::button("t-delete", "Delete the style"));
            }
            v.push(p::button("t-add", "New style from the chosen object"));
        }

        v.push(p::header("fold-brushes", "Brushes", open("brushes")));
        if open("brushes") {
            self.brush_assets(kit, &wanted, &mut v);
        }

        v.push(p::header("fold-texts", "Text styles", open("texts")));
        if open("texts") {
            for t in kit.texts.iter().filter(|t| fits(&[&t.name])) {
                let kind = if t.paragraph { "paragraphs" } else { "letters" };
                v.push(p::button(&format!("text:{}", t.id), &format!("{} ({kind})", t.name)));
            }
            if let Some(t) = find(&kit.texts, s.text, |t| t.id) {
                v.push(p::text("x-name", "Name", &t.name));
                let n = count(doc, &|o| kit::follows(o, t));
                v.push(p::note(&format!("{n} texts have this style and change with it.")));
                v.push(p::button("x-update", "Change it to match the chosen text"));
                v.push(p::button("x-delete", "Delete the text style"));
            }
            v.push(p::button("x-letters", "New letter style from the chosen text"));
            v.push(p::button("x-paragraphs", "New paragraph style from the chosen text"));
        }

        v.push(p::header("fold-symbols", "Symbols", open("symbols")));
        if open("symbols") {
            let list: Vec<&Symbol> = kit.symbols.iter().filter(|y| fits(&[&y.name, &y.tags])).collect();
            if !list.is_empty() {
                let names = ["Choose…"].into_iter().chain(list.iter().map(|y| y.name.as_str()));
                let now = list.iter().position(|y| Some(y.id) == s.symbol).map_or(0, |i| i + 1);
                v.push(p::choice("y-choose", "Symbol", names, now));
            }
            if let Some(y) = find(&kit.symbols, s.symbol, |y| y.id) {
                if let Some(i) = self.symbol_picture(y) {
                    v.push(p::pad("y-picture", &format!("Place {}", y.name), i, 0.5));
                }
                v.push(p::primary("y-place", "Place on the canvas"));
                v.push(p::text("y-name", "Name", &y.name));
                v.push(p::hinted("y-tags", "Tags", &y.tags, "For the search"));
                let n = count(doc, &|o| o.symbol == Some(y.id));
                v.push(p::note(&format!(
                    "{n} copies. Double-click one to change its parts; all copies follow. Place, size, turn, opacity and blending belong to each copy."
                )));
                v.push(p::button("y-replace", "Put it in place of the chosen objects"));
                v.push(p::button("y-variant", "Duplicate as a variant"));
                v.push(p::button("y-delete", "Delete the symbol, keep its copies as groups"));
            }
            v.push(p::button("y-add", "New symbol from the chosen objects"));
            v.push(p::button("y-detach", "Detach the chosen copies"));
        }
        v.push(p::title("Libraries"));
        v.push(p::button("take", "Take assets from a project…"));
        v.push(p::note(
            "Any project is a library: save one with the assets you want to use again.",
        ));
        v
    }

    /// A symbol as a picture, kept until its parts change.
    fn symbol_picture(&self, y: &Symbol) -> Option<slint::Image> {
        let known = &self.files.objects.assets.picture;
        if let Some((parts, i)) = &*known.borrow()
            && parts.len() == y.parts.len()
            && parts.iter().zip(&y.parts).all(|(a, b)| Arc::ptr_eq(a, b))
        {
            return Some(i.clone());
        }
        let i = self.picture_of(Arc::new(kit::copy_of(y)), 280, 140)?;
        *known.borrow_mut() = Some((y.parts.clone(), i.clone()));
        Some(i)
    }
    /// An object as large as it fits into a picture.
    pub fn picture_of(&self, o: Arc<Object>, w: u32, h: u32) -> Option<slint::Image> {
        let mut art = Art::default();
        let id = art.add(Arc::unwrap_or_clone(o), None);
        let r = box_of(&art, &[id]).filter(|r| r.width() + r.height() > 1e-9)?;
        let edge = h as f64 / 6.0;
        let k = ((w as f64 - edge) / r.width().max(1e-6)).min((h as f64 - edge) / r.height().max(1e-6));
        let c = r.center();
        let (x, y) = (w as f64 / 2.0 - c.x * k, h as f64 / 2.0 - c.y * k);
        let m = Mat3([k, 0.0, x, 0.0, k, y, 0.0, 0.0, 1.0]);
        let mut doc = Document::new(w, h, yarumi_document::Depth::U8);
        doc.color = self.d()?.doc().color.clone();
        let layer = Box::new(yarumi_vector::svg::layer("", art, m));
        edit::apply(&mut doc, Command::Add { layer, above: None }).ok()?;
        crate::develop::finish(&mut doc, &self.dev.cache);
        let px: Vec<u8> = yarumi_document::composite::flatten(&doc)
            .data
            .iter()
            .flat_map(|c| {
                // On grey, where dark and light parts can both be seen.
                let s = self
                    .doc_to_screen([c[0], c[1], c[2]])
                    .map(|v| v * c[3] + 0.6 * (1.0 - c[3]));
                [s[0], s[1], s[2], 1.0].map(|v| (v.clamp(0.0, 1.0) * 255.0 + 0.5) as u8)
            })
            .collect();
        Some(crate::state::image(&px, w, h))
    }

    /// Change the assets and the active drawing in one step. `f` returns what is chosen afterwards.
    fn change_kit(
        &mut self,
        name: &str,
        f: impl FnOnce(&mut Kit, &mut Art, &[ObjectId]) -> Result<Vec<ObjectId>, String>,
    ) {
        let Some(b) = self.board_open() else {
            return self.say("Choose objects of a drawing first");
        };
        let ids = self.chosen();
        let Some(mut k) = self.d().map(|d| d.doc().kit.clone()) else {
            return;
        };
        let mut art = (*b.art).clone();
        match f(&mut k, &mut art, &ids) {
            Ok(ids) => {
                if let Some(d) = self.dm() {
                    d.ed.edit_live(|x| x.kit = k);
                }
                self.put_art(b.layer, art, name, true);
                self.choose_objects(ids);
            }
            Err(e) => self.say(&e),
        }
    }

    pub fn asset_param(&mut self, id: &str, v: f32, text: &str, done: bool) {
        self.dirty.panels = true;
        if id == "find" {
            self.files.objects.assets.find = text.into();
            return;
        }
        let Some(kit) = self.d().map(|d| d.doc().kit.clone()) else {
            return;
        };
        if let Some(g) = id.strip_prefix("in:") {
            let wanted = self.files.objects.assets.find.to_lowercase();
            let is = |w: &&Swatch| {
                w.group == g && (w.name.to_lowercase().contains(&wanted) || w.group.to_lowercase().contains(&wanted))
            };
            if let Some(w) = kit.swatches.iter().filter(is).nth(v as usize) {
                self.files.objects.assets.swatch = Some(w.id);
                self.apply_swatch(w, text == "menu");
            }
            return;
        }
        if let Some(n) = id.strip_prefix("style:").and_then(|n| n.parse().ok()) {
            let Some(t) = kit.style(n).cloned() else { return };
            self.files.objects.assets.style = Some(n);
            if !self.chosen().is_empty() {
                self.change_objects("Apply style", |a, ids| {
                    for i in ids {
                        if let Some(o) = a.get_mut(*i) {
                            kit::dress(o, &t);
                        }
                    }
                    Ok(ids.to_vec())
                });
            }
            return;
        }
        if let Some(n) = id.strip_prefix("text:").and_then(|n| n.parse().ok()) {
            let Some(t) = find(&kit.texts, Some(n), |t| t.id).cloned() else {
                return;
            };
            self.files.objects.assets.text = Some(n);
            if !self.chosen().is_empty() {
                self.change_objects("Apply text style", |a, ids| {
                    let mut any = false;
                    for i in ids {
                        any |= a.get_mut(*i).is_some_and(|o| kit::dress_text(o, &t));
                    }
                    any.then(|| ids.to_vec())
                        .ok_or("There is no text among the chosen objects".into())
                });
            }
            return;
        }
        if id.starts_with("b-") || id.starts_with("brush:") {
            return self.brush_asset(id, text);
        }
        if id.starts_with("x-") {
            return self.text_style_param(id, text.trim(), &kit);
        }
        let s = &self.files.objects.assets;
        let swatch = find(&kit.swatches, s.swatch, |w| w.id).cloned();
        let style = find(&kit.styles, s.style, |t| t.id).cloned();
        let symbol = find(&kit.symbols, s.symbol, |y| y.id).cloned();
        let name = text.trim().to_string();
        match (id, swatch, style, symbol) {
            ("w-link", ..) => drop(self.tool.opts.insert("swatch-link".into(), v)),
            ("w-color", Some(_), ..) if text == "pick" => {
                let start = kit
                    .swatch(s.swatch.unwrap_or(0))
                    .map(|w| self.doc_to_screen(sample(&w.paint)));
                self.pick_color("Swatch", start.unwrap_or([0.0; 3]), |a, c, done| {
                    a.asset_param("w-color", 0.0, &format!("#{}", p::to_hex(c)), done);
                });
            }
            ("w-color", Some(mut w), ..) => {
                let Some(c) = p::from_hex(text).map(|c| self.to_doc(c)) else {
                    return;
                };
                let a = match &w.paint {
                    Paint::Flat(c) => c[3],
                    _ => 1.0,
                };
                w.paint = Paint::Flat([c[0], c[1], c[2], a]);
                if let Some(d) = self.dm() {
                    d.ed.edit_live(|d| kit::set_swatch(d, w));
                    if done {
                        d.ed.commit("Change swatch");
                    }
                }
                self.dirty.overlay = true;
            }
            ("w-name", Some(w), ..) if !name.is_empty() => {
                self.edit_doc("Rename swatch", |d| kit::set_swatch(d, Swatch { name, ..w }))
            }
            ("w-group", Some(w), ..) => {
                self.edit_doc("Sort swatch", |d| kit::set_swatch(d, Swatch { group: name, ..w }))
            }
            ("w-take", Some(mut w), ..) => {
                let look = self.leading().and_then(|o| o.looks.last().cloned());
                let Some(l) = look else {
                    return self.say("Choose an object with a fill first");
                };
                w.paint = l.paint;
                self.edit_doc("Change swatch", |d| kit::set_swatch(d, w));
            }
            ("w-delete", Some(w), ..) => self.edit_doc("Delete swatch", |d| kit::remove_swatch(d, w.id)),
            ("w-add", ..) => {
                let c = self.to_doc(self.fg);
                let name = format!("#{}", p::to_hex(self.fg));
                self.add_swatches("", vec![(name, Paint::Flat([c[0], c[1], c[2], 1.0]))]);
            }
            ("w-add-object", ..) => self.add_object_paints(),
            ("w-pattern", ..) => self.new_pattern(),
            ("w-parts", Some(w), ..) => {
                if let Paint::Tile(t) = &w.paint {
                    self.show_pattern(t);
                }
            }
            ("w-palette", ..) => match self.d().and_then(|d| d.doc().palette.clone()) {
                Some(p) => self.add_palette(&p),
                None => self.say("This document has no palette; the Colour tab makes one, also from harmonies"),
            },
            ("w-load", ..) => self.pick_files(
                "Add a palette",
                &[("Palettes", crate::colour::PALETTES)],
                false,
                |a, f| {
                    let name = f[0].file_stem().unwrap_or_default().to_string_lossy().into_owned();
                    let r = std::fs::read(&f[0]).map_err(|e| e.to_string());
                    match r.and_then(|d| Palette::read(&name, &d)) {
                        Ok(p) => a.add_palette(&p),
                        Err(e) => a.fail(&e),
                    }
                },
            ),
            ("w-save", ..) => self.save_swatches(&kit),
            ("t-name", _, Some(t), _) if !name.is_empty() => self.edit_doc("Rename style", |d| {
                if let Some(x) = d.kit.styles.iter_mut().find(|x| x.id == t.id) {
                    x.name = name;
                }
            }),
            ("t-update", _, Some(t), _) => {
                let Some(o) = self.leading().filter(|o| !o.looks.is_empty()) else {
                    return self.say("Choose an object with a fill or stroke first");
                };
                let new = kit::style_of(&o, t.id, &t.name);
                self.edit_doc("Change style", |d| kit::set_style(d, new));
            }
            ("t-delete", _, Some(t), _) => self.edit_doc("Delete style", |d| kit::remove_style(d, t.id)),
            ("t-add", ..) => {
                let Some(o) = self.leading().filter(|o| !o.looks.is_empty()) else {
                    return self.say("Choose an object with a fill or stroke first");
                };
                let mut new = None;
                self.change_kit("New style", |k, a, ids| {
                    let id = k.new_id();
                    k.styles
                        .push(kit::style_of(&o, id, &format!("Style {}", k.styles.len() + 1)));
                    if let Some(o) = a.get_mut(o.id) {
                        o.style = Some(id);
                    }
                    new = Some(id);
                    Ok(ids.to_vec())
                });
                self.files.objects.assets.style = new;
            }
            ("y-choose", ..) => {
                let wanted = self.files.objects.assets.find.to_lowercase();
                let is =
                    |y: &&Symbol| y.name.to_lowercase().contains(&wanted) || y.tags.to_lowercase().contains(&wanted);
                let y = (v as usize).checked_sub(1);
                self.files.objects.assets.symbol = y.and_then(|i| kit.symbols.iter().filter(is).nth(i)).map(|y| y.id);
            }
            ("y-add", ..) => self.new_symbol(),
            ("y-detach", ..) => self.change_objects("Detach from symbol", |a, ids| {
                let mut any = false;
                for i in ids {
                    if let Some(o) = a.get_mut(*i) {
                        any |= o.symbol.take().is_some();
                    }
                }
                any.then(|| ids.to_vec())
                    .ok_or("None of these is a copy of a symbol".into())
            }),
            ("y-place", _, _, Some(y)) => self.place_symbol(&y),
            ("y-picture", _, _, Some(y)) if text.ends_with("up") => self.place_symbol(&y),
            ("y-name" | "y-tags", _, _, Some(y)) => self.edit_doc("Rename symbol", |d| {
                if let Some(x) = d.kit.symbols.iter_mut().find(|x| x.id == y.id) {
                    match id {
                        "y-tags" => x.tags = name,
                        _ if !name.is_empty() => x.name = name,
                        _ => {}
                    }
                }
            }),
            ("y-replace", _, _, Some(y)) => self.replace_with(&y),
            ("y-variant", _, _, Some(mut y)) => {
                let mut new = 0;
                self.edit_doc("Duplicate symbol", |d| {
                    new = d.kit.new_id();
                    (y.id, y.name) = (new, format!("{} variant", y.name));
                    d.kit.symbols.push(y);
                });
                self.files.objects.assets.symbol = Some(new);
            }
            ("y-delete", _, _, Some(y)) => self.edit_doc("Delete symbol", |d| kit::remove_symbol(d, y.id)),
            ("take", ..) => self.take_assets(),
            _ => {}
        }
    }

    fn text_style_param(&mut self, id: &str, name: &str, kit: &Kit) {
        let now = find(&kit.texts, self.files.objects.assets.text, |t| t.id).cloned();
        let lead = self.leading().and_then(|o| geometry::text_of(&o));
        match (id, now, lead) {
            ("x-name", Some(t), _) if !name.is_empty() => self.edit_doc("Rename text style", |d| {
                if let Some(x) = d.kit.texts.iter_mut().find(|x| x.id == t.id) {
                    x.name = name.into();
                }
            }),
            ("x-delete", Some(t), _) => self.edit_doc("Delete text style", |d| kit::remove_text_style(d, t.id)),
            ("x-update", Some(t), Some(s)) => {
                let new = kit::text_style_of(&s, t.id, &t.name, t.paragraph);
                self.edit_doc("Change text style", |d| kit::set_text_style(d, new));
            }
            ("x-letters" | "x-paragraphs", _, Some(s)) => {
                let paragraph = id == "x-paragraphs";
                let mut new = None;
                self.change_kit("New text style", |k, a, ids| {
                    let id = k.new_id();
                    let kind = if paragraph { "Paragraph" } else { "Letters" };
                    let t = kit::text_style_of(&s, id, &format!("{kind} {}", k.texts.len() + 1), paragraph);
                    if let Some(o) = ids.last().and_then(|i| a.get_mut(*i)) {
                        kit::dress_text(o, &t);
                    }
                    k.texts.push(t);
                    new = Some(id);
                    Ok(ids.to_vec())
                });
                self.files.objects.assets.text = new;
            }
            ("x-letters" | "x-paragraphs" | "x-update", ..) => self.say("Choose a text first"),
            _ => {}
        }
    }

    /// The object chosen last.
    fn leading(&self) -> Option<Arc<Object>> {
        self.board_here()?.art.get(*self.chosen().last()?).cloned()
    }
    fn apply_swatch(&mut self, w: &Swatch, stroke: bool) {
        if self.chosen().is_empty() {
            let c = self.doc_to_screen(sample(&w.paint));
            if stroke {
                self.bg = c;
            } else {
                self.set_fg(c);
            }
            return self.say("Nothing is chosen, so the swatch became the colour for new objects");
        }
        let link = self.tool.on("swatch-link");
        self.change_objects("Apply swatch", |a, ids| {
            let mut any = false;
            for i in ids {
                let Some(o) = a.get_mut(*i) else { continue };
                let Some(f) = geometry::path(o).map(|p| yarumi_vector::kurbo::Shape::bounding_box(&p)) else {
                    continue;
                };
                // The topmost of its kind is the one that is seen.
                if let Some(l) = o.looks.iter_mut().rev().find(|l| l.pen().is_some() == stroke) {
                    kit::paint(l, w, f);
                    if !link {
                        l.swatch = None;
                    }
                    (o.style, any) = (None, true);
                }
            }
            any.then(|| ids.to_vec()).ok_or(format!(
                "The chosen objects have no {}",
                if stroke { "stroke" } else { "fill" }
            ))
        });
    }
    fn add_swatches(&mut self, group: &str, list: Vec<(String, Paint)>) {
        let mut last = None;
        let mut n = 0;
        let group = group.to_string();
        self.edit_doc("Add swatches", |d| {
            for (name, paint) in list {
                if let Some(s) = d.kit.swatches.iter().find(|s| s.paint == paint && s.group == group) {
                    last = Some(s.id);
                    continue;
                }
                let id = d.kit.new_id();
                d.kit.swatches.push(Swatch {
                    id,
                    name,
                    group: group.clone(),
                    paint,
                });
                (last, n) = (Some(id), n + 1);
            }
        });
        self.files.objects.assets.swatch = last;
        self.say(&match n {
            0 => "These colours are swatches already".to_string(),
            1 => "Added a swatch".into(),
            n => format!("Added {n} swatches"),
        });
    }
    /// Every paint of the chosen objects becomes a swatch, which they follow from then on.
    fn add_object_paints(&mut self) {
        let screen = |a: &App, c: [f32; 3]| format!("#{}", p::to_hex(a.doc_to_screen(c)));
        let link = self.tool.on("swatch-link");
        let mut paints: Vec<(String, Paint)> = Vec::new();
        if let Some(b) = self.board_here() {
            let ids = self.chosen();
            let inside = |o: &Object| b.art.trail(o.id).iter().any(|t| ids.contains(&t.id));
            for (_, o) in b.art.walk().into_iter().filter(|(_, o)| inside(o)) {
                for l in o.looks.iter().filter(|l| l.swatch.is_none()) {
                    if !paints.iter().any(|x| x.1 == l.paint) {
                        let name = match &l.paint {
                            Paint::Flat(_) => screen(self, sample(&l.paint)),
                            Paint::Ramp(_) => format!("Gradient {}", paints.len() + 1),
                            Paint::Tile(_) => format!("Pattern {}", paints.len() + 1),
                            Paint::Net(_) => format!("Mesh {}", paints.len() + 1),
                        };
                        paints.push((name, l.paint.clone()));
                    }
                }
            }
        }
        let mut last = None;
        self.change_kit("Paints to swatches", |k, a, ids| {
            if paints.is_empty() {
                return Err("Choose objects with colours that are no swatches yet".into());
            }
            let mut known: Vec<(KitId, Paint)> = Vec::new();
            for (name, paint) in paints {
                let old = k.swatches.iter().find(|s| s.paint == paint).map(|s| s.id);
                let id = old.unwrap_or_else(|| {
                    let id = k.new_id();
                    k.swatches.push(Swatch {
                        id,
                        name,
                        group: String::new(),
                        paint: paint.clone(),
                    });
                    id
                });
                last = Some(id);
                known.push((id, paint));
            }
            let inside: Vec<ObjectId> = a
                .walk()
                .iter()
                .map(|(_, o)| o.id)
                .filter(|i| link && a.trail(*i).iter().any(|t| ids.contains(&t.id)))
                .collect();
            for i in inside {
                let Some(o) = a.get_mut(i) else { continue };
                for l in o.looks.iter_mut().filter(|l| l.swatch.is_none()) {
                    l.swatch = known.iter().find(|k| k.1 == l.paint).map(|k| k.0);
                }
            }
            Ok(ids.to_vec())
        });
        if last.is_some() {
            self.files.objects.assets.swatch = last;
        }
    }
    fn add_palette(&mut self, q: &Palette) {
        let one = |c: &[u8; 3]| {
            let s = float(*c);
            let d = self.to_doc(s);
            (format!("#{}", p::to_hex(s)), Paint::Flat([d[0], d[1], d[2], 1.0]))
        };
        let list = q.colors.iter().map(one).collect();
        let name = if q.name.is_empty() { "Palette" } else { &q.name };
        self.add_swatches(name, list);
    }
    fn save_swatches(&mut self, kit: &Kit) {
        let flat = kit.swatches.iter().filter(|w| matches!(w.paint, Paint::Flat(_)));
        let q = Palette {
            name: "Swatches".into(),
            colors: flat.map(|w| byte(self.doc_to_screen(sample(&w.paint)))).collect(),
            only: false,
        };
        if q.colors.is_empty() {
            return self.say("Palette files hold single colours only, and there are none");
        }
        self.pick_target(
            "Export swatches",
            "Swatches.gpl",
            "gpl",
            move |a, f| match yarumi_formats::write_file(&f, q.write("gpl").as_bytes(), true) {
                Ok(()) => a.say(&format!(
                    "Wrote {} colours to {}; gradients stay in projects",
                    q.colors.len(),
                    f.display()
                )),
                Err(e) => a.fail(&e.to_string()),
            },
        );
    }

    fn new_symbol(&mut self) {
        let mut new = None;
        self.change_kit("New symbol", |k, a, ids| {
            let plain = |o: &Object| matches!(o.kind, Kind::Group(_)) && o.combine.is_none() && o.symbol.is_none();
            let id = match ids {
                [] => return Err("Choose what the symbol should hold first".into()),
                [i] if a.get(*i).is_some_and(|o| plain(o)) => *i,
                _ => a
                    .group(ids)
                    .ok_or("Objects of different groups cannot become one symbol")?,
            };
            let Some(g) = a.get_mut(id) else {
                return Err("Choose what the symbol should hold first".into());
            };
            let name = if g.name.is_empty() {
                format!("Symbol {}", k.symbols.len() + 1)
            } else {
                g.name.clone()
            };
            g.name.clone_from(&name);
            new = Some(kit::new_symbol(k, g, &name));
            Ok(vec![id])
        });
        if new.is_some() {
            self.files.objects.assets.symbol = new;
        }
    }
    /// Put a copy into the middle of what is seen.
    fn place_symbol(&mut self, y: &Symbol) {
        let Some(at) = self.pos(self.size.0 / 2.0, self.size.1 / 2.0) else {
            return;
        };
        let mut o = kit::copy_of(y);
        let Some(c) = geometry::bounds(&o, Affine::IDENTITY).map(|r| r.center()) else {
            return self.say("This symbol is empty");
        };
        geometry::transform(&mut o, Affine::translate((at.0 - c.x, at.1 - c.y)), false);
        self.add_object(o);
    }
    fn replace_with(&mut self, y: &Symbol) {
        let y = y.clone();
        self.change_objects("Replace with symbol", move |a, ids| {
            let mut out = Vec::new();
            for i in a.outermost(ids) {
                let Some(was) = a.get(i).cloned() else { continue };
                let mut o = kit::copy_of(&y);
                if was.symbol.is_some() {
                    o.xform = was.xform;
                } else if let (Some(from), Some(to)) = (
                    geometry::bounds(&o, Affine::IDENTITY),
                    geometry::bounds(&was, Affine::IDENTITY),
                ) {
                    geometry::transform(&mut o, Affine::translate(to.center() - from.center()), false);
                }
                (o.opacity, o.blend) = (was.opacity, was.blend);
                a.number(&mut o);
                out.push(o.id);
                if let Some((list, n)) = a.siblings_mut(i) {
                    list[n] = Arc::new(o);
                }
            }
            if out.is_empty() {
                Err("Choose the objects to replace first".into())
            } else {
                Ok(out)
            }
        });
    }

    fn take_assets(&mut self) {
        let kinds: &[(&str, &[&str])] = &[("Projects", &["yphoto"])];
        self.pick_files("Take assets from a project", kinds, false, |a, f| {
            let file = f[0].clone();
            a.job(
                "Reading the project",
                move |_| yarumi_project::load(&file).map_err(|e| e.to_string()),
                |a, from| {
                    let Some(to) = a.d().map(|d| d.doc().color.clone()) else {
                        return;
                    };
                    let mut k = from.kit.clone();
                    if from.color != to {
                        match Converter::new(&from.color, &to, Rendering::RelativeColorimetric) {
                            Ok(c) => k.recolor(&|v| c.color(v)),
                            Err(e) => return a.fail(&e.to_string()),
                        }
                    }
                    let mut n = 0;
                    a.edit_doc("Take assets", |d| n = kit::import(&mut d.kit, &k));
                    a.say(&match n {
                        0 => "There is nothing new in that project".to_string(),
                        n => format!("Took over {n} swatches, styles, brushes and symbols"),
                    });
                },
            );
        });
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn contrast_follows_the_guideline() {
        assert!((super::contrast([0.0; 3], [1.0; 3]) - 21.0).abs() < 0.01);
        // The grey that just passes on white.
        let g = 118.0 / 255.0;
        assert!((super::contrast([g; 3], [1.0; 3]) - 4.54).abs() < 0.01);
    }
}
