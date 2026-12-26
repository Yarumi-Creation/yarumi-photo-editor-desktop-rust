//! SVG files read as drawings must look like what an independent renderer (`resvg`) makes of them, before and after
//! being written again, and must not lose what makes them editable.

use yarumi_document::art::{Art, Figure, Kind, Object};
use yarumi_document::{Depth, LayerKind, Raster, Rect, TileMap};
use yarumi_vector::svg::{self, Drawing, Level, Options};

fn file(name: &str) -> Vec<u8> {
    std::fs::read(format!("{}/tests/svg/{name}.svg", env!("CARGO_MANIFEST_DIR"))).unwrap()
}
fn show(d: &Drawing) -> Raster {
    let l = svg::layer("x", d.art.clone(), d.xform);
    let LayerKind::Derived { source, .. } = &l.kind else {
        unreachable!()
    };
    let clip = Rect::new(0, 0, d.width as i32, d.height as i32);
    let t = yarumi_vector::scene::render(source, &d.art, &TileMap::default(), clip, Depth::F32, &|_| {}).0;
    t.to_raster(clip)
}
/// Mean difference per channel over premultiplied values, and the share of pixels that are clearly different.
fn differ(a: &Raster, b: &Raster) -> (f64, f64) {
    assert_eq!((a.width, a.height), (b.width, b.height));
    let (mut sum, mut far) = (0.0f64, 0);
    for (p, q) in a.data.iter().zip(&b.data) {
        let m = |p: &[f32; 4]| [p[0] * p[3], p[1] * p[3], p[2] * p[3], p[3]];
        let (p, q) = (m(p), m(q));
        let d = (0..4).map(|i| (p[i] - q[i]).abs()).fold(0.0, f32::max);
        sum += d as f64;
        far += (d > 0.25) as usize;
    }
    let n = a.data.len() as f64;
    (sum / n, far as f64 / n)
}
/// With YARUMI_SVG_OUT set: reference and own picture side by side on white, to look at.
fn save(name: &str, a: &Raster, b: &Raster) {
    let Ok(dir) = std::env::var("YARUMI_SVG_OUT") else {
        return;
    };
    let px = image::RgbImage::from_fn(a.width * 2, a.height, |x, y| {
        let (r, x) = if x < a.width { (a, x) } else { (b, x - a.width) };
        let p = r.data[(y * a.width + x) as usize];
        image::Rgb([0, 1, 2].map(|i| ((p[i] * p[3] + 1.0 - p[3]) * 255.0 + 0.5) as u8))
    });
    px.save(format!("{dir}/{name}-both.png")).unwrap();
}
fn names(a: &Art) -> Vec<String> {
    a.walk()
        .iter()
        .map(|(n, o)| format!("{n} {} {}", o.label(), o.name))
        .collect()
}
fn find<'a>(a: &'a Art, name: &str) -> &'a Object {
    a.walk().into_iter().find(|(_, o)| o.name == name).unwrap().1
}

#[test]
fn looks_like_the_reference_and_survives_writing() {
    for name in ["shapes", "paint"] {
        let data = file(name);
        let (want, _) = svg::rasterize(&data, None).unwrap();
        let first = svg::read(&data).unwrap();
        let got = show(&first);
        save(name, &want, &got);
        let (mean, far) = differ(&want, &got);
        println!("{name}: {mean:.5} {far:.5}");
        assert!(mean < 0.004 && far < 0.002, "{name} read: {mean} {far}");
        for editable in [true, false] {
            let o = Options {
                editable,
                ..Default::default()
            };
            let (text, notes) = svg::write_art(&first.art, first.width, first.height, first.xform, &o);
            assert!(notes.is_empty(), "{notes:?}");
            if editable && let Ok(dir) = std::env::var("YARUMI_SVG_OUT") {
                std::fs::write(format!("{dir}/{name}.svg"), &text).unwrap();
            }
            // Read by the other renderer, so that a mistake made twice cannot hide.
            let (other, _) = svg::rasterize(text.as_bytes(), None).unwrap();
            let (mean, far) = differ(&want, &other);
            assert!(mean < 0.004 && far < 0.002, "{name} written: {mean} {far}");
            let second = svg::read(text.as_bytes()).unwrap();
            assert!(second.notes.is_empty(), "{:?}", second.notes);
            assert_eq!(names(&first.art), names(&second.art), "{name}");
            let (mean, far) = differ(&got, &show(&second));
            assert!(mean < 0.0005 && far == 0.0, "{name} again: {mean} {far}");
            // From here on nothing moves any more.
            let (again, _) = svg::write_art(&second.art, second.width, second.height, second.xform, &o);
            assert!(text == again, "{text}\n{again}");
        }
    }
}

#[test]
fn structure_stays_editable() {
    let d = svg::read(&file("shapes")).unwrap();
    let round = find(&d.art, "round");
    assert!(matches!(&round.kind, Kind::Shape(Figure::Rect { w: 80.0, h: 50.0, corners }) if corners[2].size == 12.0));
    assert_eq!(round.xform[4..], [110.0, 10.0]);
    let plain = find(&d.art, "plain");
    assert!(plain.attrs.contains(&("data-part".into(), "7".into())));
    assert_eq!(find(&d.art, "spots").children().len(), 2);
    let page = d.art.page.as_ref().unwrap();
    assert!(page.attrs.contains(&("<title>".into(), "Shapes".into())));
    let notes: Vec<_> = d.notes.iter().map(|n| n.to_string()).collect();
    assert_eq!(notes, ["Changed: rectangles with oval corners became paths (line 8)"]);
}

#[test]
fn our_own_figures_come_back_with_their_numbers() {
    use yarumi_document::art::*;
    let mut a = Art::default();
    let mut put = |f: Figure, name: &str| {
        let mut o = Object::new(Kind::Shape(f));
        o.name = name.into();
        o.xform = [1.0, 0.2, 0.0, 1.0, 30.0, 40.0];
        o.looks.push(Look::fill(Paint::Flat([1.0, 0.0, 0.0, 1.0])));
        a.add(o, None)
    };
    let star = Figure::Polygon {
        r: 40.0,
        sides: 5,
        inner: 0.4,
    };
    let arc = Figure::Arc {
        w: 50.0,
        h: 60.0,
        start: 20.0,
        sweep: 200.0,
        ends: ArcEnds::Pie,
    };
    let id = put(star.clone(), "star");
    put(arc.clone(), "arc");
    a.get_mut(id).unwrap().looks.push(Look::stroke(
        Paint::Flat([0.0, 0.0, 1.0, 1.0]),
        Pen {
            width: 6.0,
            side: Side::Outside,
            ..Default::default()
        },
    ));
    let m = yarumi_document::transform::Mat3::IDENTITY;
    let o = Options::default();
    let (text, notes) = svg::write_art(&a, 200, 200, m, &o);
    assert_eq!(notes.len(), 1);
    let b = svg::read(text.as_bytes()).unwrap();
    assert_eq!(find(&b.art, "arc").kind, Kind::Shape(arc));
    let g = find(&b.art, "star");
    assert_eq!(g.children()[0].kind, Kind::Shape(star));
    let mut first = b;
    first.art = a;
    first.xform = m;
    let (want, _) = svg::rasterize(text.as_bytes(), None).unwrap();
    let (mean, far) = differ(&want, &show(&first));
    assert!(mean < 0.004 && far < 0.002, "{mean} {far}");
}

#[test]
fn hostile_files_are_harmless_and_reported() {
    let d = svg::read(&file("hostile")).unwrap();
    let text: String = d.notes.iter().map(|n| format!("{n}\n")).collect();
    for part in [
        "Removed for safety: a script",
        "the script in \"onload\"",
        "the script in \"onclick\"",
        "style sheets or fonts loaded from elsewhere",
        "http://example.invalid/x.png",
        "a link that could run a script",
        "a reference to another file",
        "Left out: a copy that contains itself",
        "foreignObject",
        "animation",
        "filters such as",
    ] {
        assert!(text.contains(part), "{part} missing in\n{text}");
    }
    assert!(d.notes[0].level == Level::Unsafe);
    let (out, _) = svg::write_art(&d.art, d.width, d.height, d.xform, &Options::default());
    for bad in ["script", "alert", "onclick", "onload", "x.png", "win.ini", "java"] {
        assert!(!out.contains(bad), "{bad} in\n{out}");
    }
    assert!(out.contains("https://example.invalid/"));
    // Entities that grow without end are refused by the parser.
    let mut bomb = String::from("<!DOCTYPE svg [<!ENTITY a0 \"x\">");
    for i in 1..40 {
        bomb += &format!("<!ENTITY a{i} \"{}\">", format!("&a{};", i - 1).repeat(10));
    }
    bomb += "]><svg xmlns=\"http://www.w3.org/2000/svg\"><title>&a39;</title></svg>";
    assert!(svg::read(bomb.as_bytes()).is_err());
    // So are copies of copies.
    let mut bomb = String::from("<svg xmlns=\"http://www.w3.org/2000/svg\"><rect id=\"b0\" width=\"1\" height=\"1\"/>");
    for i in 1..12 {
        bomb += &format!(
            "<g id=\"b{i}\">{}</g>",
            format!("<use href=\"#b{}\"/>", i - 1).repeat(10)
        );
    }
    let d = svg::read((bomb + "</svg>").as_bytes()).unwrap();
    assert!(d.notes.iter().any(|n| n.text.contains("everything after")));
    // Neither depth nor nonsense brings the reader down.
    let deep = format!(
        "<svg>{}<rect width=\"9\" height=\"9\"/>{}</svg>",
        "<g>".repeat(800),
        "</g>".repeat(800)
    );
    let d = svg::read(deep.as_bytes()).unwrap();
    assert!(d.art.is_sound() && d.art.walk().iter().any(|(_, o)| o.label() == "Rectangle"));
    let odd = br#"<svg width="1e30" height="-5" viewBox="0 0 0 NaN"><path d="M0 0L1e300 1e300L5 q"/><rect width="1e999" height="5"/><circle r="-1"/><path d=""/><g transform="matrix(0 0 0 0 0 0)"><rect width="1" height="1" stroke="red" stroke-width="1e11" stroke-dasharray="1e-9"/></g></svg>"#;
    let d = svg::read(odd).unwrap();
    assert!(d.art.is_sound());
    show(&d);
}

#[test]
fn text_stays_text() {
    let d = svg::read(&file("text")).unwrap();
    if yarumi_vector::text::families().is_empty() {
        println!("SKIPPED: no fonts here");
        return;
    }
    let hello = find(&d.art, "hello");
    let texts: Vec<_> = hello
        .children()
        .iter()
        .map(|o| yarumi_vector::geometry::text_of(o).unwrap())
        .collect();
    assert_eq!(
        texts.iter().map(|t| &t.text[..]).collect::<Vec<_>>(),
        ["Hello ", "bold", " world"]
    );
    assert_eq!(texts[1].weight, 700);
    let (want, _) = svg::rasterize(&file("text"), None).unwrap();
    let got = show(&d);
    save("text", &want, &got);
    let ink = |r: &Raster| r.data.iter().map(|p| p[3] as f64).sum::<f64>();
    let k = ink(&got) / ink(&want);
    // Fonts are chosen by each renderer; size and weight must still agree roughly.
    assert!((0.7..1.4).contains(&k), "{k}");
    let (text, _) = svg::write_art(&d.art, d.width, d.height, d.xform, &Options::default());
    let again = svg::read(text.as_bytes()).unwrap();
    assert_eq!(names(&d.art), names(&again.art));
    let (mean, _) = differ(&got, &show(&again));
    assert!(mean < 0.01, "{mean}");
    // Several lines in one text come back as one.
    let mut a = Art::default();
    let spec = yarumi_vector::TextSpec {
        text: "One\nand two".into(),
        size: 30.0,
        ..Default::default()
    };
    let mut o = Object::new(Kind::Text(serde_json::to_value(&spec).unwrap()));
    o.xform[4] = 25.0;
    o.looks
        .push(yarumi_document::art::Look::fill(yarumi_document::art::Paint::Flat([
            0.0, 0.0, 0.0, 1.0,
        ])));
    a.add(o, None);
    let m = yarumi_document::transform::Mat3::IDENTITY;
    let (text, _) = svg::write_art(&a, 200, 100, m, &Options::default());
    let b = svg::read(text.as_bytes()).unwrap();
    // The layer became the group around it.
    let o = &b.art.objects[0].children()[0];
    assert_eq!(yarumi_vector::geometry::text_of(o).unwrap(), spec);
    assert!(
        (o.xform[4] - 25.0).abs() < 0.1 && o.xform[5].abs() < 0.1,
        "{:?}",
        o.xform
    );
}

#[test]
fn styled_letters_reach_other_programs() {
    use yarumi_document::art::{Look, Paint};
    use yarumi_vector::TextSpec;
    let have = yarumi_vector::text::families();
    if have.is_empty() {
        println!("SKIPPED: no fonts here");
        return;
    }
    let mut spec = TextSpec {
        text: "E = mc2 and more words that wrap".into(),
        // Named, so that both renderers show the same one.
        font: have
            .iter()
            .find(|f| ["Arial", "Helvetica", "DejaVu Sans", "Liberation Sans"].contains(&f.as_str()))
            .unwrap_or(&have[0])
            .clone(),
        size: 24.0,
        width: Some(180.0),
        height: Some(90.0),
        columns: 2,
        ..Default::default()
    };
    spec.style(6, 7, |p| (p.scale, p.rise) = (Some(0.6), Some(340.0)));
    spec.style(0, 1, |p| p.weight = Some(700));
    let mut o = Object::new(Kind::Text(serde_json::to_value(&spec).unwrap()));
    o.name = "formula".into();
    o.looks.push(Look::fill(Paint::Flat([0.0, 0.0, 0.0, 1.0])));
    o.xform = [1.0, 0.0, 0.0, 1.0, 10.0, 10.0];
    let mut a = Art::default();
    a.add(o, None);
    let m = yarumi_document::transform::Mat3::IDENTITY;
    let (text, _) = svg::write_art(&a, 200, 120, m, &Options::default());
    assert!(
        text.contains("font-weight=\"700\">E<") && text.contains("font-size=\"14.4\""),
        "{text}"
    );
    let back = svg::read(text.as_bytes()).unwrap();
    let o = find(&back.art, "formula");
    assert_eq!(yarumi_vector::geometry::text_of(o).unwrap(), spec);
    // What another renderer draws from the plain part of the file lies where it lies here.
    let (want, _) = svg::rasterize(text.as_bytes(), None).unwrap();
    let got = show(&back);
    save("formula", &want, &got);
    let (mean, _) = differ(&want, &got);
    assert!(mean < 0.03, "{mean}");
}
