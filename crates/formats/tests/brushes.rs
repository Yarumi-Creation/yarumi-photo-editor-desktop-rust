//! Every brush of the collection, drawn and compared with `fixtures/brushes.png`.
//!
//! After an intended change, run `YARUMI_UPDATE_FIXTURES=1 cargo test -p yarumi-formats --test brushes`, look at the new sheet,
//! and commit it.

use yarumi_document::{Depth, Document, Raster, presets};

const W: usize = 160;
const H: usize = 44;
const ACROSS: usize = 6;

#[test]
fn brushes_look_as_they_did() {
    let all = presets::collection();
    let rows = all.len().div_ceil(ACROSS);
    let mut sheet = Raster::new((ACROSS * W) as u32, (rows * H) as u32);
    let place = |i: usize, x: usize, y: usize| (i / ACROSS * H + y) * ACROSS * W + i % ACROSS * W + x;
    for (i, p) in all.iter().enumerate() {
        let r = presets::preview(p, W as u32, H as u32, [0.12, 0.2, 0.55], [0.97; 3]);
        for (k, px) in r.data.iter().enumerate() {
            sheet.data[place(i, k % W, k / W)] = *px;
        }
    }
    let file = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/brushes.png");
    if std::env::var_os("YARUMI_UPDATE_FIXTURES").is_some() {
        let d = Document::from_raster("brushes", &sheet, Depth::U8);
        let o = yarumi_formats::ExportOptions {
            format: "PNG".into(),
            depth: Depth::U8,
            ..Default::default()
        };
        std::fs::create_dir_all(file.parent().unwrap()).unwrap();
        let _ = std::fs::remove_file(&file);
        yarumi_formats::export(&d, &o, &file, true).unwrap();
    }
    let was = yarumi_formats::load(&file).unwrap().raster;
    assert_eq!(
        (was.width, was.height),
        (sheet.width, sheet.height),
        "the collection changed"
    );
    // Systems differ a little in sine and power; a changed brush differs far more.
    let bad: Vec<String> = all
        .iter()
        .enumerate()
        .filter_map(|(i, p)| {
            let sum: f32 = (0..W * H)
                .map(|k| place(i, k % W, k / W))
                .map(|k| (0..3).map(|c| (sheet.data[k][c] - was.data[k][c]).abs()).sum::<f32>())
                .sum();
            let mean = sum / (W * H * 3) as f32;
            (mean > 0.01).then(|| format!("{} {mean:.4}", p.name))
        })
        .collect();
    assert!(bad.is_empty(), "{bad:?}");
}
