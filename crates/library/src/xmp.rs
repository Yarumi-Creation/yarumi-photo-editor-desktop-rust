//! Rating, colour label, title and keywords in XMP sidecar files, as other photo programs write them.

use std::path::{Path, PathBuf};

#[derive(Debug, Clone, Default, PartialEq)]
pub struct Sidecar {
    pub rating: i64,
    pub label: i64,
    pub title: String,
    pub keywords: Vec<String>,
}

pub const LABELS: [&str; 6] = ["", "Red", "Yellow", "Green", "Blue", "Purple"];

/// `photo.xmp` or `photo.ext.xmp`, whichever exists.
pub fn sidecar_path(photo: &Path) -> Option<PathBuf> {
    let mut long = photo.as_os_str().to_owned();
    long.push(".xmp");
    [photo.with_extension("xmp"), long.into()]
        .into_iter()
        .find(|p| p.is_file())
}

pub fn read(path: &Path) -> Option<Sidecar> {
    if std::fs::metadata(path).ok()?.len() > 4 << 20 {
        return None;
    }
    parse(&std::fs::read_to_string(path).ok()?)
}

pub fn parse(text: &str) -> Option<Sidecar> {
    const XMP: &str = "http://ns.adobe.com/xap/1.0/";
    const DC: &str = "http://purl.org/dc/elements/1.1/";
    let doc = roxmltree::Document::parse(text.trim_start_matches('\u{feff}')).ok()?;
    let value = |name: &str| {
        doc.descendants().find_map(|n| {
            n.attribute((XMP, name))
                .or_else(|| n.has_tag_name((XMP, name)).then(|| n.text()).flatten())
                .map(str::to_string)
        })
    };
    let list = |name: &str| -> Vec<String> {
        doc.descendants()
            .find(|n| n.has_tag_name((DC, name)))
            .map(|n| {
                n.descendants()
                    .filter(|n| n.tag_name().name() == "li")
                    .filter_map(|n| n.text().map(|t| t.trim().to_string()))
                    .filter(|t| !t.is_empty())
                    .collect()
            })
            .unwrap_or_default()
    };
    let label = value("Label").unwrap_or_default();
    Some(Sidecar {
        rating: value("Rating")
            .and_then(|r| r.trim().parse::<f64>().ok())
            .unwrap_or(0.0)
            .clamp(0.0, 5.0) as i64,
        label: LABELS
            .iter()
            .skip(1)
            .position(|l| l.eq_ignore_ascii_case(label.trim()))
            .map_or(0, |i| i as i64 + 1),
        title: list("title").into_iter().next().unwrap_or_default(),
        keywords: list("subject"),
    })
}

fn esc(s: &str) -> String {
    let s: String = s.chars().filter(|c| !c.is_control()).collect();
    s.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
}

/// Write a new sidecar. An existing one is left alone, since it may hold other programs' data.
pub fn write(photo: &Path, s: &Sidecar) -> std::io::Result<bool> {
    if sidecar_path(photo).is_some() {
        return Ok(false);
    }
    let words: String = s
        .keywords
        .iter()
        .map(|w| format!("<rdf:li>{}</rdf:li>", esc(w)))
        .collect();
    let text = format!(
        "<x:xmpmeta xmlns:x=\"adobe:ns:meta/\"><rdf:RDF xmlns:rdf=\"http://www.w3.org/1999/02/22-rdf-syntax-ns#\">\n\
         <rdf:Description rdf:about=\"\" xmlns:xmp=\"http://ns.adobe.com/xap/1.0/\" \
         xmlns:dc=\"http://purl.org/dc/elements/1.1/\" xmp:Rating=\"{}\" xmp:Label=\"{}\">\n\
         <dc:title><rdf:Alt><rdf:li xml:lang=\"x-default\">{}</rdf:li></rdf:Alt></dc:title>\n\
         <dc:subject><rdf:Bag>{words}</rdf:Bag></dc:subject>\n\
         </rdf:Description></rdf:RDF></x:xmpmeta>\n",
        s.rating,
        LABELS.get(s.label as usize).unwrap_or(&""),
        esc(&s.title),
    );
    std::fs::write(photo.with_extension("xmp"), text)?;
    Ok(true)
}
