//! Combining several photos: HDR, panorama, focus stacking, averaging.

use crate::jobs::Progress;
use crate::params as p;
use crate::state::App;
use std::path::PathBuf;
use yarumi_develop::Photo;
use yarumi_document::{ColorSpace, Depth, Document, Raster};
use yarumi_formats::exif_info::PhotoInfo;
use yarumi_merge::{Projection, Watch};

#[derive(Clone)]
enum How {
    Hdr { deghost: f32 },
    Panorama { cylinder: bool, crop: bool },
    Focus { radius: f32 },
    Average,
}

/// Light that reached the sensor, relative to other shots: time × ISO / aperture².
fn exposure(i: &PhotoInfo) -> Option<f64> {
    let (t, iso) = (i.shutter? as f64, i.iso? as f64);
    let f = i.aperture.map_or(1.0, |a| a as f64);
    (t > 0.0 && iso > 0.0 && f > 0.0).then(|| t * iso / (f * f))
}

fn run(files: &[PathBuf], how: &How, align: bool, w: &Progress) -> Result<Document, String> {
    let (mut v, mut light) = (Vec::new(), Vec::new());
    for (i, f) in files.iter().enumerate() {
        let x = Photo::open(f).map_err(|e| format!("{}: {e}", f.display()))?;
        light.push(exposure(&x.info));
        let alpha = |i: usize| x.alpha.as_ref().map_or(1.0, |a| a[i]);
        let data = x
            .data
            .iter()
            .enumerate()
            .map(|(i, c)| [c[0], c[1], c[2], alpha(i)])
            .collect();
        v.push(Raster {
            width: x.width,
            height: x.height,
            data,
        });
        w.set(0.4 * (i + 1) as f32 / files.len() as f32);
        if w.stopped() {
            return Err("Stopped".into());
        }
    }
    let step = |v: f32| w.set(0.4 + v * 0.6);
    let watch = Watch {
        stop: &w.stop,
        step: &step,
    };
    let r = match how {
        How::Hdr { deghost } => yarumi_merge::hdr(v, &light, align, *deghost, &watch),
        How::Focus { radius } => yarumi_merge::focus(v, align, *radius, &watch),
        How::Average => yarumi_merge::average(v, align, &watch),
        How::Panorama { cylinder, crop } => {
            let kind = if *cylinder {
                Projection::Cylinder
            } else {
                Projection::Flat
            };
            yarumi_merge::panorama(v, kind, None, *crop, &watch)
        }
    }?;
    let mut d = Document::from_raster("Merged", &r, Depth::F32);
    d.color = ColorSpace::LinearSrgb;
    Ok(d)
}

impl App {
    pub fn merge_command(&mut self, kind: &str) {
        let kind = kind.to_string();
        let e = crate::files::picture_extensions();
        let e: Vec<&str> = e.iter().map(String::as_str).collect();
        self.pick_files(
            "Choose the photos to combine",
            &[("Pictures", &e)],
            true,
            move |a, f| a.merge(&kind, f),
        );
    }

    pub fn merge(&mut self, kind: &str, mut files: Vec<PathBuf>) {
        if files.len() < 2 {
            return self.fail("Choose at least two photos");
        }
        files.sort();
        let (title, about) = match kind {
            "hdr" => (
                "Merge exposures to HDR",
                "Shots of the same scene with different exposure become one picture that holds all its light.",
            ),
            "panorama" => (
                "Stitch a panorama",
                "Neighbouring shots should overlap by a quarter or more.",
            ),
            "focus" => (
                "Stack for focus",
                "Each part of the picture comes from the shot in which it is sharpest.",
            ),
            _ => (
                "Average against noise",
                "Same-exposure shots are averaged; things that moved in one of them are left out.",
            ),
        };
        let names: Vec<String> = files.iter().take(8).map(|f| crate::files::stem(f)).collect();
        let more = if files.len() > 8 {
            format!(" and {} more", files.len() - 8)
        } else {
            String::new()
        };
        let mut v = vec![
            p::note(about),
            p::note(&format!("{} photos: {}{more}", files.len(), names.join(", "))),
        ];
        if kind != "panorama" {
            v.push(p::toggle("align", "Line them up (hand-held shots)", true));
        }
        match kind {
            "hdr" => v.push(p::slider("ghost", "Suppress moving things", 50.0, 0.0, 100.0, 50.0, 0)),
            "panorama" => {
                v.push(p::choice(
                    "shape",
                    "Projection",
                    ["Cylinder, for wide views", "Flat, keeps lines straight"],
                    0,
                ));
                v.push(p::toggle("crop", "Crop to the filled part", true));
            }
            "focus" => v.push(p::slider("radius", "Detail size", 4.0, 1.0, 20.0, 4.0, 1)),
            _ => {}
        }
        v.push(p::note(
            "The result is a new document with 32 bits per channel in linear light. The photos stay as they are.",
        ));
        let kind = kind.to_string();
        self.ask(title, "Combine", v, move |a, v| {
            let how = match kind.as_str() {
                "hdr" => How::Hdr { deghost: v.num("ghost") / 100.0 },
                "panorama" => How::Panorama { cylinder: v.index("shape") == 0, crop: v.on("crop") },
                "focus" => How::Focus { radius: v.num("radius") },
                _ => How::Average,
            };
            let (align, files) = (v.on("align"), files.clone());
            let name = format!("{} {}", crate::files::stem(&files[0]), kind);
            a.job("Combining photos", move |w| run(&files, &how, align, w), move |a, d| {
                a.add_doc(d, &name);
                a.set_workspace("edit");
                a.say("Combined. Bright parts beyond the screen's range are kept; an Exposure adjustment brings them back");
            });
            Ok(())
        });
    }
}

#[test]
fn brackets_merge_from_files() {
    let d = std::env::temp_dir().join(format!("yarumi-merge-{}", std::process::id()));
    std::fs::create_dir_all(&d).unwrap();
    let shot = |name: &str, k: f32| -> PathBuf {
        let data = (0..200 * 100)
            .map(|i| [((i % 200) as f32 / 200.0 * k).min(1.0), 0.2 * k, 0.1 * k, 1.0])
            .collect();
        let r = Raster {
            width: 200,
            height: 100,
            data,
        };
        let mut doc = Document::from_raster("a", &r, Depth::F32);
        doc.color = ColorSpace::LinearSrgb;
        let o = yarumi_formats::ExportOptions {
            format: "OpenEXR".into(),
            depth: Depth::F32,
            ..Default::default()
        };
        yarumi_formats::export(&doc, &o, &d.join(name), true).unwrap();
        d.join(name)
    };
    let files: [&std::path::Path; 2] = [&shot("a.exr", 1.0), &shot("b.exr", 2.0)];
    let files: Vec<PathBuf> = files.iter().map(|f| f.to_path_buf()).collect();
    let m = run(&files, &How::Hdr { deghost: 0.0 }, false, &Progress::default()).unwrap();
    let r = yarumi_document::composite::flatten(&m);
    // The merged ramp is a ramp again, without the clipping of the brighter shot.
    let at = |x: usize| r.data[50 * 200 + x][0];
    assert!((at(180) / at(60) - 3.0).abs() < 0.15, "{} {}", at(180), at(60));
    std::fs::remove_dir_all(d).unwrap();
}
