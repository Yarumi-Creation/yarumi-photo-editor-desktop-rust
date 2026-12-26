//! Text shaping through `cosmic-text`: Unicode, right-to-left scripts, font fallback and wrapping.

use crate::{Paint, Stroke};
use cosmic_text::{
    Attrs, Buffer, Family, FeatureTag, FontSystem, LayoutGlyph, LetterSpacing, Metrics, Shaping, Stretch, Style,
    SwashCache, Weight,
};
use kurbo::{Affine, BezPath, ParamCurve, ParamCurveArclen, ParamCurveDeriv, Shape as _};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::sync::{LazyLock, Mutex};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum Align {
    Left,
    Center,
    Right,
    Justify,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct TextSpec {
    pub text: String,
    /// Family name; empty for the system's sans-serif font.
    pub font: String,
    pub weight: u16,
    pub italic: bool,
    pub size: f32,
    /// Extra space between letters in thousandths of the font size.
    pub tracking: f32,
    /// Line height as a multiple of the font size.
    pub leading: f32,
    pub align: Align,
    /// Wrap at this width; `None` breaks lines only where the text does.
    pub width: Option<f32>,
    /// SVG path data the first line follows.
    pub along: Option<String>,
    pub fill: Paint,
    pub stroke: Option<Stroke>,
    /// Width of the letters from 1, the narrowest, to 9; 5 is normal. Fonts without that width show their nearest.
    #[serde(skip_serializing_if = "is_normal")]
    pub stretch: u8,
    /// OpenType features by their four letters: `liga` 0 turns ligatures off, `smcp` 1 gives small capitals.
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    pub features: BTreeMap<String, u32>,
    /// Height above the baseline in thousandths of the font size.
    #[serde(skip_serializing_if = "is_zero")]
    pub rise: f32,
    /// Letters that are set differently. In order and without overlaps.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub spans: Vec<Span>,
    /// Space between paragraphs, how far their first line and all of their lines are moved in, in font sizes.
    #[serde(skip_serializing_if = "is_zero")]
    pub gap: f32,
    #[serde(skip_serializing_if = "is_zero")]
    pub first: f32,
    #[serde(skip_serializing_if = "is_zero")]
    pub indent: f32,
    /// With a width: lines that do not fit into this height go on in the next column, or are left out.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub height: Option<f32>,
    #[serde(skip_serializing_if = "is_one")]
    pub columns: u8,
    /// Space between columns in font sizes.
    #[serde(skip_serializing_if = "is_one_em")]
    pub gutter: f32,
    /// Where on the path the text starts, 0 to 1.
    #[serde(skip_serializing_if = "is_zero")]
    pub start: f32,
    /// On the other side of the path, in the other direction.
    #[serde(skip_serializing_if = "is_false")]
    pub flip: bool,
    /// Styles of the document this follows.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub char_style: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub para_style: Option<u64>,
}
fn is_normal(v: &u8) -> bool {
    *v == 5
}
fn is_one(v: &u8) -> bool {
    *v == 1
}
fn is_zero(v: &f32) -> bool {
    *v == 0.0
}
fn is_one_em(v: &f32) -> bool {
    *v == 1.0
}
fn is_false(v: &bool) -> bool {
    !*v
}

/// What is different about some of the letters, by their bytes in the text.
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Span {
    pub from: usize,
    pub to: usize,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub font: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub weight: Option<u16>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub italic: Option<bool>,
    /// Compared with the size of the text.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub scale: Option<f32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub tracking: Option<f32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub rise: Option<f32>,
}
impl Span {
    fn is_plain(&self) -> bool {
        *self
            == Self {
                from: self.from,
                to: self.to,
                ..Self::default()
            }
    }
}

/// The settings that belong to letters, and those that belong to paragraphs, for the two kinds of styles.
pub const LETTERS: [&str; 8] = [
    "font", "weight", "italic", "stretch", "size", "tracking", "features", "rise",
];
pub const PARAGRAPHS: [&str; 5] = ["align", "leading", "gap", "first", "indent"];

impl TextSpec {
    /// The letters with their style worked in.
    pub(crate) fn over(&self, span: Option<&Span>) -> TextSpec {
        let mut s = TextSpec {
            spans: Vec::new(),
            text: String::new(),
            ..self.clone()
        };
        if let Some(p) = span {
            s.font = p.font.clone().unwrap_or(s.font);
            s.weight = p.weight.unwrap_or(s.weight);
            s.italic = p.italic.unwrap_or(s.italic);
            s.size *= p.scale.filter(|k| k.is_finite()).unwrap_or(1.0).clamp(0.05, 20.0);
            s.tracking = p.tracking.unwrap_or(s.tracking);
            s.rise = p.rise.unwrap_or(s.rise);
        }
        s
    }
    /// Every font it asks for.
    pub fn fonts(&self) -> Vec<String> {
        let own = self.spans.iter().filter_map(|s| s.font.clone());
        [self.font.clone()].into_iter().chain(own).collect()
    }
    /// Style some of the letters; what `f` leaves empty stays as it was in the rest of the text.
    pub fn style(&mut self, from: usize, to: usize, f: impl Fn(&mut Span)) {
        let cut = |i: usize| {
            (0..=i.min(self.text.len()))
                .rev()
                .find(|i| self.text.is_char_boundary(*i))
        };
        let (from, to) = (cut(from).unwrap_or(0), cut(to).unwrap_or(0));
        if from >= to {
            return;
        }
        let mut out: Vec<Span> = Vec::new();
        let mut at = from;
        for s in std::mem::take(&mut self.spans) {
            let piece = |a: usize, b: usize| Span {
                from: a,
                to: b,
                ..s.clone()
            };
            if s.from < from {
                out.push(piece(s.from, s.to.min(from)));
            }
            let (a, b) = (s.from.max(from), s.to.min(to));
            if a < b {
                if at < a {
                    out.push(Span {
                        from: at,
                        to: a,
                        ..Default::default()
                    });
                }
                out.push(piece(a, b));
                at = b;
            }
            if s.to > to {
                out.push(piece(s.from.max(to), s.to));
            }
        }
        if at < to {
            out.push(Span {
                from: at,
                to,
                ..Default::default()
            });
        }
        out.iter_mut().filter(|s| s.from >= from && s.to <= to).for_each(f);
        out.retain(|s| !s.is_plain() && s.from < s.to);
        out.sort_by_key(|s| s.from);
        self.spans = out;
    }
    /// Another text, where the styled letters keep their styles.
    pub fn retext(&mut self, new: &str) {
        let old = &self.text;
        let same = |a: &mut dyn Iterator<Item = (char, char)>| -> usize {
            a.take_while(|(a, b)| a == b).map(|x| x.0.len_utf8()).sum()
        };
        let head = same(&mut old.chars().zip(new.chars()));
        let tail = same(&mut old[head..].chars().rev().zip(new[head..].chars().rev()));
        let (end, by) = (old.len() - tail, new.len() as isize - old.len() as isize);
        // Letters typed at the end of a styled part belong to it.
        let to = |i: usize, last: bool| match i {
            _ if i < head || i == head && !last => i,
            _ if i >= end => i.saturating_add_signed(by),
            _ => head,
        };
        for s in &mut self.spans {
            (s.from, s.to) = (to(s.from, false), to(s.to, true));
        }
        self.spans.retain(|s| s.from < s.to);
        self.text = new.into();
    }
    /// The box of area text.
    pub fn area(&self) -> Option<(f64, f64)> {
        let (w, h) = (self.width?, self.height?);
        (self.along.is_none() && w > 0.0 && h > 0.0).then_some((w as f64, h as f64))
    }
}

impl Default for TextSpec {
    fn default() -> Self {
        Self {
            text: String::new(),
            font: String::new(),
            weight: 400,
            italic: false,
            size: 48.0,
            tracking: 0.0,
            leading: 1.2,
            align: Align::Left,
            width: None,
            along: None,
            fill: Paint::Solid([0.0, 0.0, 0.0, 1.0]),
            stroke: None,
            stretch: 5,
            features: BTreeMap::new(),
            rise: 0.0,
            spans: Vec::new(),
            gap: 0.0,
            first: 0.0,
            indent: 0.0,
            height: None,
            columns: 1,
            gutter: 1.0,
            start: 0.0,
            flip: false,
            char_style: None,
            para_style: None,
        }
    }
}

static FONTS: LazyLock<Mutex<(FontSystem, SwashCache)>> =
    LazyLock::new(|| Mutex::new((FontSystem::new(), SwashCache::new())));

fn fonts() -> std::sync::MutexGuard<'static, (FontSystem, SwashCache)> {
    FONTS.lock().unwrap_or_else(|e| e.into_inner())
}

/// The font of texts that name none.
pub fn usual() -> Option<String> {
    use cosmic_text::fontdb::{Family, Query};
    let f = fonts();
    let id = f.0.db().query(&Query {
        families: &[Family::SansSerif],
        ..Default::default()
    })?;
    Some(f.0.db().face(id)?.families.first()?.0.clone())
}

/// Installed font families, sorted.
pub fn families() -> Vec<String> {
    let f = fonts();
    let mut v: Vec<String> =
        f.0.db()
            .faces()
            .filter_map(|f| f.families.first().map(|n| n.0.clone()))
            .filter(|n| !n.starts_with('.'))
            .collect();
    v.sort_by_key(|n| n.to_lowercase());
    v.dedup();
    v
}

pub struct Outlines {
    pub path: BezPath,
    /// Distance from the top to the first baseline.
    pub baseline: f64,
    /// Where text after the first line would go on.
    pub advance: f64,
}

/// Letters of one line that are set alike: their text, where they start, their baseline and which span they are.
pub struct Line {
    pub text: String,
    pub x: f64,
    pub y: f64,
    pub span: Option<usize>,
}

/// What a person should know about how a text is shown.
#[derive(Debug, Default, PartialEq)]
pub struct Report {
    /// Fonts that are not installed.
    pub missing: Vec<String>,
    /// Fonts used for letters the wanted one does not have.
    pub others: Vec<String>,
    /// Letters no installed font has.
    pub unknown: usize,
    /// Lines, or letters on a path, that did not fit and are not shown.
    pub hidden: usize,
}

/// A glyph at its place, in the units of the text.
struct Put {
    glyph: LayoutGlyph,
    at: (f64, f64),
}
struct Row {
    text: String,
    baseline: f64,
    glyphs: Vec<Put>,
}
struct Laid {
    rows: Vec<Row>,
    hidden: usize,
    /// From the layout's units to those of the text.
    k: f64,
}

/// Marks the invisible letter that moves a first line in.
const INDENT: usize = usize::MAX;

fn place(fs: &mut FontSystem, s: &TextSpec) -> Laid {
    let (b, k) = layout(fs, s);
    let em = UNIT as f64 * k;
    let area = s.area();
    let step = area.map_or(0.0, |_| (column(s) + s.gutter.max(0.0) * s.size) as f64);
    let columns = if area.is_some() { s.columns.max(1) as usize } else { 1 };
    let (mut rows, mut hidden) = (Vec::new(), 0);
    let (mut col, mut top) = (0usize, 0.0f64);
    for run in b.layout_runs() {
        let gap = run.line_i as f64 * s.gap.clamp(0.0, 100.0) as f64 * em;
        let y = run.line_top as f64 * k + gap;
        let low = y + run.line_height as f64 * k;
        if let Some((_, h)) = area
            && low - top > h + 1e-3
        {
            // A line taller than the area still counts, so that every column takes its share.
            if y > top || low - y > h + 1e-3 {
                (col, top) = (col + 1, y);
            }
        }
        if area.is_some_and(|a| col >= columns || low - top > a.1 + 1e-3) {
            hidden += 1;
            continue;
        }
        // In lines from right to left the start is on the right, where the narrower box already ends sooner.
        let x = col as f64 * step
            + if run.rtl {
                0.0
            } else {
                s.indent.clamp(0.0, 100.0) as f64 * em
            };
        let baseline = run.line_y as f64 * k + gap - top;
        let glyphs = run.glyphs.iter().filter(|g| g.metadata != INDENT).map(|g| {
            let rise = s.over(g.metadata.checked_sub(1).and_then(|i| s.spans.get(i))).rise;
            let rise = rise.clamp(-5000.0, 5000.0) as f64 / 1000.0 * em;
            Put {
                at: (x + g.x as f64 * k, baseline - rise),
                glyph: g.clone(),
            }
        });
        rows.push(Row {
            text: run.text.to_string(),
            baseline,
            glyphs: glyphs.collect(),
        });
    }
    Laid { rows, hidden, k }
}

pub fn lines(s: &TextSpec) -> Vec<Line> {
    let mut out = Vec::new();
    for row in place(&mut fonts().0, s).rows {
        for g in row.glyphs.chunk_by(|a, b| a.glyph.metadata == b.glyph.metadata) {
            let from = g.iter().map(|g| g.glyph.start).min().unwrap_or(0);
            let to = g.iter().map(|g| g.glyph.end).max().unwrap_or(0);
            out.push(Line {
                text: row.text[from..to].to_string(),
                x: g.iter().map(|g| g.at.0).fold(f64::MAX, f64::min),
                y: g[0].at.1,
                span: g[0].glyph.metadata.checked_sub(1),
            });
        }
    }
    // Spaces between styled letters matter, empty lines do not.
    let one = |l: &Line| !l.text.trim().is_empty() || !s.spans.is_empty() && !l.text.is_empty();
    out.retain(one);
    out
}

fn family(fs: &FontSystem, id: cosmic_text::fontdb::ID) -> Option<&str> {
    Some(fs.db().face(id)?.families.first()?.0.as_str())
}
pub fn report(s: &TextSpec) -> Report {
    let mut guard = fonts();
    let fs = &mut guard.0;
    let laid = place(fs, s);
    let mut r = Report {
        hidden: laid.hidden,
        ..Default::default()
    };
    let used = [&s.font]
        .into_iter()
        .chain(s.spans.iter().filter_map(|p| p.font.as_ref()));
    for f in used {
        let here = fs
            .db()
            .faces()
            .any(|x| x.families.iter().any(|n| n.0.eq_ignore_ascii_case(f)));
        if !here && !["", "serif", "monospace"].contains(&f.as_str()) && !r.missing.contains(f) {
            r.missing.push(f.clone());
        }
    }
    for g in laid.rows.iter().flat_map(|r| &r.glyphs) {
        r.unknown += (g.glyph.glyph_id == 0) as usize;
        let want = s
            .over(g.glyph.metadata.checked_sub(1).and_then(|i| s.spans.get(i)))
            .font;
        if let Some(f) = family(fs, g.glyph.font_id)
            && !["", "serif", "monospace"].contains(&want.as_str())
            && !r.missing.contains(&want)
            && !f.eq_ignore_ascii_case(&want)
            && !r.others.iter().any(|o| o == f)
        {
            r.others.push(f.into());
        }
    }
    if let Some(p) = along(s) {
        let long = p.path_segments(0.1).map(|s| s.arclen(0.1)).sum::<f64>();
        let from = s.start.clamp(0.0, 1.0) as f64 * long;
        let first = laid.rows.first().map_or(&[][..], |r| &r.glyphs);
        let off = |g: &&Put| from + g.at.0 + g.glyph.w as f64 * laid.k / 2.0 > long;
        r.hidden = first.iter().filter(off).count() + laid.rows.iter().skip(1).map(|r| r.glyphs.len()).sum::<usize>();
    }
    r
}

fn along(s: &TextSpec) -> Option<BezPath> {
    let p = BezPath::from_svg(s.along.as_deref()?).ok().filter(|p| !p.is_empty())?;
    Some(if s.flip { p.reverse_subpaths() } else { p })
}

/// Outlines with the first baseline's left end at the top-left corner plus one ascent.
pub fn outlines(s: &TextSpec) -> Outlines {
    let mut guard = fonts();
    let (fs, cache) = &mut *guard;
    let laid = place(fs, s);
    let k = laid.k;
    let along = along(s);
    let from = along.as_ref().filter(|_| s.start > 0.0).map_or(0.0, |p| {
        s.start.min(1.0) as f64 * p.path_segments(0.1).map(|s| s.arclen(0.1)).sum::<f64>()
    });
    let mut path = BezPath::new();
    for row in &laid.rows {
        for Put { glyph: g, at } in &row.glyphs {
            let (gx, gy) = (
                at.0 + (g.x_offset * g.font_size) as f64 * k,
                at.1 - (g.y_offset * g.font_size) as f64 * k,
            );
            let key = g.physical((0.0, 0.0), 1.0).cache_key;
            // Drop the sub-pixel part; the position is applied to the outline.
            let key = cosmic_text::CacheKey {
                x_bin: cosmic_text::SubpixelBin::Zero,
                y_bin: cosmic_text::SubpixelBin::Zero,
                ..key
            };
            let Some(cmds) = cache.get_outline_commands(fs, key) else {
                continue;
            };
            let mut o = BezPath::new();
            for c in cmds {
                use cosmic_text::Command::*;
                macro_rules! p {
                    ($v:expr) => {
                        ($v.x as f64, -$v.y as f64)
                    };
                }
                match c {
                    MoveTo(a) => o.move_to(p!(a)),
                    LineTo(a) => o.line_to(p!(a)),
                    QuadTo(a, b) => o.quad_to(p!(a), p!(b)),
                    CurveTo(a, b, c) => o.curve_to(p!(a), p!(b), p!(c)),
                    Close => o.close_path(),
                }
            }
            let place = match &along {
                None => Affine::translate((gx, gy)) * Affine::scale(k),
                Some(p) => {
                    let half = g.w as f64 / 2.0 * k;
                    let Some((at, turn)) = point_along(p, from + gx + half) else {
                        continue;
                    };
                    Affine::translate(at)
                        * Affine::rotate(turn)
                        * Affine::translate((-half, gy - row.baseline))
                        * Affine::scale(k)
                }
            };
            o.apply_affine(place);
            path.extend(o.elements().iter().copied());
        }
        if along.is_some() {
            break;
        }
    }
    let first = laid.rows.first();
    Outlines {
        path,
        baseline: first.map_or(0.0, |r| r.baseline),
        advance: first.map_or(0.0, |r| {
            let ends = r.glyphs.iter().map(|g| g.at.0 + g.glyph.w as f64 * k);
            ends.fold(0.0, f64::max)
        }),
    }
}

/// The families other programs show for these words, in the order they are looked for.
const SERIF: [&str; 4] = ["Times New Roman", "Times", "Liberation Serif", "Noto Serif"];
const MONO: [&str; 4] = ["Courier New", "Courier", "Liberation Mono", "Noto Sans Mono"];
fn generic(fs: &FontSystem, list: &[&'static str]) -> Option<&'static str> {
    let has = |n: &str| fs.db().faces().any(|f| f.families.iter().any(|x| x.0 == n));
    list.iter().copied().find(|n| has(n))
}

/// Text is laid out at this size, so that its layout does not change with the wanted one.
const UNIT: f32 = 100.0;

fn sound(size: f32) -> f32 {
    if size.is_finite() {
        size.clamp(1.0, 5000.0)
    } else {
        48.0
    }
}
/// The width of one column.
fn column(s: &TextSpec) -> f32 {
    let (w, n) = (s.width.unwrap_or(0.0), s.columns.clamp(1, 20) as f32);
    let n = if s.height.is_some() { n } else { 1.0 };
    ((w - s.gutter.max(0.0) * s.size * (n - 1.0)) / n).max(1.0)
}

fn attrs<'a>(fs: &FontSystem, s: &'a TextSpec, whole: f32, line: f32, mark: usize) -> Attrs<'a> {
    let mut a = Attrs::new()
        .family(if s.font.is_empty() {
            Family::SansSerif
        } else {
            match s.font.as_str() {
                "serif" => generic(fs, &SERIF).map_or(Family::Serif, Family::Name),
                "monospace" => generic(fs, &MONO).map_or(Family::Monospace, Family::Name),
                f => Family::Name(f),
            }
        })
        .weight(Weight(s.weight.clamp(1, 1000)))
        .style(if s.italic { Style::Italic } else { Style::Normal })
        .stretch(match s.stretch {
            ..=1 => Stretch::UltraCondensed,
            2 => Stretch::ExtraCondensed,
            3 => Stretch::Condensed,
            4 => Stretch::SemiCondensed,
            5 => Stretch::Normal,
            6 => Stretch::SemiExpanded,
            7 => Stretch::Expanded,
            8 => Stretch::ExtraExpanded,
            _ => Stretch::UltraExpanded,
        })
        .metadata(mark);
    a.letter_spacing_opt = Some(LetterSpacing(s.tracking.clamp(-500.0, 5000.0) / 1000.0));
    if s.size != whole {
        a = a.metrics(Metrics::new(UNIT * s.size / whole, line));
    }
    for (tag, v) in &s.features {
        if let Ok(t) = <&[u8; 4]>::try_from(tag.as_bytes()) {
            a.font_features.set(FeatureTag::new(t), *v);
        }
    }
    a
}

/// Shaped and wrapped text at a fixed size, and the scale to the wanted one.
fn layout(fs: &mut FontSystem, s: &TextSpec) -> (Buffer, f64) {
    let size = sound(s.size);
    let k = (size / UNIT) as f64;
    let line = UNIT * s.leading.clamp(0.2, 10.0);
    let mut b = Buffer::new(fs, Metrics::new(UNIT, line));
    let align = match s.align {
        Align::Left => cosmic_text::Align::Left,
        Align::Center => cosmic_text::Align::Center,
        Align::Right => cosmic_text::Align::Right,
        Align::Justify => cosmic_text::Align::Justified,
    };
    let indent = s.indent.clamp(0.0, 100.0) * UNIT;
    let wrap = s
        .width
        .filter(|w| *w > 0.0 && s.along.is_none())
        .map(|_| (column(s) / size * UNIT - indent).max(1.0));
    b.set_size(wrap, None);

    let base = TextSpec { size, ..s.over(None) };
    let styles: Vec<TextSpec> = s.spans.iter().map(|p| base.over(Some(p))).collect();
    let plain = attrs(fs, &base, size, line, 0);
    // A letter that is not drawn, as wide as the first line is moved in. It joins no other letter and breaks no line.
    let first = s.first.clamp(-100.0, 100.0);
    let dot = (first != 0.0).then(|| {
        b.set_text(".", &plain, Shaping::Advanced, None);
        b.shape_until_scroll(fs, false);
        let own = b.layout_runs().next().map_or(0.0, |r| r.line_w) / UNIT - s.tracking.clamp(-500.0, 5000.0) / 1000.0;
        let mut a = plain.clone().metadata(INDENT);
        a.letter_spacing_opt = Some(LetterSpacing(first - own));
        a
    });
    let mut at = 0;
    let good = |p: &Span| p.from < p.to && s.text.get(p.from..p.to).is_some();
    let mut pieces: Vec<(&str, Attrs)> = Vec::new();
    for (i, p) in s.spans.iter().enumerate().filter(|(_, p)| good(p)) {
        if p.from < at {
            continue;
        }
        pieces.push((&s.text[at..p.from], plain.clone()));
        pieces.push((&s.text[p.from..p.to], attrs(fs, &styles[i], size, line, i + 1)));
        at = p.to;
    }
    pieces.push((&s.text[at..], plain.clone()));
    let (mut parts, mut start) = (Vec::new(), true);
    for (t, a) in pieces {
        for l in t.split_inclusive('\n') {
            parts.extend(dot.iter().filter(|_| start).map(|d| (".", d.clone())));
            parts.push((l, a.clone()));
            start = l.ends_with('\n');
        }
    }
    b.set_rich_text(parts, &plain, Shaping::Advanced, Some(align));
    b.shape_until_scroll(fs, false);
    if wrap.is_none() {
        // Alignment needs a box; use the widest line.
        let w = b.layout_runs().map(|r| r.line_w).fold(0.0, f32::max);
        b.set_size(Some(w.ceil() + 1.0), None);
        b.shape_until_scroll(fs, false);
    }
    (b, k)
}

/// Position and direction at a distance along a path; `None` past its end.
fn point_along(p: &BezPath, mut dist: f64) -> Option<((f64, f64), f64)> {
    for seg in p.path_segments(0.1) {
        let len = seg.arclen(0.1);
        if dist <= len {
            let t = seg.inv_arclen(dist.max(0.0), 0.1);
            let q = seg.eval(t);
            let d = seg.to_cubic().deriv().eval(t.clamp(0.001, 0.999));
            return Some(((q.x, q.y), d.y.atan2(d.x)));
        }
        dist -= len;
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    fn spec(t: &str) -> TextSpec {
        TextSpec {
            text: t.into(),
            ..Default::default()
        }
    }
    #[test]
    fn styled_letters_stay_styled_while_the_text_changes() {
        let mut s = spec("one two three");
        s.style(4, 7, |p| p.weight = Some(700));
        s.style(6, 9, |p| p.italic = Some(true));
        let of = |s: &TextSpec| -> Vec<(String, bool, bool)> {
            let one = |p: &Span| (s.text[p.from..p.to].into(), p.weight.is_some(), p.italic.is_some());
            s.spans.iter().map(one).collect()
        };
        let want = [("tw", true, false), ("o", true, true), (" t", false, true)];
        assert_eq!(of(&s), want.map(|w| (w.0.to_string(), w.1, w.2)));
        s.retext("Ünd one two three");
        assert_eq!(of(&s), want.map(|w| (w.0.to_string(), w.1, w.2)));
        s.retext("Ünd one");
        assert!(s.spans.is_empty());
        let mut s = spec("bold");
        s.style(0, 4, |p| p.weight = Some(700));
        s.retext("bolder");
        assert_eq!((s.spans[0].from, s.spans[0].to), (0, 6));
        s.style(0, 6, |p| p.weight = None);
        assert!(s.spans.is_empty());
    }
    #[test]
    fn paragraphs_and_columns() {
        if families().is_empty() {
            eprintln!("SKIPPED: no fonts here");
            return;
        }
        let y = |s: &TextSpec| lines(s).iter().map(|l| (l.x, l.y)).collect::<Vec<_>>();
        let plain = y(&spec("a\nb"));
        let s = TextSpec {
            gap: 0.5,
            first: 2.0,
            indent: 1.0,
            ..spec("a\nb")
        };
        let moved = y(&s);
        assert!((moved[1].1 - plain[1].1 - 24.0).abs() < 0.01, "{moved:?} {plain:?}");
        assert!((moved[0].0 - plain[0].0 - 144.0).abs() < 0.5, "{moved:?} {plain:?}");
        assert!(lines(&s).iter().all(|l| !l.text.contains('.')));
        // Three lines of 57.6 in two columns of two lines each.
        let mut s = TextSpec {
            width: Some(400.0),
            height: Some(120.0),
            columns: 2,
            ..spec("a\nb\nc")
        };
        let v = y(&s);
        assert!(
            (v[2].1 - v[0].1).abs() < 0.01 && (v[2].0 - v[0].0 - 224.0).abs() < 0.5,
            "{v:?}"
        );
        assert_eq!(report(&s).hidden, 0);
        s.columns = 1;
        assert_eq!((report(&s).hidden, lines(&s).len()), (1, 2));
        s.text += "\nd\ne";
        assert_eq!((report(&s).hidden, lines(&s).len()), (3, 2));
        // Raised letters are higher and smaller ones are smaller.
        let mut s = spec("xx");
        let was = outlines(&s).path.bounding_box();
        s.style(1, 2, |p| (p.scale, p.rise) = (Some(0.5), Some(400.0)));
        let v = lines(&s);
        assert!((v[0].y - v[1].y - 19.2).abs() < 0.01);
        assert!(outlines(&s).path.bounding_box().width() < was.width() * 0.8);
        s.font = "No such font".into();
        assert_eq!(report(&s).missing, ["No such font"]);
    }
}
