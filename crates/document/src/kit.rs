//! What the drawings of a document share (colours, styles and symbols), and its artboards. Objects refer to these by
//! number and keep a copy of what they look like, so drawing them needs nothing from here.

use crate::BlendMode;
use crate::art::{Brush, Effect, Kind, Look, Object, Paint, Pen};
use crate::transform::Mat3;
use serde::{Deserialize, Serialize};
use std::sync::Arc;

pub type KitId = u64;

#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Kit {
    pub swatches: Vec<Swatch>,
    pub styles: Vec<Style>,
    pub symbols: Vec<Symbol>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub texts: Vec<TextStyle>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub brushes: Vec<Named>,
    pub next_id: KitId,
}
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Swatch {
    pub id: KitId,
    pub name: String,
    /// The colour group it is listed in.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub group: String,
    /// Of a gradient only the colours count; every object places it for itself.
    pub paint: Paint,
}
/// A brush to be used again. Lines keep a copy of it.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Named {
    pub id: KitId,
    pub name: String,
    pub brush: Arc<Brush>,
}
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Style {
    pub id: KitId,
    pub name: String,
    pub looks: Vec<Look>,
    pub opacity: f32,
    pub blend: BlendMode,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub effects: Vec<Effect>,
    /// The box its gradients were made for: x, y, width, height.
    pub frame: [f64; 4],
}
/// How letters or whole paragraphs are set.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct TextStyle {
    pub id: KitId,
    pub name: String,
    /// Alignment and spacing of paragraphs instead of the font.
    #[serde(default)]
    pub paragraph: bool,
    /// Settings of a `yarumi_vector::TextSpec`, by name.
    pub values: serde_json::Map<String, serde_json::Value>,
}
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Symbol {
    pub id: KitId,
    pub name: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub tags: String,
    /// What a group that shows it holds.
    pub parts: Vec<Arc<Object>>,
}

impl Kit {
    pub fn is_empty(&self) -> bool {
        self.swatches.is_empty()
            && self.styles.is_empty()
            && self.symbols.is_empty()
            && self.texts.is_empty()
            && self.brushes.is_empty()
    }
    pub fn new_id(&mut self) -> KitId {
        self.next_id += 1;
        self.next_id
    }
    pub fn swatch(&self, id: KitId) -> Option<&Swatch> {
        self.swatches.iter().find(|s| s.id == id)
    }
    pub fn style(&self, id: KitId) -> Option<&Style> {
        self.styles.iter().find(|s| s.id == id)
    }
    pub fn symbol(&self, id: KitId) -> Option<&Symbol> {
        self.symbols.iter().find(|s| s.id == id)
    }
    /// Change every colour, as for a new colour space.
    pub fn recolor(&mut self, f: &impl Fn([f32; 3]) -> [f32; 3]) {
        let one = |looks: Vec<Look>| {
            let mut o = Object::new(Kind::Group(Vec::new()));
            o.looks = looks;
            o.recolor(f);
            o.looks
        };
        for s in &mut self.swatches {
            if let Some(l) = one(vec![Look::fill(s.paint.clone())]).pop() {
                s.paint = l.paint;
            }
        }
        for s in &mut self.styles {
            let mut o = Object::new(Kind::Group(Vec::new()));
            (o.looks, o.effects) = (std::mem::take(&mut s.looks), std::mem::take(&mut s.effects));
            o.recolor(f);
            (s.looks, s.effects) = (o.looks, o.effects);
        }
        for b in &mut self.brushes {
            for o in &mut Arc::make_mut(&mut b.brush).parts {
                Arc::make_mut(o).recolor(f);
            }
        }
        for o in self.symbols.iter_mut().flat_map(|s| &mut s.parts) {
            Arc::make_mut(o).recolor(f);
        }
    }
    /// Drop what cannot be worked with.
    pub fn repair(&mut self) {
        let paint = |p: &Paint| Look::fill(p.clone()).is_sound();
        self.swatches.retain(|s| paint(&s.paint));
        self.styles.retain(|s| {
            let mut o = Object::new(Kind::Group(Vec::new()));
            (o.looks, o.effects) = (s.looks.clone(), s.effects.clone());
            o.is_sound() && s.opacity.is_finite() && s.frame.iter().all(|v| v.is_finite())
        });
        self.symbols.retain(|s| s.parts.iter().all(|o| o.is_sound()));
        self.brushes.retain(|b| {
            let pen = Pen {
                brush: Some(b.brush.clone()),
                ..Default::default()
            };
            Look::stroke(Paint::Flat([0.0; 4]), pen).is_sound()
        });
        let ids = self.swatches.iter().map(|s| s.id);
        let ids = ids
            .chain(self.styles.iter().map(|s| s.id))
            .chain(self.symbols.iter().map(|s| s.id))
            .chain(self.texts.iter().map(|s| s.id))
            .chain(self.brushes.iter().map(|s| s.id));
        self.next_id = self.next_id.max(ids.max().unwrap_or(0)).min(1 << 52);
    }
}

/// A named part of the canvas that is exported by itself. It holds whatever lies in it, also when artboards overlap.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Artboard {
    pub name: String,
    pub x: f64,
    pub y: f64,
    pub w: f64,
    pub h: f64,
    /// Pixels around it that are printed and cut off.
    #[serde(default)]
    pub bleed: f64,
    /// Distance from the edge to where nothing important should be placed.
    #[serde(default)]
    pub safe: f64,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub outputs: Vec<Output>,
}
/// A way in which an object or artboard is exported.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Output {
    /// Name of a picture format, or "SVG", "SVG, small" and "SVGZ".
    pub format: String,
    /// Such as "1x 2x", "16 32" for the longer edge in pixels, "200w" or "100h".
    pub sizes: String,
    /// The name of the files, with `{name}`, `{doc}`, `{scale}`, `{w}` and `{h}`; a slash makes a folder.
    pub name: String,
}
impl Default for Output {
    fn default() -> Self {
        Self {
            format: "PNG".into(),
            sizes: "1x".into(),
            name: "{name}{scale}".into(),
        }
    }
}
impl Artboard {
    pub fn is_sound(&self) -> bool {
        [self.x, self.y, self.w, self.h, self.bleed, self.safe]
            .iter()
            .all(|v| v.is_finite() && v.abs() < 1e7)
            && self.w > 0.0
            && self.h > 0.0
            && self.bleed >= 0.0
            && self.safe >= 0.0
    }
    /// Follow a change of the canvas.
    pub fn transform(&mut self, m: &Mat3) {
        let (x0, y0, x1, y1) = (self.x, self.y, self.x + self.w, self.y + self.h);
        let c = [(x0, y0), (x1, y0), (x1, y1), (x0, y1)].map(|p| m.apply(p.0, p.1));
        let low = |f: fn(&(f64, f64)) -> f64| c.iter().map(f).fold(f64::MAX, f64::min);
        let high = |f: fn(&(f64, f64)) -> f64| c.iter().map(f).fold(f64::MIN, f64::max);
        let k = ((high(|p| p.0) - low(|p| p.0)) * (high(|p| p.1) - low(|p| p.1)) / (self.w * self.h)).sqrt();
        (self.x, self.y) = (low(|p| p.0), low(|p| p.1));
        (self.w, self.h) = (high(|p| p.0) - self.x, high(|p| p.1) - self.y);
        (self.bleed, self.safe) = (self.bleed * k, self.safe * k);
    }
}
