use super::*;
use std::sync::Arc;
use std::sync::atomic::AtomicBool;
use yarumi_document::Raster;

fn photo() -> Photo {
    let (w, h) = (240u32, 160u32);
    let data = (0..w * h)
        .map(|i| {
            let (x, y) = ((i % w) as f32 / w as f32, (i / w) as f32 / h as f32);
            [x * x, y * 0.7, 0.1 + 0.3 * x]
        })
        .collect();
    Photo {
        width: w,
        height: h,
        data: Arc::new(data),
        alpha: None,
        raw: false,
        scale: 1.0,
        info: Default::default(),
        exif: None,
    }
}
fn go(p: &Photo, s: &Settings) -> Raster {
    render(p, s, Output::Srgb, &AtomicBool::new(false)).unwrap()
}
fn mean(r: &Raster) -> f32 {
    r.data.iter().map(|p| (p[0] + p[1] + p[2]) / 3.0).sum::<f32>() / r.data.len() as f32
}

#[test]
fn defaults_change_nothing() {
    let p = photo();
    let r = go(&p, &Settings::default());
    for (a, b) in p.data.iter().zip(&r.data) {
        for c in 0..3 {
            assert!((linear_to_srgb(a[c]) - b[c]).abs() < 1e-5);
        }
    }
}

/// Every slider must do something, and in the sensible direction where there is one.
#[test]
fn every_setting_has_an_effect() {
    let mut p = photo();
    // Noise and a hot pixel give the detail controls something to work on.
    let data = Arc::make_mut(&mut p.data);
    for (i, v) in data.iter_mut().enumerate() {
        let n = ((i as u32).wrapping_mul(2_654_435_761) >> 24) as f32 / 255.0 * 0.03;
        *v = [v[0] + n, v[1] + n * 0.5, v[2]];
    }
    data[80 * 240 + 100] = [3.0, 0.0, 3.0];
    data[20 * 240..30 * 240].fill([0.9; 3]);
    let lone: &[(&str, &str, f32)] = &[
        ("sharpen_radius", "sharpen", 80.0),
        ("sharpen_detail", "sharpen", 80.0),
        ("sharpen_mask", "sharpen", 80.0),
        ("grade_sh_hue", "grade_sh_sat", 60.0),
        ("grade_mid_hue", "grade_mid_sat", 60.0),
        ("grade_hi_hue", "grade_hi_sat", 60.0),
        ("grade_all_hue", "grade_all_sat", 60.0),
        ("grade_balance", "grade_sh_sat", 60.0),
        ("grade_blend", "grade_sh_sat", 60.0),
        ("vignette_mid", "vignette", -60.0),
        ("grain_size", "grain", 60.0),
    ];
    for spec in settings::GROUPS
        .iter()
        .flat_map(|g| g.specs)
        .filter(|s| s.id != "lut_strength")
    {
        let mut a = Settings::default();
        if let Some((_, with, v)) = lone.iter().find(|l| l.0 == spec.id) {
            a.set(with, *v);
        }
        let mut b = a.clone();
        b.set(spec.id, spec.max * 0.6 + spec.default * 0.4);
        let (x, y) = (go(&p, &a), go(&p, &b));
        let d: f32 = x
            .data
            .iter()
            .zip(&y.data)
            .map(|(a, b)| (0..4).map(|c| (a[c] - b[c]).abs()).sum::<f32>())
            .sum();
        assert!(d / x.data.len() as f32 > 1e-5, "{} does nothing ({d})", spec.id);
        assert!(y.data.iter().flatten().all(|v| v.is_finite()), "{}", spec.id);
    }
    let plain = mean(&go(&p, &Settings::default()));
    for id in ["exposure", "highlights", "shadows", "whites", "blacks", "curve_lights"] {
        let mut s = Settings::default();
        s.set(id, spec_half(id));
        assert!(mean(&go(&p, &s)) > plain, "{id} must brighten");
        s.set(id, -spec_half(id));
        assert!(mean(&go(&p, &s)) < plain, "{id} must darken");
    }
}
fn spec_half(id: &str) -> f32 {
    settings::spec(id).unwrap().max / 2.0
}

#[test]
fn local_masks_stay_local_and_follow_the_crop() {
    let p = photo();
    let mut s = Settings::default();
    s.locals.push(Local {
        name: "spot".into(),
        enabled: true,
        invert: false,
        parts: vec![(
            Join::Add,
            Shape::Radial {
                center: [0.5, 0.5],
                radius: [0.15, 0.15],
                angle: 0.0,
                feather: 0.2,
            },
        )],
        values: [("exposure".to_string(), 1.0)].into(),
    });
    let (a, b) = (go(&p, &Settings::default()), go(&p, &s));
    let at = |r: &Raster, x: usize, y: usize| r.data[y * r.width as usize + x][1];
    assert_eq!(at(&a, 5, 80), at(&b, 5, 80));
    assert!(at(&b, 120, 80) > at(&a, 120, 80) + 0.05);
    // The same place after cropping away the left half.
    s.crop = [0.25, 0.25, 1.0, 1.0];
    let c = go(&p, &s);
    assert_eq!((c.width, c.height), (180, 120));
    assert!((at(&c, 60, 40) - at(&b, 120, 80)).abs() < 1e-4);
    s.locals[0].invert = true;
    s.crop = [0.0, 0.0, 1.0, 1.0];
    assert!((at(&go(&p, &s), 120, 80) - at(&a, 120, 80)).abs() < 1e-4);
}

#[test]
fn geometry_maps_both_ways() {
    let mut s = Settings::default();
    for (id, v) in [
        ("rotate", 12.0),
        ("vertical", 30.0),
        ("distortion", 40.0),
        ("scale", 120.0),
        ("shift_x", 10.0),
    ] {
        s.set(id, v);
    }
    s.crop = [0.1, 0.2, 0.9, 0.8];
    let g = Geometry::new(&s, 600, 400);
    for (x, y) in [(10.0, 20.0), (240.0, 120.0), (400.0, 200.0)] {
        let q = g.to_source(x, y);
        let r = g.to_output(q.0, q.1);
        assert!((r.0 - x).abs() < 0.1 && (r.1 - y).abs() < 0.1, "{r:?} vs {x},{y}");
    }
}

#[test]
fn white_balance_picker_makes_grey() {
    let c = [0.26, 0.2, 0.14];
    let (t, u) = neutral(c).unwrap();
    let mut p = photo();
    p.data = Arc::new(vec![c; p.data.len()]);
    let mut s = Settings::default();
    s.set("temp", t);
    s.set("tint", u);
    let v = go(&p, &s).data[0];
    assert!((v[0] - v[1]).abs() < 0.005 && (v[1] - v[2]).abs() < 0.005, "{v:?}");
}

#[test]
fn settings_round_trip_and_partial_paste() {
    let mut a = Settings::default();
    a.set("exposure", 1.5);
    a.set("grain", 40.0);
    a.curves[1].insert(1, [0.5, 0.6]);
    let back: Settings = serde_json::from_str(&serde_json::to_string(&a).unwrap()).unwrap();
    assert_eq!(a, back);
    let mut b = Settings::default();
    b.set("contrast", 20.0);
    b.paste(&a, &["Effects"]);
    assert_eq!(
        (b.get("exposure"), b.get("grain"), b.get("contrast")),
        (0.0, 40.0, 20.0)
    );
    // Files from newer or older versions with missing fields still load.
    assert!(serde_json::from_str::<Settings>("{\"values\":{\"exposure\":1}}").is_ok());
}

/// A small uncompressed DNG with an RGGB mosaic, written by hand so the test needs no third-party photograph.
fn dng(path: &std::path::Path, orientation: u16) {
    let (w, h) = (96u32, 64u32);
    let mut px = Vec::new();
    for y in 0..h {
        for x in 0..w {
            // Left half neutral grey, right half red.
            let v = match (x < w / 2, y % 2, x % 2) {
                (true, ..) => 0.25,
                (false, 0, 0) => 0.5,
                _ => 0.05,
            };
            px.extend(((v * 16383.0) as u16).to_le_bytes());
        }
    }
    let mut extra: Vec<u8> = Vec::new();
    let mut tags: Vec<(u16, u16, u32, Vec<u8>)> = Vec::new();
    let short = |v: &[u16]| v.iter().flat_map(|v| v.to_le_bytes()).collect::<Vec<u8>>();
    let long = |v: u32| v.to_le_bytes().to_vec();
    let ratio = |v: &[(i32, i32)]| {
        v.iter()
            .flat_map(|v| [v.0.to_le_bytes(), v.1.to_le_bytes()].concat())
            .collect::<Vec<u8>>()
    };
    let text = |s: &str| [s.as_bytes(), &[0]].concat();
    tags.push((254, 4, 1, long(0)));
    tags.push((256, 4, 1, long(w)));
    tags.push((257, 4, 1, long(h)));
    tags.push((258, 3, 1, short(&[16])));
    tags.push((259, 3, 1, short(&[1])));
    tags.push((262, 3, 1, short(&[32803])));
    tags.push((271, 2, 7, text("Yarumi")));
    tags.push((272, 2, 5, text("Test")));
    tags.push((273, 4, 1, long(0))); // filled in below
    tags.push((274, 3, 1, short(&[orientation])));
    tags.push((277, 3, 1, short(&[1])));
    tags.push((278, 4, 1, long(h)));
    tags.push((279, 4, 1, long(px.len() as u32)));
    tags.push((284, 3, 1, short(&[1])));
    tags.push((33421, 3, 2, short(&[2, 2])));
    tags.push((33422, 1, 4, vec![0, 1, 1, 2]));
    tags.push((50706, 1, 4, vec![1, 4, 0, 0]));
    tags.push((50708, 2, 12, text("Yarumi Test")));
    tags.push((50717, 4, 1, long(16383)));
    // XYZ to sRGB as the camera's matrix, neutral white balance.
    let m = [
        32404542, -15371385, -4985314, -9692660, 18760108, 415560, 556434, -2040259, 10572252,
    ];
    tags.push((50721, 10, 9, ratio(&m.map(|v| (v, 10_000_000)))));
    tags.push((50728, 5, 3, ratio(&[(1, 1), (1, 1), (1, 1)])));
    tags.push((50778, 3, 1, short(&[21])));
    let base = 8 + 2 + tags.len() as u32 * 12 + 4;
    let mut ifd = (tags.len() as u16).to_le_bytes().to_vec();
    let spill: u32 = tags
        .iter()
        .map(|t| if t.3.len() > 4 { t.3.len() as u32 } else { 0 })
        .sum();
    for (tag, kind, count, data) in &tags {
        ifd.extend(tag.to_le_bytes());
        ifd.extend(kind.to_le_bytes());
        ifd.extend(count.to_le_bytes());
        if *tag == 273 {
            ifd.extend((base + spill).to_le_bytes());
        } else if data.len() > 4 {
            ifd.extend((base + extra.len() as u32).to_le_bytes());
            extra.extend(data);
        } else {
            let mut d = data.clone();
            d.resize(4, 0);
            ifd.extend(d);
        }
    }
    ifd.extend([0; 4]);
    let file = [b"II*\0".as_slice(), &8u32.to_le_bytes(), &ifd, &extra, &px].concat();
    std::fs::write(path, file).unwrap();
}

#[test]
fn raw_files_are_decoded_with_the_right_colours() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("a.dng");
    dng(&path, 1);
    let before = std::fs::read(&path).unwrap();
    let p = Photo::open(&path).unwrap();
    assert!(p.raw);
    assert_eq!((p.width, p.height), (96, 64));
    let grey = p.data[32 * 96 + 20];
    assert!(grey.iter().all(|v| (v - 0.25).abs() < 0.01), "{grey:?}");
    let red = p.data[32 * 96 + 75];
    assert!(red[0] > 0.4 && red[1] < 0.1 && red[2] < 0.1, "{red:?}");
    assert_eq!(std::fs::read(&path).unwrap(), before, "the original must never change");
    assert_eq!(read(&path).model.as_deref(), Some("Test"));
    dng(&path, 6);
    let p = Photo::open(&path).unwrap();
    assert_eq!((p.width, p.height), (64, 96));
    assert!(p.data[75 * 64 + 32][1] < 0.1 && p.data[20 * 64 + 32][1] > 0.2);
    std::fs::write(&path, b"not a raw file at all").unwrap();
    assert!(Photo::open(&path).is_err());
}
fn read(p: &std::path::Path) -> yarumi_formats::exif_info::PhotoInfo {
    photo::read_info(p).unwrap()
}
