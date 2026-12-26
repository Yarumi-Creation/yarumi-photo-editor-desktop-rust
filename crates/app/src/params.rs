//! Builders for the controls Rust sends to the window, and readers for what comes back.

use slint::{Color, ModelRc, SharedString, VecModel};
pub use yarumi_ui::Param;

pub fn model<T: Clone + 'static>(v: Vec<T>) -> ModelRc<T> {
    ModelRc::new(VecModel::from(v))
}
/// Equal lists give the same model, so that an unchanged control compares equal and is left alone.
pub fn strings<S: AsRef<str>>(v: impl IntoIterator<Item = S>) -> ModelRc<SharedString> {
    thread_local!(static KNOWN: std::cell::RefCell<std::collections::HashMap<Vec<String>, ModelRc<SharedString>>> = Default::default());
    let v: Vec<String> = v.into_iter().map(|s| s.as_ref().to_string()).collect();
    KNOWN.with_borrow_mut(|k| {
        if k.len() > 500 {
            k.clear();
        }
        k.entry(v)
            .or_insert_with_key(|v| model(v.iter().map(|s| s.as_str().into()).collect()))
            .clone()
    })
}

/// Colours for `swatches`, shared like [`strings`].
fn colors(v: &[[f32; 3]]) -> ModelRc<Color> {
    thread_local!(static KNOWN: std::cell::RefCell<std::collections::HashMap<Vec<u32>, ModelRc<Color>>> = Default::default());
    let v: Vec<u32> = v.iter().map(|c| to_color(*c).as_argb_encoded()).collect();
    KNOWN.with_borrow_mut(|k| {
        if k.len() > 200 {
            k.clear();
        }
        k.entry(v)
            .or_insert_with_key(|v| model(v.iter().map(|c| Color::from_argb_encoded(*c)).collect()))
            .clone()
    })
}

fn new(kind: &str, id: &str, label: &str) -> Param {
    Param {
        kind: kind.into(),
        id: id.into(),
        label: label.into(),
        enabled: true,
        open: true,
        ..Default::default()
    }
}
pub fn slider(id: &str, label: &str, value: f32, min: f32, max: f32, reset: f32, decimals: i32) -> Param {
    Param {
        value,
        min,
        max,
        reset,
        decimals,
        ..new("slider", id, label)
    }
}
pub fn percent(id: &str, label: &str, value: f32) -> Param {
    slider(id, label, value * 100.0, 0.0, 100.0, 100.0, 0)
}
pub fn toggle(id: &str, label: &str, on: bool) -> Param {
    Param {
        value: on as i32 as f32,
        ..new("toggle", id, label)
    }
}
pub fn choice<S: AsRef<str>>(id: &str, label: &str, options: impl IntoIterator<Item = S>, index: usize) -> Param {
    Param {
        options: strings(options),
        value: index as f32,
        ..new("choice", id, label)
    }
}
pub fn text(id: &str, label: &str, value: &str) -> Param {
    Param {
        text: value.into(),
        ..new("text", id, label)
    }
}
pub fn hinted(id: &str, label: &str, value: &str, hint: &str) -> Param {
    Param {
        options: strings([hint]),
        ..text(id, label, value)
    }
}
pub fn multiline(id: &str, label: &str, value: &str) -> Param {
    Param {
        text: value.into(),
        ..new("multiline", id, label)
    }
}
pub fn number(id: &str, label: &str, value: impl std::fmt::Display) -> Param {
    let t = value.to_string();
    Param {
        value: t.parse().unwrap_or(0.0),
        text: t.into(),
        ..new("number", id, label)
    }
}
pub fn header(id: &str, label: &str, open: bool) -> Param {
    Param {
        open,
        ..new("header", id, label)
    }
}
pub fn title(label: &str) -> Param {
    new("title", "", label)
}
pub fn note(label: &str) -> Param {
    new("note", "", label)
}
pub fn button(id: &str, label: &str) -> Param {
    new("button", id, label)
}
pub fn primary(id: &str, label: &str) -> Param {
    Param {
        value: 1.0,
        ..button(id, label)
    }
}
pub fn color(id: &str, label: &str, c: [f32; 3]) -> Param {
    Param {
        color: to_color(c),
        ..new("color", id, label)
    }
}
pub fn curve(id: &str, points: &[[f32; 2]], eval: impl Fn(f32) -> f32) -> Param {
    use std::fmt::Write;
    let mut d = String::new();
    for i in 0..=100 {
        let _ = write!(
            d,
            "{}{} {:.2} ",
            if i == 0 { "M" } else { "L" },
            i,
            100.0 - eval(i as f32 / 100.0) * 100.0
        );
    }
    for p in points {
        let (x, y) = (p[0] * 100.0, 100.0 - p[1] * 100.0);
        let _ = write!(d, "M{} {}h4v4h-4z ", x - 2.0, y - 2.0);
    }
    Param {
        text: d.into(),
        ..new("curve", id, "Curve")
    }
}
pub fn swatches(id: &str, label: &str, c: &[[f32; 3]], chosen: Option<usize>) -> Param {
    Param {
        colors: colors(c),
        value: chosen.map_or(-1.0, |i| i as f32),
        ..new("swatches", id, label)
    }
}
/// A picture to click and draw on, `tall` times as high as it is wide.
pub fn pad(id: &str, label: &str, picture: slint::Image, tall: f32) -> Param {
    Param {
        picture,
        max: tall,
        ..new("pad", id, label)
    }
}
/// A picture that shows its pixels, each `times` as large.
pub fn picture(id: &str, label: &str, picture: slint::Image, times: f32) -> Param {
    Param {
        picture,
        value: times,
        ..new("picture", id, label)
    }
}
pub fn wheel(id: &str, label: &str, hue: f32, sat: f32) -> Param {
    Param {
        value: hue,
        min: sat,
        ..new("wheel", id, label)
    }
}
pub fn picker(id: &str, c: [f32; 3]) -> Param {
    let [h, s, v] = to_hsv(c);
    Param {
        value: h,
        min: s,
        max: v,
        ..new("picker", id, "Colour")
    }
}
pub fn disabled(mut p: Param) -> Param {
    p.enabled = false;
    p
}
pub fn tip(mut p: Param, t: &str) -> Param {
    p.text = t.into();
    p
}

pub fn to_color(c: [f32; 3]) -> Color {
    let b = |v: f32| (v.clamp(0.0, 1.0) * 255.0 + 0.5) as u8;
    Color::from_rgb_u8(b(c[0]), b(c[1]), b(c[2]))
}
pub fn to_hex(c: [f32; 3]) -> String {
    let c = to_color(c);
    format!("{:02x}{:02x}{:02x}", c.red(), c.green(), c.blue())
}
pub fn from_hex(s: &str) -> Option<[f32; 3]> {
    let s = s.trim().trim_start_matches('#');
    let s = if s.len() == 3 {
        s.chars().flat_map(|c| [c, c]).collect()
    } else {
        s.to_string()
    };
    let v = (s.len() == 6).then(|| u32::from_str_radix(&s, 16).ok()).flatten()?;
    Some([16, 8, 0].map(|b| (v >> b & 255) as f32 / 255.0))
}
/// Hue in degrees, saturation and value in 0..1.
pub fn to_hsv(c: [f32; 3]) -> [f32; 3] {
    let (x, n) = (c[0].max(c[1]).max(c[2]), c[0].min(c[1]).min(c[2]));
    let d = x - n;
    let h = if d <= 0.0 {
        0.0
    } else if x == c[0] {
        ((c[1] - c[2]) / d).rem_euclid(6.0)
    } else if x == c[1] {
        (c[2] - c[0]) / d + 2.0
    } else {
        (c[0] - c[1]) / d + 4.0
    };
    [h * 60.0, if x > 0.0 { d / x } else { 0.0 }, x]
}
pub fn from_hsv([h, s, v]: [f32; 3]) -> [f32; 3] {
    [5.0, 3.0, 1.0].map(|n: f32| {
        let k = (n + h / 60.0).rem_euclid(6.0);
        v - v * s * k.min(4.0 - k).clamp(0.0, 1.0)
    })
}

/// The answers of a dialog, by control name.
pub struct Values<'a>(pub &'a [Param]);
impl Values<'_> {
    fn find(&self, id: &str) -> Option<&Param> {
        self.0.iter().find(|p| p.id == id)
    }
    pub fn num(&self, id: &str) -> f32 {
        self.find(id).map_or(0.0, |p| {
            if p.kind == "number" {
                p.text.trim().parse().unwrap_or(0.0)
            } else {
                p.value
            }
        })
    }
    pub fn index(&self, id: &str) -> usize {
        self.num(id).max(0.0) as usize
    }
    pub fn on(&self, id: &str) -> bool {
        self.num(id) > 0.5
    }
    pub fn text(&self, id: &str) -> String {
        self.find(id).map_or(String::new(), |p| p.text.to_string())
    }
    pub fn color(&self, id: &str) -> [f32; 3] {
        self.find(id).map_or([0.0; 3], |p| {
            if p.kind == "picker" {
                from_hsv([p.value, p.min, p.max])
            } else {
                [p.color.red(), p.color.green(), p.color.blue()].map(|v| v as f32 / 255.0)
            }
        })
    }
}

#[test]
fn colours_round_trip() {
    for c in [[0.2, 0.4, 0.6], [1.0, 0.0, 0.0], [0.5, 0.5, 0.5], [0.9, 0.1, 0.8]] {
        let d = from_hsv(to_hsv(c));
        assert!((0..3).all(|i| (c[i] - d[i]).abs() < 1e-5), "{c:?} {d:?}");
    }
    assert_eq!(from_hex("#fff"), Some([1.0; 3]));
    assert_eq!(from_hex(&to_hex([1.0, 0.0, 0.2])), Some([1.0, 0.0, 0.2]));
    assert_eq!(from_hex("xyz"), None);
}
