//! Drawings as SVG text.

use super::read::BLENDS;
use crate::{TextSpec, geometry, text};
use kurbo::{Affine, BezPath, PathEl, Point};
use std::collections::{HashMap, HashSet};
use std::fmt::Write;
use std::sync::Arc;
use yarumi_document::art::{
    Art, Cap, CornerKind, Figure, Join, Kind, Look, Net, Object, Paint, Pen, Place, Ramp, RampKind, Side, Spread, Stop,
    Tile, What, to_base64,
};
use yarumi_document::effects::{self, EffectKind};
use yarumi_document::layer::GradientShape;
use yarumi_document::transform::Mat3;
use yarumi_document::{BlendMode, Document, Layer, LayerKind, Rgba};

/// A PNG file standing for a layer SVG cannot describe, with its place on the page.
pub struct Pixels {
    pub png: Vec<u8>,
    pub area: yarumi_document::Rect,
}

pub struct Options<'a> {
    /// Digits after the decimal point.
    pub digits: usize,
    /// Keep the numbers of stars, corners and text next to their outlines, so that they stay editable here.
    pub editable: bool,
    /// For the source editor: marks which object each element shows, and keeps live settings out of the way.
    pub source: bool,
    /// Gradient nets as this many flat shapes across each cell; without it they are pictures inside the file.
    pub nets: Option<usize>,
    /// Letters as outlines: the same everywhere, but no longer text.
    pub outlines: bool,
    /// Pictures for the layers that are not vectors; without it they are left out.
    #[allow(clippy::type_complexity)]
    pub pixels: Option<&'a dyn Fn(&Layer) -> Option<Pixels>>,
}
impl Default for Options<'_> {
    fn default() -> Self {
        Self {
            digits: 3,
            editable: true,
            source: false,
            outlines: false,
            nets: None,
            pixels: None,
        }
    }
}

struct Writer<'a> {
    o: &'a Options<'a>,
    out: String,
    defs: String,
    ids: HashSet<String>,
    /// The last number given to each name.
    last: HashMap<String, u32>,
    level: usize,
    notes: Vec<String>,
    /// From where objects are being written to the canvas, for lengths in pixels.
    around: Affine,
    /// Inside something whose live settings are kept as a whole.
    kept: bool,
    tiles: Vec<(Arc<Tile>, Affine, String)>,
}

/// The document as SVG, and what could not be written as it is. Colours must be sRGB already.
pub fn write(d: &Document, o: &Options) -> (String, Vec<String>) {
    let mut w = Writer {
        o,
        out: String::new(),
        defs: String::new(),
        ids: HashSet::new(),
        last: HashMap::new(),
        level: 1,
        notes: Vec::new(),
        around: Affine::IDENTITY,
        kept: false,
        tiles: Vec::new(),
    };
    // A page that came from an SVG file and still is the same is described the same way.
    let whole = match &d.layers[..] {
        [l] if l.visible && l.opacity == 1.0 && l.blend == BlendMode::Normal && plain(l) => match &l.kind {
            LayerKind::Derived { source, .. } => source.art.as_deref().and_then(|a| {
                let p = a.page.as_ref()?;
                (p.canvas == [d.width, d.height] && p.xform == source.xform.0 && l.offset == (0, 0)).then_some((a, p))
            }),
            _ => None,
        },
        _ => None,
    };
    let mut root = String::new();
    if let Some((a, p)) = whole {
        for (k, v) in &p.attrs {
            if k == "id" {
                w.ids.insert(v.clone());
            }
            if !k.starts_with('<') {
                let _ = write!(root, " {k}=\"{}\"", escape(v));
            }
        }
        w.about(&p.attrs);
        let m = p.xform;
        w.around = Affine::new([m[0], m[3], m[1], m[4], m[2], m[5]].map(|v| v / m[8]));
        a.objects.iter().for_each(|o| w.object(o));
    } else {
        let _ = write!(
            root,
            " width=\"{0}\" height=\"{1}\" viewBox=\"0 0 {0} {1}\"",
            d.width, d.height
        );
        d.layers.iter().for_each(|l| w.layer(d, l));
    }
    let defs = if w.defs.is_empty() {
        String::new()
    } else {
        format!("  <defs>\n{}  </defs>\n", w.defs)
    };
    w.notes.sort();
    w.notes.dedup();
    let text = format!(
        "<svg xmlns=\"http://www.w3.org/2000/svg\"{root}>\n{defs}{}</svg>\n",
        w.out
    );
    (super::sealed(text), w.notes)
}

fn plain(l: &Layer) -> bool {
    l.mask.is_none() && !l.clip && !l.effects.iter().any(|e| e.enabled)
}

pub fn escape(v: &str) -> String {
    let mut s = String::with_capacity(v.len());
    for c in v.chars() {
        match c {
            '&' => s.push_str("&amp;"),
            '<' => s.push_str("&lt;"),
            '>' => s.push_str("&gt;"),
            '"' => s.push_str("&quot;"),
            '\n' | '\t' | '\r' => {
                let _ = write!(s, "&#{};", c as u32);
            }
            // Other control characters are not allowed in XML at all.
            c if c.is_control() => {}
            c => s.push(c),
        }
    }
    s
}

pub fn num(v: f64, digits: usize) -> String {
    let mut s = format!("{v:.digits$}");
    if s.contains('.') {
        s.truncate(s.trim_end_matches('0').trim_end_matches('.').len());
    }
    if s == "-0" { "0".into() } else { s }
}

pub fn path_data(p: &BezPath, digits: usize) -> String {
    let mut s = String::new();
    let pts = |s: &mut String, c: char, v: &[Point]| {
        s.push(c);
        for (i, p) in v.iter().enumerate() {
            let gap = if i > 0 { " " } else { "" };
            let _ = write!(s, "{gap}{} {}", num(p.x, digits), num(p.y, digits));
        }
    };
    for e in p.elements() {
        match e {
            PathEl::MoveTo(a) => pts(&mut s, 'M', &[*a]),
            PathEl::LineTo(a) => pts(&mut s, 'L', &[*a]),
            PathEl::QuadTo(a, b) => pts(&mut s, 'Q', &[*a, *b]),
            PathEl::CurveTo(a, b, c) => pts(&mut s, 'C', &[*a, *b, *c]),
            PathEl::ClosePath => s.push('Z'),
        }
    }
    s
}

fn hex(c: Rgba) -> String {
    let b = |v: f32| (v.clamp(0.0, 1.0) * 255.0 + 0.5) as u8;
    format!("#{:02x}{:02x}{:02x}", b(c[0]), b(c[1]), b(c[2]))
}

impl Writer<'_> {
    fn n(&self, v: f64) -> String {
        num(v, self.o.digits)
    }
    fn matrix(&self, m: Affine) -> String {
        let c = m.as_coeffs();
        let near = |a: f64, b: f64| (a - b).abs() < 1e-9;
        if near(c[0], 1.0) && near(c[1], 0.0) && near(c[2], 0.0) && near(c[3], 1.0) {
            return format!("translate({} {})", self.n(c[4]), self.n(c[5]));
        }
        // Factors need more digits than positions.
        let f = |v: f64| num(v, self.o.digits + 3);
        format!(
            "matrix({} {} {} {} {} {})",
            f(c[0]),
            f(c[1]),
            f(c[2]),
            f(c[3]),
            self.n(c[4]),
            self.n(c[5])
        )
    }
    fn id(&mut self, wish: &str) -> String {
        let mut base: String = wish
            .chars()
            .map(|c| {
                if c.is_alphanumeric() || "-_.".contains(c) {
                    c
                } else {
                    '-'
                }
            })
            .collect();
        if !base.starts_with(|c: char| c.is_alphabetic() || c == '_') {
            base.insert(0, '_');
        }
        let mut id = base.clone();
        // Counting from the start each time would take minutes for many equal names.
        let i = self.last.entry(base.clone()).or_insert(1);
        while !self.ids.insert(id.clone()) {
            *i += 1;
            id = format!("{base}-{i}");
        }
        id
    }
    fn line(&mut self, text: &str) {
        let _ = writeln!(self.out, "{:1$}{text}", "", self.level * 2);
    }
    fn note(&mut self, text: impl Into<String>) {
        self.notes.push(text.into());
    }
    /// Run `f` with its output going into `<defs>` instead.
    fn define(&mut self, f: impl FnOnce(&mut Self)) {
        let out = std::mem::take(&mut self.out);
        let level = std::mem::replace(&mut self.level, 2);
        f(self);
        let new = std::mem::replace(&mut self.out, out);
        self.defs += &new;
        self.level = level;
    }

    fn layer(&mut self, d: &Document, l: &Layer) {
        let mut g = Object::new(Kind::Group(Vec::new()));
        g.name = l.name.clone();
        g.opacity = l.opacity;
        g.blend = l.blend;
        g.visible = l.visible;
        g.locked = l.locked;
        g.xform[4] = l.offset.0 as f64;
        g.xform[5] = l.offset.1 as f64;
        if l.mask.is_some() || l.clip || l.effects.iter().any(|e| e.enabled) {
            if self.pixels(l) {
                return;
            }
            self.note(format!("{} (mask, clipping or effects)", l.name));
        }
        let page = |p: Paint| {
            let mut o = Object::new(Kind::Shape(Figure::Rect {
                w: d.width as f64,
                h: d.height as f64,
                corners: Default::default(),
            }));
            o.looks.push(Look::fill(p));
            o
        };
        let inside = match &l.kind {
            LayerKind::Group(c) => {
                let a = self.open(&g, "g");
                self.line(&format!("<{a}>"));
                self.level += 1;
                c.iter().for_each(|l| self.layer(d, l));
                self.level -= 1;
                return self.line("</g>");
            }
            LayerKind::Fill(c) => page(Paint::Flat(*c)),
            LayerKind::Gradient(r) => {
                let f = |p: [f32; 2]| p.map(|v| v as f64);
                let stop = |at, color| Stop { at, color };
                let mut ramp = Ramp::between(f(r.from), f(r.to), vec![stop(0.0, r.start), stop(1.0, r.end)]);
                if r.shape == GradientShape::Radial {
                    ramp.kind = RampKind::Radial;
                }
                page(Paint::Ramp(ramp))
            }
            LayerKind::Derived { source, .. } => {
                let list = match (&source.art, geometry::adopt(source)) {
                    (Some(a), _) => a.objects.clone(),
                    (None, Some(o)) => vec![Arc::new(o)],
                    (None, None) => {
                        if !self.pixels(l) {
                            self.note(l.name.clone());
                        }
                        return;
                    }
                };
                let m = source.xform.0;
                if m[6] != 0.0 || m[7] != 0.0 {
                    self.note(format!("{} (perspective; its shapes became paths)", l.name));
                    list.iter()
                        .flat_map(|o| bend(o, &source.xform))
                        .for_each(|o| merge(&mut g, o));
                } else {
                    let m = Affine::new([m[0], m[3], m[1], m[4], m[2], m[5]].map(|v| v / m[8]));
                    g.xform = (Affine::new(g.xform) * m).as_coeffs();
                    g.kind = Kind::Group(list);
                }
                return self.object(&g);
            }
            LayerKind::Raster(_) | LayerKind::Adjustment(_) => {
                if !self.pixels(l) {
                    self.note(l.name.clone());
                }
                return;
            }
        };
        merge(&mut g, inside);
        self.object(&g);
    }

    fn pixels(&mut self, l: &Layer) -> bool {
        let Some(p) = self.o.pixels.and_then(|f| f(l)) else {
            return false;
        };
        let id = self.id(&l.name);
        let r = p.area;
        self.line(&format!(
            "<image id=\"{id}\" x=\"{}\" y=\"{}\" width=\"{}\" height=\"{}\"{} href=\"data:image/png;base64,{}\"/>",
            r.x0,
            r.y0,
            r.width(),
            r.height(),
            if l.visible { "" } else { " display=\"none\"" },
            to_base64(&p.png)
        ));
        true
    }

    fn about(&mut self, attrs: &[(String, String)]) {
        for (k, v) in attrs.iter().filter(|(k, _)| k.starts_with('<')) {
            let t = k.trim_matches(['<', '>']);
            self.line(&format!("<{t}>{}</{t}>", escape(v)));
        }
    }

    /// Everything about an object but its outline and paint.
    fn open(&mut self, o: &Object, tag: &str) -> String {
        let mut s = tag.to_string();
        if self.o.source && o.id != 0 {
            let _ = write!(s, " data-yarumi-mark=\"{}\"", o.id);
        }
        let given = o.attrs.iter().find(|(k, _)| k == "id").map(|(_, v)| v.clone());
        let named = given.clone().or((!o.name.is_empty()).then(|| o.name.clone()));
        if let Some(n) = named {
            let id = self.id(&n);
            if id != o.name && !o.name.is_empty() {
                let _ = write!(s, " data-name=\"{}\"", escape(&o.name));
            }
            let _ = write!(s, " id=\"{}\"", escape(&id));
        }
        for (k, v) in &o.attrs {
            if k != "id" && !k.starts_with('<') && (k != "href" || tag == "a") {
                let _ = write!(s, " {k}=\"{}\"", escape(v));
            }
        }
        if !o.visible {
            s += " display=\"none\"";
        }
        if o.locked && self.o.editable {
            s += " data-locked=\"true\"";
        }
        if o.opacity < 1.0 {
            let _ = write!(s, " opacity=\"{}\"", self.n(o.opacity as f64));
        }
        if o.blend != BlendMode::Normal {
            match BLENDS.iter().find(|b| b.0 == o.blend) {
                Some(b) => {
                    let _ = write!(s, " style=\"mix-blend-mode:{}\"", b.1);
                }
                None => self.note(format!("The blend mode \"{}\" does not exist in SVG", o.blend.label())),
            }
        }
        s
    }

    /// Clip and mask; `shift` is what the element's own position takes over from its transform.
    fn cuts(&mut self, o: &Object, shift: Affine) -> String {
        let mut s = String::new();
        for (name, tag, by) in [("clip-path", "clipPath", &o.clip), ("mask", "mask", &o.mask)] {
            let Some(c) = by else { continue };
            let id = self.id(name);
            let mut c = (**c).clone();
            c.xform = (shift * Affine::new(c.xform)).as_coeffs();
            let around = self.around;
            self.define(|w| {
                if tag == "clipPath" {
                    // Only shapes may stand in a clip, so transforms and inner clips go to each of them.
                    let inner = c.clip.take().map(|k| {
                        let mut h = Object::new(Kind::Group(Vec::new()));
                        h.clip = Some(k);
                        h.xform = c.xform;
                        w.cuts(&h, Affine::new(c.xform))
                    });
                    w.line(&format!("<clipPath id=\"{id}\"{}>", inner.unwrap_or_default()));
                    w.level += 1;
                    w.outlines(&c, Affine::IDENTITY);
                    w.level -= 1;
                } else {
                    // The largest area that can matter; without it the box of the object would cut the mask.
                    let e = super::read::EVERYWHERE;
                    w.line(&format!(
                        "<mask id=\"{id}\" maskUnits=\"userSpaceOnUse\" x=\"{0}\" y=\"{0}\" width=\"{e}\" height=\"{e}\">",
                        -e / 2.0
                    ));
                    w.level += 1;
                    let bare = Object {
                        kind: c.kind.clone(),
                        id: c.id,
                        ..Object::new(Kind::Group(Vec::new()))
                    };
                    match &c.kind {
                        Kind::Group(v) if c == bare => v.iter().for_each(|c| w.object(c)),
                        _ => w.object(&c),
                    }
                    w.level -= 1;
                }
                w.line(&format!("</{tag}>"));
            });
            self.around = around;
            let _ = write!(s, " {name}=\"url(#{id})\"");
        }
        s + &self.filter(o, shift)
    }

    /// Effects on pixels as an SVG filter. Lengths are in the element's own units there.
    fn filter(&mut self, o: &Object, shift: Affine) -> String {
        let list: Vec<&effects::Effect> = o
            .effects
            .iter()
            .filter(|e| e.on)
            .filter_map(|e| match &e.what {
                What::Pixels(e) => Some(e),
                _ => None,
            })
            .collect();
        if list.is_empty() {
            return String::new();
        }
        let m = self.around * Affine::new(o.xform);
        let k = m.determinant().abs().sqrt();
        if k < 1e-9 {
            return String::new();
        }
        let mut lines: Vec<String> = Vec::new();
        let mut now = "SourceGraphic".to_string();
        let mut reach = 0.0;
        for (i, e) in list.iter().enumerate() {
            use EffectKind::*;
            let mut e = (*e).clone();
            e.validate();
            let v = &e.params;
            let n = |v: f64| num(v, 4);
            let (sin, cos) = v[0].to_radians().sin_cos();
            let (away, size, strength) = match e.kind {
                GaussianBlur => ((0.0, 0.0), v[0], 100.0),
                DropShadow | InnerShadow => ((-cos * v[1], sin * v[1]), v[2], v[3]),
                OuterGlow | InnerGlow => ((0.0, 0.0), v[0], v[1]),
                ColorOverlay => ((0.0, 0.0), 0.0, v[0]),
                k => {
                    self.note(format!(
                        "The effect \"{}\" needs pixels and was left out; turn the layer into pixels to keep it",
                        k.label()
                    ));
                    continue;
                }
            };
            reach += e.reach() as f64 / k + 1.0;
            let blur = n(size as f64 / 2.0 / k);
            let own = format!("e{i}");
            if e.kind == GaussianBlur {
                lines.push(format!(
                    "<feGaussianBlur in=\"{now}\" stdDeviation=\"{blur}\" result=\"{own}\"/>"
                ));
                now = own;
                continue;
            }
            // The direction is that of the canvas, however the object lies.
            let d = m.inverse() * Point::new(away.0 as f64, away.1 as f64) - m.inverse() * Point::ZERO;
            let c = e.colors[0];
            lines.push(format!("<feGaussianBlur in=\"{now}\" stdDeviation=\"{blur}\"/>"));
            lines.push(format!(
                "<feOffset dx=\"{}\" dy=\"{}\" result=\"{own}a\"/>",
                n(d.x),
                n(d.y)
            ));
            lines.push(format!(
                "<feFlood flood-color=\"{}\" flood-opacity=\"{}\"/>",
                hex([c[0], c[1], c[2], 1.0]),
                n(strength as f64 / 100.0)
            ));
            match e.kind {
                DropShadow | OuterGlow => {
                    lines.push(format!(
                        "<feComposite in2=\"{own}a\" operator=\"in\" result=\"{own}b\"/>"
                    ));
                    lines.push(format!(
                        "<feMerge result=\"{own}\"><feMergeNode in=\"{own}b\"/><feMergeNode in=\"{now}\"/></feMerge>"
                    ));
                }
                InnerShadow | InnerGlow => {
                    lines.push(format!("<feComposite in2=\"{own}a\" operator=\"out\"/>"));
                    lines.push(format!(
                        "<feComposite in2=\"{now}\" operator=\"atop\" result=\"{own}\"/>"
                    ));
                }
                _ => lines.push(format!(
                    "<feComposite in2=\"{now}\" operator=\"atop\" result=\"{own}\"/>"
                )),
            }
            now = own;
        }
        if lines.is_empty() {
            return String::new();
        }
        let mut still = o.clone();
        still.xform = shift.as_coeffs();
        let r = geometry::bounds(&still, Affine::IDENTITY).unwrap_or_default();
        fn wide(o: &Object) -> f64 {
            let own = o
                .looks
                .iter()
                .filter_map(|l| l.pen())
                .map(|p| p.width * p.miter.max(1.0));
            let k = Affine::new(o.xform).determinant().abs().sqrt();
            own.chain(o.children().iter().map(|c| wide(c))).fold(0.0, f64::max) * k
        }
        still.xform = Affine::IDENTITY.as_coeffs();
        let r = r.inflate(reach + wide(&still), reach + wide(&still));
        let id = self.id("effect");
        let head = format!(
            "<filter id=\"{id}\" filterUnits=\"userSpaceOnUse\" x=\"{}\" y=\"{}\" width=\"{}\" height=\"{}\" color-interpolation-filters=\"sRGB\">",
            self.n(r.x0),
            self.n(r.y0),
            self.n(r.width()),
            self.n(r.height())
        );
        self.define(|w| {
            w.line(&head);
            w.level += 1;
            lines.iter().for_each(|l| w.line(l));
            w.level -= 1;
            w.line("</filter>");
        });
        format!(" filter=\"url(#{id})\"")
    }

    /// A gradient net as a picture that is a pattern of one copy.
    fn net(&mut self, n: &Net, shift: Affine) -> String {
        self.note(
            "Gradient meshes do not exist in SVG and became pictures; they can also be written as many flat shapes",
        );
        let id = self.id("mesh");
        let r = crate::net::frame(n);
        let png = crate::net::picture(n, 1024.0).and_then(|(r, _)| {
            let px: Vec<u8> = r
                .data
                .iter()
                .flatten()
                .map(|v| (v.clamp(0.0, 1.0) * 255.0).round() as u8)
                .collect();
            let mut v = std::io::Cursor::new(Vec::new());
            image::write_buffer_with_format(
                &mut v,
                &px,
                r.width,
                r.height,
                image::ExtendedColorType::Rgba8,
                image::ImageFormat::Png,
            )
            .ok()?;
            Some(to_base64(&v.into_inner()))
        });
        let (x, y, w, h) = (num(r.x0, 5), num(r.y0, 5), num(r.width(), 5), num(r.height(), 5));
        let place = if shift == Affine::IDENTITY {
            String::new()
        } else {
            format!(" patternTransform=\"{}\"", self.matrix(shift))
        };
        self.define(|s| {
            s.line(&format!("<pattern id=\"{id}\" patternUnits=\"userSpaceOnUse\" x=\"{x}\" y=\"{y}\" width=\"{w}\" height=\"{h}\"{place}>"));
            s.level += 1;
            s.line(&format!(
                "<image width=\"{w}\" height=\"{h}\" preserveAspectRatio=\"none\" href=\"data:image/png;base64,{}\"/>",
                png.unwrap_or_default()
            ));
            s.level -= 1;
            s.line("</pattern>");
        });
        id
    }

    fn tile(&mut self, t: &Arc<Tile>, shift: Affine) -> String {
        if let Some(k) = self.tiles.iter().find(|k| k.0 == *t && k.1 == shift) {
            return k.2.clone();
        }
        let [w, h] = t.step();
        // Rows until one lies under the first again.
        let near = |n: &i32| (t.shift * *n as f64 - (t.shift * *n as f64).round()).abs() < 1e-3;
        let rows = (1..=12).find(near).unwrap_or_else(|| {
            self.note("Patterns whose rows never line up again were cut off after twelve rows");
            12
        });
        let high = h * rows as f64;
        let id = self.id("pattern");
        let place = match shift * Affine::new(t.xform) {
            m if m == Affine::IDENTITY => String::new(),
            m => format!(" patternTransform=\"{}\"", self.matrix(m)),
        };
        let (sw, sh) = (num(w, 5), num(high, 5));
        let around = self.around;
        self.define(|s| {
            s.line(&format!(
                "<pattern id=\"{id}\" patternUnits=\"userSpaceOnUse\" width=\"{sw}\" height=\"{sh}\"{place}>"
            ));
            s.level += 1;
            // Parts reaching over an edge come in on the other side.
            for row in -1..=rows {
                for x in -2 - rows..=2 + rows {
                    let at = Affine::translate(((x as f64 + t.shift * row as f64) * w, row as f64 * h));
                    for o in &t.parts {
                        let Some(b) = geometry::bounds(o, at) else { continue };
                        let edge = o
                            .looks
                            .iter()
                            .filter_map(|l| l.pen())
                            .map(|p| p.width)
                            .fold(0.0, f64::max);
                        let b = b.inflate(edge, edge);
                        if b.x1 > 1e-9 && b.y1 > 1e-9 && b.x0 < w - 1e-9 && b.y0 < high - 1e-9 {
                            let mut o = (**o).clone();
                            o.xform = (at * Affine::new(o.xform)).as_coeffs();
                            s.object(&o);
                        }
                    }
                }
            }
            s.level -= 1;
            s.line("</pattern>");
        });
        self.around = around;
        self.tiles.push((t.clone(), shift, id.clone()));
        id
    }

    fn outlines(&mut self, o: &Object, m: Affine) {
        let m = m * Affine::new(o.xform);
        if matches!(o.kind, Kind::Group(_)) && o.combine.is_none() {
            return crate::make::held(o).iter().for_each(|c| self.outlines(c, m));
        }
        let Some(p) = geometry::path(o) else { return };
        let rule = if geometry::evenodd(o) {
            " clip-rule=\"evenodd\""
        } else {
            ""
        };
        let d = path_data(&(m * p), self.o.digits);
        self.line(&format!("<path{rule} d=\"{d}\"/>"));
    }

    /// Whether an object has settings that plain SVG elements lose.
    fn is_live(o: &Object) -> bool {
        let looks: Vec<&Look> = o.looks.iter().filter(|l| l.on).collect();
        let fills = looks.iter().filter(|l| l.pen().is_none()).count();
        o.combine.is_some()
            || o.make.is_some()
            || !o.effects.is_empty()
            || looks.iter().any(|l| {
                l.pen()
                    .is_some_and(|p| crate::ink::is_special(p) || p.side != Side::Center && closed(o))
                    || matches!(&l.paint, Paint::Ramp(r) if r.kind == RampKind::Conic)
                    || matches!(l.paint, Paint::Net(_))
            })
            || !matches!(o.kind, Kind::Picture(_)) && (fills > 1 || looks.len() - fills > 1)
    }
    fn object(&mut self, o: &Object) {
        const MOST: usize = 1 << 20;
        if self.o.editable && !self.o.source && !self.kept && Self::is_live(o) {
            let mut own = o.clone();
            super::strip(&mut own);
            let j = serde_json::to_string(&own).unwrap_or_default();
            if j.len() <= MOST {
                self.kept = true;
                self.line(&format!(
                    "<g data-yarumi-object=\"{}\" data-yarumi-sum=\"{}\">",
                    escape(&j),
                    super::NO_SUM
                ));
                self.level += 1;
                self.written(o);
                self.level -= 1;
                self.line("</g>");
                self.kept = false;
                return;
            }
        }
        self.written(o);
    }
    fn written(&mut self, o: &Object) {
        let live = o.combine.is_some()
            || o.make.is_some()
            || crate::live::changes(o)
            || o.looks
                .iter()
                .any(|l| l.on && l.pen().is_some_and(crate::ink::is_special));
        if live {
            self.note("Live shapes, effects on outlines, brushes and uneven lines were written as plain paths");
            let scale = self.around.determinant().abs().sqrt();
            return match crate::pathfinder::plain(o, crate::pathfinder::Depth::Live, scale) {
                Ok(p) => self.written(&Object { id: o.id, ..p }),
                Err(e) => self.note(format!("{}: {e}", if o.name.is_empty() { o.label() } else { &o.name })),
            };
        }
        if let Some(n) = self.o.nets
            && !matches!(o.kind, Kind::Group(_) | Kind::Picture(_))
            && o.looks
                .iter()
                .any(|l| l.on && l.pen().is_none() && matches!(l.paint, Paint::Net(_)))
        {
            self.note("Gradient meshes became many flat shapes");
            let p = geometry::path(o).unwrap_or_default();
            let parts = o.looks.iter().filter(|l| l.on).map(|l| match &l.paint {
                Paint::Net(net) if l.pen().is_none() => crate::pathfinder::netted(net, &p, l, n),
                _ => {
                    let mut one = Object::new(o.kind.clone());
                    one.looks = vec![l.clone()];
                    one
                }
            });
            let mut g = o.clone();
            g.kind = Kind::Group(parts.map(Arc::new).collect());
            g.looks.clear();
            return self.written(&g);
        }
        let m = Affine::new(o.xform);
        if let Kind::Group(c) = &o.kind {
            let tag = if o.attrs.iter().any(|(k, _)| k == "href") {
                "a"
            } else {
                "g"
            };
            let mut s = self.open(o, tag);
            if m != Affine::IDENTITY {
                let _ = write!(s, " transform=\"{}\"", self.matrix(m));
            }
            s += &self.cuts(o, Affine::IDENTITY);
            self.line(&format!("<{s}>"));
            self.level += 1;
            self.about(&o.attrs);
            let around = self.around;
            self.around = around * m;
            c.iter().for_each(|c| self.object(c));
            self.around = around;
            self.level -= 1;
            return self.line(&format!("</{tag}>"));
        }
        let looks: Vec<&Look> = o.looks.iter().filter(|l| l.on).collect();
        let side = |l: &Look| l.pen().is_some_and(|p| p.side != Side::Center) && closed(o);
        let fills = looks.iter().filter(|l| l.pen().is_none()).count();
        if !matches!(o.kind, Kind::Picture(_)) && (looks.len() > 2 || fills > 1 || looks.len() - fills > 1)
            || looks.iter().any(|l| side(l))
        {
            return self.several(o, &looks);
        }
        // Positions read better than transforms.
        let c = m.as_coeffs();
        let own_place = matches!(
            o.kind,
            Kind::Shape(Figure::Rect { .. } | Figure::Ellipse { .. } | Figure::Line { .. }) | Kind::Picture(_)
        ) && c[..4] == [1.0, 0.0, 0.0, 1.0];
        let (at, rest) = if own_place {
            ((c[4], c[5]), Affine::IDENTITY)
        } else {
            ((0.0, 0.0), m)
        };
        let shift = Affine::translate(at);
        let place = if rest == Affine::IDENTITY {
            String::new()
        } else {
            format!(" transform=\"{}\"", self.matrix(rest))
        };
        let around = self.around;
        let cuts = self.cuts(o, shift);
        self.around = around * rest;
        let paint = self.looks(o, &looks, shift);
        self.around = around;
        let both = format!("{place}{cuts}{paint}");
        let n = |s: &Self, k: &str, v: f64| {
            if v == 0.0 {
                String::new()
            } else {
                format!(" {k}=\"{}\"", s.n(v))
            }
        };
        let xy = format!("{}{}", n(self, "x", at.0), n(self, "y", at.1));
        let (tag, shape) = match &o.kind {
            Kind::Shape(Figure::Rect { w, h, corners })
                if corners.iter().all(|c| c.size == corners[0].size)
                    && (corners[0].size == 0.0
                        || corners.iter().all(|c| c.kind == CornerKind::Round)
                            && corners[0].size <= w.min(*h) / 2.0) =>
            {
                let r = n(self, "rx", corners[0].size);
                (
                    "rect",
                    format!("{xy} width=\"{}\" height=\"{}\"{r}", self.n(*w), self.n(*h)),
                )
            }
            Kind::Shape(Figure::Ellipse { w, h }) => {
                let (x, y) = (n(self, "cx", at.0 + w / 2.0), n(self, "cy", at.1 + h / 2.0));
                if w == h {
                    ("circle", format!("{x}{y} r=\"{}\"", self.n(w / 2.0)))
                } else {
                    (
                        "ellipse",
                        format!("{x}{y} rx=\"{}\" ry=\"{}\"", self.n(w / 2.0), self.n(h / 2.0)),
                    )
                }
            }
            Kind::Shape(Figure::Line { x, y }) => (
                "line",
                format!(
                    " x1=\"{}\" y1=\"{}\" x2=\"{}\" y2=\"{}\"",
                    self.n(at.0),
                    self.n(at.1),
                    self.n(at.0 + x),
                    self.n(at.1 + y)
                ),
            ),
            Kind::Shape(f) => {
                // A rectangle written as a path still sits where its position says.
                let p = shift * geometry::figure_path(f);
                let saved = (self.o.editable && !matches!(f, Figure::Path(_)) && at == (0.0, 0.0))
                    .then(|| serde_json::to_string(f).ok())
                    .flatten()
                    .map_or(String::new(), |j| format!(" data-yarumi-figure=\"{}\"", escape(&j)));
                ("path", format!("{saved} d=\"{}\"", path_data(&p, self.o.digits)))
            }
            Kind::Picture(p) => {
                let kind = image::guess_format(&p.data).map_or("image/png", |f| f.to_mime_type());
                let data = to_base64(&p.data);
                (
                    "image",
                    format!(
                        "{xy} width=\"{}\" height=\"{}\" preserveAspectRatio=\"none\" href=\"data:{kind};base64,{data}\"",
                        self.n(p.w),
                        self.n(p.h)
                    ),
                )
            }
            Kind::Text(_) => return self.text(o, &both),
            Kind::Group(_) => return,
        };
        let head = self.open(o, tag);
        if o.attrs.iter().any(|(k, _)| k.starts_with('<')) {
            self.line(&format!("<{head}{shape}{both}>"));
            self.level += 1;
            self.about(&o.attrs);
            self.level -= 1;
            self.line(&format!("</{tag}>"));
        } else {
            self.line(&format!("<{head}{shape}{both}/>"));
        }
    }

    /// SVG elements have one fill and one stroke; more of them become more elements in a group.
    fn several(&mut self, o: &Object, looks: &[&Look]) {
        self.note("Objects with several fills or strokes, or strokes on one side, became groups");
        let mut g = o.clone();
        let mut v = Vec::new();
        for l in looks {
            let mut c = Object::new(o.kind.clone());
            c.looks = vec![(*l).clone()];
            if let Place::Stroke(p) = &mut c.looks[0].place
                && p.side != Side::Center
                && closed(o)
            {
                p.width *= 2.0;
                let mut own = Object::new(o.kind.clone());
                own.looks = vec![Look {
                    place: Place::Fill {
                        evenodd: geometry::evenodd(o),
                    },
                    ..Look::fill(Paint::Flat([0.0, 0.0, 0.0, 1.0]))
                }];
                if p.side == Side::Inside {
                    c.clip = Some(Arc::new(own));
                } else {
                    // White everywhere but on the object itself.
                    let r = geometry::bounds(&own, Affine::IDENTITY)
                        .unwrap_or_default()
                        .inflate(p.width * p.miter.max(1.0), p.width * p.miter.max(1.0));
                    let mut white = Object::new(Kind::Shape(Figure::Rect {
                        w: r.width(),
                        h: r.height(),
                        corners: Default::default(),
                    }));
                    (white.xform[4], white.xform[5]) = (r.x0, r.y0);
                    white.looks = vec![Look::fill(Paint::Flat([1.0; 4]))];
                    c.mask = Some(Arc::new(Object::new(Kind::Group(vec![Arc::new(white), Arc::new(own)]))));
                }
                p.side = Side::Center;
            }
            v.push(Arc::new(c));
        }
        g.kind = Kind::Group(v);
        g.looks.clear();
        self.written(&g);
    }

    fn looks(&mut self, o: &Object, looks: &[&Look], shift: Affine) -> String {
        if matches!(o.kind, Kind::Picture(_)) {
            return String::new();
        }
        let mut s = String::new();
        if !looks.iter().any(|l| l.pen().is_none()) {
            s += " fill=\"none\"";
        }
        for l in looks {
            let name = if l.pen().is_some() { "stroke" } else { "fill" };
            let alpha = match &l.paint {
                Paint::Flat(c) => {
                    let _ = write!(s, " {name}=\"{}\"", hex(*c));
                    c[3] * l.opacity
                }
                Paint::Ramp(r) if r.kind == RampKind::Conic => {
                    self.note("Conic gradients do not exist in SVG; their first colour was used");
                    let c = r.stops.first().map_or([0.0; 4], |s| s.color);
                    let _ = write!(s, " {name}=\"{}\"", hex(c));
                    c[3] * l.opacity
                }
                Paint::Ramp(r) => {
                    let id = self.ramp(r, shift);
                    let _ = write!(s, " {name}=\"url(#{id})\"");
                    l.opacity
                }
                Paint::Net(n) => {
                    let id = self.net(n, shift);
                    let _ = write!(s, " {name}=\"url(#{id})\"");
                    l.opacity
                }
                Paint::Tile(t) => {
                    let id = self.tile(t, shift);
                    let _ = write!(s, " {name}=\"url(#{id})\"");
                    l.opacity
                }
            };
            if alpha < 1.0 {
                let _ = write!(s, " {name}-opacity=\"{}\"", self.n(alpha as f64));
            }
            match &l.place {
                Place::Fill { evenodd: true } => s += " fill-rule=\"evenodd\"",
                Place::Fill { .. } => {}
                Place::Stroke(p) => s += &self.pen(p),
            }
        }
        if looks.len() == 2 && looks[0].pen().is_some() {
            s += " paint-order=\"stroke\"";
        }
        s
    }

    fn pen(&self, p: &Pen) -> String {
        let mut s = String::new();
        if p.width != 1.0 {
            let _ = write!(s, " stroke-width=\"{}\"", self.n(p.width));
        }
        match p.cap {
            Cap::Butt => {}
            Cap::Round => s += " stroke-linecap=\"round\"",
            Cap::Square => s += " stroke-linecap=\"square\"",
        }
        match p.join {
            Join::Miter if p.miter != 4.0 => {
                let _ = write!(s, " stroke-miterlimit=\"{}\"", self.n(p.miter));
            }
            Join::Miter => {}
            Join::Round => s += " stroke-linejoin=\"round\"",
            Join::Bevel => s += " stroke-linejoin=\"bevel\"",
        }
        if !p.dash.is_empty() {
            let v: Vec<String> = p.dash.iter().map(|d| self.n(*d)).collect();
            let _ = write!(s, " stroke-dasharray=\"{}\"", v.join(" "));
        }
        if p.dash_offset != 0.0 {
            let _ = write!(s, " stroke-dashoffset=\"{}\"", self.n(p.dash_offset));
        }
        if p.fixed {
            s += " vector-effect=\"non-scaling-stroke\"";
        }
        s
    }

    fn ramp(&mut self, r: &Ramp, shift: Affine) -> String {
        let m = shift * Affine::new(r.xform);
        let c = m.as_coeffs();
        let (tag, place) = if r.kind == RampKind::Linear {
            let (a, b) = (m * Point::ZERO, m * Point::new(1.0, 0.0));
            // Only a transform can say that the colour lines are not at a right angle to the direction.
            let straight = (c[0] * c[2] + c[1] * c[3]).abs() < 1e-6 * (c[0].hypot(c[1]) * c[2].hypot(c[3])).max(1e-30);
            let place = if straight {
                format!(
                    " x1=\"{}\" y1=\"{}\" x2=\"{}\" y2=\"{}\"",
                    self.n(a.x),
                    self.n(a.y),
                    self.n(b.x),
                    self.n(b.y)
                )
            } else {
                format!(
                    " x1=\"0\" y1=\"0\" x2=\"1\" y2=\"0\" gradientTransform=\"{}\"",
                    self.matrix(m)
                )
            };
            ("linearGradient", place)
        } else {
            let f = r.focus.unwrap_or([0.0; 2]);
            let round = (c[0] - c[3]).abs() < 1e-9 && c[1].abs() < 1e-9 && c[2].abs() < 1e-9 && r.focus.is_none();
            let place = if round {
                format!(
                    " cx=\"{}\" cy=\"{}\" r=\"{}\"",
                    self.n(c[4]),
                    self.n(c[5]),
                    self.n(c[0])
                )
            } else {
                format!(
                    " cx=\"0\" cy=\"0\" r=\"1\" fx=\"{}\" fy=\"{}\" gradientTransform=\"{}\"",
                    num(f[0], 5),
                    num(f[1], 5),
                    self.matrix(m)
                )
            };
            ("radialGradient", place)
        };
        let spread = match r.spread {
            Spread::Pad => "",
            Spread::Repeat => " spreadMethod=\"repeat\"",
            Spread::Reflect => " spreadMethod=\"reflect\"",
        };
        let id = self.id("gradient");
        self.define(|w| {
            w.line(&format!(
                "<{tag} id=\"{id}\" gradientUnits=\"userSpaceOnUse\"{place}{spread}>"
            ));
            w.level += 1;
            for s in &r.stops {
                let a = if s.color[3] < 1.0 {
                    format!(" stop-opacity=\"{}\"", w.n(s.color[3] as f64))
                } else {
                    String::new()
                };
                w.line(&format!(
                    "<stop offset=\"{}\" stop-color=\"{}\"{a}/>",
                    num(s.at as f64, 5),
                    hex(s.color)
                ));
            }
            w.level -= 1;
            w.line(&format!("</{tag}>"));
        });
        id
    }

    fn text(&mut self, o: &Object, both: &str) {
        let Some(t) = geometry::text_of(o) else { return };
        if self.o.outlines || t.along.is_some() {
            if t.along.is_some() && !self.o.outlines {
                self.note("Text on a path became outlines");
            }
            let d = path_data(&text::outlines(&t).path, self.o.digits);
            let head = self.open(o, "path");
            return self.line(&format!("<{head}{both} d=\"{d}\"/>"));
        }
        let lines = text::lines(&t);
        let mut s = self.font(&t, None);
        if t.align == crate::Align::Justify {
            self.note("Justified text is written with its normal word spaces");
        }
        let one = lines.len() == 1 && t.features.is_empty() && lines[0].span.is_none();
        let plain = TextSpec {
            text: t.text.clone(),
            font: t.font.clone(),
            weight: t.weight,
            italic: t.italic,
            size: t.size,
            tracking: t.tracking,
            stretch: t.stretch,
            fill: t.fill.clone(),
            stroke: t.stroke.clone(),
            ..Default::default()
        };
        if self.o.editable && (!one || plain != t) {
            let j = serde_json::to_string(&t).unwrap_or_default();
            let _ = write!(s, " data-yarumi-text=\"{}\"", escape(&j));
        }
        let head = self.open(o, "text");
        let mut body = String::new();
        let features: Vec<String> = t.features.iter().map(|(k, v)| format!("'{k}' {v}")).collect();
        let features = if features.is_empty() {
            String::new()
        } else {
            format!(" style=\"font-feature-settings:{}\"", escape(&features.join(",")))
        };
        for l in &lines {
            let (x, y) = (self.n(l.x), self.n(l.y));
            // Spaces at the ends would be dropped; they cannot be seen anyway.
            let text = escape(l.text.trim_end());
            if one {
                let _ = write!(s, " x=\"{x}\" y=\"{y}\"");
                body += &text;
            } else {
                let own = l.span.and_then(|i| t.spans.get(i)).map(|p| t.over(Some(p)));
                let own = own.map_or(String::new(), |p| self.font(&p, Some(&t)));
                let _ = write!(body, "<tspan x=\"{x}\" y=\"{y}\"{own}{features}>{text}</tspan>");
            }
        }
        self.line(&format!("<{head}{s}{both}>{body}</text>"));
    }
    /// Attributes for the letters, or only those that differ from `from`.
    fn font(&self, t: &TextSpec, from: Option<&TextSpec>) -> String {
        let usual = TextSpec::default();
        let was = from.unwrap_or(&usual);
        let mut s = String::new();
        if from.is_none() || t.font != was.font {
            let family = match t.font.as_str() {
                "" => "sans-serif".to_string(),
                f @ ("serif" | "monospace") => f.to_string(),
                f => format!("'{}', sans-serif", f.replace('\'', "")),
            };
            let _ = write!(s, " font-family=\"{}\"", escape(&family));
        }
        if from.is_none() || t.size != was.size {
            let _ = write!(s, " font-size=\"{}\"", self.n(t.size as f64));
        }
        if t.weight != was.weight {
            let _ = write!(s, " font-weight=\"{}\"", t.weight);
        }
        if t.italic != was.italic {
            s += if t.italic {
                " font-style=\"italic\""
            } else {
                " font-style=\"normal\""
            };
        }
        if t.stretch != was.stretch {
            let _ = write!(
                s,
                " font-stretch=\"{}\"",
                super::WIDTHS[t.stretch.clamp(1, 9) as usize - 1]
            );
        }
        if t.tracking != was.tracking || t.tracking != 0.0 && t.size != was.size {
            let _ = write!(
                s,
                " letter-spacing=\"{}\"",
                self.n((t.tracking * t.size) as f64 / 1000.0)
            );
        }
        s
    }
}

fn closed(o: &Object) -> bool {
    match &o.kind {
        Kind::Shape(Figure::Line { .. } | Figure::Spiral { .. }) => false,
        Kind::Shape(Figure::Path(c)) => c.iter().any(|c| c.closed),
        _ => true,
    }
}

fn merge(g: &mut Object, o: Object) {
    if let Kind::Group(c) = &mut g.kind {
        c.push(Arc::new(o));
    }
}

/// Objects under a transform with perspective, as paths on the page.
fn bend(o: &Object, m: &Mat3) -> Vec<Object> {
    let m = m.then_after(&crate::scene::mat(&o.xform));
    match &o.kind {
        Kind::Group(_) if o.visible && o.combine.is_none() => {
            crate::make::held(o).iter().flat_map(|c| bend(c, &m)).collect()
        }
        Kind::Picture(_) => Vec::new(),
        _ => {
            let Some(p) = geometry::path(o) else { return Vec::new() };
            let mut out = o.clone();
            out.xform = yarumi_document::art::STILL;
            out.kind = Kind::Shape(Figure::Path(geometry::contours(&crate::moved(&p, &m))));
            out.combine = None;
            let k = (m.0[0] * m.0[4] - m.0[1] * m.0[3]).abs().sqrt();
            for l in &mut out.looks {
                if let Place::Stroke(p) = &mut l.place {
                    p.width *= k;
                }
            }
            vec![out]
        }
    }
}

/// One drawing by itself, for the clipboard and tests.
pub fn write_art(a: &Art, width: u32, height: u32, xform: Mat3, o: &Options) -> (String, Vec<String>) {
    let mut d = Document::new(width, height, yarumi_document::Depth::U8);
    d.push(super::layer("Drawing", a.clone(), xform));
    write(&d, o)
}
