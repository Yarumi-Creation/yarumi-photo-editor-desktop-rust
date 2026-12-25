//! The Painting Studio as a whole: which panels it shows and how it is arranged.

use crate::panels::sync;
use crate::params as p;
use crate::settings::Layout;
use crate::state::App;
use crate::tools;

impl App {
    pub fn paint_panels(&mut self) {
        let (filter, brushes) = (self.brush_filter(), self.brush_rows());
        let (settings, colour, guides) = (self.brush_params(), self.colour_params(), self.guide_params());
        let l = self.settings.layout.clone();
        let board = self.board_params();
        let mut studio = if self.d().is_some_and(|d| d.doc().anim.is_some()) {
            self.motion_params()
        } else {
            Vec::new()
        };
        studio.extend(self.studio_params());
        studio.extend(self.lapse_params());
        let below = self.below;
        let film = (below == "film").then(|| (self.film_params(), self.track_rows()));
        let pages = (below == "pages").then(|| (self.page_params(), self.page_rows()));
        let (length, frame) = self
            .d()
            .map_or((1, 0), |d| (d.doc().anim.as_ref().map_or(1, |a| a.length), d.frame));
        let rtl = self
            .d()
            .is_some_and(|d| d.doc().book.as_ref().is_some_and(|b| b.right_to_left));
        self.global(|g| {
            sync(&g.get_board_params(), board);
            sync(&g.get_studio_params(), studio);
            g.set_below(below.into());
            if let Some((params, tracks)) = film {
                sync(&g.get_film_params(), params);
                sync(&g.get_tracks(), tracks);
            }
            g.set_film_length(length as i32);
            g.set_film_frame(frame as i32);
            if let Some((params, rows)) = pages {
                sync(&g.get_page_params(), params);
                sync(&g.get_pages(), rows);
            }
            g.set_pages_reversed(rtl);
            sync(&g.get_brush_filter(), filter);
            sync(&g.get_brushes(), brushes);
            sync(&g.get_brush_params(), settings);
            sync(&g.get_colour_params(), colour);
            sync(&g.get_guide_params(), guides);
            g.set_dock_tools(l.tools);
            g.set_dock_left(l.left);
            g.set_dock_right(l.right);
            g.set_dock_swap(l.swap);
            g.set_dock_width_left(l.left_width);
            g.set_dock_width_right(l.right_width);
        });
    }

    pub fn choose_tools(&mut self) {
        let now = &self.settings.paint_tools;
        let v = tools::TOOLS
            .iter()
            .map(|t| p::toggle(t.id, t.label, tools::shown_in_paint(now, t.id)))
            .collect();
        let d = crate::dialogs::Dialog::new("Tools of the Painting Studio", "Show these", v, |a, v| {
            let chosen: Vec<String> = tools::TOOLS
                .iter()
                .filter(|t| v.on(t.id))
                .map(|t| t.id.to_string())
                .collect();
            if chosen.is_empty() {
                return Err("Leave at least one tool".into());
            }
            a.settings.paint_tools = chosen;
            a.settings.save(&a.folders);
            a.dirty.panels = true;
            Ok(())
        })
        .other("Usual ones", |a| {
            a.settings.paint_tools.clear();
            a.settings.save(&a.folders);
            a.dirty.panels = true;
        });
        self.show(d);
    }

    pub fn arrange(&mut self) {
        let controls = |l: &Layout, names: Vec<String>, at: usize| {
            vec![
                p::choice(
                    "named",
                    "Arrangement",
                    [
                        "As it is",
                        "Usual",
                        "Canvas and brushes",
                        "Canvas and colours",
                        "Left-handed",
                    ]
                    .into_iter()
                    .map(String::from)
                    .chain(names),
                    at,
                ),
                p::toggle("tools", "Tools", l.tools),
                p::toggle("left", "Brushes", l.left),
                p::toggle("right", "Colours and layers", l.right),
                p::toggle("swap", "Brushes on the right, colours on the left", l.swap),
                p::slider("lw", "Width of the brushes", l.left_width, 200.0, 500.0, 250.0, 0),
                p::slider("rw", "Width of the colours", l.right_width, 240.0, 560.0, 292.0, 0),
                p::hinted("name", "Keep as", "", "A name, to find this arrangement again"),
            ]
        };
        let names: Vec<String> = self.settings.layouts.keys().cloned().collect();
        let d = crate::dialogs::Dialog::new(
            "Arrange the Painting Studio",
            "Use",
            controls(&self.settings.layout, names, 0),
            |a, v| {
                let l = Layout {
                    tools: v.on("tools"),
                    left: v.on("left"),
                    right: v.on("right"),
                    swap: v.on("swap"),
                    left_width: v.num("lw"),
                    right_width: v.num("rw"),
                };
                let name = v.text("name").trim().to_string();
                if !name.is_empty() {
                    a.settings.layouts.insert(name, l.clone());
                }
                a.settings.layout = l;
                a.settings.save(&a.folders);
                a.dirty.panels = true;
                Ok(())
            },
        )
        .changing(move |a, id, v| {
            if id != "named" {
                return None;
            }
            let i = v.index("named");
            let usual = Layout::default();
            let l = match i {
                0 => a.settings.layout.clone(),
                1 => usual,
                2 => Layout { right: false, ..usual },
                3 => Layout { left: false, ..usual },
                4 => Layout { swap: true, ..usual },
                _ => a.settings.layouts.values().nth(i - 5)?.clone(),
            };
            Some(controls(&l, a.settings.layouts.keys().cloned().collect(), i))
        });
        self.show(d);
    }
}
