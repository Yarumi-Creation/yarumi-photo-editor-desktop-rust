//! Reading and writing image files.

pub mod color;
pub mod exif_info;
pub mod motion;
pub mod ora;
pub mod pages;
pub mod vector_pdf;

use color::{ColorError, Converter, Named, Rendering};
use image::codecs::{bmp, gif, hdr, ico, jpeg, openexr, png, pnm, qoi, tga, tiff, webp};
use image::{DynamicImage, ExtendedColorType as Ct, ImageDecoder, ImageEncoder, ImageFormat, ImageReader, Limits};
use std::io::{BufWriter, Cursor, Write};
use std::path::Path;
use std::sync::Arc;
use yarumi_document::composite::flatten;
use yarumi_document::layer::MAX_EDGE;
use yarumi_document::{ColorSpace, Depth, Document, Raster};

#[derive(Debug, thiserror::Error)]
pub enum FormatError {
    #[error("{0}")]
    Io(#[from] std::io::Error),
    #[error("The image could not be read or written: {0}")]
    Codec(#[from] image::ImageError),
    #[error(transparent)]
    Color(#[from] ColorError),
    #[error("{0}")]
    Unsupported(String),
    #[error("\"{0}\" already exists")]
    Exists(String),
}

/// What a format can hold. Checked by tests that write and read each one.
#[derive(Debug)]
pub struct FormatInfo {
    pub name: &'static str,
    pub ext: &'static [&'static str],
    pub read: bool,
    /// Bit depths that can be written; empty when the format is read-only.
    pub write: &'static [Depth],
    pub alpha: bool,
    pub icc: bool,
    pub exif: bool,
    pub quality: bool,
    format: ImageFormat,
}

use Depth::*;
const fn info(
    name: &'static str,
    ext: &'static [&'static str],
    write: &'static [Depth],
    format: ImageFormat,
) -> FormatInfo {
    FormatInfo {
        name,
        ext,
        read: true,
        write,
        alpha: true,
        icc: false,
        exif: false,
        quality: false,
        format,
    }
}

pub static FORMATS: &[FormatInfo] = &[
    FormatInfo {
        icc: true,
        exif: true,
        ..info("PNG", &["png"], &[U8, U16], ImageFormat::Png)
    },
    FormatInfo {
        alpha: false,
        icc: true,
        exif: true,
        quality: true,
        ..info("JPEG", &["jpg", "jpeg", "jpe", "jfif"], &[U8], ImageFormat::Jpeg)
    },
    FormatInfo {
        icc: true,
        ..info("TIFF", &["tif", "tiff"], &[U8, U16, F32], ImageFormat::Tiff)
    },
    FormatInfo {
        icc: true,
        exif: true,
        ..info("WebP (lossless)", &["webp"], &[U8], ImageFormat::WebP)
    },
    info("OpenEXR", &["exr"], &[F32], ImageFormat::OpenExr),
    FormatInfo {
        alpha: false,
        ..info("Radiance HDR", &["hdr"], &[F32], ImageFormat::Hdr)
    },
    info("BMP", &["bmp"], &[U8], ImageFormat::Bmp),
    info("GIF", &["gif"], &[U8], ImageFormat::Gif),
    info("ICO", &["ico"], &[U8], ImageFormat::Ico),
    info("TGA", &["tga"], &[U8], ImageFormat::Tga),
    info("QOI", &["qoi"], &[U8], ImageFormat::Qoi),
    FormatInfo {
        alpha: false,
        ..info("PPM", &["ppm", "pgm", "pbm", "pnm"], &[U8, U16], ImageFormat::Pnm)
    },
    info("DDS", &["dds"], &[], ImageFormat::Dds),
];

pub fn format_for(path: &Path) -> Option<&'static FormatInfo> {
    let e = path.extension()?.to_str()?.to_ascii_lowercase();
    FORMATS.iter().find(|f| f.ext.contains(&e.as_str()))
}
pub fn by_name(name: &str) -> Option<&'static FormatInfo> {
    FORMATS.iter().find(|f| f.name == name)
}
pub fn readable_extensions() -> Vec<&'static str> {
    FORMATS
        .iter()
        .filter(|f| f.read)
        .flat_map(|f| f.ext.iter().copied())
        .collect()
}

pub struct Loaded {
    pub raster: Raster,
    pub depth: Depth,
    pub color: ColorSpace,
    pub exif: Option<Vec<u8>>,
    pub dpi: f32,
    /// Things the user should know about how the file was read.
    pub notes: Vec<String>,
}

impl Loaded {
    pub fn into_document(self, name: &str) -> Document {
        let mut d = Document::from_raster(name, &self.raster, self.depth);
        d.color = self.color;
        d.exif = self.exif.map(Arc::new);
        d.dpi = self.dpi;
        d
    }
}

/// Decoded size limit: refuses decompression bombs while leaving room for very large photographs.
const MAX_DECODED: u64 = 8 << 30;

pub fn load(path: &Path) -> Result<Loaded, FormatError> {
    decode(&std::fs::read(path)?, format_for(path))
}

/// Size in pixels from the header alone.
pub fn dimensions(path: &Path) -> Option<(u32, u32)> {
    ImageReader::open(path)
        .ok()?
        .with_guessed_format()
        .ok()?
        .into_dimensions()
        .ok()
}

/// The same for a picture inside another file.
pub fn picture_size(data: &[u8]) -> Option<(u32, u32)> {
    let r = ImageReader::new(std::io::Cursor::new(data));
    r.with_guessed_format().ok()?.into_dimensions().ok()
}

pub fn load_bytes(data: &[u8]) -> Result<Loaded, FormatError> {
    decode(data, None)
}

fn decode(data: &[u8], by_name: Option<&FormatInfo>) -> Result<Loaded, FormatError> {
    let mut r = ImageReader::new(Cursor::new(data)).with_guessed_format()?;
    if r.format().is_none() {
        // TGA has no signature; go by the name.
        match by_name {
            Some(f) => r.set_format(f.format),
            None => return Err(FormatError::Unsupported("This file type is not supported".into())),
        }
    }
    let format = r.format();
    let mut l = Limits::no_limits();
    (l.max_image_width, l.max_image_height, l.max_alloc) = (Some(MAX_EDGE), Some(MAX_EDGE), Some(MAX_DECODED));
    r.limits(l);
    let mut d = r.into_decoder()?;
    let mut notes = Vec::new();
    let mut icc = d.icc_profile().unwrap_or_default();
    if format == Some(ImageFormat::Tiff) && icc.is_none() {
        // The size limit set above also hides the profiles of small pictures in image 0.25.10; ask without it.
        icc = tiff::TiffDecoder::new(Cursor::new(data))
            .and_then(|mut d| d.icc_profile())
            .unwrap_or_default();
    }
    if let Some(Err(why)) = icc.as_deref().map(color::usable_rgb) {
        notes.push(format!("Read as sRGB, because {why}."));
        icc = None;
    }
    let mut exif = d.exif_metadata().unwrap_or_default();
    let mut turn = d.orientation().unwrap_or(image::metadata::Orientation::NoTransforms);
    if let Some(e) = &mut exif
        && let Some(o) = image::metadata::Orientation::remove_from_exif_chunk(e)
    {
        turn = o;
    }
    let mut img = DynamicImage::from_decoder(d)?;
    img.apply_orientation(turn);
    let depth = match img.color() {
        image::ColorType::L16 | image::ColorType::La16 | image::ColorType::Rgb16 | image::ColorType::Rgba16 => U16,
        image::ColorType::Rgb32F | image::ColorType::Rgba32F => F32,
        _ => U8,
    };
    let color = match (depth, icc) {
        (F32, None) => ColorSpace::LinearSrgb,
        (F32, Some(_)) => {
            notes.push("The profile of this 32-bit image was not used; it is treated as linear sRGB.".into());
            ColorSpace::LinearSrgb
        }
        (_, Some(p)) => ColorSpace::Icc(Arc::new(p)),
        _ => ColorSpace::Srgb,
    };
    if format == Some(ImageFormat::Gif) {
        notes.push("Only the first frame of an animation is opened.".into());
    }
    let (width, height) = (img.width(), img.height());
    let data: Vec<[f32; 4]> = match depth {
        U8 => img
            .into_rgba8()
            .pixels()
            .map(|p| p.0.map(|v| v as f32 / 255.0))
            .collect(),
        U16 => img
            .into_rgba16()
            .pixels()
            .map(|p| p.0.map(|v| v as f32 / 65535.0))
            .collect(),
        F32 => img
            .into_rgba32f()
            .pixels()
            .map(|p| p.0.map(|v| if v.is_finite() { v } else { 0.0 }))
            .collect(),
    };
    let dpi = exif.as_deref().and_then(exif_info::dpi).unwrap_or(72.0);
    Ok(Loaded {
        raster: Raster { width, height, data },
        depth,
        color,
        exif,
        dpi,
        notes,
    })
}

#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
#[serde(default)]
pub struct ExportOptions {
    pub format: String,
    pub depth: Depth,
    pub quality: u8,
    /// Longest edge, or `None` for full size.
    pub long_edge: Option<u32>,
    /// `None` keeps the document's own profile.
    pub profile: Option<Named>,
    pub intent: Rendering,
    pub embed_profile: bool,
    pub metadata: bool,
    /// Shown behind transparency where the format has none.
    pub matte: [f32; 3],
}

impl Default for ExportOptions {
    fn default() -> Self {
        Self {
            format: "PNG".into(),
            depth: U8,
            quality: 90,
            long_edge: None,
            profile: Some(Named::Srgb),
            intent: Rendering::RelativeColorimetric,
            embed_profile: true,
            metadata: true,
            matte: [1.0; 3],
        }
    }
}

impl ExportOptions {
    pub fn info(&self) -> Result<&'static FormatInfo, FormatError> {
        by_name(&self.format)
            .filter(|f| !f.write.is_empty())
            .ok_or_else(|| FormatError::Unsupported(format!("Writing {} is not supported", self.format)))
    }
    /// The depth that will really be written: the requested one, or the nearest the format has.
    pub fn actual_depth(&self, f: &FormatInfo) -> Depth {
        if f.write.contains(&self.depth) {
            self.depth
        } else {
            *f.write.last().unwrap_or(&U8)
        }
    }
    /// Starting points, all original to this application.
    pub fn presets() -> Vec<(&'static str, ExportOptions)> {
        let d = ExportOptions::default;
        let jpeg = |quality, long_edge| ExportOptions {
            format: "JPEG".into(),
            quality,
            long_edge,
            ..d()
        };
        vec![
            ("High-quality JPEG", jpeg(95, None)),
            (
                "Web image, 2048 px",
                ExportOptions {
                    metadata: false,
                    ..jpeg(82, Some(2048))
                },
            ),
            (
                "Social media, 1080 px",
                ExportOptions {
                    metadata: false,
                    ..jpeg(88, Some(1080))
                },
            ),
            ("Wallpaper, 3840 px", jpeg(92, Some(3840))),
            (
                "Thumbnail, 320 px",
                ExportOptions {
                    metadata: false,
                    ..jpeg(75, Some(320))
                },
            ),
            ("Transparent graphic (PNG)", d()),
            (
                "Print (16-bit TIFF, Adobe RGB)",
                ExportOptions {
                    format: "TIFF".into(),
                    depth: U16,
                    profile: Some(Named::AdobeRgb),
                    ..d()
                },
            ),
            (
                "Lossless archive (16-bit PNG, own profile)",
                ExportOptions {
                    depth: U16,
                    profile: None,
                    ..d()
                },
            ),
            (
                "Compositing (OpenEXR, linear)",
                ExportOptions {
                    format: "OpenEXR".into(),
                    depth: F32,
                    profile: Some(Named::LinearSrgb),
                    ..d()
                },
            ),
        ]
    }
}

/// Everything that would be lost, in words for the export dialog.
pub fn warnings(doc: &Document, o: &ExportOptions) -> Vec<String> {
    let Ok(f) = o.info() else {
        return vec![format!("Writing {} is not supported.", o.format)];
    };
    let mut w = Vec::new();
    let depth = o.actual_depth(f);
    if doc.layers.len() > 1 {
        w.push("Layers are merged. Save the project to keep them.".into());
    }
    if depth != o.depth {
        w.push(format!("{} is written as {}.", f.name, depth.label()));
    }
    if (doc.depth, depth) == (U16, U8) || (doc.depth == F32 && depth != F32) {
        w.push(format!(
            "Tones are reduced from {} to {}.",
            doc.depth.label(),
            depth.label()
        ));
    }
    if doc.depth == F32 && depth != F32 {
        w.push("Values brighter than white are clipped.".into());
    }
    if !f.alpha {
        w.push(format!(
            "{} has no transparency; it is filled with the matte colour.",
            f.name
        ));
    }
    if !f.icc && depth != F32 && o.profile != Some(Named::Srgb) {
        w.push(format!(
            "{} cannot carry a colour profile. Choose sRGB so other programs show it correctly.",
            f.name
        ));
    }
    if o.metadata && doc.exif.is_some() && !f.exif {
        w.push(format!("Camera metadata cannot be written to {} files.", f.name));
    }
    if f.name == "GIF" {
        w.push("GIF is limited to 256 colours.".into());
    }
    w
}

/// Flatten and convert to the pixels that will be written.
pub fn render(doc: &Document, o: &ExportOptions) -> Result<(Raster, ColorSpace), FormatError> {
    let mut doc = doc.clone();
    yarumi_document::effects::refresh(&mut doc);
    prepare(flatten(&doc), &doc.color, o)
}

/// Resize and colour-convert a finished picture according to the options.
pub fn prepare(mut r: Raster, from: &ColorSpace, o: &ExportOptions) -> Result<(Raster, ColorSpace), FormatError> {
    if let Some(edge) = o.long_edge {
        let long = r.width.max(r.height);
        if edge > 0 && edge < long {
            let k = |v: u32| ((v as u64 * edge as u64 + long as u64 / 2) / long as u64).max(1) as u32;
            r = yarumi_document::transform::resize(&r, k(r.width), k(r.height));
        }
    }
    let f = o.info()?;
    let to = if o.actual_depth(f) == F32 {
        ColorSpace::LinearSrgb
    } else {
        match o.profile {
            Some(n) => n.space()?,
            // Float documents are linear; integer files of that would look black.
            None if *from == ColorSpace::LinearSrgb => ColorSpace::Srgb,
            None => from.clone(),
        }
    };
    Converter::new(from, &to, o.intent)?.pixels(&mut r.data);
    if !f.alpha {
        for p in &mut r.data {
            let a = p[3];
            (0..3).for_each(|i| p[i] = p[i] * a + o.matte[i] * (1.0 - a));
            p[3] = 1.0;
        }
    }
    Ok((r, to))
}

/// Encode a prepared picture.
/// One icon file holding pictures of several sizes, each at most 256 pixels.
pub fn icon(sizes: &[Raster]) -> Result<Vec<u8>, FormatError> {
    let mut all = Vec::new();
    for r in sizes {
        if r.width > 256 || r.height > 256 {
            return Err(FormatError::Unsupported(
                "Icons can be at most 256 pixels wide and high".into(),
            ));
        }
        let px: Vec<u8> = r
            .data
            .iter()
            .flatten()
            .map(|v| (v.clamp(0.0, 1.0) * 255.0).round() as u8)
            .collect();
        all.push(ico::IcoFrame::as_png(
            &px,
            r.width,
            r.height,
            image::ExtendedColorType::Rgba8,
        )?);
    }
    let mut out = Vec::new();
    ico::IcoEncoder::new(&mut out).encode_images(&all)?;
    Ok(out)
}

pub fn encode(
    r: &Raster,
    space: &ColorSpace,
    exif: Option<&[u8]>,
    dpi: f32,
    o: &ExportOptions,
) -> Result<Vec<u8>, FormatError> {
    let f = o.info()?;
    let depth = o.actual_depth(f);
    let (w, h) = (r.width, r.height);
    let n = if f.alpha { 4 } else { 3 };
    let flat = || r.data.iter().flat_map(|p| p[..n].iter().copied());
    let buf: Vec<u8> = match depth {
        U8 => flat().map(|v| (v.clamp(0.0, 1.0) * 255.0 + 0.5) as u8).collect(),
        U16 => flat()
            .flat_map(|v| ((v.clamp(0.0, 1.0) * 65535.0 + 0.5) as u16).to_ne_bytes())
            .collect(),
        F32 => flat().flat_map(f32::to_ne_bytes).collect(),
    };
    let ct = match (depth, n) {
        (U8, 4) => Ct::Rgba8,
        (U8, _) => Ct::Rgb8,
        (U16, 4) => Ct::Rgba16,
        (U16, _) => Ct::Rgb16,
        (F32, 4) => Ct::Rgba32F,
        (F32, _) => Ct::Rgb32F,
    };
    let icc = if f.icc && o.embed_profile && depth != F32 {
        Some(color::profile_of(space)?.icc().map_err(ColorError::from)?)
    } else {
        None
    };
    let exif = exif.filter(|_| f.exif && o.metadata).map(<[u8]>::to_vec);
    let mut out = Cursor::new(Vec::new());
    fn go(
        mut e: impl ImageEncoder,
        icc: Option<Vec<u8>>,
        exif: Option<Vec<u8>>,
        buf: &[u8],
        w: u32,
        h: u32,
        ct: Ct,
    ) -> Result<(), FormatError> {
        // Only formats registered as supporting them get this far with a profile or metadata.
        let unsupported = |e: image::error::UnsupportedError| FormatError::Codec(image::ImageError::Unsupported(e));
        if let Some(p) = icc {
            e.set_icc_profile(p).map_err(unsupported)?;
        }
        if let Some(x) = exif {
            e.set_exif_metadata(x).map_err(unsupported)?;
        }
        Ok(e.write_image(buf, w, h, ct)?)
    }
    let dst = &mut out;
    match f.format {
        ImageFormat::Png => {
            let e = png::PngEncoder::new_with_quality(dst, png::CompressionType::Default, png::FilterType::Adaptive);
            go(e, icc, exif, &buf, w, h, ct)?;
        }
        ImageFormat::Jpeg => {
            let mut e = jpeg::JpegEncoder::new_with_quality(dst, o.quality.clamp(1, 100));
            e.set_pixel_density(jpeg::PixelDensity::dpi(dpi.round().clamp(1.0, 65535.0) as u16));
            go(e, icc, exif, &buf, w, h, ct)?;
        }
        ImageFormat::Tiff => go(tiff::TiffEncoder::new(dst), icc, exif, &buf, w, h, ct)?,
        ImageFormat::WebP => go(webp::WebPEncoder::new_lossless(dst), icc, exif, &buf, w, h, ct)?,
        ImageFormat::OpenExr => go(openexr::OpenExrEncoder::new(dst), icc, exif, &buf, w, h, ct)?,
        ImageFormat::Hdr => go(hdr::HdrEncoder::new(dst), icc, exif, &buf, w, h, ct)?,
        ImageFormat::Bmp => go(bmp::BmpEncoder::new(dst), icc, exif, &buf, w, h, ct)?,
        ImageFormat::Gif => gif::GifEncoder::new(dst).encode(&buf, w, h, ct)?,
        ImageFormat::Ico => {
            if w > 256 || h > 256 {
                return Err(FormatError::Unsupported(
                    "Icons can be at most 256 pixels wide and high".into(),
                ));
            }
            go(ico::IcoEncoder::new(dst), icc, exif, &buf, w, h, ct)?;
        }
        ImageFormat::Tga => go(tga::TgaEncoder::new(dst), icc, exif, &buf, w, h, ct)?,
        ImageFormat::Qoi => go(qoi::QoiEncoder::new(dst), icc, exif, &buf, w, h, ct)?,
        ImageFormat::Pnm => go(pnm::PnmEncoder::new(dst), icc, exif, &buf, w, h, ct)?,
        _ => return Err(FormatError::Unsupported(format!("Writing {} is not supported", f.name))),
    }
    Ok(out.into_inner())
}

/// Write through a temporary file in the same folder, so an interrupted export never leaves half a file.
pub fn write_file(path: &Path, data: &[u8], overwrite: bool) -> Result<(), FormatError> {
    let exists = || FormatError::Exists(path.display().to_string());
    if !overwrite && path.exists() {
        return Err(exists());
    }
    let dir = path
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or(Path::new("."));
    let mut t = tempfile::NamedTempFile::new_in(dir)?;
    {
        let mut b = BufWriter::new(t.as_file_mut());
        b.write_all(data)?;
        b.flush()?;
    }
    t.as_file().sync_all()?;
    if overwrite {
        t.persist(path).map_err(|e| e.error)?;
    } else {
        t.persist_noclobber(path).map_err(|e| {
            if e.error.kind() == std::io::ErrorKind::AlreadyExists {
                exists()
            } else {
                FormatError::Io(e.error)
            }
        })?;
    }
    #[cfg(unix)]
    {
        // Temporary files are private; exported ones get the usual permissions.
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o644))?;
    }
    Ok(())
}

pub fn export(doc: &Document, o: &ExportOptions, path: &Path, overwrite: bool) -> Result<(), FormatError> {
    let (r, space) = render(doc, o)?;
    let data = encode(&r, &space, doc.exif.as_ref().map(|e| e.as_slice()), doc.dpi, o)?;
    write_file(path, &data, overwrite)
}

/// A small sRGB picture for lists.
pub fn thumbnail(r: &Raster, color: &ColorSpace, edge: u32) -> Result<(u32, u32, Vec<u8>), FormatError> {
    let o = ExportOptions {
        long_edge: Some(edge),
        format: "PNG".into(),
        ..Default::default()
    };
    let (r, _) = prepare(r.clone(), color, &o)?;
    let px = r
        .data
        .iter()
        .flat_map(|p| p.map(|v| (v.clamp(0.0, 1.0) * 255.0 + 0.5) as u8))
        .collect();
    Ok((r.width, r.height, px))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn picture() -> Raster {
        let mut r = Raster::new(61, 37);
        for (i, p) in r.data.iter_mut().enumerate() {
            let (x, y) = (i % 61, i / 61);
            *p = [x as f32 / 60.0, y as f32 / 36.0, 0.25, if x > 30 { 1.0 } else { 0.0 }];
            if p[3] == 0.0 {
                *p = [0.0; 4];
            }
        }
        r
    }

    /// Every claim in the registry, checked by writing and reading back.
    #[test]
    fn registry_is_true() {
        let src = picture();
        for f in FORMATS {
            for &depth in f.write {
                let o = ExportOptions {
                    format: f.name.into(),
                    depth,
                    matte: [0.0; 3],
                    quality: 100,
                    ..Default::default()
                };
                let from = if depth == F32 {
                    ColorSpace::LinearSrgb
                } else {
                    ColorSpace::Srgb
                };
                let (r, space) = prepare(src.clone(), &from, &o).unwrap();
                let bytes = encode(&r, &space, None, 72.0, &o).unwrap();
                let dir = tempfile::tempdir().unwrap();
                let path = dir.path().join(format!("a.{}", f.ext[0]));
                write_file(&path, &bytes, false).unwrap();
                let back = load(&path).unwrap_or_else(|e| panic!("{} {depth:?}: {e}", f.name));
                assert_eq!(back.depth, depth, "{}", f.name);
                assert_eq!((back.raster.width, back.raster.height), (61, 37), "{}", f.name);
                let tol = match f.name {
                    "JPEG" => 0.06,
                    // 2257 colours squeezed into a 256-colour palette.
                    "GIF" => 0.16,
                    "Radiance HDR" => 0.01,
                    _ if depth == U8 => 0.5 / 255.0 + 1e-4,
                    _ => 1e-4,
                };
                for (i, (a, b)) in r.data.iter().zip(&back.raster.data).enumerate() {
                    let ok = (0..4).all(|k| (a[k] - b[k]).abs() <= tol) || (a[3] == 0.0 && b[3] == 0.0);
                    assert!(ok, "{} {depth:?} pixel {i}: {a:?} vs {b:?}", f.name);
                }
                assert_eq!(
                    matches!(back.color, ColorSpace::Icc(_)),
                    f.icc && depth != F32,
                    "{}",
                    f.name
                );
            }
        }
    }

    #[test]
    fn never_overwrites_unless_told() {
        let dir = tempfile::tempdir().unwrap();
        let p = dir.path().join("a.png");
        let d = Document::from_raster("x", &picture(), U8);
        export(&d, &ExportOptions::default(), &p, false).unwrap();
        let before = std::fs::read(&p).unwrap();
        assert!(matches!(
            export(&d, &ExportOptions::default(), &p, false),
            Err(FormatError::Exists(_))
        ));
        assert_eq!(std::fs::read(&p).unwrap(), before);
        export(&d, &ExportOptions::default(), &p, true).unwrap();
        assert_eq!(
            std::fs::read_dir(dir.path()).unwrap().count(),
            1,
            "no temporary files left"
        );
    }

    #[test]
    fn profiles_convert_pixels_and_round_trip() {
        let mut d = Document::from_raster("x", &picture(), U16);
        d.color = Named::AdobeRgb.space().unwrap();
        let o = ExportOptions {
            depth: U16,
            ..Default::default()
        };
        let (r, _) = render(&d, &o).unwrap();
        let src = flatten(&d);
        let i = 36 * 61 + 40;
        assert!((r.data[i][1] - src.data[i][1]).abs() > 0.001 || (r.data[i][0] - src.data[i][0]).abs() > 0.01);
        let (r, s) = render(
            &d,
            &ExportOptions {
                profile: None,
                ..o.clone()
            },
        )
        .unwrap();
        assert_eq!((r, &s), (src, &d.color));
        assert!(
            warnings(
                &d,
                &ExportOptions {
                    format: "JPEG".into(),
                    ..o
                }
            )
            .len()
                >= 3
        );
    }

    #[test]
    fn damaged_files_are_errors() {
        assert!(load_bytes(b"").is_err());
        assert!(load_bytes(b"\x89PNG\r\n\x1a\nrubbish").is_err());
        let o = ExportOptions::default();
        let mut b = encode(&picture(), &ColorSpace::Srgb, None, 72.0, &o).unwrap();
        b.truncate(b.len() / 2);
        assert!(load_bytes(&b).is_err());
    }
}
