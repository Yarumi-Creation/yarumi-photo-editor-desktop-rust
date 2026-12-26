//! Drawings in the forms other programs take them in: style sheets, web pages, components.

use super::words::{Bit, El, Tree, roomy, tree};
use super::write::path_data;
use crate::geometry;
use crate::pathfinder::{Depth, expand};
use kurbo::{Affine, BezPath, Rect, Shape as _};
use std::fmt::Write;
use yarumi_document::BlendMode;
use yarumi_document::art::{Art, Kind, Object, ObjectId, Paint, Place, to_base64};
use yarumi_document::transform::Mat3;

/// For `url(…)` in style sheets. Letters stay readable, only what would end the address early is escaped.
pub fn css(svg: &str) -> String {
    let mut out = String::from("url(\"data:image/svg+xml,");
    for c in svg.trim().chars() {
        match c {
            '"' => out.push('\''),
            // The quotes inside values are entities already, so these are the ones around them or in text.
            '\'' => out += "%27",
            '%' | '#' | '<' | '>' | '{' | '}' | '\\' | '^' | '`' | '|' | '&' => {
                let _ = write!(out, "%{:02X}", c as u32);
            }
            '\n' | '\r' | '\t' => out += "%20",
            c => out.push(c),
        }
    }
    out + "\")"
}
pub fn base64(svg: &str) -> String {
    format!("data:image/svg+xml;base64,{}", to_base64(svg.trim().as_bytes()))
}

/// Words joined with capitals: `arrow left-2` becomes `ArrowLeft2`.
pub fn title(name: &str) -> String {
    let mut out: String = name
        .split(|c: char| !c.is_ascii_alphanumeric())
        .filter(|w| !w.is_empty())
        .map(|w| w[..1].to_uppercase() + &w[1..])
        .collect();
    if !out.starts_with(|c: char| c.is_ascii_alphabetic()) {
        out.insert_str(0, "Drawing");
    }
    out
}

fn camel(k: &str) -> String {
    let mut out = String::new();
    let mut up = false;
    for c in k.chars() {
        match c {
            '-' | ':' => up = true,
            c if up => {
                out.extend(c.to_uppercase());
                up = false;
            }
            c => out.push(c),
        }
    }
    out
}
/// A value without its entities.
pub fn plain(v: &str) -> String {
    let mut out = v.to_string();
    for (a, b) in [
        ("&lt;", "<"),
        ("&gt;", ">"),
        ("&quot;", "\""),
        ("&apos;", "'"),
        ("&amp;", "&"),
    ] {
        out = out.replace(a, b);
    }
    out
}
fn quoted(v: &str) -> String {
    serde_json::to_string(v).unwrap_or_default()
}
/// A component for React, with the properties it is given passed on to the `svg`.
pub fn react(svg: &str, name: &str) -> Result<String, String> {
    fn go(e: &El, out: &mut String, level: usize, root: bool) {
        let pad = "  ".repeat(level);
        let _ = write!(out, "{pad}<{}", e.name);
        for (k, v) in &e.attrs {
            // Handlers given as text are refused there, and are never taken from a file anyway.
            if k.starts_with("on") {
                continue;
            }
            if k == "style" {
                let list: Vec<String> = plain(v)
                    .split(';')
                    .filter_map(|p| p.split_once(':'))
                    .map(|(k, v)| {
                        let k = k.trim();
                        let k = if k.starts_with("--") {
                            k.into()
                        } else {
                            camel(k.trim_start_matches('-'))
                        };
                        format!("{}: {}", quoted(&k), quoted(v.trim()))
                    })
                    .collect();
                let _ = write!(out, " style={{{{ {} }}}}", list.join(", "));
                continue;
            }
            let k = match k.as_str() {
                "class" => "className".into(),
                k if k.starts_with("data-") || k.starts_with("aria-") => k.to_string(),
                k => camel(k),
            };
            let _ = write!(out, " {k}=\"{v}\"");
        }
        if root {
            *out += " {...props}";
        }
        let kids: Vec<&Bit> = e
            .kids
            .iter()
            .filter(|k| match k {
                Bit::El(c) => c.name != "script",
                Bit::Text(t) => !t.trim().is_empty(),
                Bit::Comment(_) => false,
                Bit::Other(_) => true,
            })
            .collect();
        if kids.is_empty() {
            *out += " />\n";
            return;
        }
        *out += ">\n";
        for k in kids {
            match k {
                Bit::El(c) => go(c, out, level + 1, false),
                Bit::Text(t) => {
                    let _ = writeln!(out, "{pad}  {{{}}}", quoted(&plain(t)));
                }
                Bit::Other(t) => {
                    let t = t.trim_start_matches("<![CDATA[").trim_end_matches("]]>");
                    let _ = writeln!(out, "{pad}  {{{}}}", quoted(t));
                }
                Bit::Comment(_) => {}
            }
        }
        let _ = writeln!(out, "{pad}</{}>", e.name);
    }
    roomy(|| {
        let Tree { root, .. } = tree(svg)?;
        let mut out = format!("export function {}(props) {{\n  return (\n", title(name));
        go(&root, &mut out, 2, true);
        Ok(out + "  );\n}\n")
    })
}

/// Outlines with their colour, and whether they are filled by the even-odd rule.
type Outlines = Vec<(BezPath, [f32; 4], bool)>;

/// Every filled outline of the chosen objects, or of all, in the units of the drawing's page, with its colour and rule.
/// Strokes, letters and live effects are outlines too then. The notes tell what plain colours cannot show.
fn outlines(a: &Art, ids: &[ObjectId]) -> Result<(Outlines, Vec<String>), String> {
    let all: Vec<ObjectId> = a.objects.iter().map(|o| o.id).collect();
    let ids = if ids.is_empty() { &all[..] } else { ids };
    let mut a = a.clone();
    let left = expand(&mut a, ids, Depth::All)?.1;
    let mut notes: Vec<String> = Vec::new();
    if !left.is_empty() {
        notes.push(format!("Left out: {}", left.join(", ")));
    }
    fn go(o: &Object, m: Affine, alpha: f32, out: &mut Outlines, notes: &mut Vec<String>) {
        if !o.visible {
            return;
        }
        let m = m * Affine::new(o.xform);
        let alpha = alpha * o.opacity;
        for (is, what) in [
            (o.clip.is_some(), "clipping"),
            (o.mask.is_some(), "masks"),
            (o.blend != BlendMode::Normal, "blend modes"),
            (matches!(o.kind, Kind::Picture(_)), "pictures"),
        ] {
            if is {
                notes.push(format!("Left out: {what}"));
            }
        }
        if let Kind::Group(c) = &o.kind {
            return c.iter().for_each(|c| go(c, m, alpha, out, notes));
        }
        let Some(p) = geometry::path(o) else { return };
        for l in o.looks.iter().filter(|l| l.on) {
            let Place::Fill { evenodd } = l.place else { continue };
            let mut c = match &l.paint {
                Paint::Flat(c) => *c,
                Paint::Ramp(r) => {
                    notes.push("Gradients became one colour".into());
                    r.color(0.5)
                }
                Paint::Net(n) => {
                    notes.push("Gradients became one colour".into());
                    n.sample()
                }
                Paint::Tile(_) => {
                    notes.push("Left out: patterns".into());
                    continue;
                }
            };
            c[3] *= alpha * l.opacity;
            out.push((m * p.clone(), c, evenodd));
        }
    }
    let mut out = Vec::new();
    for id in ids {
        let trail = a.trail(*id);
        let Some((o, around)) = trail.split_last() else {
            continue;
        };
        let m = around.iter().fold(Affine::IDENTITY, |m, o| m * Affine::new(o.xform));
        go(o, m, 1.0, &mut out, &mut notes);
    }
    notes.sort();
    notes.dedup();
    Ok((out, notes))
}

/// The outlines as the text of one `d` attribute.
pub fn data(a: &Art, ids: &[ObjectId], digits: usize) -> Result<(String, Vec<String>), String> {
    let (list, notes) = outlines(a, ids)?;
    if list.is_empty() {
        return Err("There is no filled or outlined shape".into());
    }
    let all: BezPath = list.iter().flat_map(|l| l.0.elements().iter().copied()).collect();
    let long = path_data(&all, digits);
    Ok((super::tidy::short_path(&long, digits).unwrap_or(long), notes))
}

/// A Slint component that scales with its size.
pub fn slint(
    a: &Art,
    ids: &[ObjectId],
    page: Rect,
    m: &Mat3,
    name: &str,
    digits: usize,
) -> Result<(String, Vec<String>), String> {
    let (list, notes) = outlines(a, ids)?;
    if list.is_empty() {
        return Err("There is no filled or outlined shape".into());
    }
    let (w, h) = (super::write::num(page.width(), 2), super::write::num(page.height(), 2));
    let mut out = format!(
        "export component {} inherits Rectangle {{\n    preferred-width: {w}px;\n    preferred-height: {h}px;\n",
        title(name)
    );
    for (p, c, evenodd) in list {
        let p = Affine::translate((-page.x0, -page.y0)) * crate::moved(&p, m);
        if p.bounding_box().area() <= 0.0 {
            continue;
        }
        let c = c.map(|v| (v.clamp(0.0, 1.0) * 255.0 + 0.5) as u8);
        let long = path_data(&p, digits);
        let d = super::tidy::short_path(&long, digits).unwrap_or(long);
        let rule = if evenodd { " fill-rule: evenodd;" } else { "" };
        let _ = writeln!(
            out,
            "    Path {{ width: 100%; height: 100%; viewbox-width: {w}; viewbox-height: {h}; fill: #{:02x}{:02x}{:02x}{:02x};{rule} commands: \"{d}\"; }}",
            c[0], c[1], c[2], c[3]
        );
    }
    Ok((out + "}\n", notes))
}

#[cfg(test)]
mod tests {
    use super::*;
    use yarumi_document::art::{Figure, Look, Pen};

    #[test]
    fn addresses_for_style_sheets_mean_the_same_drawing() {
        let svg = "<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"9\" height=\"9\">\n<path fill=\"#f00\" d=\"M0 0H9V9z\"/><text>50% 'a' &amp; b</text></svg>";
        let c = css(svg);
        let inner = c
            .strip_prefix("url(\"data:image/svg+xml,")
            .unwrap()
            .strip_suffix("\")")
            .unwrap();
        assert!(!inner.contains(['"', '#', '<', '\n']));
        // Back again, as a browser reads it.
        let mut back = Vec::new();
        let b = inner.as_bytes();
        let mut i = 0;
        while i < b.len() {
            if b[i] == b'%' {
                back.push(u8::from_str_radix(&inner[i + 1..i + 3], 16).unwrap());
                i += 3;
            } else {
                back.push(b[i]);
                i += 1;
            }
        }
        let back = String::from_utf8(back).unwrap();
        let (a, b) = (
            super::super::rasterize(svg.as_bytes(), None).unwrap().0,
            super::super::rasterize(back.as_bytes(), None).unwrap().0,
        );
        assert!(a.data == b.data, "{back}");
        assert!(back.contains("50% 'a' &amp; b"));
        assert!(base64("<svg/>").ends_with("PHN2Zy8+"));
    }

    #[test]
    fn components_have_the_names_their_languages_want() {
        let svg = "<svg xmlns=\"http://www.w3.org/2000/svg\"><!-- c --><g class=\"a\" stroke-width=\"2\" onclick=\"x()\" style=\"mix-blend-mode:screen;fill:red\"><text>a {b} &lt;</text></g></svg>";
        let r = react(svg, "arrow left-2").unwrap();
        assert!(r.starts_with("export function ArrowLeft2(props) {"));
        assert!(
            r.contains(
                "className=\"a\" strokeWidth=\"2\" style={{ \"mixBlendMode\": \"screen\", \"fill\": \"red\" }}>"
            ),
            "{r}"
        );
        assert!(r.contains("{\"a {b} <\"}") && !r.contains("onclick") && !r.contains("<!--"));
        assert_eq!(title("2 b"), "Drawing2B");
    }

    #[test]
    fn outlines_cover_fills_and_strokes() {
        let mut a = Art::default();
        let mut o = Object::new(Kind::Shape(Figure::Rect {
            w: 10.0,
            h: 10.0,
            corners: Default::default(),
        }));
        o.xform[4] = 5.0;
        o.looks.push(Look::fill(Paint::Flat([1.0, 0.0, 0.0, 1.0])));
        o.looks.push(Look::stroke(
            Paint::Flat([0.0, 0.0, 1.0, 0.5]),
            Pen {
                width: 2.0,
                ..Default::default()
            },
        ));
        let id = a.add(o, None);
        let (d, notes) = data(&a, &[id], 2).unwrap();
        let b = BezPath::from_svg(&d).unwrap().bounding_box();
        assert_eq!((b.x0, b.y0, b.x1, b.y1), (4.0, -1.0, 16.0, 11.0));
        assert!(notes.is_empty());
        let (s, _) = slint(&a, &[], Rect::new(0.0, 0.0, 24.0, 24.0), &Mat3::IDENTITY, "box", 2).unwrap();
        assert!(
            s.contains("export component Box") && s.contains("#ff0000ff") && s.contains("#0000ff80"),
            "{s}"
        );
        assert!(data(&Art::default(), &[], 2).is_err());
    }
}
