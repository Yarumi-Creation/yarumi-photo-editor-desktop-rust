//! Drawing guides in the window: the panel, their handles, and how strokes follow them.

use crate::params::{self as p, Param};
use crate::state::{App, Doc};
use crate::tools::Drag;
use yarumi_document::assist::{Assist, Kind, Snap};
use yarumi_document::brush::Symmetry;

type P = (f64, f64);

pub const COMPOSITION: [&str; 6] = [
    "None",
    "Rule of thirds",
    "Golden ratio",
    "Diagonals",
    "Centre lines",
    "Golden spiral",
];
const SYMMETRY: [&str; 5] = ["Mirror", "Mirror across", "Four ways", "Radial", "Kaleidoscope"];

/// Lines over the whole picture that help to place things.
pub fn composition(kind: usize, w: f64, h: f64) -> Vec<Vec<P>> {
    let cross = |ts: &[f64]| -> Vec<Vec<P>> {
        ts.iter()
            .flat_map(|t| [vec![(w * t, 0.0), (w * t, h)], vec![(0.0, h * t), (w, h * t)]])
            .collect()
    };
    match kind {
        1 => cross(&[1.0 / 3.0, 2.0 / 3.0]),
        2 => cross(&[0.381966, 0.618034]),
        3 => vec![vec![(0.0, 0.0), (w, h)], vec![(w, 0.0), (0.0, h)]],
        4 => cross(&[0.5]),
        5 => {
            // Quarter circles in the squares cut from a golden rectangle, stretched to the picture.
            let phi = 1.618034f64;
            let (mut x, mut y, mut a, mut b) = (0.0, 0.0, phi, 1.0);
            let mut line = Vec::new();
            for turn in 0..10 {
                let s = a.min(b);
                let (cx, cy, from) = match turn % 4 {
                    0 => (x + s, y + s, 180.0f64),
                    1 => (x + a - s, y + s, 270.0),
                    2 => (x + a - s, y + b - s, 0.0),
                    _ => (x + s, y + b - s, 90.0),
                };
                for i in 0..=16 {
                    let (sn, cs) = (from + i as f64 * 90.0 / 16.0).to_radians().sin_cos();
                    line.push(((cx + cs * s) / phi * w, (cy + sn * s) * h));
                }
                match turn % 4 {
                    0 => (x, a) = (x + s, a - s),
                    1 => (y, b) = (y + s, b - s),
                    2 => a -= s,
                    _ => b -= s,
                }
            }
            vec![line]
        }
        _ => Vec::new(),
    }
}

/// Lines that make icons of different shapes look equally large: a circle, a square, a wide and a tall box of about the
/// same weight, the box around them, the middle and the diagonals.
pub fn icon_lines([x, y, w, h]: [f64; 4]) -> Vec<Vec<P>> {
    let (cx, cy, s) = (x + w / 2.0, y + h / 2.0, w.min(h));
    let rect = |a: f64, b: f64| {
        let (a, b) = (a * s / 2.0, b * s / 2.0);
        vec![
            (cx - a, cy - b),
            (cx + a, cy - b),
            (cx + a, cy + b),
            (cx - a, cy + b),
            (cx - a, cy - b),
        ]
    };
    let live = 5.0 / 6.0;
    // As much area as the circle.
    let square = live * (std::f64::consts::PI / 4.0).sqrt();
    let flat = square * square / live;
    let circle = (0..=64).map(|i| {
        let (sin, cos) = (i as f64 / 64.0 * std::f64::consts::TAU).sin_cos();
        (cx + cos * s * live / 2.0, cy + sin * s * live / 2.0)
    });
    let c = s / 2.0;
    vec![
        rect(live, live),
        rect(square, square),
        rect(live, flat),
        rect(flat, live),
        circle.collect(),
        vec![(cx, y), (cx, y + h)],
        vec![(x, cy), (x + w, cy)],
        vec![(cx - c, cy - c), (cx + c, cy + c)],
        vec![(cx + c, cy - c), (cx - c, cy + c)],
    ]
}

impl App {
    pub fn guide_params(&self) -> Vec<Param> {
        let mut v = Vec::new();
        let o = |id: &str| self.tool.opt(id);
        v.push(p::choice(
            "composition",
            "Picture",
            COMPOSITION,
            o("composition") as usize,
        ));
        let view = self.d().map(|d| d.view.mirror);
        v.push(p::toggle("mirror", "Show the picture mirrored", view == Some(true)));
        v.push(p::toggle("grey", "Show brightness only", self.tool.grey));
        let Some(d) = self.d() else { return v };
        v.push(p::title("Drawing guides"));
        v.push(p::choice(
            "add",
            "Add",
            ["Choose…"].into_iter().chain(Kind::ALL.iter().map(|k| k.label())),
            0,
        ));
        let list = &d.doc().assists;
        if list.is_empty() {
            v.push(p::note("Rulers, perspective and mirrors that strokes follow. They are saved with the document and never exported."));
            return v;
        }
        v.push(p::toggle("follow", "Strokes follow the guides", o("follow") > 0.5));
        v.push(p::button("tool", "Move the guides"));
        for (i, a) in list.iter().enumerate() {
            let open = !self.open_groups.contains(&format!("closed guide{i}"));
            v.push(p::header(&format!("{i}:fold"), a.kind.label(), open));
            if !open {
                continue;
            }
            v.push(p::note(a.kind.help()));
            v.push(p::toggle(&format!("{i}:on"), "Active", a.on));
            if a.kind == Kind::Mirror {
                let (k, n) = match a.symmetry {
                    Symmetry::Horizontal => (1, 0),
                    Symmetry::Both => (2, 0),
                    Symmetry::Radial(n) => (3, n),
                    Symmetry::Kaleidoscope(n) => (4, n),
                    _ => (0, 0),
                };
                v.push(p::choice(&format!("{i}:symmetry"), "Kind", SYMMETRY, k));
                if n > 0 {
                    v.push(p::slider(&format!("{i}:copies"), "Copies", n as f32, 2.0, 32.0, 6.0, 0));
                }
            } else {
                v.push(p::toggle(&format!("{i}:snap"), "Strokes follow it", a.snap));
                v.push(p::slider(
                    &format!("{i}:lines"),
                    "Lines",
                    a.lines as f32,
                    0.0,
                    72.0,
                    12.0,
                    0,
                ));
            }
            v.push(p::button(&format!("{i}:remove"), "Remove"));
        }
        v
    }

    pub fn guide_param(&mut self, id: &str, v: f32, done: bool) {
        self.dirty.panels = true;
        self.dirty.overlay = true;
        self.dirty.canvas = true;
        let n = v.max(0.0) as usize;
        match id {
            "composition" | "follow" => {
                self.tool.opts.insert(id.into(), v);
                return;
            }
            "mirror" => return self.command("view-mirror"),
            "grey" => return self.command("view-grey"),
            "tool" => return self.set_tool("guide"),
            "add" => {
                let Some(k) = n.checked_sub(1).and_then(|i| Kind::ALL.get(i)).copied() else {
                    return;
                };
                self.edit_doc("Add guide", |d| {
                    // One picture has one mirror; a second would fight the first.
                    if k == Kind::Mirror {
                        d.assists.retain(|a| a.kind != Kind::Mirror);
                    }
                    d.assists.push(Assist::new(k, d.width as f64, d.height as f64));
                });
                return self.set_tool("guide");
            }
            _ => {}
        }
        let Some((i, what)) = id
            .split_once(':')
            .and_then(|(i, w)| Some((i.parse::<usize>().ok()?, w)))
        else {
            return;
        };
        if what == "fold" {
            let k = format!("closed guide{i}");
            if !self.open_groups.remove(&k) {
                self.open_groups.insert(k);
            }
            return;
        }
        let Some(d) = self.dm() else { return };
        let what = what.to_string();
        d.ed.edit_live(|doc| {
            if what == "remove" && i < doc.assists.len() {
                doc.assists.remove(i);
            }
            let Some(a) = doc.assists.get_mut(i) else { return };
            match what.as_str() {
                "on" => a.on = v > 0.5,
                "snap" => a.snap = v > 0.5,
                "lines" => a.lines = v as u8,
                "symmetry" => {
                    a.symmetry = [
                        Symmetry::Vertical,
                        Symmetry::Horizontal,
                        Symmetry::Both,
                        Symmetry::Radial(6),
                        Symmetry::Kaleidoscope(6),
                    ][n.min(4)]
                }
                "copies" => {
                    let n = (n as u8).clamp(2, 32);
                    a.symmetry = match a.symmetry {
                        Symmetry::Kaleidoscope(_) => Symmetry::Kaleidoscope(n),
                        _ => Symmetry::Radial(n),
                    }
                }
                _ => {}
            }
        });
        if done {
            d.ed.commit("Change guide");
        }
    }

    /// The handle under the pointer, or a whole guide when its line is hit.
    pub fn guide_down(&mut self, at: P) {
        let r = self.reach(9.0);
        let Some(d) = self.d() else { return };
        let list = &d.doc().assists;
        let far = |q: &[f64; 2]| (q[0] - at.0).hypot(q[1] - at.1);
        let near = list
            .iter()
            .enumerate()
            .flat_map(|(i, a)| a.points.iter().enumerate().map(move |(k, q)| (i, k, q)))
            .map(|(i, k, q)| (i, Some(k), far(q)))
            .filter(|x| x.2 < r)
            .min_by(|a, b| a.2.total_cmp(&b.2));
        let line = || {
            let view = self.canvas_view(d);
            list.iter().enumerate().find_map(|(i, a)| {
                let own = a.drawing(view).0;
                let hit = own.iter().flat_map(|l| l.windows(2)).any(|w| {
                    let v = [w[1][0] - w[0][0], w[1][1] - w[0][1]];
                    let l = (v[0] * v[0] + v[1] * v[1]).max(1e-9);
                    let t = (((at.0 - w[0][0]) * v[0] + (at.1 - w[0][1]) * v[1]) / l).clamp(0.0, 1.0);
                    far(&[w[0][0] + v[0] * t, w[0][1] + v[1] * t]) < r
                });
                hit.then_some((i, None, 0.0))
            })
        };
        if let Some((guide, part, _)) = near.or_else(line) {
            self.tool.drag = Drag::Assist {
                guide,
                part,
                from: at,
                points: list[guide].points.clone(),
            };
        }
    }
    pub fn guide_drag(&mut self, to: P, level: bool) {
        let Drag::Assist {
            guide,
            part,
            from,
            points,
        } = &self.tool.drag
        else {
            return;
        };
        let (g, mut new) = (*guide, points.clone());
        let by = [to.0 - from.0, to.1 - from.1];
        for (i, q) in new.iter_mut().enumerate() {
            if part.is_none_or(|k| k == i) {
                *q = [q[0] + by[0], q[1] + by[1]];
            }
        }
        if let (true, Some(k)) = (level, *part)
            && new.len() > 1
        {
            // Shift: level, upright or slanted by steps of 15 degrees about the neighbouring handle.
            let o = new[if k == 0 { 1 } else { 0 }];
            let v = [new[k][0] - o[0], new[k][1] - o[1]];
            let step = std::f64::consts::PI / 12.0;
            let (s, c) = ((v[1].atan2(v[0]) / step).round() * step).sin_cos();
            let l = v[0].hypot(v[1]);
            new[k] = [o[0] + c * l, o[1] + s * l];
        }
        if let Some(d) = self.dm() {
            d.ed.edit_live(|doc| {
                if let Some(a) = doc.assists.get_mut(g) {
                    a.points = new;
                }
            });
        }
        self.dirty.overlay = true;
    }

    /// The visible part of the canvas, whatever the view's rotation.
    pub fn canvas_view(&self, d: &Doc) -> [f64; 4] {
        let (w, h) = (self.size.0 * self.scale, self.size.1 * self.scale);
        let c = [(0.0, 0.0), (w, 0.0), (0.0, h), (w, h)].map(|q| d.view.to_canvas(q.0, q.1));
        let f = |g: fn(f64, f64) -> f64, k: fn(&P) -> f64| c.iter().map(k).reduce(g).unwrap_or(0.0);
        [
            f(f64::min, |q| q.0),
            f(f64::min, |q| q.1),
            f(f64::max, |q| q.0),
            f(f64::max, |q| q.1),
        ]
    }
    pub fn stroke_guides(&self, at: P) -> (Option<Snap>, Option<&Assist>) {
        let Some(d) = self.d() else { return (None, None) };
        let list = &d.doc().assists;
        let snap = (self.tool.opt("follow") > 0.5)
            .then(|| Snap::new(list, [at.0, at.1], self.reach(12.0)))
            .flatten();
        (snap, list.iter().find(|a| a.on && a.kind == Kind::Mirror))
    }
}

#[test]
fn the_spiral_stays_inside_and_does_not_jump() {
    let l = composition(5, 800.0, 500.0).remove(0);
    assert!(
        l.iter()
            .all(|p| (-0.5..=800.5).contains(&p.0) && (-0.5..=500.5).contains(&p.1))
    );
    assert!(l.windows(2).all(|w| (w[0].0 - w[1].0).hypot(w[0].1 - w[1].1) < 60.0));
}
