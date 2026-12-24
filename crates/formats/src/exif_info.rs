//! Camera metadata read from EXIF blocks and files.

use exif::{In, Reader, Tag, Value};
use std::path::Path;

/// What the library and info panel show. Absent values are `None`, never guessed.
#[derive(Debug, Clone, Default, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct PhotoInfo {
    pub make: Option<String>,
    pub model: Option<String>,
    pub lens: Option<String>,
    pub iso: Option<u32>,
    pub aperture: Option<f64>,
    /// Exposure time in seconds.
    pub shutter: Option<f64>,
    pub focal: Option<f64>,
    /// `YYYY-MM-DD HH:MM:SS`, camera local time.
    pub taken: Option<String>,
    pub gps: Option<(f64, f64)>,
}

impl PhotoInfo {
    pub fn summary(&self) -> String {
        let mut v = Vec::new();
        v.extend(self.model.clone());
        v.extend(self.lens.clone());
        v.extend(self.shutter.map(shutter_text));
        v.extend(self.aperture.map(|a| format!("f/{a:.1}")));
        v.extend(self.iso.map(|i| format!("ISO {i}")));
        v.extend(self.focal.map(|f| format!("{f:.0} mm")));
        v.join("  ·  ")
    }
}

pub fn shutter_text(s: f64) -> String {
    if s > 0.0 && s < 0.4 {
        format!("1/{:.0} s", 1.0 / s)
    } else {
        format!("{s:.1} s")
    }
}

pub fn dpi(block: &[u8]) -> Option<f32> {
    let e = Reader::new().read_raw(block.to_vec()).ok()?;
    let f = |t| match &e.get_field(t, In::PRIMARY)?.value {
        Value::Rational(v) => v.first().map(|r| r.to_f64()),
        _ => None,
    };
    let per_cm = e
        .get_field(Tag::ResolutionUnit, In::PRIMARY)
        .and_then(|f| f.value.get_uint(0))
        == Some(3);
    let v = f(Tag::XResolution)? * if per_cm { 2.54 } else { 1.0 };
    (v.is_finite() && (1.0..=9600.0).contains(&v)).then_some(v as f32)
}

pub fn from_block(block: &[u8]) -> Option<PhotoInfo> {
    Reader::new().read_raw(block.to_vec()).ok().map(|e| from_exif(&e))
}

/// Read a file's metadata without decoding its pixels. TIFF-based RAW files work too.
pub fn from_file(path: &Path) -> Option<PhotoInfo> {
    let mut f = std::io::BufReader::new(std::fs::File::open(path).ok()?);
    Reader::new().read_from_container(&mut f).ok().map(|e| from_exif(&e))
}

/// "2024:05:06 07:08:09" as cameras write it, to a form that sorts and reads normally.
pub fn date(s: &str) -> Option<String> {
    let (d, t) = s.trim_matches(['\0', ' ']).split_once(' ')?;
    (d.len() == 10 && t.len() == 8 && !d.starts_with("0000")).then(|| format!("{} {t}", d.replace(':', "-")))
}

fn from_exif(e: &exif::Exif) -> PhotoInfo {
    let get = |t| e.get_field(t, In::PRIMARY);
    let text = |t| match &get(t)?.value {
        Value::Ascii(v) => {
            let s = String::from_utf8_lossy(v.first()?)
                .trim_matches(['\0', ' '])
                .to_string();
            (!s.is_empty()).then_some(s)
        }
        _ => None,
    };
    let num = |t| match &get(t)?.value {
        Value::Rational(v) => v.first().map(|r| r.to_f64()).filter(|v| v.is_finite() && *v > 0.0),
        _ => None,
    };
    let degrees = |t, r, neg: &str| {
        let Value::Rational(v) = &get(t)?.value else {
            return None;
        };
        let d = v.first()?.to_f64() + v.get(1)?.to_f64() / 60.0 + v.get(2)?.to_f64() / 3600.0;
        d.is_finite()
            .then(|| if text(r).as_deref() == Some(neg) { -d } else { d })
    };
    PhotoInfo {
        make: text(Tag::Make),
        model: text(Tag::Model),
        lens: text(Tag::LensModel),
        iso: get(Tag::PhotographicSensitivity).and_then(|f| f.value.get_uint(0)),
        aperture: num(Tag::FNumber),
        shutter: num(Tag::ExposureTime),
        focal: num(Tag::FocalLength),
        taken: text(Tag::DateTimeOriginal)
            .or_else(|| text(Tag::DateTime))
            .and_then(|s| date(&s)),
        gps: degrees(Tag::GPSLatitude, Tag::GPSLatitudeRef, "S").zip(degrees(
            Tag::GPSLongitude,
            Tag::GPSLongitudeRef,
            "W",
        )),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use exif::{Field, Rational, experimental::Writer};

    #[test]
    fn reads_camera_fields() {
        let r = |a, b| Value::Rational(vec![Rational { num: a, denom: b }]);
        let s = |t: &str| Value::Ascii(vec![t.as_bytes().to_vec()]);
        let dms = Value::Rational(
            [(10, 1), (30, 1), (0, 1)]
                .map(|(num, denom)| Rational { num, denom })
                .to_vec(),
        );
        let fields = [
            (Tag::Model, s("Test Cam")),
            (Tag::ExposureTime, r(1, 250)),
            (Tag::FNumber, r(28, 10)),
            (Tag::PhotographicSensitivity, Value::Short(vec![400])),
            (Tag::DateTimeOriginal, s("2024:05:06 07:08:09")),
            (Tag::GPSLatitude, dms.clone()),
            (Tag::GPSLatitudeRef, s("S")),
            (Tag::GPSLongitude, dms),
            (Tag::GPSLongitudeRef, s("E")),
        ]
        .map(|(tag, value)| Field {
            tag,
            ifd_num: In::PRIMARY,
            value,
        });
        let mut w = Writer::new();
        fields.iter().for_each(|f| w.push_field(f));
        let mut out = std::io::Cursor::new(Vec::new());
        w.write(&mut out, false).unwrap();
        let i = from_block(out.get_ref()).unwrap();
        assert_eq!(i.taken.as_deref(), Some("2024-05-06 07:08:09"));
        assert_eq!((i.iso, i.aperture, i.gps), (Some(400), Some(2.8), Some((-10.5, 10.5))));
        assert_eq!(i.summary(), "Test Cam  ·  1/250 s  ·  f/2.8  ·  ISO 400");
        assert_eq!((i.lens, i.focal), (None, None));
        assert!(from_block(b"junk").is_none());
    }
}
