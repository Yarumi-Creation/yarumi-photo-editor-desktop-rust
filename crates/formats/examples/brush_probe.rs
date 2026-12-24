use yarumi_document::*;
fn main() {
    let all = presets::collection();
    let (w, h) = (220, 60);
    let cols = 6;
    let rows = all.len().div_ceil(cols);
    let mut o = Raster::new((cols * w) as u32, (rows * h) as u32);
    let t = std::time::Instant::now();
    for (i, p) in all.iter().enumerate() {
        let r = presets::preview(p, w as u32, h as u32, [0.12, 0.2, 0.55], [0.97; 3]);
        for y in 0..h {
            for x in 0..w {
                o.data[((i / cols) * h + y) * cols * w + (i % cols) * w + x] = r.data[y * w + x];
            }
        }
    }
    eprintln!("{} brushes {:?}", all.len(), t.elapsed());
    let d = Document::from_raster("x", &o, Depth::U8);
    let _ = std::fs::remove_file("target/brushes.png");
    yarumi_formats::export(
        &d,
        &yarumi_formats::ExportOptions {
            format: "PNG".into(),
            depth: Depth::U8,
            ..Default::default()
        },
        std::path::Path::new("target/brushes.png"),
        true,
    )
    .unwrap();
}
