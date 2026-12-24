//! Draws the application icon with the editor's own shape and resampling code: `cargo run -p yarumi-formats --example icon`.
//! The mark is original: a "Y" standing in a six-bladed aperture.

use std::f32::consts::PI;
use yarumi_document::{Depth, Document, Plane, Raster, Rect, select, transform};
use yarumi_formats::{ExportOptions, export};

const S: i32 = 1024;

fn rounded(x0: f32, y0: f32, x1: f32, y1: f32, r: f32) -> Vec<[f32; 2]> {
    let corners = [
        (x1 - r, y0 + r, -0.5),
        (x1 - r, y1 - r, 0.0),
        (x0 + r, y1 - r, 0.5),
        (x0 + r, y0 + r, 1.0),
    ];
    let turn = |(cx, cy, a): (f32, f32, f32)| {
        (0..=16).map(move |i| {
            let t = (a + i as f32 / 32.0) * PI;
            [cx + r * t.cos(), cy + r * t.sin()]
        })
    };
    corners.into_iter().flat_map(turn).collect()
}

fn main() {
    let canvas = Rect::new(0, 0, S, S);
    let mut img = Raster::new(S as u32, S as u32);
    let mut paint = |shape: &Plane, c: [f32; 3]| {
        for (i, p) in img.data.iter_mut().enumerate() {
            let a = shape.get(i as i32 % S, i as i32 / S);
            let out = a + p[3] * (1.0 - a);
            if a > 0.0 {
                (0..3).for_each(|k| p[k] = (c[k] * a + p[k] * p[3] * (1.0 - a)) / out);
                p[3] = out;
            }
        }
    };
    let fill = |o: Vec<[f32; 2]>| select::polygon(&[o], canvas, true);
    paint(&fill(rounded(24.0, 24.0, 1000.0, 1000.0, 220.0)), [0.23, 0.14, 0.44]);
    paint(&fill(rounded(38.0, 38.0, 986.0, 986.0, 206.0)), [0.03, 0.02, 0.06]);
    let at = |deg: f32, r: f32| [512.0 + r * deg.to_radians().cos(), 512.0 + r * deg.to_radians().sin()];
    for i in 0..6 {
        let a = i as f32 * 60.0 - 90.0;
        let k = 0.5 + 0.1 * i as f32;
        let blade = vec![
            at(a + 3.0, 372.0),
            at(a + 57.0, 372.0),
            at(a + 84.0, 236.0),
            at(a + 27.0, 236.0),
        ];
        paint(&fill(blade), [0.545 * k, 0.36 * k, 0.965 * k]);
    }
    for (a, b) in [
        ([402.0, 392.0], [512.0, 522.0]),
        ([622.0, 392.0], [512.0, 522.0]),
        ([512.0, 522.0], [512.0, 652.0]),
    ] {
        let (dx, dy): (f32, f32) = (b[0] - a[0], b[1] - a[1]);
        let turn = dy.atan2(dx);
        let w = 30.0;
        let half = |c: [f32; 2], from: f32| {
            (0..=24).map(move |i| {
                let t = from + i as f32 / 24.0 * PI;
                [c[0] + w * t.cos(), c[1] + w * t.sin()]
            })
        };
        paint(
            &fill(half(b, turn - PI / 2.0).chain(half(a, turn + PI / 2.0)).collect()),
            [0.94, 0.92, 1.0],
        );
    }
    let dir = concat!(env!("CARGO_MANIFEST_DIR"), "/../../assets/icons");
    let png = |size: u32| {
        let d = Document::from_raster("icon", &transform::resize(&img, size, size), Depth::U8);
        let path = format!("{dir}/yarumi-photo-{size}.png");
        export(&d, &ExportOptions::default(), path.as_ref(), true).unwrap();
        (size, std::fs::read(&path).unwrap(), path)
    };
    png(1024);
    let (_, _, main) = png(256);
    std::fs::copy(main, format!("{dir}/yarumi-photo.png")).unwrap();
    let mut entries: Vec<_> = [16, 24, 32, 48, 64, 128].into_iter().map(png).collect();
    entries.push(png(256));
    let mut ico = vec![0, 0, 1, 0, entries.len() as u8, 0];
    let mut at = 6 + 16 * entries.len();
    for (s, data, _) in &entries {
        ico.extend([*s as u8, *s as u8, 0, 0, 1, 0, 32, 0]); // 256 is written as 0
        ico.extend((data.len() as u32).to_le_bytes());
        ico.extend((at as u32).to_le_bytes());
        at += data.len();
    }
    for (s, data, path) in &entries {
        ico.extend(data);
        if ![48, 128, 256].contains(s) {
            std::fs::remove_file(path).unwrap();
        }
    }
    std::fs::write(format!("{dir}/yarumi-photo.ico"), ico).unwrap();
}
