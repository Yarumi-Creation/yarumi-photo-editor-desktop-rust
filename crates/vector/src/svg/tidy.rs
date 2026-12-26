//! Making SVG files smaller. Every step can be chosen, and what each did is counted; the application shows the picture
//! before and after, because "smaller" may not become "different" unnoticed.

use super::words::{Bit, El, Tree, print, roomy, tree};
use super::write::num;
use kurbo::Affine;
use std::collections::{HashMap, HashSet};
use std::fmt::Write;
use std::str::FromStr;
use svgtypes::PathSegment;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, serde::Serialize, serde::Deserialize)]
pub enum Step {
    Scripts,
    Comments,
    EditorData,
    Titles,
    Hidden,
    UnusedDefs,
    SameDefs,
    Groups,
    Transforms,
    Paths,
    Numbers,
    Styles,
    TextColor,
    UnusedNames,
    ShortNames,
    Spaces,
}
impl Step {
    pub const ALL: [Step; 16] = {
        use Step::*;
        [
            Scripts,
            Comments,
            EditorData,
            Titles,
            Hidden,
            UnusedDefs,
            SameDefs,
            Groups,
            Transforms,
            Paths,
            Numbers,
            Styles,
            TextColor,
            UnusedNames,
            ShortNames,
            Spaces,
        ]
    };
    pub fn label(self) -> &'static str {
        match self {
            Step::Scripts => "Remove scripts and event handlers",
            Step::Comments => "Remove comments and declarations",
            Step::EditorData => "Remove data of drawing programs",
            Step::Titles => "Remove titles and descriptions",
            Step::Hidden => "Remove hidden objects",
            Step::UnusedDefs => "Remove definitions nobody uses",
            Step::SameDefs => "Join equal definitions",
            Step::Groups => "Dissolve needless groups",
            Step::Transforms => "Shorten transforms",
            Step::Paths => "Shorten paths",
            Step::Numbers => "Round numbers",
            Step::Styles => "Shorten styles and colours",
            Step::TextColor => "Follow the colour of the text around it",
            Step::UnusedNames => "Remove names nobody uses",
            Step::ShortNames => "Shorten names",
            Step::Spaces => "Remove line breaks",
        }
    }
    /// What is lost with it, where something is.
    pub fn costs(self) -> &'static str {
        match self {
            Step::EditorData => "Also the settings this program keeps for live effects, stars and text",
            Step::Titles => "Screen readers read them aloud",
            Step::Hidden => "They cannot be shown again",
            Step::Groups => "Groups with a name stay",
            Step::TextColor => "Only for drawings in one colour; it becomes the text's colour",
            Step::UnusedNames => "Styles and scripts of a web page may look for them",
            Step::ShortNames => "Several files on one web page may then use the same names",
            _ => "",
        }
    }
}

#[derive(Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct Settings {
    /// Digits after the decimal point, for the size the drawing is shown at.
    pub digits: usize,
    pub steps: Vec<Step>,
}
impl Default for Settings {
    fn default() -> Self {
        Self::presets().swap_remove(0).1
    }
}
impl Settings {
    pub fn presets() -> Vec<(&'static str, Settings)> {
        use Step::*;
        let but = |digits, not: &[Step]| Settings {
            digits,
            steps: Step::ALL.into_iter().filter(|s| !not.contains(s)).collect(),
        };
        vec![
            ("Website", but(2, &[Titles, TextColor, UnusedNames])),
            ("App icon", but(2, &[TextColor])),
            ("Slint asset", but(3, &[TextColor])),
            ("Icon library", but(2, &[Titles])),
            ("Favicon", but(2, &[TextColor])),
            ("Logo", but(3, &[Titles, TextColor, UnusedNames, ShortNames])),
            (
                "Fine illustration",
                but(4, &[Titles, Hidden, TextColor, UnusedNames, ShortNames]),
            ),
        ]
    }
}

pub struct Tidied {
    pub text: String,
    /// What was done, and how often.
    pub done: Vec<(Step, usize)>,
    /// What was left alone, and why.
    pub notes: Vec<String>,
}

pub fn tidy(text: &str, s: &Settings) -> Result<Tidied, String> {
    roomy(|| Ok(run(tree(text)?, s)))
}

/// Attributes that are lengths or positions.
const LENGTHS: &[&str] = &[
    "x",
    "y",
    "width",
    "height",
    "cx",
    "cy",
    "r",
    "rx",
    "ry",
    "x1",
    "y1",
    "x2",
    "y2",
    "fx",
    "fy",
    "dx",
    "dy",
    "stroke-width",
    "stroke-dashoffset",
    "stroke-dasharray",
    "stroke-miterlimit",
    "stdDeviation",
    "font-size",
    "points",
    "opacity",
    "fill-opacity",
    "stroke-opacity",
    "stop-opacity",
    "flood-opacity",
    "offset",
];
/// Properties that may be written as attributes and pass on to what is inside, with what they are when nobody says.
const PASSED_ON: &[(&str, &str)] = &[
    ("clip-rule", "nonzero"),
    ("color", ""),
    ("fill", "#000"),
    ("fill-opacity", "1"),
    ("fill-rule", "nonzero"),
    ("font-family", ""),
    ("font-size", ""),
    ("font-style", "normal"),
    ("font-weight", "normal"),
    ("letter-spacing", ""),
    ("paint-order", "normal"),
    ("stroke", "none"),
    ("stroke-dasharray", "none"),
    ("stroke-dashoffset", "0"),
    ("stroke-linecap", "butt"),
    ("stroke-linejoin", "miter"),
    ("stroke-miterlimit", "4"),
    ("stroke-opacity", "1"),
    ("stroke-width", "1"),
    ("text-anchor", "start"),
    ("visibility", "visible"),
];
const ALONE: &[(&str, &str)] = &[
    ("clip-path", "none"),
    ("display", "inline"),
    ("filter", "none"),
    ("flood-color", ""),
    ("flood-opacity", "1"),
    ("mask", "none"),
    ("opacity", "1"),
    ("stop-color", ""),
    ("stop-opacity", "1"),
];
const COLORS: &[&str] = &["fill", "stroke", "stop-color", "flood-color", "lighting-color", "color"];
/// Names shorter than the number of the colour.
const NAMED: &[(&str, &str)] = &[
    ("#f00", "red"),
    ("#d2b48c", "tan"),
    ("#ffd700", "gold"),
    ("#808080", "gray"),
    ("#008000", "green"),
    ("#000080", "navy"),
    ("#ffc0cb", "pink"),
    ("#dda0dd", "plum"),
    ("#008080", "teal"),
    ("#800000", "maroon"),
    ("#ffa500", "orange"),
    ("#800080", "purple"),
    ("#c0c0c0", "silver"),
    ("#808000", "olive"),
    ("#a52a2a", "brown"),
];
const DEFINED: &[&str] = &[
    "linearGradient",
    "radialGradient",
    "pattern",
    "clipPath",
    "mask",
    "filter",
    "marker",
    "symbol",
];

fn run(mut t: Tree, s: &Settings) -> Tidied {
    let on = |x: Step| s.steps.contains(&x);
    let mut done: Vec<(Step, usize)> = Vec::new();
    let mut notes = Vec::new();
    macro_rules! step {
        ($s:expr, $n:expr) => {
            if on($s) {
                let n: usize = $n;
                match done.iter_mut().find(|d| d.0 == $s) {
                    Some(d) => d.1 += n,
                    None => done.push(($s, n)),
                }
            }
        };
    }
    step!(Step::Scripts, scripts(&mut t.root));
    step!(Step::Comments, comments(&mut t));
    step!(Step::EditorData, editor_data(&mut t.root));
    step!(
        Step::Titles,
        drop_els(&mut t.root, &|e| ["title", "desc"].contains(&e.name.as_str()))
    );
    // A style sheet or script can depend on any name, group or attribute, and animations on what is hidden now.
    let mut free = true;
    t.root.each(&mut |e| {
        let own = e.name.rsplit(':').next().unwrap_or("");
        free &= !["style", "script", "animate", "animateTransform", "animateMotion", "set"].contains(&own);
    });
    if !free {
        notes.push("The file has a style sheet, script or animation; its groups, names and hidden objects stay".into());
    }
    if free {
        step!(Step::Hidden, hidden(&mut t.root));
    }
    step!(Step::Styles, styles(&mut t.root, free));
    step!(Step::Transforms, transforms(&mut t.root, s.digits));
    if free {
        step!(Step::Groups, groups(&mut t.root, s.digits));
    }
    step!(Step::Paths, paths(&mut t.root, s.digits));
    step!(Step::Numbers, numbers(&mut t.root, s.digits));
    // Joining definitions can leave some without use, and the other way round.
    for _ in 0..10 {
        let before = done.iter().map(|d| d.1).sum::<usize>();
        if free {
            step!(Step::SameDefs, same_defs(&mut t.root));
        }
        step!(Step::UnusedDefs, unused_defs(&mut t.root));
        if done.iter().map(|d| d.1).sum::<usize>() == before {
            break;
        }
    }
    if on(Step::TextColor) {
        match text_color(&mut t.root) {
            Ok(n) => step!(Step::TextColor, n),
            Err(e) => notes.push(e.into()),
        }
    }
    if free {
        step!(Step::UnusedNames, unused_names(&mut t.root));
        step!(Step::ShortNames, short_names(&mut t.root));
    }
    let text = print(&t, !on(Step::Spaces));
    if on(Step::Spaces) {
        done.push((Step::Spaces, 1));
    }
    done.retain(|d| d.1 > 0);
    Tidied { text, done, notes }
}

/// Take out every element `f` names, with all in it.
fn drop_els(e: &mut El, f: &impl Fn(&El) -> bool) -> usize {
    let was = e.kids.len();
    e.kids.retain(|k| !matches!(k, Bit::El(c) if f(c)));
    let mut n = was - e.kids.len();
    for k in &mut e.kids {
        if let Bit::El(c) = k {
            n += drop_els(c, f);
        }
    }
    n
}
fn drop_attrs(e: &mut El, f: &impl Fn(&str, &str) -> bool) -> usize {
    let mut n = 0;
    e.each_mut(&mut |e| {
        let was = e.attrs.len();
        e.attrs.retain(|(k, v)| !f(k, v));
        n += was - e.attrs.len();
    });
    n
}

fn scripts(root: &mut El) -> usize {
    let runs = |k: &str, v: &str| {
        let v: String = v.chars().filter(|c| !c.is_whitespace() && !c.is_control()).collect();
        k.starts_with("on") || k.ends_with("href") && v.to_lowercase().starts_with("javascript:")
    };
    drop_els(root, &|e| e.name.rsplit(':').next() == Some("script")) + drop_attrs(root, &runs)
}
fn comments(t: &mut Tree) -> usize {
    fn go(e: &mut El) -> usize {
        let was = e.kids.len();
        e.kids.retain(|k| !matches!(k, Bit::Comment(_)));
        let mut n = was - e.kids.len();
        for k in &mut e.kids {
            if let Bit::El(c) = k {
                n += go(c);
            }
        }
        n
    }
    let mut n = go(&mut t.root);
    for v in [&mut t.before, &mut t.after] {
        let was = v.len();
        // Entities the file defines are used further down, and other declarations may name a style sheet.
        v.retain(|k| match k {
            Bit::Comment(_) => false,
            Bit::Other(s) => s.contains("<!ENTITY") || s.contains("xml-stylesheet"),
            _ => true,
        });
        n += was - v.len();
    }
    n
}
fn editor_data(root: &mut El) -> usize {
    let foreign = |name: &str| {
        name.split_once(':')
            .is_some_and(|(p, _)| !["xml", "xlink", "svg", "xmlns"].contains(&p))
    };
    let mut n = drop_els(root, &|e| e.name == "metadata" || foreign(&e.name));
    n += drop_attrs(root, &|k, _| {
        foreign(k) || k.starts_with("data-yarumi") || ["data-name", "data-locked", "enable-background"].contains(&k)
    });
    // Prefixes nobody uses any more.
    let mut used = HashSet::new();
    root.each(&mut |e| {
        let names = e.attrs.iter().map(|a| a.0.as_str()).filter(|k| !k.starts_with("xmlns"));
        for k in names.chain([e.name.as_str()]) {
            if let Some((p, _)) = k.split_once(':') {
                used.insert(p.to_string());
            }
        }
    });
    n + drop_attrs(root, &|k, _| {
        k.strip_prefix("xmlns:").is_some_and(|p| !used.contains(p))
    })
}

/// Everything a reference anywhere in the file can mean.
fn used_names(root: &El) -> HashMap<String, usize> {
    let mut out: HashMap<String, usize> = HashMap::new();
    let mut add = |t: &str| {
        for p in t.split('#').skip(1) {
            let end = p
                .find(|c: char| c.is_whitespace() || ")'\"&,.{>+~:[;".contains(c))
                .unwrap_or(p.len());
            *out.entry(p[..end].to_string()).or_default() += 1;
            // Names may hold dots too.
            let end = p.find([')', '\'', '"', '&', ' ']).unwrap_or(p.len());
            *out.entry(p[..end].to_string()).or_default() += 1;
        }
    };
    root.each(&mut |e| {
        e.attrs.iter().filter(|a| a.0 != "d").for_each(|a| add(&a.1));
        for k in &e.kids {
            if let Bit::Text(s) | Bit::Other(s) = k {
                add(s);
            }
        }
    });
    root.each(&mut |e| {
        for (k, v) in &e.attrs {
            if k.starts_with("aria-") {
                for w in v.split_whitespace() {
                    *out.entry(w.to_string()).or_default() += 1;
                }
            }
        }
    });
    out
}
fn holds(e: &El, used: &HashMap<String, usize>) -> bool {
    let mut any = false;
    e.each(&mut |e| any |= e.get("id").is_some_and(|i| used.contains_key(i)));
    any
}

fn hidden(root: &mut El) -> usize {
    let used = used_names(root);
    let zero = |e: &El, k: &str| e.get(k).and_then(|v| v.parse::<f64>().ok()) == Some(0.0);
    let out = drop_els(root, &|e| {
        let styled = |v: &str| {
            e.get("style")
                .is_some_and(|s| s.split(';').any(|p| p.replace(' ', "") == v))
        };
        // Other elements may still use it, and in a <switch> the choice would change.
        !holds(e, &used)
            && (e.get("display") == Some("none")
                || styled("display:none")
                || e.name == "path" && e.get("d").is_none_or(|d| d.trim().is_empty())
                || e.name == "rect" && (zero(e, "width") || zero(e, "height"))
                || e.name == "circle" && zero(e, "r")
                || e.name == "ellipse" && (zero(e, "rx") || zero(e, "ry")))
    });
    out + empty_defs(root)
}
fn empty_defs(root: &mut El) -> usize {
    drop_els(root, &|e| e.name == "defs" && e.els().next().is_none())
}

fn unused_defs(root: &mut El) -> usize {
    fn go(e: &mut El, defs: bool, used: &HashMap<String, usize>) -> usize {
        let was = e.kids.len();
        e.kids.retain(|k| match k {
            Bit::El(c) if defs || DEFINED.contains(&c.name.as_str()) => {
                ["style", "script"].contains(&c.name.as_str()) || holds(c, used)
            }
            _ => true,
        });
        let mut n = was - e.kids.len();
        for k in &mut e.kids {
            if let Bit::El(c) = k {
                let defs = c.name == "defs";
                // What is defined may hold definitions itself.
                n += go(c, defs, used);
            }
        }
        n
    }
    let mut n = 0;
    loop {
        let used = used_names(root);
        let k = go(root, false, &used) + empty_defs(root);
        n += k;
        if k == 0 {
            return n;
        }
    }
}

/// Change what `url(#a)`, `#a` and lists of names mean.
fn rename(root: &mut El, to: &HashMap<String, String>) {
    root.each_mut(&mut |e| {
        for (k, v) in &mut e.attrs {
            if k == "id" {
                if let Some(n) = to.get(v.as_str()) {
                    v.clone_from(n);
                }
            } else if k.starts_with("aria-") {
                let w: Vec<&str> = v
                    .split_whitespace()
                    .map(|w| to.get(w).map_or(w, |n| n.as_str()))
                    .collect();
                if w.join(" ") != *v && v.split_whitespace().any(|w| to.contains_key(w)) {
                    *v = w.join(" ");
                }
            } else if k.ends_with("href") {
                if let Some(n) = v.trim().strip_prefix('#').and_then(|i| to.get(i)) {
                    *v = format!("#{n}");
                }
            } else if v.contains("url(") {
                let mut out = String::new();
                let mut rest = v.as_str();
                while let Some(i) = rest.find("url(") {
                    let (a, b) = rest.split_at(i + 4);
                    out += a;
                    let end = b.find(')').unwrap_or(b.len());
                    let id = b[..end].trim().trim_matches(['"', '\'']).trim_start_matches("&quot;");
                    match id.trim_end_matches("&quot;").strip_prefix('#').and_then(|i| to.get(i)) {
                        Some(n) => {
                            let _ = write!(out, "#{n}");
                        }
                        None => out += &b[..end],
                    }
                    rest = &b[end..];
                }
                *v = out + rest;
            }
        }
    });
}

fn same_defs(root: &mut El) -> usize {
    let mut seen: HashMap<String, String> = HashMap::new();
    let mut to: HashMap<String, String> = HashMap::new();
    root.each(&mut |e| {
        if !DEFINED.contains(&e.name.as_str()) {
            return;
        }
        let Some(id) = e.get("id").map(String::from) else {
            return;
        };
        // Definitions with names inside may be used in part.
        let mut inner = false;
        e.els().for_each(|c| c.each(&mut |c| inner |= c.get("id").is_some()));
        if inner {
            return;
        }
        let mut bare = e.clone();
        bare.take("id");
        bare.attrs.sort();
        let key = print(
            &Tree {
                before: vec![],
                root: bare,
                after: vec![],
            },
            false,
        );
        match seen.get(&key) {
            Some(first) => drop(to.insert(id, first.clone())),
            None => drop(seen.insert(key, id)),
        }
    });
    if to.is_empty() {
        return 0;
    }
    let n = drop_els(root, &|e| e.get("id").is_some_and(|i| to.contains_key(i)));
    rename(root, &to);
    n
}

fn groups(e: &mut El, digits: usize) -> usize {
    let mut n = 0;
    for k in &mut e.kids {
        if let Bit::El(c) = k {
            n += groups(c, digits);
        }
    }
    if e.name == "switch" {
        return n;
    }
    // In a clip only shapes may stand, but there a group is a mistake already.
    let mut out = Vec::with_capacity(e.kids.len());
    for k in std::mem::take(&mut e.kids) {
        let Bit::El(mut g) = k else {
            out.push(k);
            continue;
        };
        if g.name != "g" {
            out.push(Bit::El(g));
            continue;
        }
        let kids = g.els().count();
        let quiet = g.kids.iter().all(|k| match k {
            Bit::Text(t) => t.trim().is_empty(),
            Bit::El(c) => !["title", "desc"].contains(&c.name.as_str()),
            _ => false,
        });
        if !quiet {
            out.push(Bit::El(g));
            continue;
        }
        if kids == 0 && g.get("id").is_none() && g.get("filter").is_none() {
            n += 1;
            continue;
        }
        if g.attrs.is_empty() {
            n += 1;
            out.append(&mut g.kids);
            continue;
        }
        // What the only object in a group gets from it, it can say itself.
        let easy = g
            .attrs
            .iter()
            .all(|(k, _)| k == "transform" || PASSED_ON.iter().any(|p| p.0 == k));
        let mut only = g.kids.iter_mut().filter_map(|k| match k {
            Bit::El(c) => Some(c),
            _ => None,
        });
        if let (true, Some(c), None) = (easy, only.next(), only.next()) {
            let alone = c.get("style").is_none()
                && ["g", "path", "rect", "circle", "ellipse", "line", "polygon", "polyline"].contains(&c.name.as_str());
            if alone {
                for (k, v) in &g.attrs {
                    if k == "transform" {
                        let own = c.take("transform").unwrap_or_default();
                        let both = format!("{v} {own}");
                        let t = both.trim();
                        c.set("transform", short_transform(t, digits).unwrap_or(t.into()));
                    } else if c.get(k).is_none() {
                        c.set(k, v.clone());
                    }
                }
                if c.get("transform") == Some("") {
                    c.take("transform");
                }
                let c = std::mem::take(c);
                n += 1;
                out.push(Bit::El(c));
                continue;
            }
        }
        out.push(Bit::El(g));
    }
    e.kids = out;
    n
}

/// A number without what can be left out.
fn tight(v: f64, digits: usize) -> String {
    let s = num(v, digits);
    match s.strip_prefix("0.") {
        Some(r) => format!(".{r}"),
        None => s.strip_prefix("-0.").map(|r| format!("-.{r}")).unwrap_or(s),
    }
}
fn list(v: &[f64], digits: usize) -> String {
    let mut out = String::new();
    for v in v {
        join(&mut out, &tight(*v, digits));
    }
    out
}
/// Add a number with only as much space as readers need.
fn join(out: &mut String, n: &str) {
    let dot = out
        .rsplit(|c: char| !c.is_ascii_digit() && c != '.')
        .next()
        .is_some_and(|l| l.contains('.'));
    let glued = out.is_empty()
        || out.ends_with(|c: char| c.is_ascii_alphabetic())
        || n.starts_with('-')
        || n.starts_with('.') && dot;
    if !glued {
        out.push(' ');
    }
    *out += n;
}

fn short_transform(v: &str, digits: usize) -> Option<String> {
    let t = svgtypes::Transform::from_str(v).ok()?;
    let m = [t.a, t.b, t.c, t.d, t.e, t.f];
    // Factors work on every coordinate, so they need more digits.
    let f = digits + 3;
    let near = |a: f64, b: f64| (a - b).abs() < 0.5 * 10f64.powi(-(f as i32));
    let still = |v: f64| v.abs() < 0.5 * 10f64.powi(-(digits as i32));
    let mut out = vec![format!(
        "matrix({})",
        [list(&m[..4], f), list(&m[4..], digits)].join(" ").replace(" -", "-")
    )];
    let straight = near(m[1], 0.0) && near(m[2], 0.0);
    if straight && near(m[0], 1.0) && near(m[3], 1.0) {
        out.push(match (still(m[4]), still(m[5])) {
            (true, true) => String::new(),
            (_, true) => format!("translate({})", tight(m[4], digits)),
            _ => format!("translate({})", list(&m[4..], digits)),
        });
    } else if straight {
        let k = if near(m[0], m[3]) {
            tight(m[0], f)
        } else {
            list(&[m[0], m[3]], f)
        };
        out.push(match still(m[4]) && still(m[5]) {
            true => format!("scale({k})"),
            false => format!("translate({})scale({k})", list(&m[4..], digits)),
        });
    } else if near(m[0], m[3]) && near(m[1], -m[2]) && near(m[0].hypot(m[1]), 1.0) {
        let a = tight(m[1].atan2(m[0]).to_degrees(), digits + 2);
        out.push(match still(m[4]) && still(m[5]) {
            true => format!("rotate({a})"),
            false => format!("translate({})rotate({a})", list(&m[4..], digits)),
        });
    }
    out.into_iter().min_by_key(String::len)
}
fn transforms(root: &mut El, digits: usize) -> usize {
    let mut n = 0;
    root.each_mut(&mut |e| {
        for k in ["transform", "gradientTransform", "patternTransform"] {
            let more = if k == "transform" { 0 } else { 2 };
            let Some(new) = e.get(k).and_then(|v| short_transform(v, digits + more)) else {
                continue;
            };
            if new.is_empty() {
                e.take(k);
                n += 1;
            } else if e.get(k).is_some_and(|v| new.len() < v.len()) {
                e.set(k, new);
                n += 1;
            }
        }
    });
    n
}

/// More digits where a small drawing is shown large, so that rounding means the same everywhere.
fn with_scale(root: &mut El, digits: usize, f: &mut impl FnMut(&mut El, usize)) {
    fn go(e: &mut El, digits: usize, k: f64, f: &mut impl FnMut(&mut El, usize)) {
        let own = e
            .get("transform")
            .and_then(|v| svgtypes::Transform::from_str(v).ok())
            .map_or(1.0, |t| {
                let m = Affine::new([t.a, t.b, t.c, t.d, t.e, t.f]).as_coeffs();
                m[0].hypot(m[1]).max(m[2].hypot(m[3]))
            });
        let k = k * own;
        // Fractions of an object's box and what filters count in are small numbers too.
        let fine = if DEFINED[..6].contains(&e.name.as_str()) || e.name.starts_with("fe") {
            2
        } else {
            0
        };
        f(e, digits + fine + k.log10().ceil().clamp(0.0, 9.0) as usize);
        for c in &mut e.kids {
            if let Bit::El(c) = c {
                go(c, digits + fine, k, f);
            }
        }
    }
    let view: Vec<f64> = root
        .get("viewBox")
        .unwrap_or("")
        .split([' ', ','])
        .filter_map(|v| v.parse().ok())
        .collect();
    let mut k = 1.0;
    if let [_, _, w, h] = view[..] {
        let long = w.max(h).max(1e-9);
        let size = |k: &str| root.get(k)?.trim_end_matches("px").parse::<f64>().ok();
        let shown = size("width").into_iter().chain(size("height")).fold(24.0, f64::max);
        k = (shown / long).max(1.0);
    }
    go(root, digits, k, f);
}

fn paths(root: &mut El, digits: usize) -> usize {
    let mut n = 0;
    with_scale(root, digits, &mut |e, digits| {
        if e.name != "path" {
            return;
        }
        if let Some(d) = e.get("d").and_then(|d| short_path(d, digits))
            && e.get("d").is_some_and(|o| d.len() < o.len())
        {
            e.set("d", d);
            n += 1;
        }
    });
    n
}

/// The same path in fewer letters: relative where that is shorter, without repeated commands, and with the short forms
/// for upright and level lines and for curves that go on smoothly. `None` where the path has a mistake.
pub fn short_path(d: &str, digits: usize) -> Option<String> {
    let mut out = String::new();
    let mut last = ' ';
    // Where the path really is, where the written one is, and where each began its part.
    let (mut real, mut at) = ((0.0f64, 0.0f64), (0.0f64, 0.0f64));
    let (mut real0, mut at0) = (real, at);
    // The control point a smooth curve would mirror, for cubic and quadratic ones.
    let (mut cubic, mut quad) = (None::<(f64, f64)>, None::<(f64, f64)>);
    let half = 0.5 * 10f64.powi(-(digits as i32));
    let round = |v: f64| num(v, digits).parse::<f64>().unwrap_or(v);
    for s in svgtypes::PathParser::from(d) {
        let s = s.ok()?;
        let p = |abs: bool, x: f64, y: f64| {
            if abs { (x, y) } else { (real.0 + x, real.1 + y) }
        };
        // The letter, its absolute points, and numbers before them that are no positions.
        let mut flags = String::new();
        let (mut c, mut v): (char, Vec<(f64, f64)>) = match s {
            PathSegment::MoveTo { abs, x, y } => ('M', vec![p(abs, x, y)]),
            PathSegment::LineTo { abs, x, y } => ('L', vec![p(abs, x, y)]),
            PathSegment::HorizontalLineTo { abs, x } => ('L', vec![(if abs { x } else { real.0 + x }, real.1)]),
            PathSegment::VerticalLineTo { abs, y } => ('L', vec![(real.0, if abs { y } else { real.1 + y })]),
            PathSegment::CurveTo {
                abs,
                x1,
                y1,
                x2,
                y2,
                x,
                y,
            } => ('C', vec![p(abs, x1, y1), p(abs, x2, y2), p(abs, x, y)]),
            PathSegment::SmoothCurveTo { abs, x2, y2, x, y } => {
                let c = cubic.map_or(real, |c| (2.0 * real.0 - c.0, 2.0 * real.1 - c.1));
                ('C', vec![c, p(abs, x2, y2), p(abs, x, y)])
            }
            PathSegment::Quadratic { abs, x1, y1, x, y } => ('Q', vec![p(abs, x1, y1), p(abs, x, y)]),
            PathSegment::SmoothQuadratic { abs, x, y } => {
                let c = quad.map_or(real, |c| (2.0 * real.0 - c.0, 2.0 * real.1 - c.1));
                ('Q', vec![c, p(abs, x, y)])
            }
            PathSegment::EllipticalArc {
                abs,
                rx,
                ry,
                x_axis_rotation: a,
                large_arc: l,
                sweep: s,
                x,
                y,
            } => {
                // A radius rounded to nothing would make a line of it.
                if rx.abs() < half || ry.abs() < half {
                    ('L', vec![p(abs, x, y)])
                } else {
                    flags = format!("{} {} {}", list(&[rx, ry, a], digits), l as u8, s as u8);
                    ('A', vec![p(abs, x, y)])
                }
            }
            PathSegment::ClosePath { .. } => {
                if last != 'z' {
                    out.push('z');
                }
                last = 'z';
                (real, at, cubic, quad) = (real0, at0, None, None);
                continue;
            }
        };
        let end = v[v.len() - 1];
        let same = |a: (f64, f64), b: (f64, f64)| (a.0 - b.0).abs() <= half && (a.1 - b.1).abs() <= half;
        let mirror = |c: Option<(f64, f64)>, at: (f64, f64)| c.map_or(at, |c| (2.0 * at.0 - c.0, 2.0 * at.1 - c.1));
        // What the reader of the written path will take as the last control point.
        let (keep_cubic, keep_quad) = match c {
            'C' => (Some(v[1]), None),
            'Q' => (None, Some(v[0])),
            _ => (None, None),
        };
        if c == 'C' && same(v[0], mirror(cubic, at)) {
            (c, v) = ('S', v[1..].to_vec());
        } else if c == 'Q' && same(v[0], mirror(quad, at)) && quad.is_some() {
            (c, v) = ('T', v[1..].to_vec());
        }
        let mut best: Option<(String, char, (f64, f64))> = None;
        for relative in [false, true] {
            let from = if relative { at } else { (0.0, 0.0) };
            let n: Vec<f64> = v
                .iter()
                .flat_map(|p| [round(p.0 - from.0), round(p.1 - from.1)])
                .collect();
            let to = (from.0 + n[n.len() - 2], from.1 + n[n.len() - 1]);
            let mut forms = vec![(c, n.clone())];
            if c == 'L' && (to.0 - at.0).abs() < half * 0.01 {
                forms.push(('V', vec![n[1]]));
            } else if c == 'L' && (to.1 - at.1).abs() < half * 0.01 {
                forms.push(('H', vec![n[0]]));
            }
            for (c, n) in forms {
                let l = if relative { c.to_ascii_lowercase() } else { c };
                let goes_on = l == last && l != 'M' && l != 'm' || (last, l) == ('M', 'L') || (last, l) == ('m', 'l');
                let mut s = String::new();
                if !goes_on {
                    s.push(l);
                }
                // `join` looks at what is written so far, so try it on the end of that.
                let tail = out.len() - out.rfind(|c: char| !c.is_ascii_digit() && c != '.').unwrap_or(0);
                let mut t = if goes_on {
                    out[out.len() - tail..].to_string()
                } else {
                    s.clone()
                };
                let was = t.len();
                if !flags.is_empty() {
                    join(&mut t, &flags);
                    t.push(' ');
                    t += &list(&n, digits);
                } else {
                    n.iter().for_each(|v| join(&mut t, &tight(*v, digits)));
                }
                let s = s + &t[was..];
                if best.as_ref().is_none_or(|b| s.len() < b.0.len()) {
                    best = Some((s, l, to));
                }
            }
        }
        let (s, l, to) = best?;
        out += &s;
        // A later line may follow a move without its letter, so the move is what counts there.
        last = l;
        (real, at) = (end, (round(to.0), round(to.1)));
        (cubic, quad) = (keep_cubic, keep_quad);
        if c == 'M' {
            (real0, at0) = (real, at);
        }
    }
    Some(out)
}

fn numbers(root: &mut El, digits: usize) -> usize {
    let mut n = 0;
    with_scale(root, digits, &mut |e, digits| {
        for (k, v) in &mut e.attrs {
            if !LENGTHS.contains(&k.as_str()) {
                continue;
            }
            let digits = if k.ends_with("opacity") || k == "offset" {
                digits.max(3)
            } else {
                digits
            };
            let one = |s: &str| -> Option<String> {
                let end = s.rfind(|c: char| c.is_ascii_digit() || c == '.').map(|i| i + 1)?;
                let unit = match &s[end..] {
                    "px" => "",
                    u if u.is_empty() || u == "%" || u.chars().all(|c| c.is_ascii_alphabetic()) => u,
                    _ => return None,
                };
                let x = s[..end].parse::<f64>().ok()?;
                let t = tight(x, digits);
                // Something thin must not vanish.
                Some(if t == "0" && x != 0.0 { s.into() } else { t + unit })
            };
            let parts: Option<Vec<String>> = v
                .split(|c: char| c.is_whitespace() || c == ',')
                .filter(|s| !s.is_empty())
                .map(one)
                .collect();
            let Some(p) = parts else { continue };
            let new = p.join(" ");
            if new.len() < v.len() && !new.is_empty() {
                *v = new;
                n += 1;
            }
        }
    });
    n
}

fn short_color(v: &str) -> Option<String> {
    let c = svgtypes::Color::from_str(v.trim()).ok().filter(|c| c.alpha == 255)?;
    let long = format!("#{:02x}{:02x}{:02x}", c.red, c.green, c.blue);
    let b = long.as_bytes();
    let hex = if b[1] == b[2] && b[3] == b[4] && b[5] == b[6] {
        format!("#{}{}{}", b[1] as char, b[3] as char, b[5] as char)
    } else {
        long
    };
    Some(NAMED.iter().find(|n| n.0 == hex).map_or(hex, |n| n.1.into()))
}
fn styles(root: &mut El, free: bool) -> usize {
    let mut n = 0;
    // Attributes are weaker than style sheets, so moving there is safe only without any.
    if free {
        root.each_mut(&mut |e| {
            let Some(s) = e.get("style").map(String::from) else {
                return;
            };
            if s.contains("url(&quot;") || s.contains("!important") || s.contains("/*") {
                return;
            }
            let mut rest = Vec::new();
            for p in s.split(';').map(str::trim).filter(|p| !p.is_empty()) {
                match p.split_once(':').map(|(k, v)| (k.trim(), v.trim())) {
                    Some((k, v)) if PASSED_ON.iter().chain(ALONE).any(|p| p.0 == k) => e.set(k, v.into()),
                    _ => rest.push(p),
                }
            }
            let rest = rest.join(";");
            if rest != s {
                n += 1;
            }
            match rest.is_empty() {
                true => drop(e.take("style")),
                false => e.set("style", rest),
            }
        });
    }
    root.each_mut(&mut |e| {
        for (k, v) in e.attrs.iter_mut().filter(|a| COLORS.contains(&a.0.as_str())) {
            if let Some(s) = short_color(v).filter(|s| s.len() < v.len() && k != "id") {
                *v = s;
                n += 1;
            }
        }
    });
    // What is the default anyway, where nothing around says otherwise. Copies may stand anywhere, so not in definitions.
    fn go(e: &mut El, said: &[String]) -> usize {
        if e.name == "defs" || DEFINED.contains(&e.name.as_str()) || e.get("id").is_some_and(|_| e.name != "svg") {
            return 0;
        }
        let was = e.attrs.len();
        let drawn = [
            "g", "path", "rect", "circle", "ellipse", "line", "polygon", "polyline", "text", "tspan", "image",
        ];
        if drawn.contains(&e.name.as_str()) && e.get("style").is_none() {
            let plain = |k: &str, v: &str| {
                let is = |p: &(&str, &str)| p.0 == k && !p.1.is_empty() && p.1 == v;
                PASSED_ON.iter().any(is) && !said.iter().any(|s| s == k) || ALONE.iter().any(is)
            };
            e.attrs.retain(|(k, v)| !plain(k, v));
        }
        let mut n = was - e.attrs.len();
        let mut said = said.to_vec();
        said.extend(
            e.attrs
                .iter()
                .map(|a| a.0.clone())
                .filter(|k| PASSED_ON.iter().any(|p| p.0 == k)),
        );
        for c in &mut e.kids {
            if let Bit::El(c) = c {
                n += go(c, &said);
            }
        }
        n
    }
    if free {
        n += go(root, &[]);
    }
    n
}

fn text_color(root: &mut El) -> Result<usize, &'static str> {
    let mut found: HashSet<String> = HashSet::new();
    let (mut other, mut silent) = (false, false);
    root.each(&mut |e| {
        for (k, v) in &e.attrs {
            if COLORS.contains(&k.as_str()) && v != "none" && v != "currentColor" {
                other |= v.contains("url(") || k == "stop-color";
                found.extend(short_color(v));
            }
        }
        other |= e.name == "image" || e.get("style").is_some_and(|s| s.contains('#') || s.contains("rgb"));
        silent |= e.name == "style";
    });
    // Black is also what is painted when nothing is said.
    let mut black = false;
    fn unsaid(e: &El, said: bool, black: &mut bool) {
        let said = said || e.get("fill").is_some();
        let shape = ["path", "rect", "circle", "ellipse", "polygon", "polyline", "text"].contains(&e.name.as_str());
        *black |= shape && !said;
        if !DEFINED.contains(&e.name.as_str()) {
            e.els().for_each(|c| unsaid(c, said, black));
        }
    }
    unsaid(root, false, &mut black);
    if black {
        found.insert("#000".into());
    }
    if other || silent || found.len() != 1 {
        return Err("The drawing has several colours, gradients or pictures, so it cannot follow the text's colour");
    }
    let mut n = 0;
    root.each_mut(&mut |e| {
        for (k, v) in &mut e.attrs {
            if ["fill", "stroke"].contains(&k.as_str()) && v != "none" && v != "currentColor" {
                *v = "currentColor".into();
                n += 1;
            }
        }
    });
    if black && root.get("fill").is_none() {
        root.set("fill", "currentColor".into());
        n += 1;
    }
    Ok(n)
}

fn unused_names(root: &mut El) -> usize {
    let used = used_names(root);
    drop_attrs(root, &|k, v| k == "id" && !used.contains_key(v))
}
fn short_names(root: &mut El) -> usize {
    let used = used_names(root);
    let mut ids: Vec<(usize, String)> = Vec::new();
    let mut fixed: HashSet<String> = HashSet::new();
    root.each(&mut |e| {
        if let Some(i) = e.get("id") {
            match used.get(i) {
                Some(n) => ids.push((*n, i.into())),
                // Names nobody uses here mean something to somebody else.
                None => drop(fixed.insert(i.into())),
            }
        }
    });
    ids.sort_by_key(|a| std::cmp::Reverse(a.0));
    let mut free = (0..).map(|mut i: usize| {
        let mut s = String::new();
        loop {
            s.insert(0, (b'a' + (i % 26) as u8) as char);
            if i < 26 {
                return s;
            }
            i = i / 26 - 1;
        }
    });
    let mut to = HashMap::new();
    for (_, id) in ids {
        let Some(new) = free.by_ref().find(|n| !fixed.contains(n)) else {
            break;
        };
        if new.len() < id.len() {
            to.insert(id, new);
        } else {
            // This one stays, so nobody else may get its name.
            fixed.insert(id);
        }
    }
    // A short name that stays may already have been given away.
    to.retain(|_, n| !fixed.contains(n));
    rename(root, &to);
    to.len()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::svg::rasterize;

    fn all() -> Settings {
        Settings {
            digits: 2,
            steps: Step::ALL.into_iter().filter(|s| *s != Step::TextColor).collect(),
        }
    }
    fn far(a: &str, b: &str) -> f32 {
        let (a, _) = rasterize(a.as_bytes(), None).unwrap();
        let (b, _) = rasterize(b.as_bytes(), None).unwrap();
        assert_eq!((a.width, a.height), (b.width, b.height));
        a.data
            .iter()
            .zip(&b.data)
            .flat_map(|(p, q)| (0..4).map(move |i| (p[i] * p[3] - q[i] * q[3]).abs().max((p[3] - q[3]).abs())))
            .fold(0.0, f32::max)
    }
    fn page(inner: &str) -> String {
        format!(
            "<svg xmlns=\"http://www.w3.org/2000/svg\" xmlns:xlink=\"http://www.w3.org/1999/xlink\" \
             xmlns:inkscape=\"http://www.inkscape.org/\" width=\"100\" height=\"100\" viewBox=\"0 0 100 100\">{inner}</svg>"
        )
    }

    #[test]
    fn the_sample_files_look_the_same_and_are_smaller() {
        for name in ["shapes", "paint", "text"] {
            let f = format!("{}/tests/svg/{name}.svg", env!("CARGO_MANIFEST_DIR"));
            let t = std::fs::read_to_string(f).unwrap();
            for (preset, s) in Settings::presets().into_iter().filter(|p| p.0 != "Icon library") {
                let r = tidy(&t, &s).unwrap();
                assert!(r.text.len() < t.len(), "{name} for {preset}");
                let d = far(&t, &r.text);
                assert!(d < 0.12, "{name} for {preset}: {d}\n{}", r.text);
                let again = tidy(&r.text, &s).unwrap();
                assert!(again.text.len() <= r.text.len());
            }
        }
    }

    #[test]
    fn paths_get_short_and_stay_in_place() {
        let p = |d| short_path(d, 2).unwrap();
        assert_eq!(p("M 10.000 10.000 L 20.0 10.0 L 20 30 Z"), "M10 10H20V30z");
        assert_eq!(
            p("M0 0 C 10 0 20 10 20 20 C 20 30 30 40 40 40"),
            "M0 0C10 0 20 10 20 20S30 40 40 40"
        );
        assert_eq!(p("M0.5 -0.5 L 1.25 0.75"), "M.5-.5 1.25.75");
        assert_eq!(p("m5 5 5 5 z m 1 1 h 2"), "M5 5l5 5zM6 6H8");
        assert!(short_path("M 0 0 L 5 oops", 2).is_none());
        // Many small steps must not add up to a distance.
        let long: String = "m0 0".to_string() + &" l 0.3333 0.1111".repeat(3000);
        let end = |d: &str| {
            let p = kurbo::BezPath::from_svg(d).unwrap();
            p.segments().last().unwrap().reverse()
        };
        use kurbo::ParamCurve;
        let (a, b) = (end(&long).start(), end(&p(&long)).start());
        assert!((a - b).hypot() < 0.02, "{a:?} {b:?}");
        // Arcs with flags, over all kinds of commands.
        let d =
            "M10 80 A 45 45 0 0 0 125.5 125.123 a 1.234 5.678 30 1 1 -3.5 .25 Q 1 2 3 4 T 5 6 t 1 1 S 1 1 2 2 H 9 V 8";
        let k = kurbo::Shape::bounding_box(&kurbo::BezPath::from_svg(d).unwrap());
        let l = kurbo::Shape::bounding_box(&kurbo::BezPath::from_svg(&short_path(d, 4).unwrap()).unwrap());
        assert!((k.x0 - l.x0).abs() + (k.y0 - l.y0).abs() + (k.x1 - l.x1).abs() + (k.y1 - l.y1).abs() < 0.01);
    }

    #[test]
    fn every_step_does_its_work() {
        let t = page(
            "<!-- note --><metadata>m</metadata><script>alert(1)</script>\
             <defs><linearGradient id=\"one\"><stop offset=\"0\" stop-color=\"#ff0000\"/><stop offset=\"1\" stop-color=\"#0000ff\"/></linearGradient>\
             <linearGradient id=\"two\"><stop offset=\"0\" stop-color=\"#ff0000\"/><stop offset=\"1\" stop-color=\"#0000ff\"/></linearGradient>\
             <linearGradient id=\"three\"/></defs>\
             <g><g transform=\"translate(10 0)\"><rect onclick=\"x()\" inkscape:label=\"r\" transform=\"scale(1)\" x=\"1.23456\" y=\"0.5\" width=\"30\" height=\"30\" style=\"fill:url(#one);stroke:#112233\"/></g></g>\
             <rect x=\"50\" width=\"20\" height=\"20\" fill=\"url(#two)\" opacity=\"1\"/><rect display=\"none\" width=\"9\" height=\"9\"/>",
        );
        let r = tidy(&t, &all()).unwrap();
        assert!(far(&t, &r.text) < 0.02);
        for no in [
            "note", "metadata", "script", "onclick", "inkscape", "three", "two", "<g", "style", "none", "\n",
        ] {
            assert!(!r.text.contains(no), "{no} in {}", r.text);
        }
        assert!(r.text.contains("stroke=\"#123\"") && r.text.contains("url(#a)") && r.text.contains("x=\"1.23\""));
        let steps: Vec<Step> = r.done.iter().map(|d| d.0).collect();
        for s in [
            Step::SameDefs,
            Step::UnusedDefs,
            Step::Groups,
            Step::Hidden,
            Step::EditorData,
        ] {
            assert!(steps.contains(&s), "{s:?}");
        }
        // Nothing chosen, nothing changed but white space.
        let r = tidy(
            &t,
            &Settings {
                digits: 2,
                steps: vec![],
            },
        )
        .unwrap();
        assert!(r.done.is_empty() && r.text.contains("alert(1)") && r.text.contains("1.23456"));
    }

    #[test]
    fn a_style_sheet_keeps_what_it_may_need() {
        let t =
            page("<style>#a > .b { fill: red }</style><g id=\"a\"><g><path class=\"b\" d=\"M0 0H50V50Z\"/></g></g>");
        let r = tidy(&t, &all()).unwrap();
        assert!(
            r.text.contains("id=\"a\"") && r.text.matches("<g").count() == 2,
            "{}",
            r.text
        );
        assert_eq!(r.notes.len(), 1);
        assert!(far(&t, &r.text) < 0.02);
    }

    #[test]
    fn small_pages_keep_enough_digits() {
        let t = "<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"200\" height=\"200\" viewBox=\"0 0 1 1\">\
             <path d=\"M0.12345 0.12345L0.87654 0.23456L0.54321 0.87654Z\"/></svg>";
        let r = tidy(t, &all()).unwrap();
        assert!(far(t, &r.text) < 0.1, "{}", r.text);
    }

    #[test]
    fn one_colour_can_follow_the_text() {
        let s = Settings {
            digits: 2,
            steps: vec![Step::TextColor],
        };
        let r = tidy(
            &page("<path d=\"M0 0H9\"/><g stroke=\"#000000\" fill=\"none\"><path d=\"M0 0H9\"/></g>"),
            &s,
        )
        .unwrap();
        assert_eq!(r.text.matches("currentColor").count(), 2, "{}", r.text);
        let r = tidy(&page("<path d=\"M0 0H9\"/><path fill=\"red\" d=\"M0 0H9\"/>"), &s).unwrap();
        assert!(!r.text.contains("currentColor") && r.notes.len() == 1);
    }
}
