//! The SVG source of a drawing next to its canvas, making SVG files smaller, and copying drawings as code.
//!
//! The document stays the truth. A source that can be read is taken over after a short pause; one that cannot leaves the
//! drawing as it was, and stays in the field until it is repaired or given up.

use crate::art::Board;
use crate::dialogs::Dialog;
use crate::params::{self as p, Values};
use crate::state::{App, image, with};
use std::sync::Arc;
use std::time::{Duration, Instant};
use yarumi_document::art::{Art, ObjectId};
use yarumi_document::transform::Mat3;
use yarumi_document::{ColorSpace, LayerId, LayerKind};
use yarumi_formats::color::{Converter, Rendering};
use yarumi_ui::{Param, SourceRow, SourceWord};
use yarumi_vector::svg::share;
use yarumi_vector::svg::source::{self, Source};
use yarumi_vector::svg::tidy::{self, Step, Tidied};
use yarumi_vector::svg::words::{self, Spot, Word};

/// Longer sources make typing slow.
// shortcut: the text field lays out the whole text at every key, so this is a limit until it can do parts.
const LONGEST: usize = 1 << 20;
const DIGITS: usize = 3;

/// One drawing at one moment.
#[derive(Clone)]
struct Of {
    doc: u64,
    layer: LayerId,
    art: Arc<Art>,
}
impl Of {
    fn is(&self, o: &Of) -> bool {
        self.doc == o.doc && self.layer == o.layer && Arc::ptr_eq(&self.art, &o.art)
    }
}

#[derive(Default)]
pub struct State {
    pub open: bool,
    text: String,
    words: Vec<(std::ops::Range<usize>, Word)>,
    /// Where each line starts.
    lines: Vec<usize>,
    spots: Vec<Spot>,
    of: Option<Of>,
    source: Option<Arc<Source>>,
    /// The text says something the drawing does not show yet.
    ahead: bool,
    typed: Option<Instant>,
    /// What is wrong with the text, and in which line.
    wrong: Option<(String, u32)>,
    note: String,
    caret: usize,
    /// The object the caret and the canvas agree on.
    follows: Option<ObjectId>,
    serial: i32,
    jump: i32,
    find: String,
    with: String,
    /// First line, lines, first column and columns that can be seen.
    pub view: [usize; 4],
    tidy: Option<Tidying>,
}

/// A file or drawing being made smaller.
struct Tidying {
    name: String,
    text: Arc<str>,
    settings: tidy::Settings,
    preset: usize,
    note: String,
    done: Option<(tidy::Settings, Arc<str>)>,
}

/// The row numbers begin at 1, like those of messages.
fn line_of(lines: &[usize], at: usize) -> usize {
    lines.partition_point(|l| *l <= at).max(1)
}
fn cut(t: &str, mut at: usize) -> usize {
    at = at.min(t.len());
    while !t.is_char_boundary(at) {
        at -= 1;
    }
    at
}

/// The coloured pieces of one line between two columns.
fn row(
    t: &str,
    line: std::ops::Range<usize>,
    all: &[(std::ops::Range<usize>, Word)],
    cols: [usize; 2],
) -> Vec<SourceWord> {
    let own = &t[line.clone()];
    // The font gives every letter the same width, but only the usual ones are surely in it.
    if !own.is_ascii() {
        let shown: String = own.chars().take(2000).collect();
        return vec![SourceWord {
            at: 0,
            text: shown.into(),
            kind: Word::Text as i32,
        }];
    }
    let from = (line.start + cols[0]).min(line.end);
    let to = (from + cols[1]).min(line.end);
    let first = all.partition_point(|w| w.0.end <= from);
    all[first..]
        .iter()
        .take_while(|w| w.0.start < to)
        .map(|(r, k)| {
            let (a, b) = (r.start.max(from), r.end.min(to));
            SourceWord {
                at: (a - line.start) as i32,
                text: t[a..b].into(),
                kind: *k as i32,
            }
        })
        .collect()
}

fn font() -> String {
    let have = yarumi_vector::text::families();
    let known = [
        "Cascadia Mono",
        "Consolas",
        "SF Mono",
        "Menlo",
        "JetBrains Mono",
        "DejaVu Sans Mono",
        "Liberation Mono",
        "Noto Sans Mono",
        "Courier New",
    ];
    let found = known.iter().find(|k| have.iter().any(|h| h == *k));
    found.unwrap_or(&"monospace").to_string()
}

impl App {
    fn code_board(&self) -> Option<(Of, Board)> {
        let b = self.board_here()?;
        let of = Of {
            doc: self.d()?.uid,
            layer: b.layer,
            art: b.art.clone(),
        };
        Some((of, b))
    }

    /// Bring the text up to date with the drawing, if the panel is open and nothing in it waits.
    pub fn code_sync(&mut self) {
        let open = self.code.open;
        self.global(|g| g.set_source_open(open));
        if !open {
            return;
        }
        let Some((now, _)) = self.code_board() else {
            if self.code.of.take().is_some() || self.code.note.is_empty() {
                (self.code.source, self.code.wrong, self.code.ahead) = (None, None, false);
                self.code.note = "Choose or draw something in a drawing to see its source".into();
                self.code_show(String::new());
            }
            return;
        };
        // What is being dragged changes many times a second.
        if self.d().is_some_and(|d| !Arc::ptr_eq(d.ed.committed(), d.ed.doc())) {
            return;
        }
        let same_place = self
            .code
            .of
            .as_ref()
            .is_some_and(|o| o.doc == now.doc && o.layer == now.layer);
        if self.code.of.as_ref().is_some_and(|o| o.is(&now)) || same_place && self.code.ahead {
            self.code_follow();
            return self.code_params();
        }
        let Some((w, h, color)) = self.d().map(|d| (d.doc().width, d.doc().height, d.doc().color.clone())) else {
            return;
        };
        let art = now.art.clone();
        self.quiet(
            "source",
            move || {
                let k = Converter::new(&color, &ColorSpace::Srgb, Rendering::RelativeColorimetric);
                let back = Converter::new(&ColorSpace::Srgb, &color, Rendering::RelativeColorimetric);
                let mut a = (*art).clone();
                if let Ok(c) = k {
                    a.objects.iter_mut().for_each(|o| Arc::make_mut(o).recolor(&|v| c.color(v)));
                }
                let s = source::source(&a, (w, h), DIGITS)?;
                Ok::<_, String>(match back {
                    Ok(c) => s.tinted(&|v| c.color(v)),
                    Err(_) => s,
                })
            },
            move |a, r| {
                if !a.code_board().is_some_and(|(o, _)| o.is(&now)) {
                    // Changed again meanwhile.
                    a.dirty.panels = true;
                    return;
                }
                // Typed meanwhile: that counts, and the text is written anew once it is taken over.
                if a.code.ahead && a.code.of.as_ref().is_some_and(|o| o.doc == now.doc && o.layer == now.layer) {
                    return;
                }
                a.code.of = Some(now);
                (a.code.ahead, a.code.wrong) = (false, None);
                match r {
                    Ok(s) if s.text.len() > LONGEST => {
                        a.code.note = format!(
                            "The source has {:.1} MB, which is too much for this field. Export the drawing as SVG instead.",
                            s.text.len() as f64 / 1e6
                        );
                        a.code.source = None;
                        a.code_show(String::new());
                    }
                    Ok(s) => {
                        a.code.note = match s.notes.len() {
                            0 => "The drawing and its source say the same".into(),
                            _ => s.notes.join(" · "),
                        };
                        let text = s.text.clone();
                        a.code.source = Some(Arc::new(s));
                        a.code.follows = None;
                        a.code_show(text);
                        a.code_follow();
                    }
                    Err(e) => {
                        a.code.source = None;
                        a.code.note = e;
                        a.code_show(String::new());
                    }
                }
            },
        );
    }

    fn code_take(&mut self, text: String) {
        let c = &mut self.code;
        c.words = words::words(&text);
        c.spots = words::spots(&text);
        c.lines = std::iter::once(0)
            .chain(text.match_indices('\n').map(|(i, _)| i + 1))
            .collect();
        c.text = text;
        c.caret = c.caret.min(c.text.len());
    }
    /// Put a text into the field.
    fn code_show(&mut self, text: String) {
        self.code_take(text);
        self.code.serial += 1;
        let (c, find, with) = (&self.code, self.code.find.clone(), self.code.with.clone());
        self.global(|g| {
            if g.get_source_font().is_empty() {
                g.set_source_font(font().into());
            }
            g.set_source_text(c.text.as_str().into());
            g.set_source_lines(c.lines.len() as i32);
            g.set_source_find(find.into());
            g.set_source_replace(with.into());
            g.set_source_serial(c.serial);
        });
        self.code_rows();
        self.code_params();
    }
    /// The coloured lines that can be seen, and the line below them.
    pub fn code_rows(&mut self) {
        let c = &self.code;
        let [first, count, col, cols] = c.view;
        let first = first.min(c.lines.len().saturating_sub(1));
        let bad = c.wrong.as_ref().map(|w| w.1 as usize);
        let here = c.follows.and_then(|id| {
            let s = c.source.as_ref().filter(|_| !c.ahead)?;
            let r = &s.places.iter().find(|p| p.0 == id)?.1;
            Some(line_of(&c.lines, r.start)..=line_of(&c.lines, r.end.max(1) - 1))
        });
        let rows: Vec<SourceRow> = (first..(first + count).min(c.lines.len()))
            .map(|i| {
                let end = c.lines.get(i + 1).map_or(c.text.len(), |n| n - 1);
                SourceRow {
                    number: i as i32 + 1,
                    bad: bad == Some(i + 1),
                    here: here.as_ref().is_some_and(|h| h.contains(&(i + 1))),
                    words: p::model(row(&c.text, c.lines[i]..end, &c.words, [col, cols])),
                }
            })
            .collect();
        let note = match &c.wrong {
            Some((e, l)) => format!("Line {l}: {e}. The drawing stays as it was."),
            None if c.ahead => "Reading…".into(),
            None => c.note.clone(),
        };
        self.global(|g| {
            g.set_source_first(first as i32);
            g.set_source_rows(p::model(rows));
            g.set_source_note(note.into());
            g.set_source_bad(c.wrong.is_some());
            g.set_source_ahead(c.ahead);
        });
    }

    pub fn code_edit(&mut self, text: &str) {
        if text == self.code.text {
            return;
        }
        self.code_take(text.into());
        self.global(|g| g.set_source_lines(self.code.lines.len() as i32));
        self.code_wait();
    }
    /// Take the text over once nobody has typed for a moment.
    fn code_wait(&mut self) {
        let now = Instant::now();
        (self.code.ahead, self.code.typed) = (true, Some(now));
        self.code_rows();
        slint::Timer::single_shot(Duration::from_millis(400), move || {
            with(|a| {
                if a.code.typed == Some(now) {
                    a.code_apply();
                }
            })
        });
    }
    pub fn code_apply(&mut self) {
        if !self.code.ahead {
            return;
        }
        let Some((now, b)) = self.code_board() else { return };
        if self.d().and_then(|d| d.doc().layer(b.layer)).is_some_and(|l| l.locked) {
            self.code.wrong = Some(("The layer is locked".into(), 1));
            return self.code_rows();
        }
        let Some(before) = self.code.source.clone() else { return };
        let Some((color, at)) = self.d().and_then(|d| {
            let LayerKind::Derived { source, .. } = &d.doc().layer(b.layer)?.kind else {
                return None;
            };
            Some((d.doc().color.clone(), source.xform))
        }) else {
            return;
        };
        let (text, art) = (self.code.text.clone(), now.art.clone());
        let sent = text.clone();
        self.quiet(
            "source-apply",
            move || {
                words::check(&text)?;
                let c = Converter::new(&ColorSpace::Srgb, &color, Rendering::RelativeColorimetric);
                let f = c.as_ref().ok().map(|c| move |v: [f32; 3]| c.color(v));
                let r = source::apply(&art, &before, &text, &at, f.as_ref().map(|f| f as source::Tint));
                r.map_err(|e| (e, 1))
            },
            move |a, r| {
                if a.code.text != sent || !a.code_board().is_some_and(|(o, _)| o.is(&now)) {
                    return a.code_apply();
                }
                match r {
                    Err(e) => {
                        a.code.wrong = Some(e);
                        a.code_rows();
                    }
                    Ok(r) => a.code_done(now, at, r),
                }
            },
        );
    }
    fn code_done(&mut self, now: Of, at: Mat3, r: source::Applied) {
        (self.code.ahead, self.code.wrong) = (false, None);
        self.code.note = match r.source.notes.len() {
            0 => "The drawing and its source say the same".into(),
            n => format!("{n} remarks: {}", r.source.notes.join(" · ")),
        };
        let want = r.art;
        let same = self.code.of.as_ref().is_some_and(|o| o.is(&now));
        if want != *now.art || r.xform != at {
            let resize = r.size.filter(|_| self.d().is_some_and(|d| d.doc().layers.len() == 1));
            if let Some(d) = self.dm() {
                d.ed.edit_live(|doc| {
                    if let Some(LayerKind::Derived { source, .. }) = doc.layer_mut(now.layer).map(|l| &mut l.kind) {
                        (source.art, source.xform, source.stale) = (Some(Arc::new(want.clone())), r.xform, true);
                    }
                    if let Some((w, h)) = resize {
                        (doc.width, doc.height) = (w, h);
                    }
                });
            }
            self.finish_art(now.layer, "Edit the source");
        }
        self.code.source = Some(Arc::new(r.source));
        // Where copies of a symbol followed, or the drawing had changed otherwise, the text has to follow too.
        self.code.of = self.code_board().map(|b| b.0).filter(|o| same && *o.art == want);
        self.dirty.panels = true;
        self.dirty.overlay = true;
        self.code_rows();
        self.code_params();
    }

    /// The text cursor moved: choose the object it is in.
    pub fn code_caret(&mut self, from: usize, to: usize, inside: bool) {
        self.code.caret = cut(&self.code.text, to);
        if inside
            && from == to
            && !self.code.ahead
            && let Some(id) = self.code.source.as_ref().and_then(|s| s.object_at(to))
            && self.code.follows != Some(id)
        {
            self.code.follows = Some(id);
            self.choose_objects(vec![id]);
            self.code_rows();
        }
        self.code_params();
    }
    /// Something else was chosen on the canvas: show it in the text.
    fn code_follow(&mut self) {
        let last = self.chosen().last().copied();
        if last == self.code.follows || self.code.ahead {
            return;
        }
        self.code.follows = last;
        let c = &self.code;
        if last.is_some() && c.source.as_ref().and_then(|s| s.object_at(c.caret)) == last {
            // The cursor is in it already, and a new text must not move it.
            self.code_select(self.code.caret, self.code.caret, false);
            return self.code_rows();
        }
        let place = last.and_then(|id| {
            let s = self.code.source.as_ref()?;
            s.places.iter().find(|p| p.0 == id).map(|p| p.1.start)
        });
        if let Some(at) = place {
            let head = self
                .code
                .spots
                .iter()
                .find(|s| s.all.start == at)
                .map_or(at, |s| s.head);
            // The cursor goes to the start, so that long elements do not scroll the text aside.
            self.code_select(head, at, false);
        }
        self.code_rows();
    }
    fn code_select(&mut self, from: usize, to: usize, grab: bool) {
        self.code.caret = cut(&self.code.text, to);
        self.code.jump += 1;
        let jump = self.code.jump;
        self.global(|g| {
            g.set_source_from(from as i32);
            g.set_source_to(to as i32);
            g.set_source_grab(grab);
            g.set_source_jump(jump);
        });
    }

    /// The element the cursor is in, and those around it, outermost first.
    fn code_trail(&self) -> Vec<&Spot> {
        let c = &self.code;
        let at = c.caret;
        let on = |s: &&Spot| s.all.start < at && at <= s.all.end || s.all.start == at;
        let mut v: Vec<&Spot> = c.spots.iter().filter(on).collect();
        // Between two elements the cursor touches both; the one it is really in counts.
        while v.len() > 1 && v[v.len() - 2].depth >= v[v.len() - 1].depth {
            v.remove(v.len() - 2);
        }
        v
    }
    fn code_params(&mut self) {
        let mut v = Vec::new();
        let trail = self.code_trail();
        if let Some(s) = trail.last() {
            let t = &self.code.text;
            let names: Vec<String> = trail
                .iter()
                .map(|s| {
                    let id = s.attrs.iter().find(|a| &t[a.0.clone()] == "id");
                    s.name.clone() + &id.map_or(String::new(), |a| format!("#{}", &t[a.1.clone()]))
                })
                .collect();
            v.push(p::note(&names.join(" › ")));
            v.push(p::choice(
                "go",
                "Go to",
                ["This element", "Around it", "First inside", "Next", "Previous"],
                0,
            ));
            for (i, (k, r)) in s.attrs.iter().enumerate() {
                let value = share::plain(&t[r.clone()]);
                // A field cannot show the data of a picture or a long outline.
                if value.len() > 4000 {
                    v.push(p::note(&format!("{}: {} letters", &t[k.clone()], value.len())));
                } else {
                    v.push(p::text(&format!("a:{i}"), &t[k.clone()], &value));
                }
            }
            v.push(p::hinted("add", "New attribute", "", "name=value"));
        }
        self.global(|g| crate::panels::sync(&g.get_source_params(), v));
    }

    pub fn code_param(&mut self, id: &str, v: f32, text: &str) {
        match id {
            "find" => {
                self.code.find = text.into();
                self.global(|g| g.set_source_find(text.into()));
            }
            "replace" => {
                self.code.with = text.into();
                self.global(|g| g.set_source_replace(text.into()));
            }
            "next" => self.code_find(),
            "one" => {
                // Replace what is found under the cursor, then go on.
                let (c, n) = (&self.code, self.code.find.len());
                let at = c.caret.checked_sub(n).filter(|a| n > 0 && c.text.is_char_boundary(*a));
                if let Some(at) = at
                    && c.text[at..c.caret].eq_ignore_ascii_case(&c.find)
                {
                    let with = c.with.clone();
                    self.code_put(at, at + n, &with);
                    self.code.caret = at + with.len();
                }
                self.code_find();
            }
            "all" => {
                let (c, n) = (&self.code, self.code.find.len());
                if n == 0 {
                    return;
                }
                let places = find_all(&c.text, &c.find);
                let mut out = String::with_capacity(c.text.len());
                let mut at = 0;
                for i in &places {
                    out += &c.text[at..*i];
                    out += &c.with;
                    at = i + n;
                }
                out += &c.text[at..];
                self.say(&format!("Replaced {} places in the source", places.len()));
                if !places.is_empty() {
                    self.code_show(out);
                    self.code_wait();
                }
            }
            "format" => match words::tidy_lines(&self.code.text) {
                Ok(t) => {
                    self.code_show(t);
                    self.code_wait();
                }
                Err(e) => self.say(&format!("Only a source without mistakes can be formatted: {e}")),
            },
            "go" => {
                let all = &self.code.spots;
                let Some(now) = self.code_trail().last().map(|s| (*s).clone()) else {
                    return;
                };
                let i = all.iter().position(|s| s.all == now.all).unwrap_or(0);
                let next = match v as usize {
                    1 => all[..i].iter().rev().find(|s| s.depth < now.depth),
                    2 => all.get(i + 1).filter(|s| s.depth > now.depth),
                    3 => all[i + 1..]
                        .iter()
                        .find(|s| s.depth <= now.depth)
                        .filter(|s| s.depth == now.depth),
                    4 => all[..i]
                        .iter()
                        .rev()
                        .find(|s| s.depth <= now.depth)
                        .filter(|s| s.depth == now.depth),
                    _ => Some(&now),
                };
                match next.map(|s| (s.all.start, s.head)) {
                    Some((a, b)) => {
                        self.code_select(b, a, true);
                        if let Some(o) = self.code.source.as_ref().and_then(|s| s.object_at(a))
                            && !self.code.ahead
                        {
                            self.code.follows = Some(o);
                            self.choose_objects(vec![o]);
                        }
                        self.code_rows();
                        self.code_params();
                    }
                    None => self.say("There is no such element"),
                }
            }
            "add" => {
                let Some((k, v)) = text.split_once('=') else {
                    if !text.trim().is_empty() {
                        self.say("Write a new attribute as name=value");
                    }
                    return;
                };
                let k = k.trim();
                let fits = |c: char| c.is_alphanumeric() || "-_:.".contains(c);
                let Some(s) = self.code_trail().last().map(|s| (*s).clone()) else {
                    return;
                };
                if k.is_empty() || !k.chars().all(fits) || !k.starts_with(|c: char| c.is_alphabetic() || c == '_') {
                    return self.say("That is no name for an attribute");
                }
                if s.attrs.iter().any(|a| self.code.text[a.0.clone()] == *k) {
                    return self.say("The element has that attribute already");
                }
                let at = s.all.start + 1 + s.name.len();
                let v = yarumi_vector::svg::escape(v.trim().trim_matches('"'));
                self.code_put(at, at, &format!(" {k}=\"{v}\""));
            }
            _ => {
                let Some(r) = id
                    .strip_prefix("a:")
                    .and_then(|i| i.parse::<usize>().ok())
                    .and_then(|i| self.code_trail().last()?.attrs.get(i).cloned())
                else {
                    return;
                };
                if share::plain(&self.code.text[r.1.clone()]) != text && !r.1.is_empty() {
                    self.code_put(r.1.start, r.1.end, &yarumi_vector::svg::escape(text));
                }
            }
        }
    }
    fn code_put(&mut self, from: usize, to: usize, new: &str) {
        let mut t = self.code.text.clone();
        t.replace_range(from..to, new);
        self.code_show(t);
        self.code_wait();
    }
    fn code_find(&mut self) {
        let c = &self.code;
        let n = c.find.len();
        if n == 0 {
            return;
        }
        let all = find_all(&c.text, &c.find);
        // Behind the cursor first, then from the top.
        let at = all.iter().find(|i| **i >= c.caret).or(all.first()).copied();
        match at {
            Some(i) => {
                let count = all.len();
                let which = all.partition_point(|k| *k <= i);
                self.code_select(i, i + n, true);
                self.say(&format!("{which} of {count}"));
                self.code_params();
            }
            None => self.say("Not found"),
        }
    }

    // ---- Commands --------------------------------------------------------------------------------------------------

    pub fn code_command(&mut self, id: &str) -> bool {
        match id {
            "vec-source" => {
                self.code.open ^= true;
                self.dirty.panels = true;
                if self.code.open && !self.in_vector() {
                    self.set_workspace("vector");
                }
                self.code_sync();
                // The canvas gets its new size with the next picture.
                slint::Timer::single_shot(Duration::from_millis(60), || with(|a| a.fit_view()));
            }
            "svg-tidy" => {
                let Some((doc, name)) = self.d().map(|d| (d.doc().clone(), d.name.clone())) else {
                    return true;
                };
                let cache = self.dev.cache.clone();
                self.job(
                    "Writing SVG",
                    move |_| {
                        let mut doc = (*doc).clone();
                        crate::develop::finish(&mut doc, &cache);
                        Ok(crate::files::svg_text(&doc, 5, false, false, true, None)?.0)
                    },
                    move |a, t| a.tidy_dialog(name, t),
                );
            }
            "svg-tidy-file" => self.pick_files(
                "Make an SVG file smaller",
                &[("SVG", &["svg", "svgz"])],
                false,
                |a, f| {
                    let Some(f) = f.first() else { return };
                    let read = std::fs::read(f).map_err(|e| e.to_string());
                    let text = read
                        .and_then(|d| yarumi_vector::svg::unpack(&d))
                        .and_then(|d| String::from_utf8(d).map_err(|_| "The file is not UTF-8 text".into()));
                    match text {
                        Ok(t) => a.tidy_dialog(f.file_stem().unwrap_or_default().to_string_lossy().into(), t),
                        Err(e) => a.fail(&format!("{}: {e}", f.display())),
                    }
                },
            ),
            _ if id.starts_with("copy-as-") => self.copy_as(&id[8..]),
            _ => return false,
        }
        true
    }

    /// The chosen objects, or the whole drawing, as text on the clipboard.
    fn copy_as(&mut self, how: &str) {
        let Some((of, b)) = self.code_board() else {
            return self.say("Choose a drawing first");
        };
        let ids: Vec<ObjectId> = match self.chosen() {
            v if v.is_empty() => of.art.objects.iter().map(|o| o.id).collect(),
            v => v,
        };
        let Some((color, doc_name)) = self.d().map(|d| (d.doc().color.clone(), d.name.clone())) else {
            return;
        };
        let mut art = (*of.art).clone();
        if let Ok(c) = Converter::new(&color, &ColorSpace::Srgb, Rendering::RelativeColorimetric) {
            art.objects
                .iter_mut()
                .for_each(|o| Arc::make_mut(o).recolor(&|v| c.color(v)));
        }
        let name = match &ids[..] {
            [id] => art.get(*id).map(|o| o.name.clone()).filter(|n| !n.is_empty()),
            _ => None,
        }
        .unwrap_or(doc_name);
        let svg = |outlines| {
            let (t, notes) = source::part(&art, &ids, DIGITS, outlines)?;
            let mut s = tidy::Settings::default();
            s.steps.retain(|s| *s != Step::Groups);
            Ok::<_, String>((tidy::tidy(&t, &s)?.text, notes))
        };
        let r = match how {
            "svg" => source::part(&art, &ids, DIGITS, false),
            "css" => svg(false).map(|(t, n)| (share::css(&t), n)),
            "base64" => svg(false).map(|(t, n)| (share::base64(&t), n)),
            "react" => svg(false).and_then(|(t, n)| Ok((share::react(&t, &name)?, n))),
            "path" => share::data(&art, &ids, DIGITS),
            _ => {
                let seen = ids
                    .iter()
                    .filter_map(|i| {
                        let m = yarumi_vector::geometry::around(&art, *i);
                        let mut o = (**art.get(*i)?).clone();
                        o.xform = (m * yarumi_vector::kurbo::Affine::new(o.xform)).as_coeffs();
                        source::seen(&o)
                    })
                    .reduce(|a, b| a.union(b));
                match seen {
                    Some(r) => {
                        let r = yarumi_vector::moved(&yarumi_vector::kurbo::Shape::to_path(&r, 0.1), &b.m);
                        let r = yarumi_vector::kurbo::Shape::bounding_box(&r);
                        share::slint(&art, &ids, r, &b.m, &name, DIGITS)
                    }
                    None => Err("Nothing that can be seen is chosen".into()),
                }
            }
        };
        match r {
            Err(e) => self.say(&e),
            Ok((t, notes)) => {
                let n = t.len();
                let put = self.clipboard().and_then(|c| c.set_text(t).map_err(|e| e.to_string()));
                match put {
                    Err(e) => self.fail(&e),
                    Ok(()) if notes.is_empty() => self.say(&format!("Copied {n} letters")),
                    Ok(()) => self.say(&format!("Copied {n} letters. {}", notes.join(" · "))),
                }
            }
        }
    }

    fn tidy_dialog(&mut self, name: String, text: String) {
        self.code.tidy = Some(Tidying {
            name,
            text: text.into(),
            settings: self.settings.svg_tidy.clone(),
            preset: 0,
            note: "Working…".into(),
            done: None,
        });
        let v = self.tidy_params();
        let mut d = Dialog::new("Make the SVG smaller", "Save as…", v, |a, _| {
            let Some(t) = &a.code.tidy else { return Ok(()) };
            let Some((_, text)) = t.done.clone().filter(|d| d.0 == t.settings) else {
                return Err("The result is not ready yet".into());
            };
            let name = t.name.clone();
            a.settings.svg_tidy = t.settings.clone();
            a.settings.save(&a.folders);
            a.pick_target(
                "Save the smaller SVG",
                &format!("{name}.min.svg"),
                "svg",
                move |a, f| {
                    let r = yarumi_formats::write_file(&f, text.as_bytes(), true).map_err(|e| e.to_string());
                    match r {
                        Ok(()) => a.say(&format!("Saved {} ({})", f.display(), size(text.len()))),
                        Err(e) => a.fail(&e),
                    }
                    a.code.tidy = None;
                },
            );
            Ok(())
        })
        .changing(|a, id, v| a.tidy_change(id, v))
        .cancelled(|a| a.code.tidy = None);
        d.width = 640.0;
        self.show(d);
        self.preview_tidy();
    }
    fn tidy_params(&self) -> Vec<Param> {
        let Some(t) = &self.code.tidy else { return Vec::new() };
        let presets = tidy::Settings::presets();
        let mut v = vec![
            p::choice(
                "preset",
                "For",
                ["My choices"].into_iter().chain(presets.iter().map(|p| p.0)),
                t.preset,
            ),
            p::note(&t.note),
            p::slider("digits", "Decimals", t.settings.digits as f32, 0.0, 6.0, 2.0, 0),
        ];
        for (i, s) in Step::ALL.into_iter().enumerate() {
            let on = t.settings.steps.contains(&s);
            let one = p::toggle(&format!("s{i}"), s.label(), on);
            v.push(if s.costs().is_empty() {
                one
            } else {
                p::tip(one, s.costs())
            });
        }
        v.push(p::button("copy", "Copy the result"));
        v.push(p::button("copy-css", "Copy as address for style sheets"));
        v
    }
    fn tidy_change(&mut self, id: &str, v: &Values) -> Option<Vec<Param>> {
        let t = self.code.tidy.as_mut()?;
        match id {
            "preset" => {
                t.preset = v.index("preset");
                if let Some(s) = t
                    .preset
                    .checked_sub(1)
                    .and_then(|i| tidy::Settings::presets().into_iter().nth(i))
                {
                    t.settings = s.1;
                }
            }
            "copy" | "copy-css" => {
                let ready = t.done.clone().filter(|d| d.0 == t.settings);
                let r = match ready {
                    Some((_, x)) => {
                        let x = if id == "copy" { x.to_string() } else { share::css(&x) };
                        let n = x.len();
                        self.clipboard()
                            .and_then(|c| c.set_text(x).map_err(|e| e.to_string()))
                            .map(|_| format!("Copied {n} letters"))
                    }
                    None => Err("The result is not ready yet".into()),
                };
                self.say(&r.unwrap_or_else(|e| e));
                return None;
            }
            _ => {
                t.preset = 0;
                t.settings.digits = v.num("digits") as usize;
                t.settings.steps = Step::ALL
                    .into_iter()
                    .enumerate()
                    .filter(|(i, _)| v.on(&format!("s{i}")))
                    .map(|s| s.1)
                    .collect();
            }
        }
        self.preview_tidy();
        Some(self.tidy_params())
    }
    pub fn preview_tidy(&mut self) {
        let Some(t) = &self.code.tidy else { return };
        let (text, s) = (t.text.clone(), t.settings.clone());
        self.quiet(
            "tidy",
            move || {
                let r = tidy::tidy(&text, &s)?;
                let seen = compare(&text, &r.text);
                Ok::<_, String>((s, text.len(), r, seen))
            },
            |a, r| {
                let Some(t) = &mut a.code.tidy else { return };
                match r {
                    Err(e) => t.note = e,
                    Ok((s, was, r, seen)) => {
                        if s != t.settings {
                            return a.preview_tidy();
                        }
                        t.note = report(was, &r, seen.as_ref().map(|s| s.1).map_err(|e| e.as_str()));
                        t.done = Some((s, r.text.into()));
                        if let (Ok((px, _, w, h)), Some(d)) = (seen, &mut a.dialog) {
                            d.image = image(&px, w, h);
                        }
                    }
                }
                let v = a.tidy_params();
                if let Some(d) = &mut a.dialog {
                    d.params = v;
                }
                a.sync_dialog();
            },
        );
    }
}

/// Every place of a text, large and small letters alike, none overlapping.
fn find_all(t: &str, what: &str) -> Vec<usize> {
    // Only the letters of ASCII change, so places are the same in both.
    let (t, what) = (t.to_ascii_lowercase(), what.to_ascii_lowercase());
    if what.is_empty() {
        return Vec::new();
    }
    t.match_indices(&what).map(|m| m.0).collect()
}
fn size(n: usize) -> String {
    match n {
        0..10_000 => format!("{n} bytes"),
        _ => format!("{:.1} kB", n as f64 / 1000.0),
    }
}
fn report(was: usize, r: &Tidied, far: Result<f32, &str>) -> String {
    let less = 100.0 - r.text.len() as f64 / was.max(1) as f64 * 100.0;
    let mut out = format!("{} → {}, {:.0} % less. ", size(was), size(r.text.len()), less.max(0.0));
    out += &match far {
        Err(e) => format!("The pictures could not be compared: {e}. "),
        Ok(d) if d < 0.02 => "Left before, right after; no difference can be seen. ".into(),
        Ok(d) => format!(
            "Left before, middle after, right what is different, which is up to {:.0} % in single pixels. ",
            d * 100.0
        ),
    };
    let done: Vec<String> = r
        .done
        .iter()
        .filter(|d| d.0 != Step::Spaces)
        .map(|(s, n)| format!("{} ({n})", s.label()))
        .collect();
    out += &done.join(", ");
    for n in &r.notes {
        out += &format!(". {n}");
    }
    out
}
/// Both drawings on grey, the largest difference of a pixel, and with it where they differ, as one picture.
type Seen = (Vec<u8>, f32, u32, u32);
fn compare(a: &str, b: &str) -> Result<Seen, String> {
    let draw = |t: &str| yarumi_vector::svg::rasterize(t.as_bytes(), Some(400)).map(|r| r.0);
    let (a, b) = (draw(a)?, draw(b)?);
    if (a.width, a.height) != (b.width, b.height) {
        return Err("they have different sizes".into());
    }
    let on = |p: &[f32; 4], i: usize| p[i] * p[3] + 0.6 * (1.0 - p[3]);
    let far: Vec<f32> = a
        .data
        .iter()
        .zip(&b.data)
        .map(|(p, q)| {
            (0..3)
                .map(|i| (on(p, i) - on(q, i)).abs())
                .fold((p[3] - q[3]).abs(), f32::max)
        })
        .collect();
    let most = far.iter().copied().fold(0.0, f32::max);
    let (w, h, gap) = (a.width as usize, a.height as usize, 12);
    let parts = if most < 0.02 { 2 } else { 3 };
    let wide = w * parts + gap * (parts - 1);
    let mut px = vec![0u8; wide * h * 4];
    for y in 0..h {
        for part in 0..parts {
            for x in 0..w {
                let i = y * w + x;
                let c = match part {
                    0 => [0, 1, 2].map(|k| on(&a.data[i], k)),
                    1 => [0, 1, 2].map(|k| on(&b.data[i], k)),
                    _ => [far[i] * 4.0, far[i] * 1.5, far[i] * 1.5],
                };
                let at = (y * wide + part * (w + gap) + x) * 4;
                px[at..at + 3].copy_from_slice(&c.map(|v| (v.clamp(0.0, 1.0) * 255.0) as u8));
                px[at + 3] = 255;
            }
        }
    }
    Ok((px, most, wide as u32, h as u32))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rows_hold_the_words_that_can_be_seen() {
        let t = "<a b=\"cdef\">\n é <x/>\n</a>";
        let w = words::words(t);
        let v = row(t, 0..12, &w, [4, 5]);
        let v: Vec<_> = v.iter().map(|w| (w.at, w.text.to_string(), w.kind)).collect();
        assert_eq!(v, [(4, "=".into(), 0), (5, "\"cde".into(), 3)]);
        // Letters that may be wider come in one piece.
        let end = 13 + t[13..].find('\n').unwrap();
        assert_eq!(row(t, 13..end, &w, [0, 99]).len(), 1);
        assert_eq!(line_of(&[0, 13, 23], 13), 2);
        assert_eq!(line_of(&[0, 13, 23], 12), 1);
        assert_eq!(find_all("aAa bAAb", "aa"), [0, 5]);
    }

    #[test]
    fn differences_are_measured_and_shown() {
        let svg = |c| {
            format!(
                "<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"40\" height=\"20\"><path fill=\"{c}\" d=\"M0 0H20V20H0z\"/></svg>"
            )
        };
        let (px, far, w, h) = compare(&svg("#000"), &svg("black")).unwrap();
        assert_eq!((far, w, h, px.len()), (0.0, 812, 200, 812 * 200 * 4));
        let (_, far, w, _) = compare(&svg("#000"), &svg("#fff")).unwrap();
        assert_eq!((far, w), (1.0, 1224));
        assert!(
            compare(
                &svg("#000"),
                "<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"9\" height=\"9\"/>"
            )
            .is_err()
        );
    }
}
