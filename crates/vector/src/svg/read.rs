//! SVG files as editable drawings.
//!
//! Files are untrusted: nothing they name is ever opened, scripts and event handlers are not kept, entities are only
//! those the file defines itself (the XML parser limits their expansion), and copies made by `use` are counted.
//! Everything that is changed or left out is reported.

use crate::geometry::{contours, path};
use crate::{TextSpec, text};
use kurbo::{Affine, BezPath, Point, Rect, Shape as _};
use roxmltree::Node;
use std::collections::{BTreeMap, HashMap};
use std::ops::Range;
use std::rc::Rc;
use std::str::FromStr;
use std::sync::Arc;
use svgtypes::{Align, AspectRatio, LengthUnit, SimplePathSegment};
use yarumi_document::BlendMode;
use yarumi_document::art::{
    Art, Cap, Corner, CornerKind, Effect, Figure, Join, Kind, Look, MAX_DEPTH, Object, ObjectId, Page, Paint, Pen,
    Picture, Place, Ramp, RampKind, Spread, Stop, Tile, What, from_base64,
};
use yarumi_document::effects::{self, EffectKind};
use yarumi_document::transform::Mat3;

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Level {
    /// Removed because it could run code or reach outside the file.
    Unsafe,
    LeftOut,
    Changed,
}
#[derive(Debug, Clone, PartialEq)]
pub struct Note {
    pub level: Level,
    pub text: String,
    pub count: usize,
    /// Line of the first place it concerns.
    pub line: u32,
}
impl std::fmt::Display for Note {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        let what = match self.level {
            Level::Unsafe => "Removed for safety",
            Level::LeftOut => "Left out",
            Level::Changed => "Changed",
        };
        write!(f, "{what}: {}", self.text)?;
        match self.count {
            1 => write!(f, " (line {})", self.line),
            n => write!(f, " ({n} times, first in line {})", self.line),
        }
    }
}

pub struct Drawing {
    pub art: Art,
    /// Pixels at 96 per inch.
    pub width: u32,
    pub height: u32,
    /// From the drawing's units to pixels.
    pub xform: Mat3,
    pub notes: Vec<Note>,
    /// The bytes of the element each object was read from.
    pub places: Vec<(ObjectId, Range<usize>)>,
}

const MAX_BYTES: u64 = 512 << 20;
const MAX_OBJECTS: usize = 300_000;
const MAX_SIDE: f64 = 16384.0;
const SVG: &str = "http://www.w3.org/2000/svg";
const XLINK: &str = "http://www.w3.org/1999/xlink";

/// Properties an element takes over from the one around it.
const INHERITED: &[&str] = &[
    "clip-rule",
    "color",
    "fill",
    "fill-opacity",
    "fill-rule",
    "font-family",
    "font-size",
    "font-style",
    "font-weight",
    "letter-spacing",
    "font-stretch",
    "paint-order",
    "stroke",
    "stroke-dasharray",
    "stroke-dashoffset",
    "stroke-linecap",
    "stroke-linejoin",
    "stroke-miterlimit",
    "stroke-opacity",
    "stroke-width",
    "text-anchor",
    "visibility",
    // Not supported, but known here so that their use is reported where it matters.
    "marker-end",
    "marker-mid",
    "marker-start",
    "text-decoration",
    "writing-mode",
];
const OWN: &[&str] = &[
    "clip-path",
    "display",
    "filter",
    "mask",
    "mix-blend-mode",
    "opacity",
    "stop-color",
    "stop-opacity",
    "transform",
    "vector-effect",
    "baseline-shift",
];
/// Hints for faster or crisper drawing, and metadata of editors; nothing visible is lost with them.
const SILENT: &[&str] = &[
    "id",
    "style",
    "class",
    "version",
    "baseProfile",
    "space",
    "enable-background",
    "color-rendering",
    "color-interpolation",
    "color-interpolation-filters",
    "image-rendering",
    "shape-rendering",
    "text-rendering",
    "overflow",
    "pathLength",
    "contentScriptType",
    "contentStyleType",
    "zoomAndPan",
    "requiredFeatures",
    "requiredExtensions",
    "systemLanguage",
    "xml:space",
    "font-variant",
    "line-height",
    "word-spacing",
    "focusable",
    "tabindex",
    "text-align",
    "white-space",
    "isolation",
    "stroke-alignment",
    "solid-color",
    "solid-opacity",
];

/// The size of a mask that is not limited; standards have no word for it.
pub(super) const EVERYWHERE: f64 = 2e6;

const ANIMATION: &[&str] = &["animate", "animateTransform", "animateMotion", "animateColor", "set"];

type Props = HashMap<String, String>;

#[derive(Clone)]
struct Around {
    style: Rc<Props>,
    font_size: f64,
    /// What percentages are of.
    view: (f64, f64),
    depth: usize,
    /// Inside a clip only outlines count.
    clip: bool,
}

struct Reader<'a, 'i> {
    doc: &'a roxmltree::Document<'i>,
    ids: HashMap<&'a str, Node<'a, 'i>>,
    css: simplecss::StyleSheet<'a>,
    notes: BTreeMap<(Level, String), (usize, u32)>,
    count: usize,
    /// References being followed, against files that refer to themselves.
    open: Vec<roxmltree::NodeId>,
    /// The elements that became objects, by where they start.
    seen: HashMap<usize, Range<usize>>,
    /// Inside clips, masks and patterns, whose parts are no objects of the drawing.
    apart: usize,
}

struct Css<'a, 'i>(Node<'a, 'i>);
impl simplecss::Element for Css<'_, '_> {
    fn parent_element(&self) -> Option<Self> {
        self.0.parent_element().map(Css)
    }
    fn prev_sibling_element(&self) -> Option<Self> {
        self.0.prev_sibling_element().map(Css)
    }
    fn has_local_name(&self, name: &str) -> bool {
        self.0.tag_name().name() == name
    }
    fn attribute_matches(&self, name: &str, op: simplecss::AttributeOperator<'_>) -> bool {
        self.0.attribute(name).is_some_and(|v| op.matches(v))
    }
    fn pseudo_class_matches(&self, c: simplecss::PseudoClass<'_>) -> bool {
        matches!(c, simplecss::PseudoClass::FirstChild) && self.0.prev_sibling_element().is_none()
    }
}

pub fn unpack(data: &[u8]) -> Result<Vec<u8>, String> {
    use std::io::Read;
    if !data.starts_with(&[0x1f, 0x8b]) {
        return Ok(data.to_vec());
    }
    let mut out = Vec::new();
    flate2::read::GzDecoder::new(data)
        .take(MAX_BYTES + 1)
        .read_to_end(&mut out)
        .map_err(|e| format!("Damaged compression: {e}"))?;
    if out.len() as u64 > MAX_BYTES {
        return Err("The file is too large".into());
    }
    Ok(out)
}

pub fn read(data: &[u8]) -> Result<Drawing, String> {
    // Nested elements are followed by recursion; give them more room than a worker thread has.
    std::thread::scope(|s| {
        std::thread::Builder::new()
            .stack_size(64 << 20)
            .spawn_scoped(s, || read_here(data))
            .map_err(|e| e.to_string())?
            .join()
            .map_err(|_| "The file could not be read".to_string())?
    })
}

fn read_here(data: &[u8]) -> Result<Drawing, String> {
    let data = unpack(data)?;
    if data.len() as u64 > MAX_BYTES {
        return Err("The file is too large".into());
    }
    let source = std::str::from_utf8(data.strip_prefix(b"\xef\xbb\xbf").unwrap_or(&data))
        .map_err(|_| "The file is not UTF-8 text".to_string())?;
    let o = roxmltree::ParsingOptions {
        allow_dtd: true,
        nodes_limit: 5_000_000,
        ..Default::default()
    };
    let doc = roxmltree::Document::parse_with_options(source, o).map_err(|e| e.to_string())?;
    let root = doc.root_element();
    if root.tag_name().name() != "svg" || root.tag_name().namespace().is_some_and(|n| n != SVG) {
        return Err("This is not an SVG file".into());
    }
    let mut css = simplecss::StyleSheet::new();
    for n in doc
        .descendants()
        .filter(|n| n.has_tag_name("style") || n.has_tag_name((SVG, "style")))
    {
        for t in n.children().filter_map(|c| c.text()) {
            css.parse_more(t);
        }
    }
    let mut r = Reader {
        doc: &doc,
        ids: doc
            .descendants()
            .filter_map(|n| Some((n.attribute("id")?, n)))
            .collect(),
        css,
        notes: BTreeMap::new(),
        count: 0,
        open: Vec::new(),
        seen: HashMap::new(),
        apart: 0,
    };
    for n in doc.descendants().filter(|n| n.tag_name().name() == "style") {
        if n.text()
            .is_some_and(|t| t.contains("@import") || t.contains("@font-face"))
        {
            r.note(n, Level::Unsafe, "style sheets or fonts loaded from elsewhere");
        }
    }
    Ok(r.root(root))
}

impl<'a, 'i> Reader<'a, 'i> {
    fn note(&mut self, n: Node, level: Level, text: impl Into<String>) {
        let line = self.doc.text_pos_at(n.range().start).row;
        self.notes.entry((level, text.into())).or_insert((0, line)).0 += 1;
    }

    fn root(mut self, n: Node<'a, 'i>) -> Drawing {
        let mut a = Around {
            style: Rc::default(),
            font_size: 16.0,
            view: (0.0, 0.0),
            depth: 0,
            clip: false,
        };
        let view = view_box(n);
        a.view = view.map_or((300.0, 150.0), |v| (v.width(), v.height()));
        let side = |s: &mut Self, name: &str, i: usize| {
            let v = n.attribute(name).filter(|v| *v != "auto")?;
            s.length(n, v, &a, i).filter(|v| *v > 0.0)
        };
        let (w, h) = (side(&mut self, "width", 0), side(&mut self, "height", 1));
        let own = self.style(n);
        a = self.inside(n, &own, &a);
        a.depth = 0;
        // Without a size the page is as large as what is on it.
        let mut objects = Vec::new();
        let (w, h) = match (w, h, view) {
            (Some(w), Some(h), _) => (w, h),
            (Some(w), None, Some(v)) => (w, w * v.height() / v.width()),
            (None, Some(h), Some(v)) => (h * v.width() / v.height(), h),
            (None, None, Some(v)) => (v.width(), v.height()),
            (w, h, None) => {
                self.children(n, &a, &mut objects);
                let b = objects
                    .iter()
                    .filter_map(|o| crate::geometry::bounds(o, Affine::IDENTITY))
                    .reduce(|a, b| a.union(b))
                    .unwrap_or(Rect::new(0.0, 0.0, 300.0, 150.0));
                (w.unwrap_or(b.x1.max(1.0)), h.unwrap_or(b.y1.max(1.0)))
            }
        };
        if objects.is_empty() {
            a.view = view.map_or((w, h), |v| (v.width(), v.height()));
            self.children(n, &a, &mut objects);
        }
        let mut place = view.map_or(Affine::IDENTITY, |v| self.fit(n, v, w, h).0);
        let k = (MAX_SIDE / w.max(h)).min(1.0);
        if k < 1.0 {
            self.note(
                n,
                Level::Changed,
                format!("the page of {w:.0} × {h:.0} was scaled down to fit"),
            );
            place = Affine::scale(k) * place;
        }
        let (width, height) = (
            ((w * k - 1e-6).ceil() as u32).max(1),
            ((h * k - 1e-6).ceil() as u32).max(1),
        );
        let xform = crate::scene::mat(&place.as_coeffs());
        let mut art = Art::default();
        /// Until objects have numbers, theirs tell where their element starts.
        fn starting(o: &Object, out: &mut Vec<usize>) {
            out.push(o.id as usize);
            o.children().iter().for_each(|c| starting(c, out));
        }
        /// Lengths of filters from the units of their element to pixels.
        fn pixels(o: &mut Object, around: f64) {
            let k = around * Affine::new(o.xform).determinant().abs().sqrt();
            for e in &mut o.effects {
                if let What::Pixels(e) = &mut e.what
                    && !e.enabled
                {
                    let lengths = if e.kind == EffectKind::DropShadow { 1..3 } else { 0..1 };
                    e.params[lengths].iter_mut().for_each(|v| *v *= k as f32);
                    e.enabled = true;
                    e.validate();
                }
            }
            if let Kind::Group(c) = &mut o.kind {
                c.iter_mut().for_each(|c| pixels(Arc::make_mut(c), k));
            }
        }
        let k = place.determinant().abs().sqrt();
        let mut places = Vec::new();
        for mut o in objects {
            pixels(&mut o, k);
            let mut starts = Vec::new();
            starting(&o, &mut starts);
            art.number(&mut o);
            // Numbers are given in the same order.
            let first = o.id;
            let at = |(i, s): (usize, usize)| Some((first + i as ObjectId, self.seen.get(&s.checked_sub(1)?)?.clone()));
            places.extend(starts.into_iter().enumerate().filter_map(at));
            art.objects.push(Arc::new(o));
        }
        let mut attrs: Vec<(String, String)> = ["width", "height", "viewBox", "preserveAspectRatio"]
            .iter()
            .filter_map(|k| Some((k.to_string(), n.attribute(*k)?.to_string())))
            .collect();
        attrs.extend(self.kept(n));
        art.page = Some(Page {
            attrs,
            canvas: [width, height],
            xform: xform.0,
        });
        let notes = self
            .notes
            .into_iter()
            .map(|((level, text), (count, line))| Note {
                level,
                text,
                count,
                line,
            })
            .collect();
        Drawing {
            art,
            width,
            height,
            xform,
            notes,
            places,
        }
    }

    // ---- Values ----------------------------------------------------------------------------------------------------

    fn length(&mut self, n: Node, v: &str, a: &Around, side: usize) -> Option<f64> {
        let Ok(l) = svgtypes::Length::from_str(v.trim()) else {
            self.note(
                n,
                Level::Changed,
                format!("the length \"{}\" is not understood", short(v)),
            );
            return None;
        };
        let k = match l.unit {
            LengthUnit::None | LengthUnit::Px => 1.0,
            LengthUnit::Em => a.font_size,
            LengthUnit::Ex => a.font_size / 2.0,
            LengthUnit::In => 96.0,
            LengthUnit::Cm => 96.0 / 2.54,
            LengthUnit::Mm => 96.0 / 25.4,
            LengthUnit::Pt => 4.0 / 3.0,
            LengthUnit::Pc => 16.0,
            LengthUnit::Percent => {
                let (w, h) = a.view;
                [w, h, ((w * w + h * h) / 2.0).sqrt()][side] / 100.0
            }
        };
        Some(l.number * k).filter(|v| v.is_finite() && v.abs() < 1e12)
    }
    /// An attribute that is a length; `side` tells what percentages are of: width, height or both.
    fn get(&mut self, n: Node, name: &str, a: &Around, side: usize) -> f64 {
        n.attribute(name)
            .and_then(|v| self.length(n, v, a, side))
            .unwrap_or(0.0)
    }

    /// The element's own properties, from attributes, style sheets and `style`, later ones winning.
    fn style(&mut self, n: Node<'a, 'i>) -> Props {
        let known = |k: &str| INHERITED.contains(&k) || OWN.contains(&k);
        let mut out: Props = n
            .attributes()
            .filter(|a| a.namespace().is_none() && known(a.name()))
            .map(|a| (a.name().to_string(), a.value().trim().to_string()))
            .collect();
        let inline = simplecss::DeclarationTokenizer::from(n.attribute("style").unwrap_or(""));
        let mut all: Vec<(bool, &str, &str)> = Vec::new();
        for r in self.css.rules.iter().filter(|r| r.selector.matches(&Css(n))) {
            all.extend(r.declarations.iter().map(|d| (d.important, d.name, d.value)));
        }
        all.extend(inline.map(|d| (d.important, d.name, d.value)));
        // The sort keeps the order within both halves.
        all.sort_by_key(|d| d.0);
        for (_, k, v) in all {
            let v = v.trim();
            if k == "font" {
                if let Ok(f) = svgtypes::FontShorthand::from_str(v) {
                    for (k, v) in [
                        ("font-style", f.font_style),
                        ("font-weight", f.font_weight),
                        ("font-size", Some(f.font_size)),
                        ("font-family", Some(f.font_family)),
                    ] {
                        out.insert(k.into(), v.unwrap_or("normal").into());
                    }
                }
            } else if k == "marker" {
                for m in ["marker-start", "marker-mid", "marker-end"] {
                    out.insert(m.into(), v.into());
                }
            } else if known(k) {
                out.insert(k.into(), v.into());
            } else if !SILENT.contains(&k) && !k.starts_with('-') {
                self.note(n, Level::LeftOut, format!("the style property \"{}\"", short(k)));
            }
        }
        out.retain(|k, v| v != "inherit" || !INHERITED.contains(&k.as_str()));
        out
    }

    fn inside(&mut self, n: Node, own: &Props, a: &Around) -> Around {
        let mut b = a.clone();
        b.depth += 1;
        if own.keys().any(|k| INHERITED.contains(&k.as_str())) {
            let mut s = (*a.style).clone();
            s.extend(
                own.iter()
                    .filter(|(k, _)| INHERITED.contains(&k.as_str()))
                    .map(|(k, v)| (k.clone(), v.clone())),
            );
            b.style = Rc::new(s);
        }
        if let Some(v) = own.get("font-size") {
            let sizes = [
                ("xx-small", 9.6),
                ("x-small", 12.0),
                ("small", 13.3),
                ("medium", 16.0),
                ("large", 19.2),
                ("x-large", 24.0),
                ("xx-large", 32.0),
                ("larger", a.font_size * 1.2),
                ("smaller", a.font_size / 1.2),
            ];
            let named = sizes.iter().find(|s| s.0 == v).map(|s| s.1);
            let percent = v.strip_suffix('%').and_then(|v| v.trim().parse::<f64>().ok());
            b.font_size = named
                .or(percent.map(|p| a.font_size * p / 100.0))
                .or_else(|| self.length(n, v, a, 2))
                .filter(|v| *v > 0.0)
                .unwrap_or(a.font_size);
        }
        b
    }

    fn color(&mut self, n: Node, v: &str, a: &Around) -> Option<[f32; 4]> {
        let v = if v.eq_ignore_ascii_case("currentcolor") {
            a.style.get("color").cloned().unwrap_or_else(|| "black".into())
        } else {
            v.to_string()
        };
        match svgtypes::Color::from_str(v.trim()) {
            Ok(c) => Some([c.red, c.green, c.blue, c.alpha].map(|v| v as f32 / 255.0)),
            Err(_) => {
                self.note(
                    n,
                    Level::Changed,
                    format!("the colour \"{}\" is not understood", short(&v)),
                );
                None
            }
        }
    }

    /// The element a reference inside this file names.
    fn target(&mut self, n: Node, v: &str) -> Option<Node<'a, 'i>> {
        let id = v.trim();
        let id = id
            .strip_prefix("url(")
            .and_then(|v| v.split(')').next())
            .unwrap_or(id)
            .trim_matches(['"', '\'', ' ']);
        let Some(id) = id.strip_prefix('#') else {
            self.note(n, Level::Unsafe, "a reference to another file");
            return None;
        };
        let t = self.ids.get(id).copied();
        if t.is_none() {
            self.note(
                n,
                Level::LeftOut,
                format!("something named \"{}\" that is not in the file", short(id)),
            );
        }
        t
    }

    /// The part of a view box shown in a viewport: its transform, and whether something is cut off.
    fn fit(&mut self, n: Node, v: Rect, w: f64, h: f64) -> (Affine, bool) {
        let ratio = n
            .attribute("preserveAspectRatio")
            .and_then(|a| AspectRatio::from_str(a).ok())
            .unwrap_or(AspectRatio {
                defer: false,
                align: Align::XMidYMid,
                slice: false,
            });
        let (kx, ky) = (w / v.width(), h / v.height());
        let k = if ratio.slice { kx.max(ky) } else { kx.min(ky) };
        let (sx, sy) = if ratio.align == Align::None { (kx, ky) } else { (k, k) };
        use Align::*;
        let ax = match ratio.align {
            None | XMinYMin | XMinYMid | XMinYMax => 0.0,
            XMidYMin | XMidYMid | XMidYMax => 0.5,
            _ => 1.0,
        };
        let ay = match ratio.align {
            None | XMinYMin | XMidYMin | XMaxYMin => 0.0,
            XMinYMid | XMidYMid | XMaxYMid => 0.5,
            _ => 1.0,
        };
        let m = Affine::translate(((w - v.width() * sx) * ax, (h - v.height() * sy) * ay))
            * Affine::scale_non_uniform(sx, sy)
            * Affine::translate((-v.x0, -v.y0));
        (m, ratio.slice && kx != ky)
    }

    fn transform(&mut self, n: Node, own: &Props) -> Affine {
        // Style sheets write units that the attribute does not have.
        let Some(v) = own.get("transform").filter(|v| *v != "none") else {
            return Affine::IDENTITY;
        };
        match svgtypes::Transform::from_str(&v.replace("px", "").replace("deg", "")) {
            Ok(t)
                if [t.a, t.b, t.c, t.d, t.e, t.f]
                    .iter()
                    .all(|v| v.is_finite() && v.abs() < 1e12) =>
            {
                Affine::new([t.a, t.b, t.c, t.d, t.e, t.f])
            }
            _ => {
                self.note(n, Level::LeftOut, format!("the transform \"{}\"", short(v)));
                Affine::IDENTITY
            }
        }
    }

    /// Attributes that mean nothing here but something to others.
    fn kept(&mut self, n: Node) -> Vec<(String, String)> {
        let mut out = Vec::new();
        for a in n.attributes() {
            let k = a.name();
            if k.starts_with("on") && a.namespace().is_none() {
                self.note(n, Level::Unsafe, format!("the script in \"{}\"", short(k)));
            } else if a.namespace().is_none()
                && (["id", "class", "role", "lang"].contains(&k)
                    || (k.starts_with("data-") || k.starts_with("aria-")) && !k.starts_with("data-yarumi"))
            {
                out.push((k.to_string(), a.value().to_string()));
            }
        }
        for t in ["title", "desc"] {
            let text = n
                .children()
                .find(|c| c.is_element() && c.tag_name().name() == t)
                .and_then(|c| c.text());
            out.extend(text.map(|v| (format!("<{t}>"), v.trim().to_string())));
        }
        out
    }

    // ---- Elements --------------------------------------------------------------------------------------------------

    fn children(&mut self, n: Node<'a, 'i>, a: &Around, out: &mut Vec<Object>) {
        for c in n.children().filter(|c| c.is_element()) {
            self.child(c, a, out);
        }
    }

    fn child(&mut self, n: Node<'a, 'i>, a: &Around, out: &mut Vec<Object>) {
        let Some(mut o) = self.node(n, a) else { return };
        if self.apart == 0 {
            let r = n.range();
            o.id = r.start as ObjectId + 1;
            self.seen.insert(r.start, r);
        }
        // Deeper than drawings may be nested: the group's contents move into the one around it.
        if a.depth + 4 >= MAX_DEPTH
            && let Kind::Group(c) = &mut o.kind
        {
            let m = Affine::new(o.xform);
            if o.opacity < 1.0 || o.blend != BlendMode::Normal || o.clip.is_some() || o.mask.is_some() || !o.visible {
                self.note(
                    n,
                    Level::Changed,
                    "groups nested too deeply lost their opacity, clip or mask",
                );
            }
            for c in std::mem::take(c) {
                let mut c = Arc::unwrap_or_clone(c);
                c.xform = (m * Affine::new(c.xform)).as_coeffs();
                out.push(c);
            }
            return;
        }
        out.push(o);
    }

    fn node(&mut self, n: Node<'a, 'i>, a: &Around) -> Option<Object> {
        let tag = n.tag_name();
        if tag.namespace().is_some_and(|n| n != SVG) {
            // Data of the program that wrote the file.
            return None;
        }
        self.count += 1;
        if self.count > MAX_OBJECTS {
            if self.count == MAX_OBJECTS + 1 {
                self.note(
                    n,
                    Level::LeftOut,
                    format!("everything after the first {MAX_OBJECTS} objects"),
                );
            }
            return None;
        }
        if a.depth > 900 {
            self.note(n, Level::LeftOut, "objects nested too deeply");
            return None;
        }
        for c in n.children().filter(|c| ANIMATION.contains(&c.tag_name().name())) {
            self.note(c, Level::LeftOut, "animation; the first state is shown");
        }
        let own = self.style(n);
        if own.get("display").is_some_and(|d| d == "none") && a.clip {
            return None;
        }
        let b = self.inside(n, &own, a);
        let place = self.transform(n, &own);
        // `shift` moves figures that start at the origin here to where the file has them.
        let mut shift = (0.0, 0.0);
        let mut extra = Affine::IDENTITY;
        let mut clip = None;
        let shape = |f: Figure| Some(Kind::Shape(f));
        if let Some(j) = n.attribute("data-yarumi-object").filter(|_| !a.clip) {
            if n.attribute("data-yarumi-sum") == Some(&super::sum(self.doc, n))
                && let Some(mut o) = serde_json::from_str::<Object>(j).ok().filter(|o| o.is_sound())
            {
                super::strip(&mut o);
                o.xform = (place * Affine::new(o.xform)).as_coeffs();
                if let Some(i) = n.children().find(|c| c.is_element()).and_then(|c| c.attribute("id"))
                    && o.name.is_empty()
                {
                    o.name = i.chars().take(200).collect();
                }
                return Some(o);
            }
            self.note(
                n,
                Level::Changed,
                "live settings do not fit what another program changed; the shapes were taken as they are",
            );
        }
        let kind = match tag.name() {
            "g" | "a" | "svg" | "switch" => {
                let mut v = Vec::new();
                let mut b = b.clone();
                if tag.name() == "svg" {
                    let w = n
                        .attribute("width")
                        .and_then(|v| self.length(n, v, a, 0))
                        .unwrap_or(a.view.0);
                    let h = n
                        .attribute("height")
                        .and_then(|v| self.length(n, v, a, 1))
                        .unwrap_or(a.view.1);
                    extra = Affine::translate((self.get(n, "x", a, 0), self.get(n, "y", a, 1)));
                    b.view = (w, h);
                    if let Some(vb) = view_box(n) {
                        let (m, _) = self.fit(n, vb, w, h);
                        extra *= m;
                        b.view = (vb.width(), vb.height());
                        clip = Some(m.inverse() * Rect::new(0.0, 0.0, w, h).to_path(0.1));
                    } else {
                        clip = Some(Rect::new(0.0, 0.0, w, h).to_path(0.1));
                    }
                }
                if tag.name() == "switch" {
                    let fits =
                        |c: &Node| c.is_element() && c.attribute("systemLanguage").is_none_or(|l| l.starts_with("en"));
                    if let Some(c) = n.children().find(fits) {
                        self.child(c, &b, &mut v);
                    }
                } else {
                    self.children(n, &b, &mut v);
                }
                Some(Kind::Group(v.into_iter().map(Arc::new).collect()))
            }
            "use" => {
                let href = n.attribute((XLINK, "href")).or(n.attribute("href"))?;
                let t = self.target(n, href)?;
                if self.open.contains(&t.id()) || n.ancestors().any(|p| p == t) {
                    self.note(n, Level::LeftOut, "a copy that contains itself");
                    return None;
                }
                self.open.push(t.id());
                extra = Affine::translate((self.get(n, "x", a, 0), self.get(n, "y", a, 1)));
                let mut v = Vec::new();
                if t.has_tag_name((SVG, "symbol")) || t.has_tag_name("symbol") {
                    let own = self.style(t);
                    let mut c = self.inside(t, &own, &b);
                    let w = n.attribute("width").and_then(|v| self.length(n, v, a, 0));
                    let h = n.attribute("height").and_then(|v| self.length(n, v, a, 1));
                    if let Some(vb) = view_box(t) {
                        let (w, h) = (w.unwrap_or(a.view.0), h.unwrap_or(a.view.1));
                        let (m, _) = self.fit(t, vb, w, h);
                        extra *= m;
                        c.view = (vb.width(), vb.height());
                        clip = Some(m.inverse() * Rect::new(0.0, 0.0, w, h).to_path(0.1));
                    }
                    self.children(t, &c, &mut v);
                } else {
                    self.child(t, &b, &mut v);
                }
                self.open.pop();
                self.note(n, Level::Changed, "linked copies became independent objects");
                Some(Kind::Group(v.into_iter().map(Arc::new).collect()))
            }
            "path" => {
                let p = self.path_data(n, n.attribute("d").unwrap_or(""));
                shape(Figure::Path(contours(&p)))
            }
            "rect" => {
                shift = (self.get(n, "x", a, 0), self.get(n, "y", a, 1));
                let (w, h) = (self.get(n, "width", a, 0), self.get(n, "height", a, 1));
                if w <= 0.0 || h <= 0.0 {
                    return None;
                }
                let radius = |s: &mut Self, k: &str, i| {
                    let v = n.attribute(k).filter(|v| *v != "auto")?;
                    s.length(n, v, a, i).filter(|v| *v >= 0.0)
                };
                let (rx, ry) = (radius(self, "rx", 0), radius(self, "ry", 1));
                let (rx, ry) = (
                    rx.or(ry).unwrap_or(0.0).min(w / 2.0),
                    ry.or(rx).unwrap_or(0.0).min(h / 2.0),
                );
                if (rx - ry).abs() < 1e-6 || rx <= 0.0 || ry <= 0.0 {
                    let size = if rx <= 0.0 || ry <= 0.0 { 0.0 } else { rx };
                    let kind = CornerKind::Round;
                    shape(Figure::Rect {
                        w,
                        h,
                        corners: [Corner { size, kind }; 4],
                    })
                } else {
                    self.note(n, Level::Changed, "rectangles with oval corners became paths");
                    let r = Figure::Rect {
                        w: w / rx,
                        h: h / ry,
                        corners: [Corner {
                            size: 1.0,
                            kind: CornerKind::Round,
                        }; 4],
                    };
                    let p = Affine::scale_non_uniform(rx, ry) * crate::geometry::figure_path(&r);
                    shape(Figure::Path(contours(&p)))
                }
            }
            "circle" | "ellipse" => {
                let round = tag.name() == "circle";
                let (rx, ry) = if round {
                    let r = self.get(n, "r", a, 2);
                    (r, r)
                } else {
                    let (x, y) = (self.get(n, "rx", a, 0), self.get(n, "ry", a, 1));
                    let auto = |v: f64, k: &str, o: f64| {
                        if n.attribute(k).is_none_or(|v| v == "auto") {
                            o
                        } else {
                            v
                        }
                    };
                    (auto(x, "rx", y), auto(y, "ry", x))
                };
                if rx <= 0.0 || ry <= 0.0 {
                    return None;
                }
                shift = (self.get(n, "cx", a, 0) - rx, self.get(n, "cy", a, 1) - ry);
                shape(Figure::Ellipse {
                    w: rx * 2.0,
                    h: ry * 2.0,
                })
            }
            "line" => {
                shift = (self.get(n, "x1", a, 0), self.get(n, "y1", a, 1));
                shape(Figure::Line {
                    x: self.get(n, "x2", a, 0) - shift.0,
                    y: self.get(n, "y2", a, 1) - shift.1,
                })
            }
            "polyline" | "polygon" => {
                let mut p = BezPath::new();
                for q in svgtypes::PointsParser::from(n.attribute("points").unwrap_or("")) {
                    if p.elements().is_empty() {
                        p.move_to(q)
                    } else {
                        p.line_to(q)
                    }
                }
                if tag.name() == "polygon" && !p.is_empty() {
                    p.close_path();
                }
                shape(Figure::Path(contours(&p)))
            }
            "text" => return self.text(n, &own, a, &b, place),
            "image" => {
                let (k, s, c) = self.picture(n, a)?;
                (shift, clip) = (s, c);
                Some(k)
            }
            "defs" | "symbol" | "linearGradient" | "radialGradient" | "clipPath" | "mask" | "title" | "desc"
            | "metadata" | "style" => return None,
            "pattern" | "filter" | "marker" => return None,
            "script" => {
                self.note(n, Level::Unsafe, "a script");
                return None;
            }
            t if ANIMATION.contains(&t) => return None,
            "foreignObject" => {
                self.note(n, Level::LeftOut, "embedded web content (foreignObject)");
                return None;
            }
            t => {
                self.note(n, Level::LeftOut, format!("the element \"{}\"", short(t)));
                return None;
            }
        }?;
        let mut o = Object::new(kind);
        if let Kind::Shape(f) = &mut o.kind {
            restore(n, f);
        }
        if tag.name() == "a" {
            self.link(n, &mut o);
        }
        for a in n.attributes().filter(|a| a.namespace().is_none()) {
            let k = a.name();
            let known = INHERITED.contains(&k) || OWN.contains(&k) || SILENT.contains(&k);
            let ours = [
                "x",
                "y",
                "x1",
                "x2",
                "y1",
                "y2",
                "cx",
                "cy",
                "r",
                "rx",
                "ry",
                "width",
                "height",
                "d",
                "points",
                "viewBox",
                "preserveAspectRatio",
                "href",
                "lang",
                "role",
                "target",
            ];
            if !known && !ours.contains(&k) && !["on", "data-", "aria-"].iter().any(|p| k.starts_with(p)) {
                self.note(n, Level::LeftOut, format!("the attribute \"{}\"", short(k)));
            }
        }
        self.dress(n, &own, a, &b, &mut o, place * extra, shift);
        if let Some(c) = clip {
            // The edge of a nested page cuts; a clip of its own goes around it.
            let c = Object::new(Kind::Shape(Figure::Path(contours(&c))));
            if o.clip.is_some() {
                let mut g = Object::new(Kind::Group(Vec::new()));
                std::mem::swap(&mut g.clip, &mut o.clip);
                std::mem::swap(&mut g.name, &mut o.name);
                std::mem::swap(&mut g.xform, &mut o.xform);
                o.clip = Some(Arc::new(c));
                g.kind = Kind::Group(vec![Arc::new(o)]);
                return Some(g);
            }
            o.clip = Some(Arc::new(c));
        }
        Some(o)
    }

    fn link(&mut self, n: Node, o: &mut Object) {
        let href = n
            .attribute((XLINK, "href"))
            .or(n.attribute("href"))
            .unwrap_or("")
            .trim();
        let scheme: String = href
            .chars()
            .filter(|c| !c.is_whitespace() && !c.is_control())
            .take_while(|c| *c != ':')
            .collect();
        let web = !href.contains(':')
            || ["http", "https", "mailto"]
                .iter()
                .any(|s| scheme.eq_ignore_ascii_case(s));
        if !web {
            self.note(n, Level::Unsafe, "a link that could run a script");
        } else if !href.is_empty() {
            o.attrs.push(("href".into(), href.into()));
        }
    }

    fn path_data(&mut self, n: Node, d: &str) -> BezPath {
        let mut p = BezPath::new();
        for s in svgtypes::SimplifyingPathParser::from(d) {
            match s {
                Ok(SimplePathSegment::MoveTo { x, y }) => p.move_to((x, y)),
                Ok(SimplePathSegment::LineTo { x, y }) => p.line_to((x, y)),
                Ok(SimplePathSegment::CurveTo { x1, y1, x2, y2, x, y }) => p.curve_to((x1, y1), (x2, y2), (x, y)),
                Ok(SimplePathSegment::Quadratic { x1, y1, x, y }) => p.quad_to((x1, y1), (x, y)),
                Ok(SimplePathSegment::ClosePath) => p.close_path(),
                Err(_) => {
                    self.note(n, Level::Changed, "damaged path data; drawn up to the mistake");
                    break;
                }
            }
        }
        let b = p.control_box();
        if !p.elements().is_empty()
            && [b.x0, b.y0, b.x1, b.y1]
                .iter()
                .any(|v| !v.is_finite() || v.abs() > 1e11)
        {
            self.note(n, Level::LeftOut, "a path with impossible numbers");
            return BezPath::new();
        }
        p
    }

    /// Name, place, looks, clip and mask, which all elements share.
    #[allow(clippy::too_many_arguments)]
    fn dress(
        &mut self,
        n: Node<'a, 'i>,
        own: &Props,
        a: &Around,
        b: &Around,
        o: &mut Object,
        place: Affine,
        shift: (f64, f64),
    ) {
        o.xform = (place * Affine::translate(shift)).as_coeffs();
        o.attrs.extend(self.kept(n));
        const INKSCAPE: &str = "http://www.inkscape.org/namespaces/inkscape";
        const SODIPODI: &str = "http://sodipodi.sourceforge.net/DTD/sodipodi-0.dtd";
        o.name = n
            .attribute((INKSCAPE, "label"))
            .or(n.attribute("data-name"))
            .or(n.attribute("id"))
            .unwrap_or("")
            .chars()
            .take(200)
            .collect();
        o.locked = n.attribute((SODIPODI, "insensitive")).is_some() || n.attribute("data-locked") == Some("true");
        o.attrs.retain(|(k, _)| k != "data-name" && k != "data-locked");
        o.visible = own.get("display").is_none_or(|d| d != "none");
        if !matches!(o.kind, Kind::Group(_)) && b.style.get("visibility").is_some_and(|v| v != "visible") {
            o.visible = false;
        }
        let back = Affine::translate((-shift.0, -shift.1));
        if a.clip {
            let evenodd = b.style.get("clip-rule").is_some_and(|r| r == "evenodd");
            o.looks = vec![Look {
                place: Place::Fill { evenodd },
                ..Look::fill(Paint::Flat([0.0, 0.0, 0.0, 1.0]))
            }];
        } else {
            if let Some(v) = own.get("opacity") {
                o.opacity = ratio(v).unwrap_or(1.0);
            }
            if let Some(v) = own.get("mix-blend-mode").filter(|v| *v != "normal") {
                match BLENDS.iter().find(|m| m.1 == v) {
                    Some(m) => o.blend = m.0,
                    None => self.note(
                        n,
                        Level::Changed,
                        format!("the blend mode \"{}\" became normal", short(v)),
                    ),
                }
            }
            if matches!(o.kind, Kind::Shape(_) | Kind::Text(_)) {
                o.looks = self.looks(n, own, b, o, back);
            }
            if let Some(v) = own.get("filter").filter(|v| *v != "none").cloned() {
                match self.filter(n, &v, b) {
                    Some(list) => o.effects = list,
                    None => self.note(
                        n,
                        Level::LeftOut,
                        "filters other than blur and shadow; the objects are shown without them",
                    ),
                }
            }
            let marked = ["marker-start", "marker-mid", "marker-end"]
                .iter()
                .any(|m| b.style.get(*m).is_some_and(|v| v != "none"));
            if marked && matches!(o.kind, Kind::Shape(Figure::Path(_) | Figure::Line { .. })) {
                self.note(n, Level::LeftOut, "line ends such as arrowheads (markers)");
            }
        }
        let box_of = |o: &Object| {
            let mut o = o.clone();
            o.xform = Affine::translate(shift).as_coeffs();
            crate::geometry::bounds(&o, Affine::IDENTITY)
        };
        for name in ["clip-path", "mask"] {
            let Some(v) = own.get(name).filter(|v| *v != "none").cloned() else {
                continue;
            };
            if !v.starts_with("url(") {
                self.note(n, Level::LeftOut, format!("the {name} \"{}\"", short(&v)));
                continue;
            }
            let Some(t) = self.target(n, &v) else { continue };
            if self.open.contains(&t.id()) {
                self.note(n, Level::LeftOut, "a clip or mask that contains itself");
                continue;
            }
            self.open.push(t.id());
            self.apart += 1;
            let g = if name == "mask" {
                self.mask(t, a, box_of(o))
            } else {
                self.clip(t, a, box_of(o))
            };
            self.apart -= 1;
            self.open.pop();
            let Some(mut g) = g else { continue };
            g.xform = (back * Affine::new(g.xform)).as_coeffs();
            if name == "mask" {
                o.mask = Some(Arc::new(g))
            } else {
                o.clip = Some(Arc::new(g))
            }
        }
    }

    fn clip(&mut self, t: Node<'a, 'i>, a: &Around, area: Option<Rect>) -> Option<Object> {
        if t.tag_name().name() != "clipPath" {
            return None;
        }
        let own = self.style(t);
        let mut b = self.inside(t, &own, a);
        b.clip = true;
        let mut v = Vec::new();
        self.children(t, &b, &mut v);
        let mut g = Object::new(Kind::Group(v.into_iter().map(Arc::new).collect()));
        let mut m = self.transform(t, &own);
        if t.attribute("clipPathUnits") == Some("objectBoundingBox") {
            m = unit(area?) * m;
        }
        g.xform = m.as_coeffs();
        if let Some(c) = own.get("clip-path").filter(|v| *v != "none").cloned()
            && let Some(u) = self.target(t, &c).filter(|u| !self.open.contains(&u.id()))
        {
            self.open.push(u.id());
            g.clip = self.clip(u, a, area).map(Arc::new);
            self.open.pop();
        }
        Some(g)
    }

    fn mask(&mut self, t: Node<'a, 'i>, a: &Around, area: Option<Rect>) -> Option<Object> {
        if t.tag_name().name() != "mask" {
            return None;
        }
        if t.attribute("mask-type") == Some("alpha") || t.attribute("style").is_some_and(|s| s.contains("alpha")) {
            self.note(t, Level::Changed, "masks by opacity are used by brightness");
        }
        let own = self.style(t);
        let b = self.inside(t, &own, a);
        let mut v = Vec::new();
        self.children(t, &b, &mut v);
        let mut g = Object::new(Kind::Group(v.into_iter().map(Arc::new).collect()));
        let content = match t.attribute("maskContentUnits") {
            Some("objectBoundingBox") => unit(area?),
            _ => Affine::IDENTITY,
        };
        g.xform = content.as_coeffs();
        let side = |s: &mut Self, k: &str, d: f64, i: usize| {
            t.attribute(k)
                .and_then(|v| {
                    let v = v.trim();
                    match v.strip_suffix('%') {
                        Some(p) => p.parse::<f64>().ok().map(|p| p / 100.0),
                        None => s.length(t, v, &b, i),
                    }
                })
                .unwrap_or(d)
        };
        let r = [("x", -0.1, 0), ("y", -0.1, 1), ("width", 1.2, 0), ("height", 1.2, 1)]
            .map(|(k, d, i)| side(self, k, d, i));
        let region = Rect::new(r[0], r[1], r[0] + r[2], r[1] + r[3]).to_path(0.1);
        let region = match t.attribute("maskUnits") {
            Some("userSpaceOnUse") if t.attribute("width").is_some() && r[2] < EVERYWHERE => Some(region),
            Some("userSpaceOnUse") => None,
            _ => Some(unit(area?) * region),
        };
        g.clip = region.map(|r| {
            let r = content.inverse() * r;
            Arc::new(Object::new(Kind::Shape(Figure::Path(contours(&r)))))
        });
        Some(g)
    }

    // ---- Paint -----------------------------------------------------------------------------------------------------

    fn looks(&mut self, n: Node<'a, 'i>, own: &Props, b: &Around, o: &Object, back: Affine) -> Vec<Look> {
        let get = |k: &str| b.style.get(k).cloned();
        let mut out = Vec::new();
        let area = path(o).filter(|p| !p.is_empty()).map(|p| p.bounding_box());
        let opacity = |k: &str| get(k).and_then(|v| ratio(&v)).unwrap_or(1.0);
        if let Some(paint) = self.paint(n, &get("fill").unwrap_or("black".into()), b, area, back) {
            let evenodd = get("fill-rule").is_some_and(|r| r == "evenodd");
            out.push(Look {
                opacity: opacity("fill-opacity"),
                place: Place::Fill { evenodd },
                ..Look::fill(paint)
            });
        }
        let width = match get("stroke-width") {
            Some(v) => self.length(n, &v, b, 2).unwrap_or(1.0),
            None => 1.0,
        };
        if width > 0.0
            && let Some(paint) = self.paint(n, &get("stroke").unwrap_or("none".into()), b, area, back)
        {
            let mut dash: Vec<f64> = get("stroke-dasharray")
                .filter(|v| v != "none")
                .map(|v| {
                    v.split([',', ' ', '\t', '\n'])
                        .filter(|v| !v.is_empty())
                        .filter_map(|v| self.length(n, v, b, 2))
                        .collect()
                })
                .unwrap_or_default();
            if dash.iter().any(|d| *d < 0.0) || dash.iter().sum::<f64>() <= 0.0 {
                dash.clear();
            }
            if dash.len() % 2 == 1 {
                dash.extend(dash.clone());
            }
            let pen = Pen {
                width,
                cap: match get("stroke-linecap").as_deref() {
                    Some("round") => Cap::Round,
                    Some("square") => Cap::Square,
                    _ => Cap::Butt,
                },
                join: match get("stroke-linejoin").as_deref() {
                    Some("round") => Join::Round,
                    Some("bevel") => Join::Bevel,
                    _ => Join::Miter,
                },
                miter: get("stroke-miterlimit")
                    .and_then(|v| v.parse().ok())
                    .filter(|v: &f64| v.is_finite())
                    .unwrap_or(4.0),
                dash,
                dash_offset: get("stroke-dashoffset")
                    .and_then(|v| self.length(n, &v, b, 2))
                    .unwrap_or(0.0),
                fixed: own.get("vector-effect").is_some_and(|v| v == "non-scaling-stroke"),
                ..Default::default()
            };
            let look = Look {
                opacity: opacity("stroke-opacity"),
                ..Look::stroke(paint, pen)
            };
            let first = get("paint-order").is_some_and(|v| v.trim_start().starts_with("stroke"));
            out.insert(if first { 0 } else { out.len() }, look);
        }
        out
    }

    fn paint(&mut self, n: Node<'a, 'i>, v: &str, b: &Around, area: Option<Rect>, back: Affine) -> Option<Paint> {
        let flat = |c: Option<[f32; 4]>| c.map(Paint::Flat);
        match svgtypes::Paint::from_str(v) {
            Ok(svgtypes::Paint::None) => None,
            Ok(svgtypes::Paint::FuncIRI(_, fallback)) => {
                let other = |s: &mut Self| match fallback {
                    Some(svgtypes::PaintFallback::Color(c)) => {
                        Some(Paint::Flat([c.red, c.green, c.blue, c.alpha].map(|v| v as f32 / 255.0)))
                    }
                    Some(svgtypes::PaintFallback::CurrentColor) => s.color(n, "currentColor", b).map(Paint::Flat),
                    Some(svgtypes::PaintFallback::None) | None => None,
                };
                let Some(t) = self.target(n, v) else { return other(self) };
                match t.tag_name().name() {
                    "linearGradient" | "radialGradient" => self.gradient(t, b, area, back),
                    "pattern" => {
                        self.apart += 1;
                        let p = self.pattern(t, b, area, back);
                        self.apart -= 1;
                        if p.is_none() {
                            self.note(n, Level::LeftOut, "a pattern without a size or contents");
                        }
                        p.or_else(|| other(self))
                    }
                    _ => other(self),
                }
            }
            Ok(svgtypes::Paint::ContextFill | svgtypes::Paint::ContextStroke) => {
                self.note(n, Level::Changed, "paint taken from a surrounding object");
                flat(Some([0.0, 0.0, 0.0, 1.0]))
            }
            _ => flat(self.color(n, v, b)),
        }
    }

    /// A blur or a shadow. Lengths are in the units here; [`Reader::root`] turns them into pixels.
    fn filter(&mut self, n: Node<'a, 'i>, v: &str, b: &Around) -> Option<Vec<Effect>> {
        let mut parts: Vec<Node> = Vec::new();
        if v.starts_with("url(") {
            let t = self.target(n, v).filter(|t| t.tag_name().name() == "filter")?;
            if t.attribute("primitiveUnits") == Some("objectBoundingBox") {
                return None;
            }
            parts.extend(t.children().filter(|c| c.is_element()));
        }
        let [one] = parts[..] else { return None };
        let two = |k: &str, d: f64| {
            let v: Vec<f64> = one
                .attribute(k)
                .unwrap_or("")
                .split([' ', ','])
                .filter_map(|v| v.parse().ok())
                .collect();
            (
                v.first().copied().unwrap_or(d),
                v.get(1).or(v.first()).copied().unwrap_or(d),
            )
        };
        let source = |v: Option<&str>| v.is_none_or(|v| v == "SourceGraphic");
        if !source(one.attribute("in")) {
            return None;
        }
        let (sx, sy) = two(
            "stdDeviation",
            if one.tag_name().name() == "feDropShadow" {
                2.0
            } else {
                0.0
            },
        );
        if (sx - sy).abs() > 1e-3 * sx.max(sy) {
            return None;
        }
        let mut e = match one.tag_name().name() {
            "feGaussianBlur" => {
                let mut e = effects::Effect::new(EffectKind::GaussianBlur);
                e.params[0] = sx as f32 * 2.0;
                e
            }
            "feDropShadow" => {
                let (dx, dy) = (two("dx", 2.0).0, two("dy", 2.0).0);
                let own = |k: &str| {
                    let inline = simplecss::DeclarationTokenizer::from(one.attribute("style").unwrap_or(""));
                    let v = inline.filter(|d| d.name == k).map(|d| d.value).last();
                    v.or(one.attribute(k)).map(str::to_string)
                };
                let c = self
                    .color(one, &own("flood-color").unwrap_or("black".into()), b)
                    .unwrap_or([0.0, 0.0, 0.0, 1.0]);
                let a = own("flood-opacity").and_then(|v| ratio(&v)).unwrap_or(1.0) * c[3];
                let mut e = effects::Effect::new(EffectKind::DropShadow);
                e.params = vec![
                    dy.atan2(-dx).to_degrees() as f32,
                    dx.hypot(dy) as f32,
                    sx as f32 * 2.0,
                    a * 100.0,
                ];
                e.colors[0] = [c[0], c[1], c[2]];
                e
            }
            _ => return None,
        };
        // Not in pixels yet.
        e.enabled = false;
        Some(vec![Effect {
            on: true,
            what: What::Pixels(e),
        }])
    }

    fn pattern(&mut self, t: Node<'a, 'i>, b: &Around, area: Option<Rect>, back: Affine) -> Option<Paint> {
        let mut chain = vec![t];
        while let Some(href) = chain
            .last()
            .and_then(|n| n.attribute((XLINK, "href")).or(n.attribute("href")))
        {
            match self.target(t, href) {
                Some(u) if !chain.contains(&u) && chain.len() < 32 => chain.push(u),
                _ => break,
            }
        }
        let find = |k: &str| chain.iter().find_map(|n| n.attribute(k));
        let source = chain.iter().find(|n| n.children().any(|c| c.is_element())).copied()?;
        if self.open.contains(&source.id()) {
            return None;
        }
        let boxed = find("patternUnits") != Some("userSpaceOnUse");
        let mut num = |k: &str, side: usize| {
            let v = find(k).unwrap_or("0");
            match v.trim().strip_suffix('%') {
                Some(p) if boxed => p.parse::<f64>().map_or(0.0, |p| p / 100.0),
                _ => self.length(t, v, b, side).unwrap_or(0.0),
            }
        };
        let (mut x, mut y) = (num("x", 0), num("y", 1));
        let (mut w, mut h) = (num("width", 0), num("height", 1));
        let r = area.filter(|r| r.width() > 0.0 && r.height() > 0.0);
        if boxed {
            let r = r?;
            (x, w) = (r.x0 + x * r.width(), w * r.width());
            (y, h) = (r.y0 + y * r.height(), h * r.height());
        }
        if !(w > 1e-6 && h > 1e-6 && w < 1e9 && h < 1e9) {
            return None;
        }
        let own = self.style(source);
        // Inside, colours come from around the pattern, not from what is painted with it.
        let plain = Around {
            style: Rc::default(),
            ..b.clone()
        };
        let mut c = self.inside(source, &own, &plain);
        self.open.push(source.id());
        let mut v = Vec::new();
        self.children(source, &c, &mut v);
        self.open.pop();
        let inner = if let Some(vb) = chain.iter().find_map(|n| view_box(*n)) {
            c.view = (vb.width(), vb.height());
            self.fit(source, vb, w, h).0
        } else if find("patternContentUnits") == Some("objectBoundingBox") {
            let r = r?;
            Affine::scale_non_uniform(r.width(), r.height())
        } else {
            // Measured from the corner of the copy, as browsers do it.
            Affine::IDENTITY
        };
        for o in &mut v {
            o.xform = (inner * Affine::new(o.xform)).as_coeffs();
        }
        let turn = find("patternTransform")
            .and_then(|v| svgtypes::Transform::from_str(v).ok())
            .map_or(Affine::IDENTITY, |t| Affine::new([t.a, t.b, t.c, t.d, t.e, t.f]));
        let m = (if boxed { Affine::IDENTITY } else { back }) * turn * Affine::translate((x, y));
        if v.is_empty() || !m.is_finite() {
            return None;
        }
        // What reaches over an edge is cut there in SVG.
        let cell = Rect::new(0.0, 0.0, w, h);
        let over = v.iter().any(|o| {
            let edge = o
                .looks
                .iter()
                .filter_map(|l| l.pen())
                .map(|p| p.width / 2.0)
                .fold(0.0, f64::max);
            crate::geometry::bounds(o, Affine::IDENTITY)
                .is_some_and(|b| cell.inflate(1e-3, 1e-3).union(b.inflate(edge, edge)) != cell.inflate(1e-3, 1e-3))
        });
        let mut parts: Vec<Arc<Object>> = v.into_iter().map(Arc::new).collect();
        if over {
            let mut g = Object::new(Kind::Group(parts));
            g.clip = Some(Arc::new(Object::new(Kind::Shape(Figure::Rect {
                w,
                h,
                corners: Default::default(),
            }))));
            parts = vec![Arc::new(g)];
        }
        Some(Paint::Tile(Arc::new(Tile {
            w,
            h,
            gap: [0.0; 2],
            shift: 0.0,
            parts,
            xform: m.as_coeffs(),
        })))
    }

    fn gradient(&mut self, t: Node<'a, 'i>, b: &Around, area: Option<Rect>, back: Affine) -> Option<Paint> {
        // What a gradient does not say itself is taken from the one it refers to.
        let mut chain = vec![t];
        while let Some(href) = chain
            .last()
            .and_then(|n| n.attribute((XLINK, "href")).or(n.attribute("href")))
        {
            match self.target(t, href) {
                Some(u) if !chain.contains(&u) && chain.len() < 32 => chain.push(u),
                _ => break,
            }
        }
        let find = |k: &str| chain.iter().find_map(|n| n.attribute(k));
        let source = chain
            .iter()
            .find(|n| n.children().any(|c| c.tag_name().name() == "stop"))
            .copied()?;
        let mut stops: Vec<Stop> = Vec::new();
        for s in source.children().filter(|c| c.tag_name().name() == "stop") {
            let own = self.style(s);
            let c = own.get("stop-color").cloned().unwrap_or("black".into());
            let mut color = self.color(s, &c, b).unwrap_or([0.0, 0.0, 0.0, 1.0]);
            color[3] *= own.get("stop-opacity").and_then(|v| ratio(v)).unwrap_or(1.0);
            let at = s.attribute("offset").and_then(ratio).unwrap_or(0.0);
            let at = stops.last().map_or(at, |l| at.max(l.at));
            stops.push(Stop { at, color });
        }
        let last = stops.last()?.color;
        if stops.len() == 1 {
            return Some(Paint::Flat(last));
        }
        let boxed = find("gradientUnits") != Some("userSpaceOnUse");
        let mut num = |k: &str, d: f64, side: usize| {
            let Some(v) = find(k) else {
                return if boxed {
                    d
                } else {
                    d * [
                        b.view.0,
                        b.view.1,
                        (b.view.0.powi(2) + b.view.1.powi(2)).sqrt() / 2f64.sqrt(),
                    ][side]
                };
            };
            match v.trim().strip_suffix('%') {
                Some(p) if boxed => p.parse::<f64>().map_or(d, |p| p / 100.0),
                _ => self.length(t, v, b, side).unwrap_or(d),
            }
        };
        let (kind, own, focus) = if t.tag_name().name() == "linearGradient" {
            let (x1, y1) = (num("x1", 0.0, 0), num("y1", 0.0, 1));
            let (x2, y2) = (num("x2", 1.0, 0), num("y2", 0.0, 1));
            if (x1, y1) == (x2, y2) {
                return Some(Paint::Flat(last));
            }
            let r = Ramp::between([x1, y1], [x2, y2], Vec::new());
            (RampKind::Linear, Affine::new(r.xform), None)
        } else {
            let (cx, cy, r) = (num("cx", 0.5, 0), num("cy", 0.5, 1), num("r", 0.5, 2));
            let fx = if find("fx").is_some() { num("fx", 0.5, 0) } else { cx };
            let fy = if find("fy").is_some() { num("fy", 0.5, 1) } else { cy };
            if r <= 0.0 {
                return Some(Paint::Flat(last));
            }
            if find("fr").is_some_and(|v| v != "0" && v != "0%") {
                self.note(t, Level::Changed, "radial gradients start at a point, not at a circle");
            }
            let mut f = [(fx - cx) / r, (fy - cy) / r];
            let d = f[0].hypot(f[1]);
            if d > 0.999 {
                f = f.map(|v| v / d * 0.999);
            }
            let m = Affine::translate((cx, cy)) * Affine::scale(r);
            (RampKind::Radial, m, (d > 1e-6).then_some(f))
        };
        let turn = find("gradientTransform")
            .and_then(|v| svgtypes::Transform::from_str(v).ok())
            .map_or(Affine::IDENTITY, |t| Affine::new([t.a, t.b, t.c, t.d, t.e, t.f]));
        let m = if boxed {
            // An outline without width or height has no box to span.
            let r = area.filter(|r| r.width() > 0.0 && r.height() > 0.0)?;
            unit(r) * turn * own
        } else {
            back * turn * own
        };
        if m.determinant().abs() < 1e-15 || !m.is_finite() {
            return Some(Paint::Flat(last));
        }
        Some(Paint::Ramp(Ramp {
            kind,
            stops,
            spread: match find("spreadMethod") {
                Some("reflect") => Spread::Reflect,
                Some("repeat") => Spread::Repeat,
                _ => Spread::Pad,
            },
            xform: m.as_coeffs(),
            focus,
        }))
    }

    fn picture(&mut self, n: Node, a: &Around) -> Option<(Kind, (f64, f64), Option<BezPath>)> {
        let href = n.attribute((XLINK, "href")).or(n.attribute("href"))?.trim();
        let Some(rest) = href.strip_prefix("data:") else {
            let name = short(href);
            self.note(
                n,
                Level::Unsafe,
                format!("the linked picture \"{name}\"; pictures outside the file are not opened"),
            );
            return None;
        };
        let (head, body) = rest.split_once(',')?;
        let data = if head.ends_with(";base64") {
            from_base64(body)
        } else {
            None
        };
        let size = data
            .as_ref()
            .and_then(|d| crate::scene::decode(d))
            .map(|r| (r.width, r.height));
        let (Some(data), Some((iw, ih))) = (data, size) else {
            self.note(
                n,
                Level::LeftOut,
                format!("an embedded picture of the kind \"{}\"", short(head)),
            );
            return None;
        };
        let (iw, ih) = (iw as f64, ih as f64);
        let side = |s: &mut Self, k, i| {
            let v = n.attribute(k).filter(|v| *v != "auto")?;
            s.length(n, v, a, i).filter(|v| *v > 0.0)
        };
        let (w, h) = match (side(self, "width", 0), side(self, "height", 1)) {
            (Some(w), Some(h)) => (w, h),
            (Some(w), None) => (w, w * ih / iw),
            (None, Some(h)) => (h * iw / ih, h),
            _ => (iw, ih),
        };
        let (m, cut) = self.fit(n, Rect::new(0.0, 0.0, iw, ih), w, h);
        let r = (m * Rect::new(0.0, 0.0, iw, ih).to_path(0.1)).bounding_box();
        let clip = cut.then(|| Rect::new(-r.x0, -r.y0, w - r.x0, h - r.y0).to_path(0.1));
        let at = (self.get(n, "x", a, 0) + r.x0, self.get(n, "y", a, 1) + r.y0);
        let kind = Kind::Picture(Picture {
            w: r.width(),
            h: r.height(),
            data: Arc::new(data),
        });
        Some((kind, at, clip))
    }

    // ---- Text ------------------------------------------------------------------------------------------------------

    fn text(&mut self, n: Node<'a, 'i>, own: &Props, a: &Around, b: &Around, place: Affine) -> Option<Object> {
        let mut runs: Vec<Run<'a, 'i>> = Vec::new();
        self.runs(n, own, b, &mut runs);
        // White space counts once, also across the borders of runs.
        let keep = n
            .ancestors()
            .find_map(|p| p.attribute(("http://www.w3.org/XML/1998/namespace", "space")))
            == Some("preserve");
        let mut blank = true;
        for r in &mut runs {
            let mut t = String::new();
            for c in r.text.chars() {
                let c = if c.is_ascii_whitespace() { ' ' } else { c };
                if c == ' ' && blank && !keep {
                    continue;
                }
                blank = c == ' ';
                t.push(c);
            }
            r.text = t;
        }
        if let Some(r) = runs.last_mut().filter(|_| !keep) {
            r.text.truncate(r.text.trim_end().len());
        }
        runs.retain(|r| !r.text.is_empty());
        let mut out: Vec<Object> = Vec::new();
        let (mut at, mut i) = (Point::ZERO, 0);
        while i < runs.len() {
            // A chunk is what the anchor moves together: up to the next absolute position.
            let end = (i + 1..runs.len())
                .find(|k| runs[*k].x.is_some() || runs[*k].y.is_some())
                .unwrap_or(runs.len());
            at = Point::new(runs[i].x.unwrap_or(at.x), runs[i].y.unwrap_or(at.y));
            let specs: Vec<_> = runs[i..end]
                .iter()
                .map(|r| {
                    let s = self.font(r);
                    let l = text::outlines(&s);
                    (s, l)
                })
                .collect();
            let long: f64 = runs[i..end]
                .iter()
                .zip(&specs)
                .map(|(r, (_, l))| r.dx + l.advance)
                .sum();
            at.x -= match runs[i].around.style.get("text-anchor").map(String::as_str) {
                Some("middle") => long / 2.0,
                Some("end") => long,
                _ => 0.0,
            };
            for (r, (spec, l)) in runs[i..end].iter().zip(specs) {
                at += (r.dx, r.dy);
                let mut o = Object::new(Kind::Text(serde_json::to_value(&spec).unwrap_or_default()));
                let shift = if r.along.is_some() {
                    (0.0, 0.0)
                } else {
                    (at.x, at.y - l.baseline)
                };
                self.dress(r.node, &r.own, a, &r.around, &mut o, Affine::IDENTITY, shift);
                at.x += l.advance;
                out.push(o);
            }
            i = end;
        }
        let mut o = if out.len() == 1 {
            let mut o = out.pop()?;
            o.xform = (place * Affine::new(o.xform)).as_coeffs();
            if let Some(s) = saved_text(n) {
                o.kind = s;
            }
            if runs[0].node != n {
                // The run's own clip and opacity stay on it; the element's go around it.
                let mut g = Object::new(Kind::Group(vec![Arc::new(o)]));
                self.dress(n, own, a, b, &mut g, Affine::IDENTITY, (0.0, 0.0));
                return Some(
                    if g.opacity == 1.0 && g.clip.is_none() && g.mask.is_none() && g.blend == BlendMode::Normal {
                        let Kind::Group(c) = g.kind else { return None };
                        let mut o = Arc::unwrap_or_clone(c.into_iter().next()?);
                        if !g.name.is_empty() {
                            o.name = g.name;
                        }
                        o.visible &= g.visible;
                        o.locked |= g.locked;
                        for (k, v) in g.attrs {
                            o.attrs.retain(|(a, _)| *a != k);
                            o.attrs.push((k, v));
                        }
                        o
                    } else {
                        g
                    },
                );
            }
            return Some(o);
        } else {
            Object::new(Kind::Group(out.into_iter().map(Arc::new).collect()))
        };
        if o.children().is_empty() {
            return None;
        }
        self.dress(n, own, a, b, &mut o, place, (0.0, 0.0));
        if let Some(s) = saved_text(n) {
            // Written here from one text: put it back together with the look of its first line.
            let Kind::Group(c) = &o.kind else { return Some(o) };
            let first = c[0].clone();
            let lead = match &s {
                Kind::Text(v) => serde_json::from_value::<TextSpec>(v.clone()).ok()?,
                _ => return Some(o),
            };
            let l = text::lines(&lead);
            let head = l.first().map_or((0.0, 0.0), |l| (l.x, l.y));
            let base = text::outlines(&TextSpec {
                text: "x".into(),
                ..self.font(&runs[0])
            })
            .baseline;
            o.xform = (Affine::new(o.xform) * Affine::new(first.xform) * Affine::translate((-head.0, base - head.1)))
                .as_coeffs();
            o.looks = first.looks.clone();
            o.kind = s;
        }
        Some(o)
    }

    fn runs(&mut self, n: Node<'a, 'i>, own: &Props, b: &Around, out: &mut Vec<Run<'a, 'i>>) {
        for k in ["textLength", "rotate", "lengthAdjust"] {
            if n.attribute(k).is_some() {
                self.note(n, Level::LeftOut, format!("the text attribute \"{k}\""));
            }
        }
        for k in ["text-decoration", "writing-mode", "baseline-shift"] {
            let v = own
                .get(k)
                .filter(|v| !["none", "normal", "baseline", "lr-tb", "lr", "horizontal-tb"].contains(&v.as_str()));
            if v.is_some() {
                self.note(n, Level::LeftOut, format!("the text style \"{k}\""));
            }
        }
        let list = |s: &mut Self, k: &str, i: usize| -> Vec<f64> {
            let v = n.attribute(k).unwrap_or("");
            v.split([',', ' ', '\t', '\n'])
                .filter(|v| !v.is_empty())
                .filter_map(|v| s.length(n, v, b, i))
                .collect()
        };
        let (x, y) = (list(self, "x", 0), list(self, "y", 1));
        let (dx, dy) = (list(self, "dx", 0), list(self, "dy", 1));
        let along = (n.tag_name().name() == "textPath")
            .then(|| {
                let href = n.attribute((XLINK, "href")).or(n.attribute("href"))?;
                let t = self.target(n, href)?;
                if n.attribute("startOffset").is_some_and(|v| v != "0" && v != "0%") {
                    self.note(n, Level::Changed, "text on a path starts at the path's beginning");
                }
                let p = self.path_data(t, t.attribute("d")?);
                let own = self.style(t);
                Some((self.transform(t, &own) * p).to_svg())
            })
            .flatten();
        let mut used = 0;
        for c in n.children() {
            if let Some(t) = c.text().filter(|_| c.is_text()) {
                // Letters with a position of their own stand alone.
                let many = [&x, &y, &dx, &dy].iter().map(|v| v.len()).max().unwrap_or(0);
                let mut rest = t;
                while !rest.is_empty() {
                    let size = if used + 1 < many {
                        rest.chars().next().map_or(1, char::len_utf8)
                    } else {
                        rest.len()
                    };
                    let (one, tail) = rest.split_at(size);
                    rest = tail;
                    let blank = one.trim().is_empty() && used == 0 && many > 0;
                    let k = if blank { usize::MAX } else { used };
                    out.push(Run {
                        node: n,
                        own: own.clone(),
                        around: b.clone(),
                        text: one.to_string(),
                        x: x.get(k).copied(),
                        y: y.get(k).copied(),
                        dx: dx.get(k).copied().unwrap_or(0.0),
                        dy: dy.get(k).copied().unwrap_or(0.0),
                        along: along.clone(),
                    });
                    if !blank {
                        used += 1;
                    }
                }
            } else if c.is_element() {
                match c.tag_name().name() {
                    "tspan" | "a" | "textPath" => {
                        let own = self.style(c);
                        if own.get("display").is_some_and(|d| d == "none") {
                            continue;
                        }
                        let first = out.len();
                        let inner = self.inside(c, &own, b);
                        self.runs(c, &own, &inner, out);
                        // A position on the element around counts for its first letters.
                        if used == 0
                            && let Some(r) = out.get_mut(first)
                        {
                            r.x = r.x.or(x.first().copied());
                            r.y = r.y.or(y.first().copied());
                            r.dx += dx.first().copied().unwrap_or(0.0);
                            r.dy += dy.first().copied().unwrap_or(0.0);
                            used = 1;
                        }
                    }
                    "title" | "desc" => {}
                    t => self.note(c, Level::LeftOut, format!("\"{}\" inside text", short(t))),
                }
            }
        }
    }

    fn font(&mut self, r: &Run<'a, 'i>) -> TextSpec {
        let get = |k: &str| r.around.style.get(k).map(String::as_str);
        let families = get("font-family")
            .and_then(|f| svgtypes::parse_font_families(f).ok())
            .unwrap_or_default();
        let have = crate::text::families();
        let mut font = None;
        for f in &families {
            let name = match f {
                svgtypes::FontFamily::Named(s) => s.clone(),
                svgtypes::FontFamily::SansSerif => String::new(),
                f => f.to_string(),
            };
            let generic = !matches!(f, svgtypes::FontFamily::Named(_));
            if generic || have.iter().any(|h| h.eq_ignore_ascii_case(&name)) {
                font = Some(name);
                break;
            }
        }
        if font.is_none()
            && let Some(f) = families.first()
        {
            let name = f.to_string().trim_matches('"').to_string();
            self.note(
                r.node,
                Level::Changed,
                format!("the font \"{}\" is not installed; another is shown", short(&name)),
            );
            font = Some(name);
        }
        let size = r.around.font_size;
        TextSpec {
            text: r.text.clone(),
            // What browsers and other renderers take when a file names no font.
            font: font.unwrap_or_else(|| "serif".into()),
            weight: match get("font-weight") {
                Some("bold" | "bolder") => 700,
                Some("lighter") => 300,
                Some(w) => w.parse().unwrap_or(400),
                None => 400,
            },
            italic: get("font-style").is_some_and(|s| s.starts_with("italic") || s.starts_with("oblique")),
            size: size as f32,
            tracking: get("letter-spacing")
                .filter(|v| *v != "normal")
                .and_then(|v| self.length(r.node, v, &r.around, 0))
                .map_or(0.0, |v| (v / size * 1000.0) as f32),
            stretch: get("font-stretch")
                .and_then(|v| super::WIDTHS.iter().position(|w| *w == v))
                .map_or(5, |i| i as u8 + 1),
            along: r.along.clone(),
            ..Default::default()
        }
    }
}

struct Run<'a, 'i> {
    node: Node<'a, 'i>,
    own: Props,
    around: Around,
    text: String,
    x: Option<f64>,
    y: Option<f64>,
    dx: f64,
    dy: f64,
    along: Option<String>,
}

pub(super) const BLENDS: &[(BlendMode, &str)] = &[
    (BlendMode::Normal, "normal"),
    (BlendMode::Darken, "darken"),
    (BlendMode::Multiply, "multiply"),
    (BlendMode::ColorBurn, "color-burn"),
    (BlendMode::Lighten, "lighten"),
    (BlendMode::Screen, "screen"),
    (BlendMode::ColorDodge, "color-dodge"),
    (BlendMode::LinearDodge, "plus-lighter"),
    (BlendMode::Overlay, "overlay"),
    (BlendMode::SoftLight, "soft-light"),
    (BlendMode::HardLight, "hard-light"),
    (BlendMode::Difference, "difference"),
    (BlendMode::Exclusion, "exclusion"),
    (BlendMode::Hue, "hue"),
    (BlendMode::Saturation, "saturation"),
    (BlendMode::Color, "color"),
    (BlendMode::Luminosity, "luminosity"),
];

fn unit(r: Rect) -> Affine {
    Affine::translate((r.x0, r.y0)) * Affine::scale_non_uniform(r.width(), r.height())
}
fn view_box(n: Node) -> Option<Rect> {
    let v = svgtypes::ViewBox::from_str(n.attribute("viewBox")?).ok()?;
    let r = Rect::new(v.x, v.y, v.x + v.w, v.y + v.h);
    (v.w > 0.0 && v.h > 0.0 && r.is_finite()).then_some(r)
}
/// `0.5` or `50%`, between 0 and 1.
fn ratio(v: &str) -> Option<f32> {
    let v = v.trim();
    let n = match v.strip_suffix('%') {
        Some(p) => p.trim().parse::<f32>().ok()? / 100.0,
        None => v.parse().ok()?,
    };
    n.is_finite().then(|| n.clamp(0.0, 1.0))
}
fn short(v: &str) -> String {
    if v.chars().count() > 40 {
        v.chars().take(40).chain(['…']).collect()
    } else {
        v.to_string()
    }
}

/// Numbers of a figure this program wrote next to its outline; used only while the outline still is the same.
fn restore(n: Node, f: &mut Figure) {
    let saved = n
        .attribute("data-yarumi-figure")
        .and_then(|v| serde_json::from_str::<Figure>(v).ok());
    if let (Some(s), Figure::Path(now)) = (saved, &*f) {
        let was = contours(&crate::geometry::figure_path(&s));
        let near = |a: [f64; 2], b: [f64; 2]| (a[0] - b[0]).abs().max((a[1] - b[1]).abs()) < 0.02;
        let same = was.len() == now.len()
            && was.iter().zip(now).all(|(a, b)| {
                a.closed == b.closed
                    && a.nodes.len() == b.nodes.len()
                    && a.nodes
                        .iter()
                        .zip(&b.nodes)
                        .all(|(a, b)| near(a.at, b.at) && near(a.before, b.before) && near(a.after, b.after))
            });
        if same {
            *f = s;
        }
    }
}
/// The same for text, whose lines SVG holds one by one.
fn saved_text(n: Node) -> Option<Kind> {
    let s: TextSpec = serde_json::from_str(n.attribute("data-yarumi-text")?).ok()?;
    let plain = |t: &str| t.chars().filter(|c| !c.is_whitespace()).collect::<String>();
    let now: String = n
        .descendants()
        .filter(|c| c.is_text())
        .filter_map(|c| c.text())
        .collect();
    // Lines that did not fit into the area were not written.
    let shown = || text::lines(&s).iter().map(|l| l.text.as_str()).collect::<String>();
    (plain(&now) == plain(&s.text) || plain(&now) == plain(&shown()))
        .then(|| serde_json::to_value(s).ok().map(Kind::Text))?
}
