//! Documents of several pages: PDF for printing, CBZ for comic readers.

use image::codecs::{jpeg, png};
use image::{ExtendedColorType, ImageEncoder};
use std::fmt::Write as _;
use std::io::Cursor;

pub struct Page {
    pub width: u32,
    pub height: u32,
    /// Red, green, blue without gaps; sRGB.
    pub rgb: Vec<u8>,
}

pub struct Layout {
    pub title: String,
    pub dpi: f32,
    /// Pixels cut off at every edge after printing.
    pub bleed: f32,
    pub right_to_left: bool,
    /// JPEG quality; without it pictures are stored exactly.
    pub quality: Option<u8>,
}

fn text(e: impl std::fmt::Display) -> String {
    e.to_string()
}

/// `page` is asked for one page after the other.
pub fn pdf(count: usize, l: &Layout, mut page: impl FnMut(usize) -> Result<Page, String>) -> Result<Vec<u8>, String> {
    let mut out = b"%PDF-1.7\n%\xE2\xE3\xCF\xD3\n".to_vec();
    let mut places = vec![0usize; 4 + count * 3];
    let mut put = |out: &mut Vec<u8>, id: usize, head: &str, stream: Option<&[u8]>| {
        places[id] = out.len();
        out.extend(format!("{id} 0 obj\n{head}\n").bytes());
        if let Some(s) = stream {
            out.extend(b"stream\n");
            out.extend(s);
            out.extend(b"\nendstream\n");
        }
        out.extend(b"endobj\n");
    };
    let order = if l.right_to_left {
        " /ViewerPreferences << /Direction /R2L >>"
    } else {
        ""
    };
    let two = if count > 2 { " /PageLayout /TwoPageRight" } else { "" };
    put(
        &mut out,
        1,
        &format!("<< /Type /Catalog /Pages 2 0 R{order}{two} >>"),
        None,
    );
    let kids = (0..count).fold(String::new(), |mut s, i| {
        let _ = write!(s, "{} 0 R ", 4 + i * 3);
        s
    });
    put(
        &mut out,
        2,
        &format!("<< /Type /Pages /Count {count} /Kids [{kids}] >>"),
        None,
    );
    // UTF-16, because titles may be in any language.
    let title = l.title.encode_utf16().fold("FEFF".to_string(), |mut s, c| {
        let _ = write!(s, "{c:04X}");
        s
    });
    put(
        &mut out,
        3,
        &format!("<< /Title <{title}> /Producer (Yarumi Photo) >>"),
        None,
    );
    for i in 0..count {
        let p = page(i)?;
        if p.rgb.len() != p.width as usize * p.height as usize * 3 {
            return Err("A page has the wrong size".into());
        }
        let k = 72.0 / l.dpi.clamp(1.0, 9600.0);
        let (w, h, b) = (p.width as f32 * k, p.height as f32 * k, l.bleed.max(0.0) * k);
        let id = 4 + i * 3;
        let trim = if b * 2.0 < w.min(h) { b } else { 0.0 };
        put(
            &mut out,
            id,
            &format!(
                "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 {w:.3} {h:.3}] /BleedBox [0 0 {w:.3} {h:.3}] /TrimBox [{trim:.3} {trim:.3} {:.3} {:.3}] /Resources << /XObject << /P {} 0 R >> >> /Contents {} 0 R >>",
                w - trim,
                h - trim,
                id + 2,
                id + 1
            ),
            None,
        );
        let draw = format!("q {w:.3} 0 0 {h:.3} 0 0 cm /P Do Q");
        put(
            &mut out,
            id + 1,
            &format!("<< /Length {} >>", draw.len()),
            Some(draw.as_bytes()),
        );
        let (filter, data) = match l.quality {
            Some(q) => {
                let mut v = Vec::new();
                jpeg::JpegEncoder::new_with_quality(&mut v, q.clamp(1, 100))
                    .write_image(&p.rgb, p.width, p.height, ExtendedColorType::Rgb8)
                    .map_err(text)?;
                ("/Filter /DCTDecode".to_string(), v)
            }
            None => {
                // The compressed part of a PNG file is what PDF calls Flate with a PNG predictor.
                let mut v = Cursor::new(Vec::new());
                png::PngEncoder::new(&mut v)
                    .write_image(&p.rgb, p.width, p.height, ExtendedColorType::Rgb8)
                    .map_err(text)?;
                let f = format!(
                    "/Filter /FlateDecode /DecodeParms << /Predictor 15 /Colors 3 /BitsPerComponent 8 /Columns {} >>",
                    p.width
                );
                (f, idat(&v.into_inner()))
            }
        };
        put(
            &mut out,
            id + 2,
            &format!(
                "<< /Type /XObject /Subtype /Image /Width {} /Height {} /ColorSpace /DeviceRGB /BitsPerComponent 8 {filter} /Length {} >>",
                p.width,
                p.height,
                data.len()
            ),
            Some(&data),
        );
    }
    let table = out.len();
    let n = places.len();
    let mut t = format!("xref\n0 {n}\n0000000000 65535 f \n");
    places[1..].iter().for_each(|p| {
        let _ = writeln!(t, "{p:010} 00000 n ");
    });
    let _ = write!(
        t,
        "trailer\n<< /Size {n} /Root 1 0 R /Info 3 0 R >>\nstartxref\n{table}\n%%EOF\n"
    );
    out.extend(t.bytes());
    Ok(out)
}
fn idat(png: &[u8]) -> Vec<u8> {
    let (mut at, mut out) = (8, Vec::new());
    while let Some(h) = png.get(at..at + 8) {
        let len = u32::from_be_bytes([h[0], h[1], h[2], h[3]]) as usize;
        if &h[4..8] == b"IDAT" {
            out.extend(png.get(at + 8..at + 8 + len).unwrap_or_default());
        }
        at += len + 12;
    }
    out
}

pub(crate) fn crc(data: &[u8]) -> u32 {
    static TABLE: std::sync::OnceLock<[u32; 256]> = std::sync::OnceLock::new();
    let t = TABLE.get_or_init(|| {
        std::array::from_fn(|i| (0..8).fold(i as u32, |c, _| if c & 1 == 1 { c >> 1 ^ 0xEDB8_8320 } else { c >> 1 }))
    });
    !data
        .iter()
        .fold(!0u32, |c, b| t[((c ^ *b as u32) & 255) as usize] ^ c >> 8)
}

/// A ZIP archive without further compression, which suits pictures that are compressed already.
pub fn zip(files: &[(String, Vec<u8>)]) -> Result<Vec<u8>, String> {
    let big = |_| "The archive would be larger than 4 GB".to_string();
    let (mut out, mut list) = (Vec::new(), Vec::new());
    for (name, data) in files {
        let at = u32::try_from(out.len()).map_err(big)?;
        let len = u32::try_from(data.len()).map_err(big)?;
        let mut head = Vec::new();
        // Version 2.0, UTF-8 names, stored; the date is the first one ZIP knows.
        [20u16, 0x0800, 0, 0, 0x21]
            .iter()
            .for_each(|v| head.extend(v.to_le_bytes()));
        [crc(data), len, len].iter().for_each(|v| head.extend(v.to_le_bytes()));
        head.extend((name.len() as u16).to_le_bytes());
        head.extend(0u16.to_le_bytes());
        out.extend(b"PK\x03\x04");
        out.extend(&head);
        out.extend(name.bytes());
        out.extend(data);
        list.extend(b"PK\x01\x02");
        list.extend(20u16.to_le_bytes());
        list.extend(&head);
        list.extend([0u8; 10]);
        list.extend(at.to_le_bytes());
        list.extend(name.bytes());
    }
    let (at, len) = (
        u32::try_from(out.len()).map_err(big)?,
        u32::try_from(list.len()).map_err(big)?,
    );
    let n = u16::try_from(files.len()).map_err(|_| "Too many files for one archive")?;
    out.extend(list);
    out.extend(b"PK\x05\x06\0\0\0\0");
    [n, n].iter().for_each(|v| out.extend(v.to_le_bytes()));
    [len, at].iter().for_each(|v| out.extend(v.to_le_bytes()));
    out.extend(0u16.to_le_bytes());
    Ok(out)
}

/// One page as a file for [`cbz`]: JPEG with a quality, otherwise PNG.
pub fn picture(w: u32, h: u32, rgb: &[u8], quality: Option<u8>) -> Result<(&'static str, Vec<u8>), String> {
    let mut v = Vec::new();
    match quality {
        Some(q) => jpeg::JpegEncoder::new_with_quality(&mut v, q.clamp(1, 100))
            .write_image(rgb, w, h, image::ExtendedColorType::Rgb8)
            .map_err(text)?,
        None => png::PngEncoder::new(&mut v)
            .write_image(rgb, w, h, image::ExtendedColorType::Rgb8)
            .map_err(text)?,
    }
    Ok((if quality.is_some() { "jpg" } else { "png" }, v))
}

pub(crate) fn escape(t: &str) -> String {
    // Signs XML has no place for would make the whole file unreadable.
    let ok = |c: &char| !c.is_control() || matches!(c, '\t' | '\n');
    let t: String = t.chars().filter(ok).collect();
    t.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
}

/// `pages` are finished picture files with their endings.
pub fn cbz(title: &str, right_to_left: bool, pages: Vec<(&str, Vec<u8>)>) -> Result<Vec<u8>, String> {
    let safe = escape(title);
    let info = format!(
        "<?xml version=\"1.0\" encoding=\"utf-8\"?>\n<ComicInfo>\n  <Title>{safe}</Title>\n  <PageCount>{}</PageCount>\n  <Manga>{}</Manga>\n</ComicInfo>\n",
        pages.len(),
        if right_to_left { "YesAndRightToLeft" } else { "No" }
    );
    let mut files: Vec<(String, Vec<u8>)> = pages
        .into_iter()
        .enumerate()
        .map(|(i, (ext, data))| (format!("{:04}.{ext}", i + 1), data))
        .collect();
    files.push(("ComicInfo.xml".into(), info.into_bytes()));
    zip(&files)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn page(i: usize) -> Result<Page, String> {
        let rgb = (0..60 * 80)
            .flat_map(|k| [(k % 60 * 4) as u8, (i * 80) as u8, 200])
            .collect();
        Ok(Page {
            width: 60,
            height: 80,
            rgb,
        })
    }

    #[test]
    fn pdf_offsets_are_right_and_the_page_size_is_real() {
        let l = Layout {
            title: "Ночь (1)".into(),
            dpi: 300.0,
            bleed: 6.0,
            right_to_left: true,
            quality: None,
        };
        let d = pdf(3, &l, page).unwrap();
        let find = |what: &[u8]| d.windows(what.len()).filter(|w| *w == what).count();
        assert_eq!((find(b"/Type /Page "), find(b"/Direction /R2L")), (3, 1));
        assert_eq!(find(b"/MediaBox [0 0 14.400 19.200]"), 3);
        assert_eq!(find(b"/TrimBox [1.440 1.440 12.960 17.760]"), 3);
        let tail = String::from_utf8_lossy(&d[d.len() - 400..]).to_string();
        let start: usize = tail
            .split("startxref\n")
            .nth(1)
            .unwrap()
            .lines()
            .next()
            .unwrap()
            .parse()
            .unwrap();
        assert!(d[start..].starts_with(b"xref"));
        let table = String::from_utf8_lossy(&d[start..]).to_string();
        for (id, line) in table.lines().skip(3).take(12).enumerate() {
            let at: usize = line[..10].parse().unwrap();
            assert!(
                d[at..].starts_with(format!("{} 0 obj", id + 1).as_bytes()),
                "object {}",
                id + 1
            );
        }
    }

    #[test]
    fn archives_are_real_zip_files() {
        assert_eq!(crc(b"123456789"), 0xCBF4_3926);
        let z = cbz("A & B", true, vec![("png", vec![1, 2, 3]), ("jpg", vec![4])]).unwrap();
        let dir = tempfile::tempdir().unwrap();
        let p = dir.path().join("a.zip");
        std::fs::write(&p, &z).unwrap();
        // Read by another program than the one that wrote it.
        let out = std::process::Command::new("python")
            .args([
                "-I",
                "-c",
                "import sys,zipfile;z=zipfile.ZipFile(sys.argv[1]);assert z.testzip() is None;print(*z.namelist())",
            ])
            .arg(&p)
            .output();
        match out {
            Ok(o) if o.status.success() || !o.stderr.is_empty() => {
                assert_eq!(
                    String::from_utf8_lossy(&o.stdout).trim(),
                    "0001.png 0002.jpg ComicInfo.xml"
                )
            }
            _ => eprintln!("not cross-checked: no Python here"),
        }
        assert!(z.windows(9).any(|w| w == b"A &amp; B"));
    }
}
