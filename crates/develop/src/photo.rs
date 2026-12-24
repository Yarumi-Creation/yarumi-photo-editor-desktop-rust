//! Opening photographs: camera RAW through `rawler`, everything else through `yarumi-formats`. The result is
//! scene-linear with sRGB primaries, not clipped at white.

use rawler::decoders::{Orientation, RawDecodeParams, supported_extensions};
use rawler::imgop::develop::{Intermediate, ProcessingStep, RawDevelop};
use rawler::imgop::xyz::Illuminant;
use rawler::rawsource::RawSource;
use rayon::prelude::*;
use std::path::Path;
use std::sync::Arc;
use yarumi_document::{ColorSpace, Raster};
use yarumi_formats::color::{Converter, Rendering};
use yarumi_formats::exif_info::{self, PhotoInfo};

#[derive(Debug, thiserror::Error)]
pub enum PhotoError {
    #[error("{0}")]
    Io(#[from] std::io::Error),
    #[error("{0}")]
    Format(#[from] yarumi_formats::FormatError),
    #[error("This RAW file could not be decoded: {0}")]
    Raw(String),
}

#[derive(Clone)]
pub struct Photo {
    pub width: u32,
    pub height: u32,
    pub data: Arc<Vec<[f32; 3]>>,
    /// Transparency of non-RAW pictures, if any.
    pub alpha: Option<Arc<Vec<f32>>>,
    pub raw: bool,
    /// 1 at full size; smaller for previews.
    pub scale: f32,
    pub info: PhotoInfo,
    pub exif: Option<Vec<u8>>,
}

pub fn raw_extensions() -> Vec<String> {
    supported_extensions()
        .iter()
        .map(|e| e.to_lowercase())
        .filter(|e| !["tif", "tiff"].contains(&e.as_str()))
        .collect()
}

pub fn is_raw(path: &Path) -> bool {
    path.extension()
        .is_some_and(|e| raw_extensions().contains(&e.to_string_lossy().to_lowercase()))
}

/// The decoder library stops with a panic on some unusual files; turn that into an error.
fn guarded<T>(f: impl FnOnce() -> Result<T, String>) -> Result<T, PhotoError> {
    std::panic::catch_unwind(std::panic::AssertUnwindSafe(f))
        .unwrap_or_else(|_| Err("the file uses something the decoder does not handle".into()))
        .map_err(PhotoError::Raw)
}

type M3 = [[f32; 3]; 3];
fn mul(a: M3, b: M3) -> M3 {
    std::array::from_fn(|i| std::array::from_fn(|j| (0..3).map(|k| a[i][k] * b[k][j]).sum()))
}
pub(crate) fn invert(m: M3) -> Option<M3> {
    let c = |a: usize, b: usize, i: usize, j: usize| m[a][i] * m[b][j] - m[a][j] * m[b][i];
    let det = m[0][0] * c(1, 2, 1, 2) - m[0][1] * c(1, 2, 0, 2) + m[0][2] * c(1, 2, 0, 1);
    (det.abs() > 1e-9).then(|| {
        [
            [c(1, 2, 1, 2) / det, -c(0, 2, 1, 2) / det, c(0, 1, 1, 2) / det],
            [-c(1, 2, 0, 2) / det, c(0, 2, 0, 2) / det, -c(0, 1, 0, 2) / det],
            [c(1, 2, 0, 1) / det, -c(0, 2, 0, 1) / det, c(0, 1, 0, 1) / det],
        ]
    })
}
const SRGB_TO_XYZ: M3 = [
    [0.412_456_4, 0.357_576_1, 0.180_437_5],
    [0.212_672_9, 0.715_152_2, 0.072_175],
    [0.019_333_9, 0.119_192, 0.950_304_1],
];

fn rational(r: &rawler::formats::tiff::Rational) -> Option<f64> {
    (r.d != 0).then_some(r.n as f64 / r.d as f64)
}

fn raw_info(md: &rawler::decoders::RawMetadata) -> PhotoInfo {
    let e = &md.exif;
    PhotoInfo {
        make: Some(md.make.clone()),
        model: Some(md.model.clone()),
        lens: md
            .lens
            .as_ref()
            .map(|l| l.lens_model.clone())
            .or_else(|| e.lens_model.clone()),
        iso: e.iso_speed_ratings.map(u32::from).or(e.iso_speed),
        aperture: e.fnumber.as_ref().and_then(rational),
        shutter: e.exposure_time.as_ref().and_then(rational),
        focal: e.focal_length.as_ref().and_then(rational),
        taken: e.date_time_original.as_deref().and_then(exif_info::date),
        ..Default::default()
    }
}

/// Camera facts without decoding the picture.
pub fn read_info(path: &Path) -> Option<PhotoInfo> {
    if is_raw(path) {
        return guarded(|| {
            let src = RawSource::new(path).map_err(|e| e.to_string())?;
            let d = rawler::get_decoder(&src).map_err(|e| e.to_string())?;
            Ok(raw_info(
                &d.raw_metadata(&src, &RawDecodeParams::default())
                    .map_err(|e| e.to_string())?,
            ))
        })
        .ok();
    }
    exif_info::from_file(path)
}

/// The preview a camera stores in its RAW files, turned upright; quick to show.
pub fn embedded_preview(path: &Path) -> Option<Raster> {
    guarded(|| {
        let src = RawSource::new(path).map_err(|e| e.to_string())?;
        let d = rawler::get_decoder(&src).map_err(|e| e.to_string())?;
        let p = RawDecodeParams::default();
        let img = [
            d.preview_image(&src, &p),
            d.thumbnail_image(&src, &p),
            d.full_image(&src, &p),
        ]
        .into_iter()
        .find_map(|r| r.ok().flatten())
        .ok_or("no preview")?;
        let turn = d
            .raw_metadata(&src, &p)
            .ok()
            .and_then(|m| m.exif.orientation)
            .unwrap_or(1);
        let img = img.into_rgb8();
        let mut r = Raster::new(img.width(), img.height());
        for (o, p) in r.data.iter_mut().zip(img.pixels()) {
            *o = [p.0[0] as f32 / 255.0, p.0[1] as f32 / 255.0, p.0[2] as f32 / 255.0, 1.0];
        }
        let (w, h, data) = turned(r.data, r.width, r.height, Orientation::from_u16(turn));
        Ok(Raster {
            width: w,
            height: h,
            data,
        })
    })
    .ok()
}

fn turned<T: Copy + Send + Sync>(d: Vec<T>, w: u32, h: u32, o: Orientation) -> (u32, u32, Vec<T>) {
    use Orientation::*;
    let (w, h) = (w as usize, h as usize);
    let swap = matches!(o, Transpose | Rotate90 | Transverse | Rotate270);
    let (nw, nh) = if swap { (h, w) } else { (w, h) };
    let from = |x: usize, y: usize| match o {
        Normal | Unknown => (x, y),
        HorizontalFlip => (w - 1 - x, y),
        Rotate180 => (w - 1 - x, h - 1 - y),
        VerticalFlip => (x, h - 1 - y),
        Transpose => (y, x),
        Rotate90 => (y, h - 1 - x),
        Transverse => (w - 1 - y, h - 1 - x),
        Rotate270 => (w - 1 - y, x),
    };
    if matches!(o, Normal | Unknown) {
        return (w as u32, h as u32, d);
    }
    let out = (0..nw * nh)
        .into_par_iter()
        .map(|i| {
            let (x, y) = from(i % nw, i / nw);
            d[y * w + x]
        })
        .collect();
    (nw as u32, nh as u32, out)
}

impl Photo {
    pub fn open(path: &Path) -> Result<Self, PhotoError> {
        if is_raw(path) {
            Self::open_raw(path)
        } else {
            Self::from_loaded(yarumi_formats::load(path)?)
        }
    }

    pub fn from_loaded(l: yarumi_formats::Loaded) -> Result<Self, PhotoError> {
        let mut r = l.raster;
        if l.color != ColorSpace::LinearSrgb {
            Converter::new(&l.color, &ColorSpace::LinearSrgb, Rendering::RelativeColorimetric)
                .map_err(yarumi_formats::FormatError::from)?
                .pixels(&mut r.data);
        }
        let clear = r.data.iter().any(|p| p[3] < 1.0);
        Ok(Self {
            width: r.width,
            height: r.height,
            alpha: clear.then(|| Arc::new(r.data.iter().map(|p| p[3]).collect())),
            data: Arc::new(r.data.into_iter().map(|p| [p[0], p[1], p[2]]).collect()),
            raw: false,
            scale: 1.0,
            info: l.exif.as_deref().and_then(exif_info::from_block).unwrap_or_default(),
            exif: l.exif,
        })
    }

    fn open_raw(path: &Path) -> Result<Self, PhotoError> {
        guarded(|| {
            let e = |e: rawler::RawlerError| e.to_string();
            let src = RawSource::new(path).map_err(|e| e.to_string())?;
            let d = rawler::get_decoder(&src).map_err(e)?;
            let p = RawDecodeParams::default();
            let raw = d.raw_image(&src, &p, false).map_err(e)?;
            let info = d.raw_metadata(&src, &p).map(|m| raw_info(&m)).unwrap_or_default();
            use ProcessingStep::*;
            let steps = [Rescale, Demosaic, FujiRotate, CropActiveArea, CropDefault];
            let img = RawDevelop::new_with(&steps).develop_intermediate(&raw).map_err(e)?;
            let dim = img.dim();
            let wb = {
                let w = raw.wb_coeffs;
                if w[..3].iter().all(|v| v.is_finite() && *v > 0.0) {
                    [w[0] / w[1], 1.0, w[2] / w[1]]
                } else {
                    [1.0; 3]
                }
            };
            let data: Vec<[f32; 3]> = match img {
                Intermediate::Monochrome(m) => m.data.par_iter().map(|v| [*v; 3]).collect(),
                Intermediate::ThreeColor(c) => {
                    use Illuminant::*;
                    let m = raw
                        .color_matrix_find_first([D65, D55, D50, Daylight, D75, Flash, B, C, A])
                        .map(|(_, m)| m);
                    let to_rgb = m
                        .filter(|m| m.len() == 9)
                        .and_then(|m| {
                            let mut cam = mul(
                                std::array::from_fn(|i| std::array::from_fn(|j| m[i * 3 + j])),
                                SRGB_TO_XYZ,
                            );
                            // White stays white: every camera channel sums to one.
                            for row in &mut cam {
                                let s: f32 = row.iter().sum();
                                row.iter_mut().for_each(|v| *v /= s);
                            }
                            invert(cam)
                        })
                        .unwrap_or([[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]]);
                    c.data
                        .par_iter()
                        .map(|p| {
                            let full = p[0].max(p[1]).max(p[2]);
                            let q: [f32; 3] = std::array::from_fn(|i| p[i] * wb[i]);
                            // Past sensor saturation the ratios between channels are wrong; go to neutral there.
                            let t = ((full - 0.9) / 0.09).clamp(0.0, 1.0);
                            let top = q[0].max(q[1]).max(q[2]);
                            let q = q.map(|v| v + (top - v) * t * t);
                            std::array::from_fn(|i| (0..3).map(|j| to_rgb[i][j] * q[j]).sum())
                        })
                        .collect()
                }
                Intermediate::FourColor(_) => return Err("sensors with four colours are not supported".into()),
            };
            let (width, height, data) = turned(data, dim.w as u32, dim.h as u32, raw.orientation);
            Ok(Self {
                width,
                height,
                data: Arc::new(data),
                alpha: None,
                raw: true,
                scale: 1.0,
                info,
                exif: None,
            })
        })
    }

    /// A reduced copy for quick previews; the photo itself when it is small enough.
    pub fn proxy(&self, edge: u32) -> Self {
        let long = self.width.max(self.height);
        if long <= edge {
            return self.clone();
        }
        let k = long as f32 / edge as f32;
        let (w, h) = (
            ((self.width as f32 / k).round() as u32).max(1),
            ((self.height as f32 / k).round() as u32).max(1),
        );
        let average = |i: usize, get: &(dyn Fn(usize) -> [f32; 4] + Sync)| {
            let (x, y) = (i as u32 % w, i as u32 / w);
            let span = |v: u32, n: u32, full: u32| {
                let a = (v as u64 * full as u64 / n as u64) as u32;
                (
                    a,
                    (((v + 1) as u64 * full as u64).div_ceil(n as u64) as u32).clamp(a + 1, full),
                )
            };
            let ((x0, x1), (y0, y1)) = (span(x, w, self.width), span(y, h, self.height));
            let mut s = [0.0f32; 4];
            for y in y0..y1 {
                for x in x0..x1 {
                    let p = get((y * self.width + x) as usize);
                    (0..4).for_each(|c| s[c] += p[c]);
                }
            }
            s.map(|v| v / ((x1 - x0) * (y1 - y0)) as f32)
        };
        let n = (w * h) as usize;
        let rgb = |i: usize| {
            let p = self.data[i];
            [p[0], p[1], p[2], 0.0]
        };
        let data = (0..n)
            .into_par_iter()
            .map(|i| average(i, &rgb))
            .map(|p| [p[0], p[1], p[2]])
            .collect();
        let alpha = self.alpha.as_ref().map(|a| {
            Arc::new(
                (0..n)
                    .into_par_iter()
                    .map(|i| average(i, &|j| [a[j], 0.0, 0.0, 0.0])[0])
                    .collect(),
            )
        });
        Self {
            width: w,
            height: h,
            data: Arc::new(data),
            alpha,
            scale: self.scale / k,
            ..self.clone()
        }
    }
}
