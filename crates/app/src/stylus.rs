//! From pen reports and mouse events to the samples a stroke is made of.

use crate::params::{self as p, Param};
use crate::state::App;
use crate::tools::Drag;
use serde::{Deserialize, Serialize};
use std::time::Instant;
use yarumi_document::brush::response;
use yarumi_document::steady::Sample;
use yarumi_pen::{Event, Report};

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    /// The response at a quarter, half and three quarters of the pressure.
    pub curve: [f32; 3],
    /// What the pen reports for the lightest and the firmest touch of this hand.
    pub light: f32,
    pub firm: f32,
    pub palms: bool,
    /// The other end of the pen erases.
    pub eraser: bool,
    /// One of [`BUTTON`] by number.
    pub button: usize,
}
impl Default for Settings {
    fn default() -> Self {
        Self {
            curve: [0.25, 0.5, 0.75],
            light: 0.0,
            firm: 1.0,
            palms: true,
            eraser: true,
            button: 1,
        }
    }
}
const BUTTON: [&str; 5] = ["Nothing", "Quick menu", "Pick a colour", "Move the view", "Undo"];

impl Settings {
    pub fn pressure(&self, raw: f32) -> f32 {
        response(&self.curve, (raw - self.light) / (self.firm - self.light).max(0.02))
    }
}

pub struct State {
    pub how: Option<Result<&'static str, String>>,
    last: Option<Report>,
    /// From the pen's window position to the canvas, fixed when it touches down.
    shift: Option<(f64, f64)>,
    /// Lightest and firmest pressure of the last stroke, as reported.
    range: Option<(f32, f32)>,
    /// Positions that arrived since the last event, in canvas coordinates.
    pub samples: Vec<Sample>,
    pub fed: Instant,
    start: Instant,
}
impl Default for State {
    fn default() -> Self {
        Self {
            how: None,
            last: None,
            shift: None,
            range: None,
            samples: Vec::new(),
            fed: Instant::now(),
            start: Instant::now(),
        }
    }
}

impl App {
    /// Listen to the pen once the window exists. Returns whether that is settled.
    pub fn attach_pen(&mut self) -> bool {
        use slint::ComponentHandle;
        use slint::winit_030::WinitWindowAccessor;
        if self.stylus.how.is_some() {
            return true;
        }
        let Some(ui) = self.ui.upgrade() else { return true };
        self.stylus.how = ui.window().with_winit_window(|w| yarumi_pen::attach(w));
        match &self.stylus.how {
            Some(Ok(how)) => tracing::info!("pen input through {how}"),
            Some(Err(e)) => tracing::warn!("no pen input: {e}"),
            None => return false,
        }
        true
    }

    /// Take in what the pen reported before this event. Returns true when a button of the pen used the event up.
    pub fn read_pen(&mut self, kind: &str, x: f64, y: f64) -> bool {
        self.stylus.samples.clear();
        let events = yarumi_pen::take();
        let was = self.stylus.last;
        let mut touched = None;
        let mut before = was.is_some_and(|r| r.down);
        let mut pressed = false;
        for (i, e) in events.iter().enumerate() {
            match e {
                Event::Move(r) => {
                    if r.down && !before {
                        touched = Some(i);
                    }
                    pressed |= r.button && !self.stylus.last.is_some_and(|l| l.button);
                    before = r.down;
                    self.stylus.last = Some(*r);
                }
                Event::Away => {
                    before = false;
                    self.stylus.last = None;
                }
            }
        }
        if kind == "down" {
            // The report this event was made from; later ones may already be waiting behind it.
            let first = touched.unwrap_or(0);
            let r = events.get(first).and_then(|e| match e {
                Event::Move(r) if r.down => Some(*r),
                _ => None,
            });
            self.stylus.shift = r
                .or(self.stylus.last.filter(|r| r.down))
                .map(|r| (x * self.scale - r.x, y * self.scale - r.y));
            if self.stylus.shift.is_some() {
                self.stylus.range = None;
            }
        }
        if let Some((dx, dy)) = self.stylus.shift {
            let skip = if kind == "down" { touched.unwrap_or(0) } else { 0 };
            for e in events.iter().skip(skip) {
                let Event::Move(r) = e else { continue };
                if !r.down {
                    continue;
                }
                let (lo, hi) = self.stylus.range.unwrap_or((r.pressure, r.pressure));
                self.stylus.range = Some((lo.min(r.pressure), hi.max(r.pressure)));
                let Some(d) = self.d() else { break };
                let q = d.view.to_canvas(r.x + dx, r.y + dy);
                let s = Sample {
                    x: q.0 as f32,
                    y: q.1 as f32,
                    pressure: self.settings.pen.pressure(r.pressure),
                    tilt: r.tilt,
                    // The picture may be turned or mirrored on screen.
                    tilt_direction: d.view.direction(r.tilt_direction as f64) as f32,
                    rotation: r.rotation,
                    time: r.time,
                    corner: false,
                };
                self.stylus.samples.push(s);
            }
        }
        let mouse = self.stylus.shift.is_none() || (kind == "down" && self.stylus.samples.is_empty());
        if mouse && let Some(q) = self.d().map(|d| d.view.to_canvas(x * self.scale, y * self.scale)) {
            self.stylus.samples.push(Sample {
                x: q.0 as f32,
                y: q.1 as f32,
                pressure: self.pressure,
                time: self.stylus.start.elapsed().as_secs_f64(),
                ..Default::default()
            });
        }
        if !self.stylus.samples.is_empty() {
            self.stylus.fed = Instant::now();
        }
        if kind == "up" || kind == "cancel" {
            self.stylus.shift = None;
        }
        let r = self.stylus.last;
        let button = self.settings.pen.button;
        if pressed && !self.tool.stroking() {
            match button {
                1 => self.open_radial(x, y),
                2 => self.pick_at(x, y),
                4 => self.command("undo"),
                _ => {}
            }
        }
        if kind == "down" && r.is_some_and(|r| r.button) && button > 0 {
            if button == 3 {
                self.tool.drag = Drag::Pan((x, y));
            }
            return true;
        }
        if kind == "down" && self.settings.pen.eraser && self.stylus.shift.is_some() && r.is_some_and(|r| r.eraser) {
            self.tool.hold("eraser");
        }
        false
    }

    pub fn pen_params(&self) -> Vec<Param> {
        let s = &self.settings.pen;
        let how = match &self.stylus.how {
            Some(Ok(h)) => format!("Listening through {h}."),
            Some(Err(e)) => format!("Pen pressure is not available: {e}."),
            None => "The window is not ready yet.".into(),
        };
        let seen = match self.stylus.range {
            Some((lo, hi)) => format!(
                "The last pen stroke went from {:.0} % to {:.0} %.",
                lo * 100.0,
                hi * 100.0
            ),
            None => "No pen has drawn since the program started.".into(),
        };
        let mut v = vec![p::note(&how), p::note(&seen)];
        v.push(p::title("Pressure"));
        for (k, n) in [
            "Response at a quarter",
            "Response at half",
            "Response at three quarters",
        ]
        .iter()
        .enumerate()
        {
            v.push(p::slider(
                &format!("pen-c{k}"),
                n,
                s.curve[k] * 100.0,
                0.0,
                100.0,
                (k + 1) as f32 * 25.0,
                0,
            ));
        }
        v.push(p::slider(
            "pen-light",
            "Lightest touch reports",
            s.light * 100.0,
            0.0,
            95.0,
            0.0,
            0,
        ));
        v.push(p::slider(
            "pen-firm",
            "Firmest touch reports",
            s.firm * 100.0,
            5.0,
            100.0,
            100.0,
            0,
        ));
        v.push(p::note(
            "To calibrate: draw one stroke in the Painting Studio from as light to as firm as is comfortable, then come back.",
        ));
        let b = p::button("pen-take", "Use the last stroke as light and firm");
        v.push(if self.stylus.range.is_some() { b } else { p::disabled(b) });
        v.push(p::title("Pen"));
        v.push(p::choice("pen-button", "Side button", BUTTON, s.button));
        v.push(p::toggle("pen-eraser", "The other end erases", s.eraser));
        v.push(p::toggle("pen-palms", "Ignore the hand while the pen is near", s.palms));
        v
    }
    pub fn pen_setting(&mut self, id: &str, v: f32) {
        let s = &mut self.settings.pen;
        match id {
            "light" => s.light = (v / 100.0).min(s.firm - 0.05),
            "firm" => s.firm = (v / 100.0).max(s.light + 0.05),
            "take" => {
                if let Some((lo, hi)) = self.stylus.range {
                    if hi - lo < 0.1 {
                        return self
                            .say("That stroke had nearly the same pressure all along; draw one from light to firm");
                    }
                    (s.light, s.firm) = (lo, hi);
                }
            }
            "button" => s.button = (v as usize).min(BUTTON.len() - 1),
            "eraser" => s.eraser = v > 0.5,
            "palms" => s.palms = v > 0.5,
            _ => {
                if let Some(c) = id
                    .strip_prefix('c')
                    .and_then(|c| c.parse::<usize>().ok())
                    .filter(|c| *c < 3)
                {
                    s.curve[c] = v / 100.0;
                }
            }
        }
        yarumi_pen::reject_palms(self.settings.pen.palms);
    }
}

#[test]
fn pressure_is_calibrated_and_bent() {
    let s = Settings::default();
    assert_eq!((s.pressure(0.0), s.pressure(0.5), s.pressure(1.0)), (0.0, 0.5, 1.0));
    let s = Settings {
        light: 0.2,
        firm: 0.7,
        curve: [0.5, 0.8, 0.9],
        ..s
    };
    assert_eq!(s.pressure(0.1), 0.0);
    assert!((s.pressure(0.45) - 0.8).abs() < 1e-5);
    assert_eq!(s.pressure(0.9), 1.0);
}
