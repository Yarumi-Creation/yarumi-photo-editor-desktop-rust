//! The Vector Studio: live effects of objects, lines with uneven widths, arrowheads and brushes, patterns, and tracing
//! pictures.

use crate::dialogs::Dialog;
use crate::params::{self as p, Param, Values};
use crate::state::App;
use crate::tools::{Drag, dist};
use std::sync::{Arc, OnceLock};
use yarumi_document::art::{
    Art, Brush, Effect, Figure, Join, Kind, Laid, Look, MAX_COPIES, Object, ObjectId, Paint, Pen, Place, Tile, Tip,
    TipShape, What,
};
use yarumi_document::effects::{Effect as Pixels, EffectKind};
use yarumi_document::kit::{Kit, Named, Swatch};
use yarumi_document::steady::Sample;
use yarumi_document::transform::Mat3;
use yarumi_document::{ColorSpace, Command, LayerKind, Raster, Rgba, TileMap, edit};
use yarumi_formats::color::{Converter, Rendering};
use yarumi_vector::autotrace::{self, Mode, Settings, Stats};
use yarumi_vector::kurbo::{Affine, BezPath, Point};
use yarumi_vector::pathfinder::{self, Depth};
use yarumi_vector::{geometry, ink, nodes, stock, svg};

type P = (f64, f64);

#[derive(Default)]
pub struct State {
    /// The brush for new lines and the one chosen in the Assets panel, by name.
    pub brush: Option<String>,
    trace: Option<Trace>,
}

// ---- Effects ------------------------------------------------------------------------------------------------------

/// Effects on outlines with settings to start from, for an object about this large.
fn outline_effects(size: f64) -> Vec<What> {
    let s = (size / 100.0).clamp(1e-3, 1e4);
    let join = Join::Round;
    vec![
        What::Offset { by: 5.0 * s, join },
        What::Round { r: 10.0 * s },
        What::Roughen {
            size: 3.0 * s,
            step: 8.0 * s,
            smooth: true,
            seed: 1,
        },
        What::Zigzag {
            size: 4.0 * s,
            step: 10.0 * s,
            smooth: false,
        },
        What::Twist { angle: 45.0 },
        What::Wave {
            size: 5.0 * s,
            length: 40.0 * s,
        },
        What::Bulge { by: 0.4 },
    ]
}
fn repeat(size: f64) -> What {
    What::Repeat {
        x: size * 1.1,
        y: 0.0,
        angle: 0.0,
        scale: 1.0,
        copies: 3,
    }
}
/// What an object can have, in the order of the menu.
fn offered(o: &Object) -> Vec<What> {
    let r = geometry::bounds(o, Affine::IDENTITY).unwrap_or_default();
    let size = r.width().max(r.height()).max(1.0) / geometry::affine(&o.xform).determinant().abs().sqrt().max(1e-9);
    let mut v = Vec::new();
    if o.combine.is_some() || !matches!(o.kind, Kind::Group(_) | Kind::Picture(_)) {
        v = outline_effects(size);
    }
    if !matches!(o.kind, Kind::Picture(_)) {
        if v.is_empty() {
            v = vec![
                What::Twist { angle: 45.0 },
                What::Wave {
                    size: size / 20.0,
                    length: size / 3.0,
                },
                What::Bulge { by: 0.3 },
            ];
        }
        v.extend(crate::shaping::warps());
        v.push(repeat(size));
    }
    let kinds = EffectKind::STYLES.iter().chain(EffectKind::FILTERS);
    v.extend(kinds.map(|k| What::Pixels(Pixels::new(*k))));
    v
}

/// Change one effect or the list. `what` is the part of the control's name after the number.
pub fn set_effect(o: &mut Object, i: usize, what: &str, v: f32, number: Option<f64>, color: Option<[f32; 3]>) {
    if i >= o.effects.len() {
        return;
    }
    match what {
        "on" => return o.effects[i].on = v > 0.5,
        "remove" => return drop(o.effects.remove(i)),
        "copy" => return o.effects.insert(i + 1, o.effects[i].clone()),
        "up" if i > 0 => return o.effects.swap(i, i - 1),
        _ => {}
    }
    let set = |x: &mut f64, lo: f64, hi: f64| *x = number.unwrap_or(v as f64).clamp(lo, hi);
    let on = v > 0.5;
    match (&mut o.effects[i].what, what) {
        (What::Offset { by, .. }, "by") => set(by, -1e5, 1e5),
        (What::Offset { join, .. }, "join") => *join = [Join::Miter, Join::Round, Join::Bevel][(v as usize).min(2)],
        (What::Round { r }, "r") => set(r, 0.0, 1e5),
        (What::Roughen { size, .. } | What::Zigzag { size, .. } | What::Wave { size, .. }, "size") => {
            set(size, 0.0, 1e5)
        }
        (What::Roughen { step, .. } | What::Zigzag { step, .. }, "step") => set(step, 1e-3, 1e5),
        (What::Roughen { smooth, .. } | What::Zigzag { smooth, .. }, "smooth") => *smooth = on,
        (What::Roughen { seed, .. }, "again") => *seed = seed.wrapping_add(1),
        (What::Twist { angle }, "angle") | (What::Repeat { angle, .. }, "angle") => set(angle, -3600.0, 3600.0),
        (What::Wave { length, .. }, "length") => set(length, 1e-3, 1e5),
        (What::Bulge { by }, "by") => *by = v as f64 / 100.0,
        (What::Repeat { x, .. }, "x") => set(x, -1e6, 1e6),
        (What::Repeat { y, .. }, "y") => set(y, -1e6, 1e6),
        (What::Repeat { scale, .. }, "scale") => *scale = (v as f64 / 100.0).clamp(0.01, 10.0),
        (What::Repeat { copies, .. }, "copies") => {
            *copies = (number.unwrap_or(v as f64).max(0.0) as u32).min(MAX_COPIES)
        }
        (w @ (What::Net { .. } | What::Corners(_)), _) => crate::shaping::set_warp(w, what, v),
        (What::Pixels(e), _) => {
            if let Some(c) = what.strip_prefix('c').and_then(|c| c.parse::<usize>().ok()) {
                if let Some(n) = color {
                    e.colors[c.min(1)] = n;
                }
            } else if let Some(x) = what.parse::<usize>().ok().and_then(|k| e.params.get_mut(k)) {
                *x = v;
                e.validate();
            }
        }
        _ => {}
    }
}
/// Add the chosen entry of the menu, 0 being its title.
pub fn add_effect(o: &mut Object, v: f32) {
    if let Some(what) = (v as usize).checked_sub(1).and_then(|i| offered(o).into_iter().nth(i)) {
        o.effects.push(Effect { on: true, what });
    }
}

fn short(v: f64) -> String {
    crate::art::short(v)
}

// ---- Lines --------------------------------------------------------------------------------------------------------

/// How wide a line is along its length.
type Profile = (&'static str, &'static [[f64; 2]]);
const PROFILES: [Profile; 6] = [
    ("Even", &[]),
    ("Thin at both ends", &[[0.0, 0.0], [0.5, 1.0], [1.0, 0.0]]),
    ("Thin at the end", &[[0.0, 1.0], [1.0, 0.0]]),
    ("Thin at the start", &[[0.0, 0.0], [1.0, 1.0]]),
    ("Thin in the middle", &[[0.0, 1.0], [0.5, 0.25], [1.0, 1.0]]),
    (
        "Swinging",
        &[[0.0, 0.2], [0.25, 1.0], [0.5, 0.3], [0.75, 1.0], [1.0, 0.2]],
    ),
];
const TIPS: [(&str, Option<TipShape>); 8] = [
    ("Plain", None),
    ("Arrow", Some(TipShape::Arrow)),
    ("Open arrow", Some(TipShape::Open)),
    ("Notched arrow", Some(TipShape::Stealth)),
    ("Circle", Some(TipShape::Circle)),
    ("Square", Some(TipShape::Square)),
    ("Diamond", Some(TipShape::Diamond)),
    ("Bar", Some(TipShape::Bar)),
];
const LAID: [(&str, Laid); 3] = [
    ("Once, as long as the line", Laid::Stretched),
    ("Again and again, bent", Laid::Repeated),
    ("Strewn about", Laid::Strewn),
];

/// The settings of a stroke that go beyond an even band. Others are left.
pub fn set_pen(q: &mut Pen, what: &str, v: f32) {
    let i = v as usize;
    let tip = |t: &mut Option<Tip>, what: &str| match what {
        "size" => {
            if let Some(t) = t {
                t.size = (v as f64 / 100.0).clamp(0.05, 20.0);
            }
        }
        _ => {
            let size = t.as_ref().map_or(1.0, |t| t.size);
            // The entry after the last one is the shape of one's own that is there already.
            if let Some((_, shape)) = TIPS.get(i) {
                *t = shape.clone().map(|shape| Tip { shape, size });
            }
        }
    };
    match what {
        "profile" => {
            if let Some(w) = PROFILES.get(i) {
                q.widths = w.1.to_vec();
            }
        }
        "nib" => q.nib = (v > 0.5).then_some([45.0, 0.8]),
        "nib-angle" => q.nib = q.nib.map(|n| [v as f64, n[1]]),
        "nib-thin" => q.nib = q.nib.map(|n| [n[0], v as f64 / 100.0]),
        "tip-start" => tip(&mut q.start, ""),
        "tip-start-size" => tip(&mut q.start, "size"),
        "tip-end" => tip(&mut q.end, ""),
        "tip-end-size" => tip(&mut q.end, "size"),
        _ => {
            let (Some(b), Some(what)) = (&mut q.brush, what.strip_prefix("b-")) else {
                return;
            };
            let b = Arc::make_mut(b);
            let part = v as f64 / 100.0;
            match what {
                "laid" => b.laid = LAID[i.min(LAID.len() - 1)].1,
                "tint" => b.tint = v > 0.5,
                "gap" => b.gap = part,
                "stray" => b.stray = part,
                "vary" => b.vary = part,
                "turn" => b.turn = part,
                "again" => b.seed = b.seed.wrapping_add(1),
                _ => {}
            }
        }
    }
}

// ---- Patterns -----------------------------------------------------------------------------------------------------

/// The one colour of a pattern, if all its parts share it.
pub fn color_of(parts: &[Arc<Object>]) -> Option<Rgba> {
    fn go(o: &Object, c: &mut Option<Rgba>) -> bool {
        o.looks.iter().all(|l| match &l.paint {
            Paint::Flat(d) => c.replace(*d).is_none_or(|e| e == *d),
            _ => false,
        }) && o.children().iter().all(|o| go(o, c))
    }
    let mut c = None;
    parts.iter().all(|o| go(o, &mut c)).then_some(c).flatten()
}
/// A colour that stands for a pattern in a list.
pub fn sample(t: &Tile) -> Rgba {
    fn first(o: &Object) -> Option<Rgba> {
        let own = o.looks.last().map(|l| paint_color(&l.paint));
        own.or(o.children().iter().find_map(|o| first(o)))
    }
    t.parts.iter().find_map(|o| first(o)).unwrap_or([0.0, 0.0, 0.0, 1.0])
}
/// One colour that stands for a paint.
pub fn paint_color(p: &Paint) -> Rgba {
    match p {
        Paint::Flat(c) => *c,
        Paint::Ramp(r) => r.color(0.5),
        Paint::Tile(t) => sample(t),
        Paint::Net(n) => n.sample(),
    }
}
/// A pattern for a shape of this size, in the colour that was there.
pub fn first_pattern(paint: &Paint, size: f64) -> Paint {
    let c = match paint {
        Paint::Flat(c) => *c,
        Paint::Ramp(r) => r.color(0.0),
        Paint::Net(n) => n.sample(),
        Paint::Tile(_) => return paint.clone(),
    };
    let size = if size.is_finite() && size > 0.0 { size } else { 100.0 };
    Paint::Tile(Arc::new(stock::pattern(1, size / 10.0, c)))
}
fn turn_of(m: Affine) -> (f64, f64) {
    let c = m.as_coeffs();
    (c[1].atan2(c[0]).to_degrees(), c[0].hypot(c[1]))
}
pub fn set_tile(t: &mut Arc<Tile>, what: &str, v: f32, number: Option<f64>, color: Option<[f32; 3]>) {
    let m = geometry::affine(&t.xform);
    let (angle, scale) = turn_of(m);
    let t = Arc::make_mut(t);
    let place = |angle: f64, scale: f64| {
        let d = m.translation();
        // A slanted pattern keeps its slant.
        let rest = Affine::scale(1.0 / turn_of(m).1.max(1e-9))
            * Affine::rotate(-turn_of(m).0.to_radians())
            * Affine::translate(-d)
            * m;
        (Affine::translate(d) * Affine::rotate(angle.to_radians()) * Affine::scale(scale) * rest).as_coeffs()
    };
    match what {
        "t-kind" => {
            if let Some(i) = (v as usize).checked_sub(1) {
                let size = t.w.max(1e-3);
                let new = stock::pattern(i, size, color_of(&t.parts).unwrap_or(sample(t)));
                *t = Tile { xform: t.xform, ..new };
            }
        }
        "t-scale" => t.xform = place(angle, (v as f64 / 100.0).clamp(0.01, 100.0)),
        "t-angle" => t.xform = place(v as f64, scale),
        "t-x" => t.gap[0] = number.unwrap_or(t.gap[0]).clamp(t.w * -0.9, 1e6),
        "t-y" => t.gap[1] = number.unwrap_or(t.gap[1]).clamp(t.h * -0.9, 1e6),
        "t-shift" => t.shift = v as f64 / 100.0,
        "t-color" => {
            if let Some(c) = color {
                t.parts.iter_mut().for_each(|o| Arc::make_mut(o).recolor(&|_| c));
            }
        }
        _ => {}
    }
}

fn tile_params(a: &App, id: &dyn Fn(&str) -> String, t: &Tile, v: &mut Vec<Param>) {
    let kinds = ["As it is"].into_iter().chain(stock::PATTERNS);
    v.push(p::choice(&id("t-kind"), "Pattern", kinds, 0));
    if let Some(c) = color_of(&t.parts) {
        v.push(p::color(&id("t-color"), "Colour", a.doc_to_screen([c[0], c[1], c[2]])));
    }
    let (angle, scale) = turn_of(geometry::affine(&t.xform));
    v.push(p::slider(
        &id("t-scale"),
        "Size",
        scale as f32 * 100.0,
        5.0,
        500.0,
        100.0,
        0,
    ));
    v.push(p::slider(&id("t-angle"), "Angle", angle as f32, -180.0, 180.0, 0.0, 0));
    v.push(p::number(&id("t-x"), "Gap across", short(t.gap[0])));
    v.push(p::number(&id("t-y"), "Gap down", short(t.gap[1])));
    v.push(p::slider(
        &id("t-shift"),
        "Rows shift by",
        t.shift as f32 * 100.0,
        0.0,
        100.0,
        0.0,
        0,
    ));
}

// ---- The width tool -----------------------------------------------------------------------------------------------

pub struct WidthGrip {
    layer: yarumi_document::LayerId,
    was: Arc<Art>,
    id: ObjectId,
    look: usize,
    /// Which of the line's width points is held.
    point: usize,
    moved: bool,
}
/// Where the width of a line can be held: the object, its look, which point, and both sides on the canvas.
type Rim = (ObjectId, usize, usize, P, P);

/// Lengths of the pieces of a contour before each and in all.
fn lengths(c: &yarumi_document::art::Contour) -> (Vec<f64>, f64) {
    use yarumi_vector::kurbo::ParamCurveArclen;
    let mut all = 0.0;
    let before = (0..nodes::segments(c))
        .map(|i| {
            let was = all;
            all += nodes::segment(c, i).arclen(1e-3);
            was
        })
        .collect();
    (before, all)
}
/// A place of a contour from 0 to 1 as a point and the direction across.
fn across(c: &yarumi_document::art::Contour, t: f64) -> Option<(Point, yarumi_vector::kurbo::Vec2)> {
    use yarumi_vector::kurbo::{ParamCurve, ParamCurveArclen, ParamCurveDeriv};
    let (before, all) = lengths(c);
    let l = t.clamp(0.0, 1.0) * all;
    let i = before.iter().rposition(|b| *b <= l)?;
    let s = nodes::segment(c, i);
    let k = s.inv_arclen((l - before[i]).min(s.arclen(1e-3)), 1e-3);
    let mut d = s.deriv().eval(k).to_vec2();
    if d.hypot() < 1e-9 {
        d = s.p3 - s.p0;
    }
    Some((s.eval(k), d.turn_90() / d.hypot().max(1e-12)))
}

impl App {
    /// The effects of the chosen object, first applied first.
    pub fn effect_params(&self, o: &Object, v: &mut Vec<Param>) {
        let open = !self.open_groups.contains("fold-effects");
        v.push(p::header("fold-effects", "Effects", open));
        if !open {
            return;
        }
        for (i, e) in o.effects.iter().enumerate() {
            let id = |t: &str| format!("e{i}:{t}");
            let number = |t: &str, l: &str, x: f64| p::number(&id(t), l, short(x));
            v.push(p::title(e.what.label()));
            v.push(p::toggle(&id("on"), "Shown", e.on));
            match &e.what {
                What::Offset { by, join } => {
                    v.push(p::tip(number("by", "Distance", *by), "Below zero the shape shrinks"));
                    let at = [Join::Miter, Join::Round, Join::Bevel].iter().position(|j| j == join);
                    v.push(p::choice(
                        &id("join"),
                        "Corners",
                        ["Pointed", "Round", "Cut off"],
                        at.unwrap_or(0),
                    ));
                }
                What::Round { r } => v.push(number("r", "Radius", *r)),
                What::Roughen { size, step, smooth, .. } => {
                    v.push(number("size", "Size", *size));
                    v.push(number("step", "Distance", *step));
                    v.push(p::toggle(&id("smooth"), "Smooth", *smooth));
                    v.push(p::button(&id("again"), "Another chance"));
                }
                What::Zigzag { size, step, smooth } => {
                    v.push(number("size", "Size", *size));
                    v.push(number("step", "Distance", *step));
                    v.push(p::toggle(&id("smooth"), "Smooth", *smooth));
                }
                What::Twist { angle } => v.push(p::slider(&id("angle"), "Angle", *angle as f32, -360.0, 360.0, 0.0, 0)),
                What::Wave { size, length } => {
                    v.push(number("size", "Size", *size));
                    v.push(number("length", "Wave length", *length));
                }
                What::Bulge { by } => v.push(p::slider(
                    &id("by"),
                    "Strength",
                    *by as f32 * 100.0,
                    -100.0,
                    100.0,
                    0.0,
                    0,
                )),
                What::Repeat {
                    x,
                    y,
                    angle,
                    scale,
                    copies,
                } => {
                    v.push(number("copies", "Copies", *copies as f64));
                    v.push(number("x", "Move across", *x));
                    v.push(number("y", "Move down", *y));
                    v.push(p::slider(&id("angle"), "Turn", *angle as f32, -180.0, 180.0, 0.0, 1));
                    v.push(p::slider(
                        &id("scale"),
                        "Size",
                        *scale as f32 * 100.0,
                        10.0,
                        200.0,
                        100.0,
                        0,
                    ));
                }
                w @ (What::Net { .. } | What::Corners(_)) => {
                    let group = matches!(o.kind, Kind::Group(_)) && o.combine.is_none();
                    crate::shaping::warp_params(w, group, &id, v);
                }
                What::Pixels(e) => {
                    for (k, s) in e.kind.params().iter().enumerate() {
                        let now = e.params.get(k).copied().unwrap_or(s.default);
                        let digits = if s.max - s.min <= 60.0 { 1 } else { 0 };
                        v.push(p::slider(
                            &id(&k.to_string()),
                            s.name,
                            now,
                            s.min,
                            s.max,
                            s.default,
                            digits,
                        ));
                    }
                    for c in 0..e.kind.colors() {
                        let label = if c == 0 { "Colour" } else { "Second colour" };
                        v.push(p::color(&id(&format!("c{c}")), label, self.doc_to_screen(e.colors[c])));
                    }
                }
            }
            if i > 0 {
                v.push(p::button(&id("up"), "Apply earlier"));
            }
            v.push(p::button(&id("copy"), "Duplicate"));
            v.push(p::button(&id("remove"), "Remove"));
        }
        let list = offered(o);
        let names = ["Add an effect…"].into_iter().chain(list.iter().map(|w| w.label()));
        v.push(p::choice("add-effect", "", names, 0));
        if o.effects.iter().any(|e| matches!(e.what, What::Pixels(_))) {
            v.push(p::note(
                "Shadows, glows and filters are computed in pixels at the size of the canvas; the object itself stays a shape. Lengths are canvas pixels.",
            ));
        }
    }

    /// Everything about a stroke beyond its width and corners.
    pub fn line_params(&self, i: usize, q: &Pen, v: &mut Vec<Param>) {
        let id = |t: &str| format!("k{i}:{t}");
        let known = PROFILES.iter().position(|w| w.1 == q.widths.as_slice());
        let own = known.is_none().then_some("Own");
        v.push(p::tip(
            p::choice(
                &id("profile"),
                "Along the line",
                PROFILES.iter().map(|w| w.0).chain(own),
                known.unwrap_or(PROFILES.len()),
            ),
            "The Width tool changes it on the canvas",
        ));
        if q.brush.is_none() {
            for (k, label, t) in [("tip-start", "Start", &q.start), ("tip-end", "End", &q.end)] {
                let shape = t.as_ref().map(|t| &t.shape);
                let at = TIPS.iter().position(|x| x.1.as_ref() == shape);
                let own = at.is_none().then_some("Own shape");
                let names = TIPS.iter().map(|x| x.0).chain(own);
                v.push(p::choice(&id(k), label, names, at.unwrap_or(TIPS.len())));
                if let Some(t) = t {
                    let now = t.size as f32 * 100.0;
                    v.push(p::slider(&id(&format!("{k}-size")), "Size", now, 20.0, 500.0, 100.0, 0));
                }
            }
            v.push(p::toggle(&id("nib"), "Flat pen", q.nib.is_some()));
            if let Some(n) = q.nib {
                v.push(p::slider(
                    &id("nib-angle"),
                    "Pen angle",
                    n[0] as f32,
                    -90.0,
                    90.0,
                    45.0,
                    0,
                ));
                v.push(p::percent(&id("nib-thin"), "Flatness", n[1] as f32));
            }
        }
        let list = self.brush_list();
        let at = q.brush.as_ref().map(|b| list.iter().position(|x| same_parts(&x.1, b)));
        let own = (at == Some(None)).then(|| "Its own".to_string());
        let names = ["No brush".to_string()]
            .into_iter()
            .chain(list.iter().map(|x| x.0.clone()))
            .chain(own);
        let now = at.map_or(0, |i| i.unwrap_or(list.len()) + 1);
        v.push(p::choice(&id("brush"), "Brush", names, now));
        if let Some(b) = &q.brush {
            let laid = LAID.iter().position(|x| x.1 == b.laid).unwrap_or(0);
            v.push(p::choice(&id("b-laid"), "Drawn", LAID.iter().map(|x| x.0), laid));
            v.push(p::toggle(&id("b-tint"), "In the stroke's colour", b.tint));
            let part = |t: &str, l: &str, x: f64, most: f32| p::slider(&id(t), l, x as f32 * 100.0, 0.0, most, 0.0, 0);
            if b.laid != Laid::Stretched {
                v.push(part("b-gap", "Gaps", b.gap, 300.0));
            }
            if b.laid == Laid::Strewn {
                v.push(part("b-stray", "Stray", b.stray, 200.0));
                v.push(part("b-vary", "Sizes differ", b.vary, 100.0));
                v.push(part("b-turn", "Turns differ", b.turn, 100.0));
                v.push(p::button(&id("b-again"), "Another chance"));
            }
        }
    }
    pub fn tile_look_params(&self, i: usize, t: &Tile, v: &mut Vec<Param>) {
        tile_params(self, &|t| format!("k{i}:{t}"), t, v);
    }

    // ---- Brushes ----------------------------------------------------------------------------------------------

    /// Brushes of the document and those that come with the program.
    pub fn brush_list(&self) -> Vec<(String, Arc<Brush>)> {
        static STOCK: OnceLock<Vec<(&'static str, Arc<Brush>)>> = OnceLock::new();
        let stock = STOCK.get_or_init(|| stock::brushes().into_iter().map(|(n, b)| (n, Arc::new(b))).collect());
        let own = self.d().map_or(&[][..], |d| &d.doc().kit.brushes[..]);
        let mut v: Vec<(String, Arc<Brush>)> = own.iter().map(|b| (b.name.clone(), b.brush.clone())).collect();
        for (n, b) in stock {
            if !v.iter().any(|x| x.0 == *n) {
                v.push((n.to_string(), b.clone()));
            }
        }
        v
    }
    /// The brush at a place of the list in [`App::line_params`].
    pub fn brush_at(&self, v: f32) -> Option<Arc<Brush>> {
        let i = (v as usize).checked_sub(1)?;
        self.brush_list().get(i).map(|x| x.1.clone())
    }

    /// The part of the Assets panel about brushes.
    pub fn brush_assets(&self, kit: &Kit, wanted: &str, v: &mut Vec<Param>) {
        let list = self.brush_list();
        let s = &self.files.objects.looks;
        let fit = list.iter().filter(|x| x.0.to_lowercase().contains(wanted));
        for (n, _) in fit {
            v.push(p::button(&format!("brush:{n}"), n));
        }
        if let Some((n, b)) = s.brush.as_ref().and_then(|n| list.iter().find(|x| x.0 == *n)) {
            let mut o = Object::new(Kind::Shape(Figure::Path(vec![curve()])));
            o.looks.push(Look::stroke(
                Paint::Flat([0.05, 0.05, 0.05, 1.0]),
                Pen {
                    width: 22.0,
                    brush: Some(b.clone()),
                    ..Default::default()
                },
            ));
            if let Some(i) = self.picture_of(Arc::new(o), 280, 90) {
                v.push(p::pad("b-picture", n, i, 0.32));
            }
            if kit.brushes.iter().any(|b| b.name == *n) {
                v.push(p::text("b-name", "Name", n));
                v.push(p::button("b-delete", "Delete the brush"));
            } else {
                v.push(p::note(
                    "Comes with the program. Lines drawn with it keep a copy of it.",
                ));
            }
        }
        v.push(p::button("b-add", "New brush from the chosen objects"));
        v.push(p::note("A brush is drawn from left to right along a line."));
    }
    pub fn brush_asset(&mut self, id: &str, text: &str) {
        let list = self.brush_list();
        let now = self.files.objects.looks.brush.clone();
        match id {
            "b-add" => self.new_brush(),
            "b-name" => {
                let name = text.trim().to_string();
                if name.is_empty() || list.iter().any(|x| x.0 == name) {
                    return self.say("Another brush has this name already");
                }
                self.files.objects.looks.brush = Some(name.clone());
                self.edit_doc("Rename brush", |d| {
                    if let Some(b) = d.kit.brushes.iter_mut().find(|b| Some(&b.name) == now.as_ref()) {
                        b.name = name;
                    }
                });
            }
            "b-delete" => self.edit_doc("Delete brush", |d| {
                d.kit.brushes.retain(|b| Some(&b.name) != now.as_ref())
            }),
            _ => {
                let Some(n) = id.strip_prefix("brush:") else { return };
                self.files.objects.looks.brush = Some(n.into());
                let Some(b) = list.into_iter().find(|x| x.0 == n).map(|x| x.1) else {
                    return;
                };
                if self.chosen().is_empty() {
                    return self.say(&format!("New lines of the Vector brush are drawn with \"{n}\""));
                }
                self.change_objects("Draw with a brush", |a, ids| {
                    let mut any = false;
                    for i in ids {
                        let Some(o) = a.get_mut(*i) else { continue };
                        for l in o.looks.iter_mut().rev() {
                            if let Place::Stroke(q) = &mut l.place {
                                (q.brush, any) = (Some(b.clone()), true);
                                o.style = None;
                                break;
                            }
                        }
                    }
                    any.then(|| ids.to_vec())
                        .ok_or("None of the chosen objects has a stroke".into())
                });
            }
        }
    }
    /// Copies of the chosen objects in the drawing's coordinates, lowest first.
    fn copies_of_chosen(&self) -> Vec<Object> {
        let Some(b) = self.board_here() else { return Vec::new() };
        let ids = b.art.outermost(&self.chosen());
        let one = |id: &ObjectId| {
            let mut o = (**b.art.get(*id)?).clone();
            o.xform = geometry::placed(&b.art, *id).as_coeffs();
            Some(o)
        };
        ids.iter().filter_map(one).collect()
    }
    fn new_brush(&mut self) {
        let list = self.copies_of_chosen();
        let Some(brush) = stock::brush_of(&list, Laid::Stretched) else {
            return self.say("Choose the shapes the brush should draw; pictures cannot be bent along a line");
        };
        let taken = self.brush_list();
        let name = (1..)
            .map(|i| format!("Brush {i}"))
            .find(|n| !taken.iter().any(|x| x.0 == *n))
            .unwrap_or_default();
        self.files.objects.looks.brush = Some(name.clone());
        self.edit_doc("New brush", |d| {
            let id = d.kit.new_id();
            let brush = Arc::new(brush);
            d.kit.brushes.push(Named { id, name, brush });
        });
        self.say("Added a brush. A line's settings say whether it is stretched, repeated or strewn");
    }
    pub fn new_pattern(&mut self) {
        let list = self.copies_of_chosen();
        let Some(tile) = stock::pattern_of(&list) else {
            return self.say("Choose the objects that should repeat");
        };
        let mut new = 0;
        self.edit_doc("New pattern", |d| {
            new = d.kit.new_id();
            let n = d
                .kit
                .swatches
                .iter()
                .filter(|s| matches!(s.paint, Paint::Tile(_)))
                .count();
            d.kit.swatches.push(Swatch {
                id: new,
                name: format!("Pattern {}", n + 1),
                group: "Patterns".into(),
                paint: Paint::Tile(Arc::new(tile)),
            });
        });
        self.files.objects.assets.swatch = Some(new);
        self.say("Added a pattern to the swatches. An empty rectangle below the others sets what repeats");
    }
    /// Put what a pattern repeats on the canvas, with its frame, to change it and take it back.
    pub fn show_pattern(&mut self, t: &Tile) {
        let Some(at) = self.pos(self.size.0 / 2.0, self.size.1 / 2.0) else {
            return;
        };
        let frame = Object::new(Kind::Shape(Figure::Rect {
            w: t.w,
            h: t.h,
            corners: Default::default(),
        }));
        let mut g = Object::new(Kind::Group(
            [Arc::new(frame)].into_iter().chain(t.parts.iter().cloned()).collect(),
        ));
        g.xform = [1.0, 0.0, 0.0, 1.0, at.0 - t.w / 2.0, at.1 - t.h / 2.0];
        g.name = "Pattern".into();
        self.add_object(g);
    }

    // ---- Commands ---------------------------------------------------------------------------------------------

    /// Returns false for commands that are not from here.
    pub fn look_command(&mut self, id: &str) -> bool {
        match id {
            "vec-expand" | "vec-appearance" => {
                let all = id == "vec-appearance";
                let mut left = Vec::new();
                let (name, depth) = if all {
                    ("Expand appearance", Depth::All)
                } else {
                    ("Outline strokes", Depth::Strokes)
                };
                self.change_objects(name, |a, i| {
                    let r = pathfinder::expand(a, i, depth)?;
                    left = r.1;
                    match r.0 {
                        0 if all => Err("Nothing chosen has effects, strokes or patterns".into()),
                        0 => Err("Nothing chosen has a stroke".into()),
                        _ => Ok(i.to_vec()),
                    }
                });
                if !left.is_empty() {
                    self.say(&format!(
                        "Kept as effects, because they are made of pixels: {}",
                        left.join(", ")
                    ));
                }
            }
            "vec-brush" => self.new_brush(),
            "vec-pattern" => self.new_pattern(),
            "vec-tip" => self.change_objects("Arrowhead from a shape", |a, ids| {
                let why = "Choose lines and, above them, the shape that ends them. It should point to the right";
                let ids = a.outermost(ids);
                let Some((top, lines)) = ids.split_last().filter(|(_, l)| !l.is_empty()) else {
                    return Err(why.into());
                };
                let m = geometry::placed(a, *top);
                let shape = a
                    .get(*top)
                    .and_then(|o| geometry::path(o))
                    .filter(|p| !p.is_empty())
                    .ok_or(why)?;
                let shape = geometry::contours(&(m * shape));
                let mut n = 0;
                for i in lines {
                    let Some(o) = a.get_mut(*i) else { continue };
                    if let Some(Place::Stroke(q)) = o
                        .looks
                        .iter_mut()
                        .rev()
                        .map(|l| &mut l.place)
                        .find(|p| matches!(p, Place::Stroke(_)))
                    {
                        q.end = Some(Tip {
                            shape: TipShape::Own(shape.clone()),
                            size: 1.0,
                        });
                        (o.style, n) = (None, n + 1);
                    }
                }
                if n == 0 {
                    return Err(why.into());
                }
                a.remove(*top);
                Ok(lines.to_vec())
            }),
            "vec-trace" => self.begin_trace(),
            _ => return false,
        }
        true
    }

    // ---- The width tool ---------------------------------------------------------------------------------------

    /// The width points of the chosen lines, those at the ends included.
    pub fn rims(&self) -> Vec<Rim> {
        let mut v = Vec::new();
        let Some(b) = self.board_here() else { return v };
        for id in self.chosen() {
            let (Some(o), Some(w)) = (b.art.get(id), crate::nodes::Way::new(&b, id)) else {
                continue;
            };
            let Some((k, q)) = pen_of(o) else { continue };
            let Some(path) = geometry::path(o) else { continue };
            for c in geometry::contours(&path).iter().take(50) {
                for (i, x) in q.widths.iter().enumerate() {
                    if let Some((at, n)) = across(c, x[0]) {
                        let d = n * (q.width * x[1] / 2.0);
                        let (a, e) = (at + d, at - d);
                        v.push((id, k, i, w.out([a.x, a.y]), w.out([e.x, e.y])));
                    }
                }
            }
        }
        v
    }
    /// The chosen or hit line at a place, and where along it from 0 to 1.
    fn line_at(&mut self, at: P) -> Option<(ObjectId, f64)> {
        let mut ids = self.chosen();
        ids.extend(self.pick_object(at, true));
        let b = self.board_here()?;
        let far = self.reach(12.0);
        let mut best: Option<(f64, ObjectId, f64)> = None;
        for id in ids {
            let (Some(o), Some(w)) = (b.art.get(id), crate::nodes::Way::new(&b, id)) else {
                continue;
            };
            let Some((_, q)) = pen_of(o) else { continue };
            let list = geometry::contours(&geometry::path(o)?);
            let own = w.own(at);
            let Some(n) = nodes::nearest(&list, [own.x, own.y]) else {
                continue;
            };
            let (before, all) = lengths(&list[n.part]);
            use yarumi_vector::kurbo::ParamCurveArclen;
            let part =
                yarumi_vector::kurbo::ParamCurve::subsegment(&nodes::segment(&list[n.part], n.segment), 0.0..n.t);
            let t = (before[n.segment] + part.arclen(1e-3)) / all.max(1e-9);
            let d = Point::new(n.at[0], n.at[1]).distance(own);
            let near = dist(w.out(n.at), at);
            if (near < far || d <= q.width * 0.75) && best.is_none_or(|b| near < b.0) {
                best = Some((near, id, t));
            }
        }
        best.map(|b| (b.1, b.2))
    }
    pub fn width_down(&mut self, at: P) {
        let near = self.reach(8.0);
        let held = self
            .rims()
            .into_iter()
            .find(|r| dist(r.3, at) < near || dist(r.4, at) < near);
        let line = if held.is_none() { self.line_at(at) } else { None };
        let Some(b) = self.board_open() else { return };
        let grip = |id, look, point| WidthGrip {
            layer: b.layer,
            was: b.art.clone(),
            id,
            look,
            point,
            moved: false,
        };
        if let Some((id, look, i, ..)) = held {
            self.tool.drag = Drag::Width(Box::new(grip(id, look, i)));
            return;
        }
        let Some((id, t)) = line else {
            return self.say("Press on a line with a stroke and pull away from it to change its width there");
        };
        if !self.chosen().contains(&id) {
            self.choose_objects(vec![id]);
        }
        let mut g = grip(id, 0, 0);
        let mut art = (*g.was).clone();
        let Some(q) = art.get_mut(id).and_then(|o| {
            o.style = None;
            let (k, _) = pen_of(o)?;
            g.look = k;
            match &mut o.looks[k].place {
                Place::Stroke(q) => Some(q),
                _ => None,
            }
        }) else {
            return;
        };
        if q.widths.is_empty() {
            q.widths = vec![[0.0, 1.0], [1.0, 1.0]];
        }
        let w = ink::width_at(&q.widths, t);
        let i = q.widths.partition_point(|x| x[0] < t);
        q.widths.insert(i, [t, w]);
        g.point = i;
        // From here on it is as if the point had always been there.
        g.was = Arc::new(art);
        self.tool.drag = Drag::Width(Box::new(g));
        self.dirty.overlay = true;
    }
    pub fn width_drag(&mut self, at: P) {
        let near = self.reach(1.0);
        let Drag::Width(g) = &mut self.tool.drag else { return };
        g.moved = true;
        let (layer, id, look, i, was) = (g.layer, g.id, g.look, g.point, g.was.clone());
        let Some(b) = self.board_here() else { return };
        let Some(w) = crate::nodes::Way::new(&b, id) else {
            return;
        };
        let mut art = (*was).clone();
        let Some(o) = art.get_mut(id) else { return };
        let list = geometry::contours(&geometry::path(o).unwrap_or_default());
        let own = w.own(at);
        let Some(Place::Stroke(q)) = o.looks.get_mut(look).map(|l| &mut l.place) else {
            return;
        };
        let Some(x) = q.widths.get(i).copied() else { return };
        let spots = list.iter().filter_map(|c| across(c, x[0]));
        // How far the pointer is from the line, measured across it.
        let Some(d) = spots
            .map(|(p, n)| ((own - p).dot(n).abs(), (own - p).hypot()))
            .min_by(|a, b| a.1.total_cmp(&b.1))
            .map(|d| d.0)
        else {
            return;
        };
        if q.width <= 0.0 {
            q.width = near.max(1e-3);
        }
        q.widths[i][1] = (d * 2.0 / q.width).clamp(0.0, 100.0);
        self.put_art(layer, art, "Change width", false);
    }
    pub fn width_drop(&mut self, g: &WidthGrip) {
        if g.moved {
            self.finish_art(g.layer, "Change width");
        }
    }
    /// A double click on a width point takes it away.
    pub fn width_double(&mut self, at: P) {
        self.tool.drag = Drag::None;
        let near = self.reach(8.0);
        let Some((id, look, i, ..)) = self
            .rims()
            .into_iter()
            .find(|r| dist(r.3, at) < near || dist(r.4, at) < near)
        else {
            return;
        };
        self.change_objects("Remove width point", |a, ids| {
            if let Some(Place::Stroke(q)) = a.get_mut(id).and_then(|o| o.looks.get_mut(look)).map(|l| &mut l.place)
                && i < q.widths.len()
            {
                q.widths.remove(i);
                if q.widths.len() < 2 && q.widths.iter().all(|x| x[1] == 1.0) {
                    q.widths.clear();
                }
            }
            Ok(ids.to_vec())
        });
    }

    // ---- The brush and the eraser -----------------------------------------------------------------------------

    pub fn ink_options(&self) -> Vec<Param> {
        let t = |k: &str| self.tool.opt(k);
        let list = self.brush_list();
        let now = &self.files.objects.looks.brush;
        let at = now.as_ref().and_then(|n| list.iter().position(|x| x.0 == *n));
        let names = ["Plain line".to_string()]
            .into_iter()
            .chain(list.into_iter().map(|x| x.0));
        vec![
            p::choice("ink-brush", "Brush", names, at.map_or(0, |i| i + 1)),
            p::slider("ink-size", "Size", t("ink-size"), 0.5, 200.0, 12.0, 1),
            p::slider("free-smooth", "Smoothing", t("free-smooth"), 0.2, 12.0, 2.0, 1),
            p::toggle("ink-press", "Pressure changes the width", self.tool.on("ink-press")),
            p::choice(
                "ink-profile",
                "Mouse",
                PROFILES.iter().map(|w| w.0),
                t("ink-profile") as usize,
            ),
            p::toggle("ink-flat", "Flat pen", self.tool.on("ink-flat")),
        ]
    }
    pub fn choose_ink(&mut self, v: f32) {
        let name = (v as usize)
            .checked_sub(1)
            .and_then(|i| self.brush_list().into_iter().nth(i));
        self.files.objects.looks.brush = name.map(|x| x.0);
        self.dirty.panels = true;
    }
    /// A line with the pressure of a pen becomes a path with widths; both stay editable.
    pub fn draw_ink(&mut self, v: &[Sample]) {
        let line: Vec<[f64; 2]> = v.iter().map(|s| [s.x as f64, s.y as f64]).collect();
        let Some(c) = nodes::trace(&line, self.reach(self.tool.opt("free-smooth") as f64), false) else {
            return;
        };
        let press: Vec<f64> = v.iter().map(|s| s.pressure as f64).collect();
        let felt = self.tool.on("ink-press") && press.iter().any(|p| (p - press[0]).abs() > 0.01);
        let widths = if felt {
            pressed(&line, &press)
        } else {
            let i = (self.tool.opt("ink-profile") as usize).min(PROFILES.len() - 1);
            PROFILES[i].1.to_vec()
        };
        let name = self.files.objects.looks.brush.clone();
        let brush = name.and_then(|n| self.brush_list().into_iter().find(|x| x.0 == n));
        let c3 = self.to_doc(self.fg);
        let mut o = Object::new(Kind::Shape(Figure::Path(vec![c])));
        o.looks.push(Look::stroke(
            Paint::Flat([c3[0], c3[1], c3[2], 1.0]),
            Pen {
                width: self.tool.opt("ink-size") as f64,
                cap: yarumi_document::art::Cap::Round,
                join: Join::Round,
                widths,
                nib: self.tool.on("ink-flat").then_some([45.0, 0.8]),
                brush: brush.map(|x| x.1),
                ..Default::default()
            },
        ));
        self.add_object(o);
    }
    pub fn rub_out(&mut self, v: &[P]) {
        let Some(b) = self.board_here() else { return };
        let mut line = BezPath::new();
        for (i, q) in v.iter().enumerate() {
            let q = Point::from(b.to_art(*q));
            if i == 0 {
                line.move_to(q);
                line.line_to((q.x + 1e-3, q.y));
            } else {
                line.line_to(q);
            }
        }
        let width = self.tool.opt("rub-size") as f64 / b.zoom();
        let pen = Pen {
            width,
            cap: yarumi_document::art::Cap::Round,
            join: Join::Round,
            ..Default::default()
        };
        let area = geometry::stroke(&line, &pen, width);
        self.change_objects("Erase", |a, ids| {
            let free = a.objects.iter().filter(|o| o.visible && !o.locked).map(|o| o.id);
            let list = if ids.is_empty() { free.collect() } else { ids.to_vec() };
            let left = pathfinder::erase(a, &list, &area)?;
            Ok(if ids.is_empty() { Vec::new() } else { left })
        });
    }
}

/// The topmost stroke of an object that is shown.
fn pen_of(o: &Object) -> Option<(usize, &Pen)> {
    let mut v = o.looks.iter().enumerate().rev().filter(|(_, l)| l.on);
    v.find_map(|(i, l)| Some((i, l.pen()?)))
}
/// Settings of a brush may have been changed for one line.
fn same_parts(a: &Brush, b: &Brush) -> bool {
    a.parts.len() == b.parts.len() && a.parts.iter().zip(&b.parts).all(|(a, b)| Arc::ptr_eq(a, b) || a == b)
}
/// The line that shows a brush.
fn curve() -> yarumi_document::art::Contour {
    let mut p = BezPath::new();
    p.move_to((0.0, 50.0));
    p.curve_to((90.0, -20.0), (150.0, 100.0), (260.0, 20.0));
    geometry::contours(&p).remove(0)
}

/// The course of the pressure in as few points as show it.
fn pressed(line: &[[f64; 2]], press: &[f64]) -> Vec<[f64; 2]> {
    let mut far = 0.0;
    let mut v: Vec<[f64; 2]> = Vec::new();
    for (i, p) in press.iter().enumerate() {
        if i > 0 {
            far += (line[i][0] - line[i - 1][0]).hypot(line[i][1] - line[i - 1][1]);
        }
        // Without its tremble.
        let near = &press[i.saturating_sub(2)..(i + 3).min(press.len())];
        let mean = near.iter().sum::<f64>() / near.len() as f64;
        v.push([far, if i == 0 || i + 1 == press.len() { *p } else { mean }]);
    }
    v.iter_mut().for_each(|x| x[0] /= far.max(1e-9));
    // Points on the way between two others are not needed.
    fn thin(v: &[[f64; 2]], out: &mut Vec<[f64; 2]>) {
        let (Some(a), Some(b)) = (v.first(), v.last()) else {
            return;
        };
        let off = |p: &[f64; 2]| (a[1] + (b[1] - a[1]) * (p[0] - a[0]) / (b[0] - a[0]).max(1e-9) - p[1]).abs();
        let worst = (1..v.len().saturating_sub(1)).max_by(|i, j| off(&v[*i]).total_cmp(&off(&v[*j])));
        if let Some(i) = worst.filter(|i| off(&v[*i]) > 0.04 && out.len() < 200) {
            thin(&v[..=i], out);
            thin(&v[i..], out);
        } else {
            out.push(*b);
        }
    }
    let mut out = vec![v[0]];
    thin(&v, &mut out);
    out.dedup_by(|b, a| b[0] - a[0] < 1e-6);
    out
}

// ---- Tracing ------------------------------------------------------------------------------------------------------

/// With which settings, what came out, and how many seconds it took.
type Traced = ((Settings, u32), Art, Stats, f64);
/// A picture that is being traced.
struct Trace {
    picture: Arc<Raster>,
    /// From the picture's pixels to the coordinates of `into`, or of the canvas.
    place: Affine,
    /// The drawing and the picture in it that is traced.
    into: Option<(yarumi_document::LayerId, ObjectId)>,
    doc: u64,
    wanted: (Settings, u32),
    done: Option<Arc<Traced>>,
}

const MODES: [(&str, Mode); 5] = [
    ("Colours", Mode::Color),
    ("Shades of grey", Mode::Grey),
    ("Black and white", Mode::BlackWhite),
    ("Silhouette", Mode::Silhouette),
    ("Lines along their middle", Mode::Lines),
];
/// Name, and what differs from the usual settings.
fn presets() -> [(&'static str, Settings); 6] {
    let s = Settings::default();
    [
        ("Illustration", s.clone()),
        (
            "Logo",
            Settings {
                colors: 5,
                least: 30,
                tolerance: 0.5,
                corner: 35.0,
                no_background: true,
                ..s.clone()
            },
        ),
        (
            "Photo, many colours",
            Settings {
                colors: 32,
                noise: 1.5,
                least: 24,
                tolerance: 1.0,
                ..s.clone()
            },
        ),
        (
            "Ink drawing",
            Settings {
                mode: Mode::BlackWhite,
                ..s.clone()
            },
        ),
        (
            "Line drawing as strokes",
            Settings {
                mode: Mode::Lines,
                noise: 1.0,
                ..s.clone()
            },
        ),
        (
            "Silhouette",
            Settings {
                mode: Mode::Silhouette,
                least: 100,
                ..s
            },
        ),
    ]
}
fn trace_params(s: &Settings, side: u32, most: u32, preset: usize, note: &str) -> Vec<Param> {
    let two = matches!(s.mode, Mode::BlackWhite | Mode::Lines);
    let mode = MODES.iter().position(|m| m.1 == s.mode).unwrap_or(0);
    let mut v = vec![
        p::choice("preset", "For", presets().iter().map(|x| x.0), preset),
        p::choice("mode", "Trace", MODES.iter().map(|m| m.0), mode),
    ];
    if two {
        v.push(p::percent("threshold", "Ink is darker than", s.threshold));
    } else if s.mode != Mode::Silhouette {
        v.push(p::slider(
            "colors",
            "Colours at most",
            s.colors as f32,
            2.0,
            64.0,
            8.0,
            0,
        ));
    }
    v.push(p::slider("noise", "Smooth noise", s.noise, 0.0, 6.0, 0.5, 1));
    v.push(p::slider(
        "least",
        "Leave out specks below",
        s.least as f32,
        0.0,
        500.0,
        12.0,
        0,
    ));
    v.push(p::slider("tolerance", "Simplify", s.tolerance as f32, 0.2, 5.0, 0.6, 1));
    if s.mode != Mode::Lines {
        v.push(p::slider(
            "corner",
            "Corner angle",
            s.corner as f32,
            10.0,
            120.0,
            50.0,
            0,
        ));
    }
    if !two && s.mode != Mode::Silhouette {
        v.push(p::toggle("no-back", "Leave out the background", s.no_background));
        v.push(p::toggle("overlap", "Close hairlines between shapes", s.overlap));
    }
    v.push(p::slider(
        "side",
        "Picture reduced to",
        side as f32,
        100.0,
        most as f32,
        most.min(1600) as f32,
        0,
    ));
    v.push(p::note(note));
    v
}
fn trace_settings(v: &Values, was: &Settings) -> Settings {
    let get = |id: &str, d: f32| if v.0.iter().any(|p| p.id == id) { v.num(id) } else { d };
    let on = |id: &str, d: bool| if v.0.iter().any(|p| p.id == id) { v.on(id) } else { d };
    Settings {
        mode: MODES[v.index("mode").min(MODES.len() - 1)].1,
        threshold: get("threshold", was.threshold * 100.0) / 100.0,
        colors: get("colors", was.colors as f32) as usize,
        noise: get("noise", was.noise),
        least: get("least", was.least as f32) as usize,
        tolerance: get("tolerance", was.tolerance as f32) as f64,
        corner: get("corner", was.corner as f32) as f64,
        no_background: on("no-back", was.no_background),
        overlap: on("overlap", was.overlap),
    }
}

/// Make a picture smaller so that its longer side has at most `side` pixels, by averaging. Colours are straight.
fn reduced(r: &Raster, side: u32) -> Raster {
    let k = r.width.max(r.height) as f64 / side.max(1) as f64;
    if k <= 1.0 {
        return r.clone();
    }
    let (w, h) = (
        (r.width as f64 / k).round().max(1.0) as u32,
        (r.height as f64 / k).round().max(1.0) as u32,
    );
    let mut out = Raster::new(w, h);
    let spans = |n: u32, of: u32| -> Vec<(u32, u32)> {
        let k = of as f64 / n as f64;
        (0..n)
            .map(|i| {
                let a = (i as f64 * k) as u32;
                (a, (((i + 1) as f64 * k).ceil() as u32).clamp(a + 1, of))
            })
            .collect()
    };
    let (xs, ys) = (spans(w, r.width), spans(h, r.height));
    for (o, y) in out.data.chunks_mut(w as usize).zip(&ys) {
        for (o, x) in o.iter_mut().zip(&xs) {
            let mut s = [0.0f32; 4];
            for j in y.0..y.1 {
                for p in &r.data[(j * r.width + x.0) as usize..(j * r.width + x.1) as usize] {
                    (0..3).for_each(|i| s[i] += p[i] * p[3]);
                    s[3] += p[3];
                }
            }
            let n = ((x.1 - x.0) * (y.1 - y.0)) as f32;
            *o = if s[3] > 0.0 {
                [s[0] / s[3], s[1] / s[3], s[2] / s[3], s[3] / n]
            } else {
                [0.0; 4]
            };
        }
    }
    out
}

/// Trace at a reduced size; the result has the coordinates of the whole picture.
fn traced(r: &Raster, wanted: &(Settings, u32)) -> (Art, Stats, f64) {
    let start = std::time::Instant::now();
    let small = reduced(r, wanted.1);
    let (mut art, stats) = autotrace::trace(&small, &wanted.0);
    let m = Affine::scale_non_uniform(
        r.width as f64 / small.width as f64,
        r.height as f64 / small.height as f64,
    );
    let ids: Vec<ObjectId> = art.objects.iter().map(|o| o.id).collect();
    for i in ids {
        if let Some(o) = art.get_mut(i) {
            geometry::transform(o, m, true);
        }
    }
    (art, stats, start.elapsed().as_secs_f64())
}

impl App {
    /// The chosen picture of a drawing, otherwise the pixels of the active layer.
    fn begin_trace(&mut self) {
        let Some((doc, d)) = self.d().map(|d| (d.uid, d.doc().clone())) else {
            return;
        };
        let chosen = self.board_here().and_then(|b| {
            let id = *self.chosen().last()?;
            let Kind::Picture(q) = &b.art.get(id)?.kind else {
                return None;
            };
            let mut r = yarumi_vector::scene::decode(&q.data)?;
            // Pictures in a drawing are sRGB.
            Converter::new(&ColorSpace::Srgb, &d.color, Rendering::RelativeColorimetric)
                .ok()?
                .pixels(&mut r.data);
            let k = Affine::scale_non_uniform(q.w / r.width as f64, q.h / r.height as f64);
            Some((r, geometry::placed(&b.art, id) * k, Some((b.layer, id))))
        });
        let (picture, place, into) = match chosen {
            Some(c) => c,
            None => {
                let Some(l) = self.d().and_then(|d| d.layer()) else {
                    return self.say("Choose a layer with a picture first");
                };
                let Some(t) = l
                    .tiles()
                    .filter(|_| !matches!(&l.kind, LayerKind::Derived { source, .. } if source.art.is_some()))
                else {
                    return self.say("Choose a layer with pixels, or a picture in a drawing");
                };
                let r = t.bounds();
                if r.is_empty() {
                    return self.say("This layer is empty");
                }
                let at = (r.x0 + l.offset.0, r.y0 + l.offset.1);
                (t.to_raster(r), Affine::translate((at.0 as f64, at.1 as f64)), None)
            }
        };
        let most = picture.width.max(picture.height).max(101);
        let side = most.min(1600);
        self.files.objects.looks.trace = Some(Trace {
            picture: Arc::new(picture),
            place,
            into,
            doc,
            wanted: (Settings::default(), side),
            done: None,
        });
        let params = trace_params(&Settings::default(), side, most, 0, "Tracing…");
        let d = Dialog::new("Trace a picture", "Add the shapes", params, |a, _| {
            a.end_trace();
            Ok(())
        })
        .changing(move |a, id, v| {
            let was = a.files.objects.looks.trace.as_ref()?.wanted.0.clone();
            let s = if id == "preset" {
                presets()[v.index("preset").min(5)].1.clone()
            } else {
                trace_settings(v, &was)
            };
            let side = v.num("side").round() as u32;
            let new = trace_params(&s, side, most, v.index("preset"), "Tracing…");
            if let Some(t) = &mut a.files.objects.looks.trace {
                t.wanted = (s, side);
            }
            a.preview_trace();
            Some(new)
        })
        .cancelled(|a| a.files.objects.looks.trace = None);
        self.show(d);
        self.preview_trace();
    }

    /// Trace with the settings of the dialog, and show the result beside the picture.
    pub fn preview_trace(&mut self) {
        let Some(t) = &self.files.objects.looks.trace else {
            return;
        };
        if t.done.as_ref().is_some_and(|d| d.0 == t.wanted) {
            return;
        }
        let (r, wanted) = (t.picture.clone(), t.wanted.clone());
        self.quiet(
            "trace",
            move || {
                let (art, stats, time) = traced(&r, &wanted);
                // Both pictures at the size they are shown in.
                let k = (330.0 / r.width as f64).min(250.0 / r.height as f64).min(1.0);
                let (w, h) = (
                    ((r.width as f64 * k) as u32).max(1),
                    ((r.height as f64 * k) as u32).max(1),
                );
                let mut doc = yarumi_document::Document::new(w, h, yarumi_document::Depth::U8);
                let m = Mat3::scale(k, k);
                let layer = Box::new(svg::layer("", art.clone(), m));
                let _ = edit::apply(&mut doc, Command::Add { layer, above: None });
                let clip = yarumi_document::Rect::new(0, 0, w as i32, h as i32);
                let shown = match doc.layers.first().map(|l| &l.kind) {
                    Some(LayerKind::Derived { source, .. }) => {
                        yarumi_vector::scene::render(source, &art, &TileMap::default(), clip, doc.depth, &|_| {})
                            .0
                            .to_raster(clip)
                    }
                    _ => Raster::new(w, h),
                };
                let mut before = reduced(&r, w.max(h));
                if (before.width, before.height) != (w, h) {
                    let old = before;
                    before = Raster::new(w, h);
                    for (i, p) in before.data.iter_mut().enumerate() {
                        let (x, y) = (i as u32 % w, i as u32 / w);
                        *p = old.clamped((x * old.width / w) as i32, (y * old.height / h) as i32);
                    }
                }
                (Arc::new((wanted, art, stats, time)), before, shown)
            },
            |a, (done, before, shown)| {
                let gap = 10;
                let (w, h) = (before.width * 2 + gap, before.height);
                let mut px = Vec::with_capacity((w * h * 4) as usize);
                for y in 0..h {
                    for x in 0..w {
                        let (r, x) = match x {
                            x if x < before.width => (&before, x),
                            x if x < before.width + gap => {
                                px.extend([0, 0, 0, 0]);
                                continue;
                            }
                            x => (&shown, x - before.width - gap),
                        };
                        let c = r.data[(y * before.width + x) as usize];
                        // On white, where what was left out can be told from black.
                        let s = a.doc_to_screen([c[0], c[1], c[2]]);
                        px.extend([0, 1, 2].map(|i| ((s[i] * c[3] + 1.0 - c[3]).clamp(0.0, 1.0) * 255.0 + 0.5) as u8));
                        px.push(255);
                    }
                }
                let Some(t) = &mut a.files.objects.looks.trace else {
                    return;
                };
                let s = done.2;
                let note = format!(
                    "Left the picture, right {} shapes with {} points in {} colours, made in {:.1} s.",
                    s.shapes, s.points, s.colors, done.3
                );
                if done.0 == t.wanted {
                    t.done = Some(done);
                }
                if let Some(d) = a.dialog.as_mut().filter(|d| d.title == "Trace a picture") {
                    d.image = crate::state::image(&px, w, h);
                    d.width = 720.0;
                    if let Some(n) = d.params.last_mut() {
                        n.label = note.into();
                    }
                    a.sync_dialog();
                }
            },
        );
    }
    fn end_trace(&mut self) {
        let Some(t) = self.files.objects.looks.trace.take() else {
            return;
        };
        let done = t.done.clone().filter(|d| d.0 == t.wanted);
        let (r, wanted) = (t.picture.clone(), t.wanted.clone());
        self.job(
            "Tracing",
            move |_| {
                Ok(done.unwrap_or_else(|| {
                    let (art, stats, time) = traced(&r, &wanted);
                    Arc::new((wanted, art, stats, time))
                }))
            },
            move |a, done| {
                if a.d().is_none_or(|d| d.uid != t.doc) {
                    return;
                }
                if done.1.objects.is_empty() {
                    return a.say("Nothing was found with these settings");
                }
                let mut g = Object::new(Kind::Group(done.1.objects.clone()));
                (g.name, g.xform) = ("Tracing".into(), t.place.as_coeffs());
                let here = a.board_here().filter(|b| t.into.is_some_and(|i| i.0 == b.layer));
                match (here, t.into) {
                    (Some(b), Some((layer, _))) => {
                        let mut art = (*b.art).clone();
                        let id = art.add(g, None);
                        a.put_art(layer, art, "Trace", true);
                        a.choose_objects(vec![id]);
                    }
                    _ => {
                        let mut art = Art::default();
                        let id = art.add(g, None);
                        a.add_drawing(art);
                        a.choose_objects(vec![id]);
                    }
                }
                a.say(&format!(
                    "Added {} shapes with {} points above the picture, which is unchanged",
                    done.2.shapes, done.2.points
                ));
            },
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn effects_and_pens_are_set_by_name() {
        let mut o = Object::new(Kind::Shape(Figure::Rect {
            w: 200.0,
            h: 100.0,
            corners: Default::default(),
        }));
        for i in 1..=offered(&o).len() {
            add_effect(&mut o, i as f32);
        }
        add_effect(&mut o, 0.0);
        let n = o.effects.len();
        assert_eq!(n, 10 + EffectKind::STYLES.len() + EffectKind::FILTERS.len());
        o.looks.push(Look::fill(Paint::Flat([0.0, 0.0, 0.0, 1.0])));
        assert!(o.is_sound());
        assert_eq!(
            o.effects[0].what,
            What::Offset {
                by: 10.0,
                join: Join::Round
            }
        );
        set_effect(&mut o, 0, "by", 0.0, Some(-7.5), None);
        set_effect(&mut o, 0, "copy", 0.0, None, None);
        set_effect(&mut o, 2, "up", 0.0, None, None);
        assert_eq!(
            o.effects[2].what,
            What::Offset {
                by: -7.5,
                join: Join::Round
            }
        );
        assert_eq!(o.effects[1].what.label(), "Round corners");
        set_effect(&mut o, 0, "remove", 0.0, None, None);
        assert_eq!(o.effects.len(), n);
        // A picture and a group can have less.
        let g = Object::new(Kind::Group(Vec::new()));
        assert_eq!(offered(&g).len(), n - 4);

        let mut q = Pen::default();
        set_pen(&mut q, "tip-end", 1.0);
        set_pen(&mut q, "tip-end-size", 250.0);
        assert_eq!(
            q.end.as_ref().map(|t| (&t.shape, t.size)),
            Some((&TipShape::Arrow, 2.5))
        );
        set_pen(&mut q, "tip-end", 0.0);
        set_pen(&mut q, "b-gap", 10.0);
        assert_eq!(q, Pen::default());
        set_pen(&mut q, "profile", 1.0);
        assert_eq!(q.widths.len(), 3);
    }
    #[test]
    fn a_pattern_turns_and_grows_in_place() {
        let Paint::Tile(mut t) = first_pattern(&Paint::Flat([1.0, 0.0, 0.0, 1.0]), 100.0) else {
            panic!()
        };
        Arc::make_mut(&mut t).xform = [1.0, 0.0, 0.0, 1.0, 5.0, 6.0];
        set_tile(&mut t, "t-angle", 90.0, None, None);
        set_tile(&mut t, "t-scale", 200.0, None, None);
        let want = [0.0, 2.0, -2.0, 0.0, 5.0, 6.0];
        assert!(
            t.xform.iter().zip(want).all(|(a, b)| (a - b).abs() < 1e-9),
            "{:?}",
            t.xform
        );
        set_tile(&mut t, "t-color", 0.0, None, Some([0.0, 0.0, 1.0]));
        set_tile(&mut t, "t-kind", 1.0, None, None);
        assert_eq!(color_of(&t.parts), Some([0.0, 0.0, 1.0, 1.0]));
        assert_eq!(turn_of(geometry::affine(&t.xform)).1, 2.0);
    }
    #[test]
    fn pressure_is_kept_in_few_points() {
        let line: Vec<[f64; 2]> = (0..101).map(|i| [i as f64, 0.0]).collect();
        let press: Vec<f64> = (0..101).map(|i| 1.0 - (i as f64 - 50.0).abs() / 50.0).collect();
        let w = pressed(&line, &press);
        assert!(w.len() < 8, "{w:?}");
        assert!(
            w.iter().all(|p| (p[1] - (1.0 - (p[0] - 0.5).abs() * 2.0)).abs() < 0.05),
            "{w:?}"
        );
        assert_eq!((w[0], w[w.len() - 1]), ([0.0, 0.0], [1.0, 0.0]));
    }
    #[test]
    fn reducing_keeps_the_mean() {
        let mut r = Raster::new(90, 60);
        r.data
            .iter_mut()
            .enumerate()
            .for_each(|(i, p)| *p = [(i % 90 < 45) as u8 as f32, 0.0, 0.0, 1.0]);
        let s = reduced(&r, 30);
        assert_eq!((s.width, s.height, s.data[0][0], s.data[29][0]), (30, 20, 1.0, 0.0));
        assert_eq!(reduced(&r, 500).data.len(), r.data.len());
    }
}
