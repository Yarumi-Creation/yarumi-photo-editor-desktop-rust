//! How text is set: the controls that every kind of text shares, whether it is a layer or an object of a drawing.

use crate::panels::fonts;
use crate::params::{self as p, Param};
use crate::state::App;
use std::sync::Arc;
use yarumi_document::art::{Art, Kind, Look, Object, Paint};
use yarumi_vector::text::{self, Align, Span, TextSpec};

const WEIGHTS: [(&str, u16); 6] = [
    ("Thin", 100),
    ("Light", 300),
    ("Regular", 400),
    ("Medium", 500),
    ("Bold", 700),
    ("Black", 900),
];
const WIDTHS: [&str; 9] = [
    "Ultra condensed",
    "Extra condensed",
    "Condensed",
    "Semi-condensed",
    "Normal",
    "Semi-expanded",
    "Expanded",
    "Extra expanded",
    "Ultra expanded",
];
/// Features with a switch: the letters, what they do, and whether fonts have them on by themselves.
const FEATURES: [(&str, &str, bool); 9] = [
    ("liga", "Ligatures", true),
    ("kern", "Kerning", true),
    ("dlig", "Rare ligatures", false),
    ("smcp", "Small capitals", false),
    ("onum", "Old-style figures", false),
    ("tnum", "Figures of one width", false),
    ("frac", "Fractions", false),
    ("swsh", "Swashes", false),
    ("salt", "Other letter shapes", false),
];
/// Size and height of raised and lowered letters.
const PLACES: [(&str, f32, f32); 2] = [("Superscript", 0.6, 340.0), ("Subscript", 0.6, -140.0)];
/// Fonts shown at once while browsing.
const SHOWN: usize = 8;

#[derive(Default)]
pub struct Letters {
    /// The letters chosen in the text field, by their bytes.
    pub range: Option<(usize, usize)>,
    find: String,
    pictures: std::cell::RefCell<std::collections::HashMap<String, slint::Image>>,
}

fn weight(w: u16) -> usize {
    WEIGHTS.iter().position(|x| x.1 >= w).unwrap_or(2)
}

impl App {
    /// Sections that are closed until they are opened.
    fn unfolded(&self, id: &str) -> bool {
        self.open_groups.contains(&format!("fold-{id}"))
    }
    /// What a text says and how it is set, without its colours.
    pub fn text_params(&self, t: &TextSpec, v: &mut Vec<Param>) {
        v.push(p::multiline("text", "Text", &t.text));
        let r = text::report(t);
        for f in &r.missing {
            v.push(p::note(&format!("\"{f}\" is not installed; another font is used.")));
        }
        if !r.others.is_empty() {
            v.push(p::note(&format!(
                "Letters the font does not have are taken from {}.",
                r.others.join(", ")
            )));
        }
        if r.unknown > 0 {
            v.push(p::note(&format!(
                "No installed font has {} of these letters.",
                r.unknown
            )));
        }
        if r.hidden > 0 {
            v.push(p::note(&if t.along.is_some() {
                format!("{} letters do not fit on the path and are not shown.", r.hidden)
            } else {
                format!("{} lines do not fit into the area and are not shown.", r.hidden)
            }));
        }
        v.push(crate::panels::font_choice("font", &t.font));
        let open = self.unfolded("fonts");
        v.push(p::header("fold-fonts", "Browse fonts", open));
        if open {
            self.font_list(v);
        }
        v.push(p::choice(
            "weight",
            "Weight",
            WEIGHTS.iter().map(|w| w.0),
            weight(t.weight),
        ));
        v.push(p::toggle("italic", "Italic", t.italic));
        v.push(p::slider("size", "Size", t.size, 4.0, 500.0, 48.0, 0));
        let sides = ["Left", "Centre", "Right", "Justify"];
        v.push(p::choice("align", "Align", sides, t.align as usize));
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

        if let Some((a, _)) = self
            .letters
            .range
            .filter(|r| r.0 < r.1 && t.text.get(r.0..r.1).is_some())
        {
            v.push(p::title("The selected letters"));
            let s = t
                .spans
                .iter()
                .find(|s| s.from <= a && a < s.to)
                .cloned()
                .unwrap_or_default();
            let rest = || ["As the rest".to_string()].into_iter();
            let i = s.font.as_ref().map_or(0, |f| {
                fonts().iter().position(|x| x.eq_ignore_ascii_case(f)).unwrap_or(0) + 1
            });
            v.push(p::choice("p:font", "Font", rest().chain(fonts().iter().cloned()), i));
            let names = rest().chain(WEIGHTS.iter().map(|w| w.0.to_string()));
            v.push(p::choice(
                "p:weight",
                "Weight",
                names,
                s.weight.map_or(0, |w| weight(w) + 1),
            ));
            v.push(p::toggle("p:italic", "Italic", s.italic.unwrap_or(t.italic)));
            let at = PLACES.iter().position(|x| s.scale == Some(x.1) && s.rise == Some(x.2));
            let names = ["Normal"].into_iter().chain(PLACES.iter().map(|x| x.0));
            v.push(p::choice("p:place", "Position", names, at.map_or(0, |i| i + 1)));
            v.push(p::slider(
                "p:scale",
                "Size (%)",
                s.scale.unwrap_or(1.0) * 100.0,
                10.0,
                400.0,
                100.0,
                0,
            ));
            v.push(p::slider(
                "p:rise",
                "Raised by",
                s.rise.unwrap_or(t.rise),
                -1000.0,
                1000.0,
                t.rise,
                0,
            ));
            v.push(p::slider(
                "p:tracking",
                "Letter spacing",
                s.tracking.unwrap_or(t.tracking),
                -200.0,
                1000.0,
                t.tracking,
                0,
            ));
            v.push(p::button("p:plain", "Set them like the rest"));
        } else {
            v.push(p::note("Select letters in the text field to set them differently."));
        }

        let open = self.unfolded("letters");
        v.push(p::header("fold-letters", "More for letters", open));
        if open {
            v.push(p::choice(
                "stretch",
                "Width",
                WIDTHS,
                t.stretch.clamp(1, 9) as usize - 1,
            ));
            v.push(p::slider("rise", "Raised by", t.rise, -1000.0, 1000.0, 0.0, 0));
            for (tag, name, on) in FEATURES {
                let now = t.features.get(tag).map_or(on, |v| *v > 0);
                v.push(p::toggle(&format!("feature:{tag}"), name, now));
            }
            let set = (1..=20)
                .find(|i| t.features.contains_key(&format!("ss{i:02}")))
                .unwrap_or(0);
            let names = ["None".to_string()]
                .into_iter()
                .chain((1..=20).map(|i| format!("Set {i}")));
            v.push(p::choice("feature-set", "Style set", names, set));
            v.push(p::note("A font shows only the features it has. Variable fonts follow the weight; other axes are not supported."));
        }
        let open = self.unfolded("paragraphs");
        v.push(p::header("fold-paragraphs", "Paragraphs and area", open));
        if open {
            v.push(p::slider("gap", "Between them", t.gap, 0.0, 5.0, 0.0, 2));
            v.push(p::slider("first", "First line in", t.first, -5.0, 10.0, 0.0, 2));
            v.push(p::slider("indent", "All lines in", t.indent, 0.0, 10.0, 0.0, 2));
            v.push(p::slider(
                "wrap",
                "Wrap width",
                t.width.unwrap_or(0.0),
                0.0,
                4000.0,
                0.0,
                0,
            ));
            if t.width.is_some() && t.along.is_none() {
                v.push(p::slider(
                    "height",
                    "Height",
                    t.height.unwrap_or(0.0),
                    0.0,
                    4000.0,
                    0.0,
                    0,
                ));
                if t.height.is_some() {
                    v.push(p::slider("columns", "Columns", t.columns as f32, 1.0, 8.0, 1.0, 0));
                    v.push(p::slider("gutter", "Between columns", t.gutter, 0.0, 10.0, 1.0, 2));
                }
            }
        }
        if t.along.is_some() {
            v.push(p::percent("start", "Start on the path", t.start));
            v.push(p::toggle("flip", "Other side of the path", t.flip));
        }
    }

    /// Installed fonts, each written in itself.
    fn font_list(&self, v: &mut Vec<Param>) {
        let l = &self.letters;
        v.push(Param {
            kind: "search".into(),
            ..p::hinted("font-find", "", &l.find, "Search fonts")
        });
        let wanted = l.find.to_lowercase();
        let list: Vec<&String> = fonts()
            .iter()
            .skip(1)
            .filter(|f| f.to_lowercase().contains(&wanted))
            .collect();
        for f in list.iter().take(SHOWN) {
            let known = l.pictures.borrow().get(*f).cloned();
            let Some(i) = known.or_else(|| {
                let spec = TextSpec {
                    text: f.to_string(),
                    font: f.to_string(),
                    ..Default::default()
                };
                let mut o = Object::new(Kind::Text(serde_json::to_value(spec).ok()?));
                o.looks = vec![Look::fill(Paint::Flat([0.0, 0.0, 0.0, 1.0]))];
                let i = self.picture_of(Arc::new(o), 280, 40)?;
                l.pictures.borrow_mut().insert(f.to_string(), i.clone());
                Some(i)
            }) else {
                // Fonts of signs cannot write their own name.
                v.push(p::button(&format!("font-show:{f}"), f));
                continue;
            };
            v.push(p::tip(p::pad(&format!("font-show:{f}"), f, i, 40.0 / 280.0), f));
        }
        if list.len() > SHOWN {
            v.push(p::note(&format!(
                "{} more; type a part of the name.",
                list.len() - SHOWN
            )));
        }
    }

    /// Notes from the text field and the font search. False when it was something else.
    pub fn letters_param(&mut self, id: &str, v: f32, t: &str) -> bool {
        match id {
            "text:sel" => {
                let (a, b) = (v.max(0.0) as usize, t.parse::<f32>().unwrap_or(0.0).max(0.0) as usize);
                let r = Some((a.min(b), a.max(b))).filter(|r| r.0 < r.1);
                if self.letters.range != r {
                    self.letters.range = r;
                    self.dirty.panels = true;
                }
            }
            "font-find" => {
                self.letters.find = t.into();
                self.dirty.panels = true;
            }
            _ if id.ends_with(":sel") => {}
            _ => return false,
        }
        true
    }
}

/// A changed control put into the text. False when the control was not one of those. `range` are the selected letters.
pub fn set_text(s: &mut TextSpec, what: &str, v: f32, t: &str, range: Option<(usize, usize)>) -> bool {
    let letters = |s: &TextSpec| {
        let a = (s.font.clone(), s.weight, s.italic, s.stretch);
        (a, s.size, s.tracking, s.features.clone(), s.rise)
    };
    let lines = |s: &TextSpec| (s.align, s.leading, s.gap, s.first, s.indent);
    let was = (letters(s), lines(s));
    let on = v > 0.5;
    if let Some(what) = what.strip_prefix("p:") {
        let Some((a, b)) = range else { return true };
        let own = (s.italic, s.rise, s.tracking);
        s.style(a, b, |x| match what {
            "font" => {
                x.font = (v as usize).checked_sub(1).map(|i| crate::panels::font_at(i as f32));
            }
            "weight" => x.weight = (v as usize).checked_sub(1).map(|i| WEIGHTS[i.min(5)].1),
            "italic" => x.italic = Some(on).filter(|v| *v != own.0),
            "place" => {
                let at = (v as usize).checked_sub(1).map(|i| PLACES[i.min(1)]);
                (x.scale, x.rise) = (at.map(|p| p.1), at.map(|p| p.2));
            }
            "scale" => x.scale = Some(v / 100.0).filter(|v| *v != 1.0),
            "rise" => x.rise = Some(v).filter(|v| *v != own.1),
            "tracking" => x.tracking = Some(v).filter(|v| *v != own.2),
            _ => {
                *x = Span {
                    from: x.from,
                    to: x.to,
                    ..Default::default()
                }
            }
        });
        return true;
    }
    if let Some(tag) = what.strip_prefix("feature:") {
        let usual = FEATURES.iter().any(|f| f.0 == tag && f.2);
        if on == usual {
            s.features.remove(tag);
        } else {
            s.features.insert(tag.into(), on as u32);
        }
    } else if let Some(f) = what.strip_prefix("font-show:") {
        if t.is_empty() || t.ends_with("up") {
            s.font = f.into();
        }
    } else {
        match what {
            "text" => s.retext(t),
            "font" => s.font = crate::panels::font_at(v),
            "weight" => s.weight = WEIGHTS[(v as usize).min(WEIGHTS.len() - 1)].1,
            "italic" => s.italic = on,
            "stretch" => s.stretch = (v as u8).min(8) + 1,
            "size" => s.size = v,
            "align" => s.align = [Align::Left, Align::Center, Align::Right, Align::Justify][(v as usize).min(3)],
            "tracking" => s.tracking = v,
            "leading" => s.leading = v,
            "rise" => s.rise = v,
            "feature-set" => {
                s.features.retain(|k, _| !k.starts_with("ss"));
                if v >= 1.0 {
                    s.features.insert(format!("ss{:02}", v as u32), 1);
                }
            }
            "gap" => s.gap = v,
            "first" => s.first = v,
            "indent" => s.indent = v,
            "wrap" => s.width = (v >= 1.0).then_some(v),
            "height" => s.height = (v >= 1.0).then_some(v),
            "columns" => s.columns = v.clamp(1.0, 20.0) as u8,
            "gutter" => s.gutter = v,
            "start" => s.start = v / 100.0,
            "flip" => s.flip = on,
            _ => return false,
        }
    }
    // Set by hand now, so it no longer follows its style.
    if letters(s) != was.0 {
        s.char_style = None;
    }
    if lines(s) != was.1 {
        s.para_style = None;
    }
    true
}

impl App {
    /// The chosen text goes along the other chosen object.
    pub fn text_on_path(&mut self) {
        self.change_objects("Text on a path", |a, ids| {
            let text = |a: &Art, i: &u64| a.get(*i).is_some_and(|o| matches!(o.kind, Kind::Text(_)));
            let (Some(t), Some(o)) = (ids.iter().find(|i| text(a, i)), ids.iter().find(|i| !text(a, i))) else {
                return Err("Choose a text and a path first".into());
            };
            use yarumi_vector::geometry;
            let path = a.get(*o).and_then(|o| geometry::path(o)).filter(|p| !p.is_empty());
            let path = path.ok_or("A group has no path of its own; choose one shape")?;
            let m = geometry::placed(a, *t);
            if m.determinant().abs() < 1e-12 {
                return Err("This text is flat and cannot follow a path".into());
            }
            let along = (m.inverse() * geometry::placed(a, *o) * path).to_svg();
            if let Some(Kind::Text(v)) = a.get_mut(*t).map(|o| &mut o.kind) {
                v["along"] = along.into();
            }
            Ok(vec![*t])
        });
    }
    pub fn text_off_path(&mut self) {
        self.change_objects("Text off the path", |a, ids| {
            let mut any = false;
            for i in ids {
                if let Some(Kind::Text(v)) = a.get_mut(*i).map(|o| &mut o.kind)
                    && let Some(v) = v.as_object_mut()
                {
                    any |= v.remove("along").is_some_and(|v| !v.is_null());
                }
            }
            any.then(|| ids.to_vec())
                .ok_or("None of these is text on a path".into())
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn text_controls_keep_to_what_they_are_about() {
        let mut s = TextSpec {
            text: "H2O".into(),
            char_style: Some(1),
            para_style: Some(2),
            ..Default::default()
        };
        assert!(set_text(&mut s, "p:place", 2.0, "", Some((1, 2))));
        assert_eq!((s.spans.len(), s.spans[0].scale, s.char_style), (1, Some(0.6), Some(1)));
        set_text(&mut s, "p:place", 0.0, "", Some((1, 2)));
        assert!(s.spans.is_empty());
        set_text(&mut s, "leading", 2.0, "", None);
        assert_eq!((s.char_style, s.para_style), (Some(1), None));
        set_text(&mut s, "feature:liga", 0.0, "", None);
        assert_eq!((s.features["liga"], s.char_style), (0, None));
        set_text(&mut s, "feature:liga", 1.0, "", None);
        set_text(&mut s, "font-show:Arial", 0.1, "0.5 move", None);
        assert!(s.features.is_empty() && s.font.is_empty() && !set_text(&mut s, "k0:color", 0.0, "", None));
    }
}
