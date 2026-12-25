//! The colour panel of the Painting Studio: wheel, numbers, harmonies, palettes and a place to mix paint.

use crate::params::{self as p, Param};
use crate::state::{App, image};
use slint::Image;
use yarumi_document::brush::Engine;
use yarumi_document::paint::{Brush, Mode, Stroke};
use yarumi_document::palette::{self, HARMONIES, Palette};
use yarumi_document::{Depth, Rect, TileMap};

type C = [f32; 3];

#[derive(Default)]
pub struct State {
    mode: usize,
    harmony: usize,
    /// Which part of the wheel the pointer went down on.
    ring: Option<bool>,
    /// Slider values of a mode as they were set. A grey has no hue of its own to read back.
    held: Option<(usize, [f32; 4])>,
    wheel: Option<(String, Image)>,
    mix: TileMap,
    mixing: Option<Stroke>,
    mix_picture: Option<Image>,
}

const MODES: [&str; 5] = ["HSV", "HSL", "RGB", "CMYK (estimate)", "Perceptual (OKLCH)"];
/// Name, largest value.
const SLIDERS: [&[(&str, f32)]; 5] = [
    &[("Hue", 360.0), ("Saturation", 100.0), ("Value", 100.0)],
    &[("Hue", 360.0), ("Saturation", 100.0), ("Lightness", 100.0)],
    &[("Red", 255.0), ("Green", 255.0), ("Blue", 255.0)],
    &[("Cyan", 100.0), ("Magenta", 100.0), ("Yellow", 100.0), ("Black", 100.0)],
    &[("Lightness", 100.0), ("Chroma", 40.0), ("Hue", 360.0)],
];
const MIX: Rect = Rect {
    x0: 0,
    y0: 0,
    x1: 256,
    y1: 128,
};
pub const PALETTES: &[&str] = &["gpl", "pal", "hex", "aco", "ase"];

fn hsl_to_rgb([h, s, l]: C) -> C {
    let v = l + s * l.min(1.0 - l);
    p::from_hsv([h, if v > 0.0 { 2.0 * (1.0 - l / v) } else { 0.0 }, v])
}
fn rgb_to_hsl(c: C) -> C {
    let [h, s, v] = p::to_hsv(c);
    let l = v * (1.0 - s / 2.0);
    let m = l.min(1.0 - l);
    [h, if m > 1e-6 { (v - l) / m } else { 0.0 }, l]
}
/// Slider positions to a colour.
fn color_of(mode: usize, v: [f32; 4]) -> C {
    let [a, b, c, d] = v;
    match mode {
        0 => p::from_hsv([a, b / 100.0, c / 100.0]),
        1 => hsl_to_rgb([a, b / 100.0, c / 100.0]),
        2 => [a / 255.0, b / 255.0, c / 255.0],
        3 => palette::from_cmyk([a / 100.0, b / 100.0, c / 100.0, d / 100.0]),
        _ => palette::from_lch([a / 100.0, b / 100.0, c]),
    }
}
fn sliders_of(mode: usize, c: C) -> [f32; 4] {
    match mode {
        0 => {
            let v = p::to_hsv(c);
            [v[0], v[1] * 100.0, v[2] * 100.0, 0.0]
        }
        1 => {
            let v = rgb_to_hsl(c);
            [v[0], v[1] * 100.0, v[2] * 100.0, 0.0]
        }
        2 => [c[0] * 255.0, c[1] * 255.0, c[2] * 255.0, 0.0],
        3 => palette::to_cmyk(c).map(|v| v * 100.0),
        _ => {
            let v = palette::to_lch(c);
            [v[0] * 100.0, v[1] * 100.0, v[2], 0.0]
        }
    }
}
fn same(a: C, b: C) -> bool {
    (0..3).all(|i| (a[i] - b[i]).abs() < 0.003)
}

impl App {
    pub fn recent_colors(&self) -> Vec<C> {
        self.settings.color_history.clone()
    }
    /// Called when a colour is painted with, not whenever one is looked at.
    pub fn remember_color(&mut self) {
        let (c, h) = (self.fg, &mut self.settings.color_history);
        h.retain(|x| !same(*x, c));
        h.insert(0, c);
        h.truncate(28);
    }

    fn color_sliders(&self) -> [f32; 4] {
        let s = &self.colour;
        match s.held {
            Some((m, v)) if m == s.mode && same(color_of(m, v), self.fg) => v,
            _ => {
                let mut v = sliders_of(s.mode, self.fg);
                if s.mode < 2 && v[1] < 0.5 {
                    v[0] = self.hsv[0];
                }
                v
            }
        }
    }

    pub fn colour_params(&mut self) -> Vec<Param> {
        let filled = self.settings.wheel_filled;
        let key = format!("{:?}{filled}", self.hsv.map(|v| (v * 1000.0) as i32));
        if self.colour.wheel.as_ref().is_none_or(|w| w.0 != key) {
            let px = palette::wheel(220, self.hsv, filled);
            self.colour.wheel = Some((key, image(&px, 220, 220)));
        }
        let wheel = self.colour.wheel.as_ref().map(|w| w.1.clone()).unwrap_or_default();
        let tip = if filled {
            "Hue around, saturation outwards; the slider below sets the brightness"
        } else {
            "Ring: hue. Inside: saturation and brightness"
        };
        let mut v = vec![p::tip(p::pad("wheel", "Colour wheel", wheel, 1.0), tip)];
        v.push(p::choice(
            "shape",
            "",
            ["Ring and square", "Filled wheel"],
            filled as usize,
        ));
        v.push(p::choice("mode", "", MODES, self.colour.mode));
        let now = self.color_sliders();
        for (i, (n, most)) in SLIDERS[self.colour.mode].iter().enumerate() {
            let d = (self.colour.mode == 4 && i < 2) as i32;
            v.push(p::slider(&format!("s{i}"), n, now[i], 0.0, *most, now[i], d));
        }
        if self.colour.mode == 3 {
            v.push(p::note(
                "Plain arithmetic, not a press profile. Use View > Soft proof to judge printing.",
            ));
        }
        v.push(p::text("hex", "Hex", &p::to_hex(self.fg)));
        v.push(p::choice("harmony", "Harmony", HARMONIES, self.colour.harmony));
        let h = palette::harmony(self.fg, self.colour.harmony);
        v.push(p::tip(p::swatches("harmonies", "", &h, None), "Click to use it"));
        let used = self.recent_colors();
        if !used.is_empty() {
            v.push(p::tip(
                p::swatches("used", "Painted with", &used, None),
                "Click to use it again",
            ));
        }
        let open = |a: &App, n: &str| a.open_groups.contains(&format!("colour {n}"));
        let on = open(self, "Palette");
        v.push(p::header("fold:Palette", "Palette", on));
        if on {
            let pal = self.d().and_then(|d| d.doc().palette.clone());
            match &pal {
                Some(x) => {
                    let c: Vec<C> = x.colors.iter().map(|c| palette::float(*c)).collect();
                    let at = x.colors.iter().position(|c| *c == palette::byte(self.fg));
                    v.push(p::tip(
                        p::swatches("palette", &format!("{} ({})", x.name, c.len()), &c, at),
                        "Click to use it, right-click to remove it",
                    ));
                    v.push(p::button("pal-add", "Add the present colour"));
                    v.push(p::toggle("only", "Paint only with these", x.only));
                    v.push(p::button("pal-save", "Export the palette…"));
                    v.push(p::button("pal-off", "Remove the palette"));
                }
                None => v.push(p::note("A palette belongs to the document and is saved with it.")),
            }
            v.push(p::button("pal-take", "Take colours from the picture…"));
            v.push(p::button("pal-load", "Load a palette…"));
        }
        let on = open(self, "Mixing");
        v.push(p::header("fold:Mixing", "Mixing", on));
        if on {
            let pic = self
                .colour
                .mix_picture
                .get_or_insert_with(|| mix_image(&self.colour.mix))
                .clone();
            v.push(p::tip(
                p::pad("mix", "Mixing surface", pic, 0.5),
                "Paint with the colour; right-click takes a colour from here",
            ));
            v.push(p::button("mix-clean", "Clean it"));
        }
        let c = self.settings.swatches.clone();
        v.push(p::tip(
            p::swatches("own", "Swatches", &c, None),
            "Click to use it, right-click to replace it with the present colour",
        ));
        v
    }

    pub fn colour_param(&mut self, id: &str, v: f32, t: &str, done: bool) {
        self.dirty.panels = true;
        let i = v.max(0.0) as usize;
        if let Some(g) = id.strip_prefix("fold:") {
            let k = format!("colour {g}");
            if !self.open_groups.remove(&k) {
                self.open_groups.insert(k);
            }
            return;
        }
        if let Some(k) = id.strip_prefix('s').and_then(|k| k.parse::<usize>().ok()) {
            let mut now = self.color_sliders();
            now[k.min(3)] = v;
            let m = self.colour.mode;
            let c = color_of(m, now);
            self.set_fg(c);
            if m < 2 {
                self.hsv[0] = now[0];
            }
            self.colour.held = Some((m, now));
            return;
        }
        let (y, kind) = t.split_once(' ').unwrap_or(("0", ""));
        let y: f32 = y.parse().unwrap_or(0.0);
        match id {
            "wheel" => {
                if kind == "down" {
                    self.colour.ring = None;
                }
                let hsv = palette::wheel_pick(v, y, self.hsv, self.settings.wheel_filled, &mut self.colour.ring);
                self.hsv = hsv;
                self.fg = p::from_hsv(hsv);
                if done {
                    self.colour.ring = None;
                }
            }
            "shape" => self.settings.wheel_filled = i == 1,
            "mode" => self.colour.mode = i.min(4),
            "hex" => match p::from_hex(t) {
                Some(c) => self.set_fg(c),
                None => self.say("Write a colour like 8b5cf6"),
            },
            "harmony" => self.colour.harmony = i.min(HARMONIES.len() - 1),
            "harmonies" => {
                if let Some(c) = palette::harmony(self.fg, self.colour.harmony).get(i) {
                    self.set_fg(*c);
                }
            }
            "used" => {
                if let Some(c) = self.settings.color_history.get(i).copied() {
                    self.set_fg(c);
                }
            }
            "own" if t == "menu" => {
                if let Some(s) = self.settings.swatches.get_mut(i) {
                    *s = self.fg;
                }
            }
            "own" => {
                if let Some(c) = self.settings.swatches.get(i).copied() {
                    self.set_fg(c);
                }
            }
            "mix" => self.mix(v, y, kind),
            "mix-clean" => {
                self.colour.mix = TileMap::default();
                self.colour.mix_picture = None;
            }
            _ => self.palette_param(id, i, t),
        }
    }

    fn mix(&mut self, x: f32, y: f32, kind: &str) {
        let at = (x * MIX.x1 as f32, y * MIX.y1 as f32);
        match kind {
            "menu" => {
                let c = self.colour.mix.get(at.0 as i32, at.1 as i32);
                if c[3] > 0.05 {
                    self.set_fg([c[0], c[1], c[2]]);
                }
                return;
            }
            "down" => {
                let b = Brush {
                    size: 22.0,
                    hardness: 0.6,
                    spacing: 0.08,
                    engine: Engine::Oil,
                    wetness: 0.55,
                    load: 0.7,
                    pigment: true,
                    ..Default::default()
                };
                self.colour.mixing = Some(Stroke::new(
                    b,
                    Mode::Paint(self.fg),
                    self.colour.mix.clone(),
                    Depth::U16,
                    (0, 0),
                    MIX,
                    None,
                    false,
                ));
            }
            _ => {}
        }
        let Some(s) = &mut self.colour.mixing else { return };
        s.add(at.0, at.1, 1.0);
        if kind == "up" {
            s.finish();
        }
        let new = s.take();
        self.colour.mix.set(new);
        self.colour.mix_picture = None;
        if kind == "up" {
            self.colour.mixing = None;
        }
    }

    fn palette_param(&mut self, id: &str, i: usize, t: &str) {
        let c = palette::byte(self.fg);
        match id {
            "palette" if t == "menu" => self.edit_doc("Palette", |d| {
                if let Some(p) = d.palette.as_mut().filter(|p| i < p.colors.len()) {
                    p.colors.remove(i);
                }
            }),
            "palette" => {
                let p = self.d().and_then(|d| d.doc().palette.as_ref()?.colors.get(i).copied());
                if let Some(c) = p {
                    self.set_fg(palette::float(c));
                }
            }
            "pal-add" => self.edit_doc("Palette", |d| {
                if let Some(p) = d.palette.as_mut().filter(|p| !p.colors.contains(&c)) {
                    p.colors.push(c);
                }
            }),
            "only" => self.edit_doc("Palette", |d| {
                if let Some(p) = &mut d.palette {
                    p.only = i > 0;
                }
            }),
            "pal-off" => self.edit_doc("Remove palette", |d| d.palette = None),
            "pal-take" => {
                if self.d().is_none() {
                    return self.say("Open a document first");
                }
                let v = vec![p::slider("n", "Colours", 12.0, 2.0, 256.0, 12.0, 0)];
                self.ask("Take colours from the picture", "Take", v, |a, v| {
                    let (n, Some(doc)) = (v.index("n"), a.d().map(|d| d.doc().clone())) else {
                        return Ok(());
                    };
                    a.job(
                        "Reading colours",
                        move |_| {
                            let r = yarumi_document::composite::flatten(&doc);
                            let (w, h, px) =
                                yarumi_formats::thumbnail(&r, &doc.color, 700).map_err(|e| e.to_string())?;
                            Ok(palette::extract(&raster(w, h, &px), n))
                        },
                        |a, c| {
                            let new = Palette {
                                name: "From the picture".into(),
                                colors: c.into_iter().map(palette::byte).collect(),
                                only: false,
                            };
                            a.open_groups.insert("colour Palette".into());
                            a.edit_doc("Take palette", |d| d.palette = Some(new));
                        },
                    );
                    Ok(())
                });
            }
            "pal-load" => {
                if self.d().is_none() {
                    return self.say("Open a document first");
                }
                self.pick_files("Load a palette", &[("Palettes", PALETTES)], false, |a, f| {
                    let r = std::fs::read(&f[0])
                        .map_err(|e| e.to_string())
                        .and_then(|d| Palette::read(&f[0].file_name().unwrap_or_default().to_string_lossy(), &d));
                    match r {
                        Ok(p) => a.edit_doc("Load palette", |d| d.palette = Some(p)),
                        Err(e) => a.fail(&e),
                    }
                });
            }
            "pal-save" => {
                let Some(p) = self.d().and_then(|d| d.doc().palette.clone()) else {
                    return;
                };
                let kinds = ["GIMP (.gpl)", "JASC (.pal)", "Plain list (.hex)"];
                let v = vec![p::text("name", "Name", &p.name), p::choice("kind", "Format", kinds, 0)];
                self.ask("Export the palette", "Export…", v, move |a, v| {
                    let ext = ["gpl", "pal", "hex"][v.index("kind").min(2)];
                    let p = Palette {
                        name: v.text("name"),
                        ..p.clone()
                    };
                    a.pick_target("Export the palette", &format!("{}.{ext}", p.name), ext, move |a, f| {
                        match yarumi_formats::write_file(&f, p.write(ext).as_bytes(), true) {
                            Ok(()) => a.say(&format!("Written to {}", f.display())),
                            Err(e) => a.fail(&e.to_string()),
                        }
                    });
                    Ok(())
                });
            }
            _ => {}
        }
    }
}

pub fn raster(w: u32, h: u32, px: &[u8]) -> yarumi_document::Raster {
    yarumi_document::Raster {
        width: w,
        height: h,
        data: px
            .as_chunks::<4>()
            .0
            .iter()
            .map(|p| [p[0], p[1], p[2], p[3]].map(|v| v as f32 / 255.0))
            .collect(),
    }
}

/// The mixing surface on warm paper.
fn mix_image(t: &TileMap) -> Image {
    let px: Vec<u8> = t
        .to_raster(MIX)
        .data
        .iter()
        .flat_map(|c| {
            let m = |i: usize, back: f32| ((c[i] * c[3] + back * (1.0 - c[3])).clamp(0.0, 1.0) * 255.0 + 0.5) as u8;
            [m(0, 0.93), m(1, 0.92), m(2, 0.89), 255]
        })
        .collect();
    image(&px, MIX.x1 as u32, MIX.y1 as u32)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_way_to_write_a_colour_gives_it_back() {
        for c in [
            [0.2, 0.5, 0.9],
            [1.0, 0.0, 0.0],
            [0.5; 3],
            [0.0; 3],
            [1.0; 3],
            [0.9, 0.85, 0.1],
        ] {
            for m in 0..MODES.len() {
                let d = color_of(m, sliders_of(m, c));
                assert!((0..3).all(|i| (c[i] - d[i]).abs() < 0.01), "{}: {c:?} {d:?}", MODES[m]);
            }
        }
    }
}
