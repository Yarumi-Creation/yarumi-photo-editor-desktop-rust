//! Text shaping through `cosmic-text`: Unicode, right-to-left scripts, font fallback and wrapping.

use crate::{Paint, Stroke};
use cosmic_text::{Attrs, Buffer, Family, FontSystem, LetterSpacing, Metrics, Shaping, Style, SwashCache, Weight};
use kurbo::{Affine, BezPath, ParamCurve, ParamCurveArclen, ParamCurveDeriv, Shape as _};
use serde::{Deserialize, Serialize};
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
        }
    }
}

static FONTS: LazyLock<Mutex<(FontSystem, SwashCache)>> =
    LazyLock::new(|| Mutex::new((FontSystem::new(), SwashCache::new())));

fn fonts() -> std::sync::MutexGuard<'static, (FontSystem, SwashCache)> {
    FONTS.lock().unwrap_or_else(|e| e.into_inner())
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
    /// The wanted font is not installed and another was used.
    pub missing_font: bool,
    /// Distance from the top to the first baseline.
    pub baseline: f64,
    /// Where text after the first line would go on.
    pub advance: f64,
}

/// One line as it is laid out: its text, where it starts and its baseline.
pub struct Line {
    pub text: String,
    pub x: f64,
    pub y: f64,
}

pub fn lines(s: &TextSpec) -> Vec<Line> {
    let mut guard = fonts();
    let (fs, _) = &mut *guard;
    let (b, k) = layout(fs, s);
    b.layout_runs()
        .map(|r| {
            let from = r.glyphs.iter().map(|g| g.start).min().unwrap_or(0);
            let to = r.glyphs.iter().map(|g| g.end).max().unwrap_or(0);
            Line {
                text: r.text[from..to].to_string(),
                x: r.glyphs.iter().map(|g| g.x).fold(f32::MAX, f32::min).min(1e9) as f64 * k,
                y: r.line_y as f64 * k,
            }
        })
        .filter(|l| !l.text.trim().is_empty())
        .collect()
}

/// Outlines with the first baseline's left end at the top-left corner plus one ascent.
pub fn outlines(s: &TextSpec) -> Outlines {
    let mut guard = fonts();
    let (fs, cache) = &mut *guard;
    let missing_font = !s.font.is_empty()
        && !fs
            .db()
            .faces()
            .any(|f| f.families.iter().any(|n| n.0.eq_ignore_ascii_case(&s.font)))
        && !["serif", "monospace"].contains(&s.font.as_str());
    let (b, k) = layout(fs, s);
    let along = s
        .along
        .as_deref()
        .and_then(|d| BezPath::from_svg(d).ok())
        .filter(|p| !p.is_empty());
    let mut path = BezPath::new();
    for run in b.layout_runs() {
        for g in run.glyphs {
            let (gx, gy) = (
                (g.x + g.x_offset * g.font_size) as f64,
                (run.line_y - g.y_offset * g.font_size) as f64,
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
                None => Affine::translate((gx * k, gy * k)) * Affine::scale(k),
                Some(p) => {
                    let mid = (gx + g.w as f64 / 2.0) * k;
                    let Some((at, turn)) = point_along(p, mid) else {
                        continue;
                    };
                    Affine::translate(at)
                        * Affine::rotate(turn)
                        * Affine::translate((-(g.w as f64) / 2.0 * k, 0.0))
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
    let first = b.layout_runs().next();
    Outlines {
        path,
        missing_font,
        baseline: first.as_ref().map_or(0.0, |r| r.line_y as f64 * k),
        advance: first.map_or(0.0, |r| {
            r.glyphs.iter().map(|g| g.x + g.w).fold(0.0, f32::max) as f64 * k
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

/// Shaped and wrapped text at a fixed size, and the scale to the wanted one, so layout does not change with the size.
fn layout(fs: &mut FontSystem, s: &TextSpec) -> (Buffer, f64) {
    let size = if s.size.is_finite() {
        s.size.clamp(1.0, 5000.0)
    } else {
        48.0
    };
    let unit = 100.0f32;
    let k = (size / unit) as f64;
    let mut b = Buffer::new(fs, Metrics::new(unit, unit * s.leading.clamp(0.2, 10.0)));
    let attrs = Attrs::new()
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
        .style(if s.italic { Style::Italic } else { Style::Normal });
    let attrs = Attrs {
        letter_spacing_opt: Some(LetterSpacing(s.tracking.clamp(-500.0, 5000.0) / 1000.0)),
        ..attrs
    };
    let align = match s.align {
        Align::Left => cosmic_text::Align::Left,
        Align::Center => cosmic_text::Align::Center,
        Align::Right => cosmic_text::Align::Right,
        Align::Justify => cosmic_text::Align::Justified,
    };
    let wrap = s
        .width
        .filter(|w| *w > 0.0 && s.along.is_none())
        .map(|w| w / size * unit);
    b.set_size(wrap, None);
    b.set_text(&s.text, &attrs, Shaping::Advanced, Some(align));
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
