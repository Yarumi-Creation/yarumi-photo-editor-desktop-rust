//! Drawings of many objects. The times are for docs/PERFORMANCE.md:
//! `cargo test --release -p yarumi-vector --test large -- --ignored --nocapture`

use std::time::Instant;
use yarumi_document::art::*;
use yarumi_document::layer::{LayerKind, Source};
use yarumi_document::transform::Mat3;
use yarumi_document::{Depth, Rect, TileMap};
use yarumi_vector::{geometry, kurbo, scene, svg};

/// Rounded boxes, circles, stars and waves with fills, gradients and strokes, spread over the canvas.
fn many(n: usize, w: f64, h: f64) -> Art {
    let mut a = Art::default();
    let mut seed = 7u32;
    let mut chance = || {
        seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
        (seed >> 8) as f64 / (1 << 24) as f64
    };
    let size = (w * h / n as f64).sqrt();
    for i in 0..n {
        let s = size * (0.4 + chance());
        let figure = match i % 4 {
            0 => Figure::Rect {
                w: s,
                h: s * 0.6,
                corners: Default::default(),
            },
            1 => Figure::Ellipse { w: s, h: s },
            2 => Figure::Polygon {
                r: s / 2.0,
                sides: 5,
                inner: 0.5,
            },
            _ => {
                let node = |k: usize| {
                    let at = [k as f64 * s / 4.0, if k.is_multiple_of(2) { 0.0 } else { s / 3.0 }];
                    let by = s / 10.0;
                    Anchor {
                        at,
                        before: [at[0] - by, at[1]],
                        after: [at[0] + by, at[1]],
                        joint: Default::default(),
                    }
                };
                Figure::Path(vec![Contour {
                    nodes: (0..5).map(node).collect(),
                    closed: false,
                }])
            }
        };
        let mut o = Object::new(Kind::Shape(figure));
        o.xform = [1.0, 0.0, 0.0, 1.0, chance() * w, chance() * h];
        let color = [chance() as f32, chance() as f32, chance() as f32, 1.0];
        if i % 4 != 3 {
            o.looks.push(Look::fill(match i % 8 {
                0 => Paint::Ramp(Ramp::between(
                    [0.0, 0.0],
                    [s, 0.0],
                    vec![
                        Stop { at: 0.0, color },
                        Stop {
                            at: 1.0,
                            color: [1.0; 4],
                        },
                    ],
                )),
                _ => Paint::Flat(color),
            }));
        }
        if i % 2 == 1 {
            let pen = Pen {
                width: (s / 20.0).max(0.2),
                ..Default::default()
            };
            o.looks.push(Look::stroke(Paint::Flat([0.0, 0.0, 0.0, 1.0]), pen));
        }
        a.add(o, None);
    }
    a
}
fn source(xform: Mat3) -> Source {
    let l = svg::layer("", Art::default(), xform);
    let LayerKind::Derived { source, .. } = l.kind else {
        unreachable!()
    };
    source
}

/// Nothing may take a time that grows with the square of the number of objects.
#[test]
fn many_objects_are_no_problem() {
    let art = many(20_000, 2000.0, 1000.0);
    let t = Instant::now();
    let (text, _) = svg::write_art(&art, 2000, 1000, Mat3::IDENTITY, &Default::default());
    let back = svg::read(text.as_bytes()).unwrap();
    // One more for the drawing itself.
    assert_eq!(back.art.walk().len(), 20_001);
    let clip = Rect::new(0, 0, 2000, 1000);
    let s = source(Mat3::IDENTITY);
    let r = scene::render(&s, &back.art, &TileMap::default(), clip, Depth::U8, &|_| {});
    assert!(!r.0.bounds().is_empty());
    // Generous: a second here in a debug build, half a minute before.
    assert!(t.elapsed().as_secs() < 60);
}

/// Coordinates at the edge of what numbers hold, empty and folded shapes neither hang nor crash anything.
#[test]
fn strange_geometry_is_survived() {
    let line = |p: &[[f64; 2]], closed| {
        let nodes = p.iter().map(|q| Anchor::corner(q[0], q[1])).collect();
        Kind::Shape(Figure::Path(vec![Contour { nodes, closed }]))
    };
    let far = 9e11;
    let shapes = [
        line(&[], true),
        line(&[[5.0, 5.0]], true),
        line(&[[5.0, 5.0]; 40], true),
        line(&[[0.0, 0.0], [10.0, 0.0], [0.0, 0.0], [10.0, 0.0]], true),
        line(&[[-far, -far], [far, far], [far, -far]], true),
        line(&[[0.0, 0.0], [1e-300, 1e-300], [1e-9, 0.0]], true),
        line(
            &(0..400)
                .map(|i| [(i * 7919 % 997) as f64, (i * 6101 % 991) as f64])
                .collect::<Vec<_>>(),
            true,
        ),
        Kind::Shape(Figure::Rect {
            w: 0.0,
            h: 30.0,
            corners: Default::default(),
        }),
        Kind::Shape(Figure::Ellipse { w: far, h: 1e-9 }),
        Kind::Group(Vec::new()),
    ];
    let pens = [
        Pen {
            width: 1e6,
            ..Default::default()
        },
        Pen {
            width: 0.1,
            dash: vec![1e-7, 1e-7],
            ..Default::default()
        },
        Pen {
            width: 9.0,
            dash: vec![0.0],
            ..Default::default()
        },
    ];
    let clip = Rect::new(0, 0, 500, 500);
    for kind in shapes {
        for pen in &pens {
            for xform in [
                STILL,
                [0.0; 6],
                [1e-7, 0.0, 0.0, 1e7, 3.0, 3.0],
                [1.0, 1.0, 1.0, 1.0, 0.0, 0.0],
            ] {
                let mut o = Object::new(kind.clone());
                o.xform = xform;
                o.looks = vec![
                    Look::fill(Paint::Flat([1.0, 0.0, 0.0, 1.0])),
                    Look::stroke(Paint::Flat([0.0, 0.0, 0.0, 1.0]), pen.clone()),
                ];
                o.effects.push(Effect {
                    on: true,
                    what: What::Twist { angle: 720.0 },
                });
                let mut a = Art::default();
                a.add(o, None);
                let s = source(Mat3::IDENTITY);
                scene::render(&s, &a, &TileMap::default(), clip, Depth::U8, &|_| {});
                geometry::hit(&a, kurbo::Point::new(5.0, 5.0), 3.0);
                let (text, _) = svg::write_art(&a, 500, 500, Mat3::IDENTITY, &Default::default());
                svg::read(text.as_bytes()).unwrap();
            }
        }
    }
}

#[test]
#[ignore = "measures time"]
fn speed() {
    let (w, h) = (3840, 2160);
    let clip = Rect::new(0, 0, w, h);
    let took = |what: &str, f: &mut dyn FnMut()| {
        let mut v: Vec<f64> = (0..5)
            .map(|_| {
                let t = Instant::now();
                f();
                t.elapsed().as_secs_f64() * 1e3
            })
            .collect();
        v.sort_by(f64::total_cmp);
        println!("  {what:<34} {:>9.2} ms", v[2]);
    };
    for n in [1_000, 10_000, 100_000] {
        println!("{n} objects on {w} x {h}");
        let art = many(n, w as f64, h as f64);
        let none = TileMap::default();
        let mut s = source(Mat3::IDENTITY);
        let draw = |s: &Source, a: &Art, t: &TileMap| scene::render(s, a, t, clip, Depth::U8, &|_| {});
        took("everything", &mut || drop(draw(&s, &art, &none)));
        let (mut tiles, drawn) = draw(&s, &art, &none);
        s.drawn = drawn;
        let mut a = art.clone();
        let id = a.objects[n / 2].id;
        took("one object moved", &mut || {
            a.get_mut(id).unwrap().xform[4] += 3.0;
            let (t, d) = draw(&s, &a, &tiles);
            (tiles, s.drawn) = (t, d);
        });
        let near = source(Mat3([8.0, 0.0, -9000.0, 0.0, 8.0, -5000.0, 0.0, 0.0, 1.0]));
        took("an eighth of it, 8 times as large", &mut || {
            drop(draw(&near, &art, &none))
        });
        let mut x = 0.0;
        took("100 times: what lies here?", &mut || {
            for _ in 0..100 {
                x += 7.0;
                geometry::hit(&art, kurbo::Point::new(x, 700.0), 4.0);
            }
        });
        let (text, _) = svg::write_art(&art, w as u32, h as u32, Mat3::IDENTITY, &Default::default());
        println!("  SVG of {:.1} MB", text.len() as f64 / 1e6);
        took("writing it", &mut || {
            svg::write_art(&art, w as u32, h as u32, Mat3::IDENTITY, &Default::default());
        });
        took("reading it", &mut || drop(svg::read(text.as_bytes()).unwrap()));
    }
}
