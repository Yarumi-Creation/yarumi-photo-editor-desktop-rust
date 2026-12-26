//! OpenRaster: layers as PNG files in a ZIP archive, understood by Krita, GIMP, MyPaint and others.
//! <https://www.openraster.org>

use crate::pages::{crc, escape, zip};
use std::io::Read;
use yarumi_document::BlendMode;

pub struct Layer {
    pub name: String,
    pub opacity: f32,
    pub visible: bool,
    pub blend: BlendMode,
    pub what: What,
}
pub enum What {
    /// A PNG file and where its corner lies.
    Picture { x: i32, y: i32, png: Vec<u8> },
    /// Bottom first.
    Group(Vec<Layer>),
}
pub struct File {
    pub width: u32,
    pub height: u32,
    pub dpi: f32,
    /// Bottom first.
    pub layers: Vec<Layer>,
}

/// Unpacked, all files together.
const MOST: u64 = 4 << 30;
const MOST_LAYERS: usize = 10_000;
const DEEP: usize = 64;

/// The modes the format knows. `Linear dodge` is its `plus`.
const MODES: [(BlendMode, &str); 16] = [
    (BlendMode::Normal, "svg:src-over"),
    (BlendMode::Multiply, "svg:multiply"),
    (BlendMode::Screen, "svg:screen"),
    (BlendMode::Overlay, "svg:overlay"),
    (BlendMode::Darken, "svg:darken"),
    (BlendMode::Lighten, "svg:lighten"),
    (BlendMode::ColorDodge, "svg:color-dodge"),
    (BlendMode::ColorBurn, "svg:color-burn"),
    (BlendMode::HardLight, "svg:hard-light"),
    (BlendMode::SoftLight, "svg:soft-light"),
    (BlendMode::Difference, "svg:difference"),
    (BlendMode::Color, "svg:color"),
    (BlendMode::Luminosity, "svg:luminosity"),
    (BlendMode::Hue, "svg:hue"),
    (BlendMode::Saturation, "svg:saturation"),
    (BlendMode::LinearDodge, "svg:plus"),
];

/// `merged` is the whole picture and `thumb` a small one of at most 256 pixels, both PNG.
pub fn write(f: &File, merged: Vec<u8>, thumb: Vec<u8>) -> Result<(Vec<u8>, Vec<String>), String> {
    fn go(list: &[Layer], deep: usize, xml: &mut String, files: &mut Vec<(String, Vec<u8>)>, notes: &mut Vec<String>) {
        // The format lists the topmost first.
        for l in list.iter().rev() {
            let mode = MODES.iter().find(|m| m.0 == l.blend).map(|m| m.1).unwrap_or_else(|| {
                notes.push(format!(
                    "OpenRaster has no \"{}\"; {} became Normal",
                    l.blend.label(),
                    l.name
                ));
                "svg:src-over"
            });
            let pad = "  ".repeat(deep);
            let about = format!(
                "name=\"{}\" opacity=\"{}\" visibility=\"{}\" composite-op=\"{mode}\"",
                escape(&l.name),
                l.opacity,
                if l.visible { "visible" } else { "hidden" }
            );
            match &l.what {
                What::Group(c) => {
                    *xml += &format!("{pad}<stack {about} isolation=\"isolate\">\n");
                    go(c, deep + 1, xml, files, notes);
                    *xml += &format!("{pad}</stack>\n");
                }
                What::Picture { x, y, png } => {
                    let name = format!("data/layer{:03}.png", files.len());
                    *xml += &format!("{pad}<layer {about} src=\"{name}\" x=\"{x}\" y=\"{y}\"/>\n");
                    files.push((name, png.clone()));
                }
            }
        }
    }
    let dpi = f.dpi.round().max(1.0);
    let mut xml = format!(
        "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<image version=\"0.0.5\" w=\"{}\" h=\"{}\" xres=\"{dpi}\" yres=\"{dpi}\">\n  <stack>\n",
        f.width, f.height
    );
    let (mut files, mut notes) = (Vec::new(), Vec::new());
    go(&f.layers, 2, &mut xml, &mut files, &mut notes);
    xml += "  </stack>\n</image>\n";
    // Programs recognise the file by its first entry.
    let mut all = vec![
        ("mimetype".to_string(), b"image/openraster".to_vec()),
        ("stack.xml".into(), xml.into_bytes()),
        ("mergedimage.png".into(), merged),
        ("Thumbnails/thumbnail.png".into(), thumb),
    ];
    all.extend(files);
    Ok((zip(&all)?, notes))
}

pub fn read(data: &[u8]) -> Result<(File, Vec<String>), String> {
    let a = Archive::new(data)?;
    if a.get("mimetype")?.trim_ascii() != b"image/openraster" {
        return Err("This is no OpenRaster file".into());
    }
    let xml = String::from_utf8(a.get("stack.xml")?).map_err(|_| "The list of layers is not UTF-8")?;
    // Entities are not needed here, and without them a file cannot swell.
    let t = roxmltree::Document::parse(&xml).map_err(|e| format!("The list of layers is damaged: {e}"))?;
    let root = t.root_element();
    let size = |n: &str| {
        root.attribute(n)
            .and_then(|v| v.parse::<u32>().ok())
            .filter(|v| (1..=65_536).contains(v))
    };
    let (Some(width), Some(height)) = (size("w"), size("h")) else {
        return Err("The picture has no usable size".into());
    };
    struct Reading<'a> {
        a: Archive<'a>,
        left: u64,
        count: usize,
        notes: Vec<String>,
    }
    impl Reading<'_> {
        fn list(&mut self, n: roxmltree::Node, deep: usize) -> Result<Vec<Layer>, String> {
            let mut v = Vec::new();
            for n in n.children().filter(|n| n.is_element()) {
                self.count += 1;
                if self.count > MOST_LAYERS || deep > DEEP {
                    return Err("The file has too many layers".into());
                }
                let is = |k: &str| n.attribute(k).unwrap_or_default();
                let name = is("name").to_string();
                let op = n.attribute("composite-op").unwrap_or("svg:src-over");
                let blend = MODES.iter().find(|m| m.1 == op).map(|m| m.0).unwrap_or_else(|| {
                    self.notes
                        .push(format!("{name}: \"{op}\" is not known here and became Normal"));
                    BlendMode::Normal
                });
                let what = match n.tag_name().name() {
                    "stack" => What::Group(self.list(n, deep + 1)?),
                    "layer" => {
                        let at = |k: &str| {
                            let v = is(k).parse::<f64>().unwrap_or(0.0);
                            v.round().clamp(-1e6, 1e6) as i32
                        };
                        let png = self.a.get(is("src")).and_then(|d| {
                            self.left = self.left.checked_sub(d.len() as u64).ok_or("The file is too large")?;
                            Ok(d)
                        });
                        match png {
                            Ok(png) => What::Picture {
                                x: at("x"),
                                y: at("y"),
                                png,
                            },
                            Err(e) => {
                                self.notes.push(format!("{name}: left out. {e}"));
                                continue;
                            }
                        }
                    }
                    other => {
                        self.notes
                            .push(format!("\"{other}\" is not known here and was left out"));
                        continue;
                    }
                };
                let opacity = n.attribute("opacity").and_then(|v| v.parse::<f32>().ok());
                v.push(Layer {
                    name,
                    opacity: opacity.filter(|v| v.is_finite()).unwrap_or(1.0).clamp(0.0, 1.0),
                    visible: is("visibility") != "hidden",
                    blend,
                    what,
                });
            }
            v.reverse();
            Ok(v)
        }
    }
    let stack = root.children().find(|n| n.has_tag_name("stack"));
    let mut r = Reading {
        a,
        left: MOST,
        count: 0,
        notes: Vec::new(),
    };
    let layers = r.list(stack.ok_or("The file has no layers")?, 0)?;
    let dpi = root.attribute("xres").and_then(|v| v.parse::<f32>().ok());
    let f = File {
        width,
        height,
        dpi: dpi.filter(|v| (1.0..=10_000.0).contains(v)).unwrap_or(72.0),
        layers,
    };
    Ok((f, r.notes))
}

/// A ZIP archive in memory; stored and deflated files below 4 GB.
struct Archive<'a> {
    data: &'a [u8],
    /// Name, method, checksum, packed and unpacked size, and where it starts.
    files: Vec<(String, u16, u32, usize, usize, usize)>,
}
impl<'a> Archive<'a> {
    fn new(data: &'a [u8]) -> Result<Self, String> {
        let bad = || "The archive is damaged".to_string();
        let n = |at: usize, len: usize| -> Option<usize> {
            let b = data.get(at..at.checked_add(len)?)?;
            Some(b.iter().rev().fold(0, |v, b| v << 8 | *b as usize))
        };
        // The end is marked, with a comment of up to 64 kB after it.
        let from = data.len().saturating_sub(65_557);
        let tail = &data[from..];
        let end = tail.windows(4).rposition(|w| w == b"PK\x05\x06").ok_or_else(bad)? + from;
        let (count, mut at) = (n(end + 10, 2).ok_or_else(bad)?, n(end + 16, 4).ok_or_else(bad)?);
        let mut files = Vec::new();
        for _ in 0..count {
            let v = |o: usize, len: usize| n(at + o, len).ok_or_else(bad);
            if v(0, 4)? != 0x0201_4b50 {
                return Err(bad());
            }
            let (long, extra, note) = (v(28, 2)?, v(30, 2)?, v(32, 2)?);
            let name = data.get(at + 46..at + 46 + long).ok_or_else(bad)?;
            files.push((
                String::from_utf8_lossy(name).into_owned(),
                v(10, 2)? as u16,
                v(16, 4)? as u32,
                v(20, 4)?,
                v(24, 4)?,
                v(42, 4)?,
            ));
            at += 46 + long + extra + note;
        }
        Ok(Self { data, files })
    }
    fn get(&self, name: &str) -> Result<Vec<u8>, String> {
        let bad = || format!("{name} is damaged");
        let f = self.files.iter().find(|f| f.0 == name);
        let (_, method, sum, packed, size, at) = f.ok_or(format!("{name} is missing"))?;
        let head = self.data.get(*at..at + 30).ok_or_else(bad)?;
        let skip = |i: usize| u16::from_le_bytes([head[i], head[i + 1]]) as usize;
        let start = at + 30 + skip(26) + skip(28);
        let raw = self.data.get(start..start + packed).ok_or_else(bad)?;
        if *size as u64 > MOST {
            return Err(format!("{name} is too large"));
        }
        let out = match method {
            0 => raw.to_vec(),
            8 => {
                let mut v = Vec::new();
                // One byte more than promised is enough to see that it does not end there.
                let mut z = flate2::read::DeflateDecoder::new(raw).take(*size as u64 + 1);
                z.read_to_end(&mut v).map_err(|_| bad())?;
                v
            }
            _ => return Err(format!("{name} is packed in a way that is not supported")),
        };
        if out.len() != *size || crc(&out) != *sum {
            return Err(bad());
        }
        Ok(out)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn file() -> File {
        let l = |name: &str, blend, what| Layer {
            name: name.into(),
            opacity: 0.5,
            visible: name != "b",
            blend,
            what,
        };
        let png = |n: u8| What::Picture {
            x: -3,
            y: n as i32,
            png: vec![n; 5],
        };
        File {
            width: 40,
            height: 30,
            dpi: 300.0,
            layers: vec![
                l("a & \"1\"", BlendMode::Multiply, png(1)),
                l(
                    "group",
                    BlendMode::Normal,
                    What::Group(vec![
                        l("b", BlendMode::LinearLight, png(2)),
                        l("c", BlendMode::Hue, png(3)),
                    ]),
                ),
            ],
        }
    }

    #[test]
    fn layers_come_back_in_order() {
        let (data, notes) = write(&file(), vec![9], vec![8]).unwrap();
        assert!(notes.len() == 1 && notes[0].contains("Linear light"));
        assert_eq!(&data[30..54], b"mimetypeimage/openraster");
        let (f, notes) = read(&data).unwrap();
        assert!(notes.is_empty());
        assert_eq!((f.width, f.height, f.dpi), (40, 30, 300.0));
        let a = &f.layers[0];
        assert_eq!(
            (&a.name[..], a.opacity, a.visible, a.blend),
            ("a & \"1\"", 0.5, true, BlendMode::Multiply)
        );
        assert!(matches!(&a.what, What::Picture { x: -3, y: 1, png } if png == &[1; 5]));
        let What::Group(g) = &f.layers[1].what else { panic!() };
        assert_eq!((&g[0].name[..], g[0].visible, &g[1].name[..]), ("b", false, "c"));
    }
    #[test]
    fn damaged_files_are_refused() {
        let (data, _) = write(&file(), vec![9], vec![8]).unwrap();
        assert!(read(b"PK").is_err() && read(&[]).is_err());
        for i in 0..data.len() {
            // Wherever it ends or one byte is wrong, there is an answer and no crash.
            let _ = read(&data[..i]);
            let mut d = data.clone();
            d[i] ^= 0x55;
            let _ = read(&d);
        }
        let xml = b"<image w=\"4\" h=\"4\"><stack>".to_vec();
        let all = [
            ("mimetype".to_string(), b"image/openraster".to_vec()),
            ("stack.xml".into(), xml),
        ];
        assert!(read(&zip(&all).unwrap()).is_err());
    }
}
