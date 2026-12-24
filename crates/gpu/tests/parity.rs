//! The graphics card and the CPU must show the same picture. Skipped, with a message, where there is no usable
//! adapter; set YARUMI_REQUIRE_GPU=1 to make that a failure (CI does, using a software Vulkan driver).

use std::sync::Arc;
use yarumi_document::effects::{Effect, EffectKind, refresh};
use yarumi_document::layer::{Gradient, GradientShape};
use yarumi_document::*;
use yarumi_gpu::software::SoftwareCanvas;
use yarumi_gpu::view::DisplayLut;
use yarumi_gpu::{Gpu, GpuCanvas, View};

fn canvas() -> Option<GpuCanvas> {
    match Gpu::open(None, true) {
        Ok(g) => {
            eprintln!("testing on {}", g.label());
            Some(GpuCanvas::new(g))
        }
        Err(e) if std::env::var_os("YARUMI_REQUIRE_GPU").is_some() => panic!("{e}"),
        Err(e) => {
            eprintln!("SKIPPED: {e}");
            None
        }
    }
}

fn compare(g: &mut GpuCanvas, d: &Document, v: &View, tolerance: i32, what: &str) {
    let lut = DisplayLut::identity(d.color == ColorSpace::LinearSrgb);
    let d = Arc::new(d.clone());
    g.set_document(&d);
    let (t, done) = g.render(v, &lut, None);
    assert!(done);
    let a = g.read(&t);
    let mut s = SoftwareCanvas::default();
    s.set_document(&d);
    let (b, _) = s.render(v, &lut, None);
    assert_eq!(a.len(), b.len());
    let worst = a
        .iter()
        .zip(&b)
        .map(|(a, b)| (*a as i32 - *b as i32).abs())
        .max()
        .unwrap_or(0);
    let off = a
        .iter()
        .zip(&b)
        .filter(|(a, b)| (**a as i32 - **b as i32).abs() > tolerance)
        .count();
    // Pixels exactly on a tile, threshold or outline boundary may round differently.
    assert!(
        off * 500 <= a.len(),
        "{what}: {off} of {} values differ by more than {tolerance}, worst {worst}",
        a.len()
    );
}

fn base(depth: Depth) -> Document {
    let mut r = Raster::new(400, 300);
    for (i, p) in r.data.iter_mut().enumerate() {
        let (x, y) = ((i % 400) as f32 / 399.0, (i / 400) as f32 / 299.0);
        *p = [x, y, (x * 7.0).sin() * 0.5 + 0.5, if y < 0.8 { 1.0 } else { 1.0 - x }];
    }
    Document::from_raster("base", &r, depth)
}
fn view() -> View {
    View {
        width: 400,
        height: 300,
        center: (200.0, 150.0),
        ..Default::default()
    }
}

#[test]
fn gpu_matches_cpu() {
    let Some(mut g) = canvas() else { return };

    for &m in BlendMode::ALL {
        for depth in [Depth::U8, Depth::F32] {
            let mut d = base(depth);
            let mut l = Layer::new(
                "g",
                LayerKind::Gradient(Gradient {
                    shape: GradientShape::Linear,
                    from: [50.0, 0.0],
                    to: [300.0, 200.0],
                    start: [0.9, 0.2, 0.1, 1.0],
                    end: [0.0, 0.4, 1.0, 0.3],
                }),
            );
            l.blend = m;
            d.push(l);
            // Hue-type modes switch branches at near-grey pixels, where 16-bit float buffers round differently.
            compare(&mut g, &d, &view(), 2, &format!("{m:?} {depth:?}"));
        }
    }

    for &k in AdjustKind::ALL {
        let mut d = base(Depth::U16);
        let mut a = Adjustment::new(k);
        for (i, (v, s)) in a.params.iter_mut().zip(k.params()).enumerate() {
            *v = s.default + (s.max - s.default) * [0.3, 0.5, 0.2][i % 3];
        }
        if k == AdjustKind::Curves {
            a.curves[0] = vec![[0.0, 0.1], [0.4, 0.3], [1.0, 0.9]];
            a.curves[2] = vec![[0.0, 0.0], [0.5, 0.7], [1.0, 1.0]];
        }
        if k == AdjustKind::Lut {
            let data = (0..27)
                .map(|i| [(i / 9) as f32 / 2.0, (i % 3) as f32 / 2.0, (i / 3 % 3) as f32 / 2.0])
                .collect();
            a.cube = Some(Arc::new(adjust::Cube {
                name: "t".into(),
                size: 3,
                data,
            }));
        }
        d.push(Layer::new("a", LayerKind::Adjustment(a)));
        compare(&mut g, &d, &view(), 2, &format!("{k:?}"));
    }
}

#[test]
fn structure_views_and_updates_match() {
    let Some(mut g) = canvas() else { return };
    let mut d = base(Depth::U8);
    let mut spot = Layer::new(
        "spot",
        LayerKind::Raster(TileMap::generate(Depth::U8, Rect::new(0, 0, 300, 280), |x, y| {
            [(x % 32) as f32 / 31.0, (y % 32) as f32 / 31.0, 0.2, 0.8]
        })),
    );
    spot.offset = (-37, 91);
    spot.mask = Some(Mask {
        plane: Plane::generate(Rect::new(20, 20, 270, 250), |x, _| x as f32 / 300.0),
        enabled: true,
        density: 0.8,
    });
    let mut clip = Layer::new("clip", LayerKind::Fill([0.2, 1.0, 0.3, 0.7]));
    clip.clip = true;
    clip.blend = BlendMode::Multiply;
    let mut group = Layer::new("group", LayerKind::Group(vec![Arc::new(spot), Arc::new(clip)]));
    group.opacity = 0.7;
    group.blend = BlendMode::Screen;
    group.mask = Some(Mask::new(Plane::generate(Rect::new(0, 0, 200, 300), |_, _| 1.0)));
    let gid = d.push(group);
    let mut inv = Layer::new("inv", LayerKind::Adjustment(Adjustment::new(AdjustKind::Invert)));
    inv.opacity = 0.5;
    d.push(inv);
    let mut styled = Layer::new(
        "styled",
        LayerKind::Raster(TileMap::generate(Depth::U8, Rect::new(150, 100, 250, 200), |_, _| {
            [1.0, 0.5, 0.0, 1.0]
        })),
    );
    styled.effects.push(Effect::new(EffectKind::DropShadow));
    d.push(styled);
    refresh(&mut d);
    d.selection = Some(Plane::generate(Rect::new(60, 60, 200, 180), |_, _| 1.0));

    let views = [
        ("actual size", view()),
        ("reduced", View { zoom: 0.21, ..view() }),
        (
            "slightly reduced",
            View {
                zoom: 0.7,
                center: (180.3, 140.8),
                ..view()
            },
        ),
        (
            "magnified",
            View {
                zoom: 5.0,
                center: (256.0, 150.0),
                ..view()
            },
        ),
        (
            "rotated",
            View {
                zoom: 1.4,
                angle: 30.0,
                ..view()
            },
        ),
        (
            "tools",
            View {
                zoom: 0.9,
                center: (200.13, 150.07),
                grid: Some(50.0),
                clipping: true,
                quick_mask: true,
                ..view()
            },
        ),
    ];
    for (n, v) in &views {
        compare(&mut g, &d, v, 2, n);
    }
    // Change one tile: the picture must follow, and only that tile may be composited again.
    let mut e = Editor::new(d, "t");
    compare(&mut g, e.doc(), &view(), 2, "before edit");
    let area = Plane::generate(Rect::new(300, 20, 320, 40), |_, _| 1.0);
    let t = edit::fill_pixels(e.doc(), 1, &area, |_, _| [1.0, 0.0, 1.0, 1.0]).unwrap();
    e.execute(Command::SetPixels {
        id: 1,
        name: "fill",
        tiles: t,
    })
    .unwrap();
    compare(&mut g, e.doc(), &view(), 2, "after edit");
    assert_eq!(g.stats.tiles_composited, 1);
    assert_eq!(g.stats.uploads, 1);
    e.execute(Command::SetVisible(gid, false)).unwrap();
    compare(&mut g, e.doc(), &view(), 2, "hidden group");
}
