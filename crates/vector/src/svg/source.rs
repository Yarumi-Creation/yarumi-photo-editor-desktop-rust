//! A drawing next to its SVG source, for editing either.
//!
//! The source cannot say everything a drawing holds: swatches, live effects, symbols, more digits. So a changed source is
//! not simply read again. It is compared, element by element, with what the source said before, and only what differs
//! is taken over; everything else keeps the object it came from.

use super::read::{Drawing, Note, read};
use super::write::{Options, write};
use crate::geometry;
use crate::pathfinder::{Depth, plain};
use std::collections::{HashMap, HashSet};
use std::hash::{DefaultHasher, Hash, Hasher};
use std::mem::discriminant;
use std::ops::Range;
use std::sync::Arc;
use yarumi_document::Document;
use yarumi_document::art::{Art, Kind, Object, ObjectId, Page, What};
use yarumi_document::transform::Mat3;

pub struct Source {
    pub text: String,
    /// Where in the text each object of the drawing is.
    pub places: Vec<(ObjectId, Range<usize>)>,
    pub notes: Vec<String>,
    read: Drawing,
}
pub struct Applied {
    pub art: Art,
    /// From the drawing's units to the canvas.
    pub xform: Mat3,
    /// The new size of the page, if it changed.
    pub size: Option<(u32, u32)>,
    /// How many objects are not what they were.
    pub changed: usize,
    pub source: Source,
}

const MARK: &str = " data-yarumi-mark=\"";

/// The source of one drawing. `size` is that of the canvas, for drawings that do not come from an SVG file.
pub fn source(a: &Art, size: (u32, u32), digits: usize) -> Result<Source, String> {
    let mut a = a.clone();
    if a.page.is_none() {
        let (w, h) = (size.0.to_string(), size.1.to_string());
        a.page = Some(Page {
            attrs: vec![
                ("width".into(), w.clone()),
                ("height".into(), h.clone()),
                ("viewBox".into(), format!("0 0 {w} {h}")),
            ],
            canvas: [size.0, size.1],
            xform: Mat3::IDENTITY.0,
        });
    }
    let page = a.page.clone().ok_or("The drawing has no page")?;
    let mut d = Document::new(page.canvas[0], page.canvas[1], yarumi_document::Depth::U8);
    d.push(super::layer("", a.clone(), Mat3(page.xform)));
    let o = Options {
        digits,
        source: true,
        ..Default::default()
    };
    let (marked, notes) = write(&d, &o);
    // The marks tell which element came from which object, and are not for reading.
    let mut text = String::with_capacity(marked.len());
    let mut starts: HashMap<usize, ObjectId> = HashMap::new();
    let known: HashSet<ObjectId> = a.walk().iter().map(|(_, o)| o.id).collect();
    let mut seen = HashSet::new();
    let mut rest = &marked[..];
    while let Some(i) = rest.find(MARK) {
        text += &rest[..i];
        rest = &rest[i + MARK.len()..];
        let end = rest.find('"').ok_or("The source could not be written")?;
        // The first element of an object holds all others; copies in definitions come from clips and masks.
        if let (Ok(id), Some(start)) = (rest[..end].parse(), text.rfind('<'))
            && known.contains(&id)
            && seen.insert(id)
        {
            starts.insert(start, id);
        }
        rest = &rest[end + 1..];
    }
    text += rest;
    let read = read(text.as_bytes())?;
    let places = read
        .places
        .iter()
        .filter_map(|(_, r)| Some((*starts.get(&r.start)?, r.clone())))
        .collect();
    Ok(Source {
        text,
        places,
        notes,
        read,
    })
}

fn key(o: &Object, out: &mut HashMap<ObjectId, u64>) -> u64 {
    let mut h = DefaultHasher::new();
    let mut own = o.clone();
    own.id = 0;
    if let Kind::Group(c) = &mut own.kind {
        for c in std::mem::take(c) {
            key(&c, out).hash(&mut h);
        }
        "group".hash(&mut h);
    }
    // Numbers that are not numbers cannot be written, but those are no sound objects either.
    serde_json::to_string(&own).unwrap_or_default().hash(&mut h);
    let k = h.finish();
    out.insert(o.id, k);
    k
}

struct Join<'a> {
    old: &'a Art,
    /// The object of the drawing each object read from the old source stands for.
    from: HashMap<ObjectId, ObjectId>,
    was_keys: HashMap<ObjectId, u64>,
    now_keys: HashMap<ObjectId, u64>,
    /// Objects read from the old source that nobody has taken yet, by what they are.
    free: HashMap<u64, Vec<&'a Arc<Object>>>,
    spans: HashMap<ObjectId, Range<usize>>,
    places: Vec<(ObjectId, Range<usize>)>,
    used: HashSet<ObjectId>,
    next: ObjectId,
    changed: usize,
}
impl<'a> Join<'a> {
    fn claim(&mut self, id: Option<ObjectId>) -> ObjectId {
        if let Some(id) = id.filter(|id| self.used.insert(*id)) {
            return id;
        }
        self.next += 1;
        self.used.insert(self.next);
        self.next
    }
    /// An object as it was, with numbers nobody else has.
    fn same(&mut self, was: &Object, now: &Object, orig: &Object) -> Object {
        self.give_up(was);
        let mut o = orig.clone();
        o.id = self.claim(Some(o.id));
        self.place(o.id, now);
        if let Kind::Group(c) = &mut o.kind {
            let (w, n) = (was.children(), now.children());
            // Where the source shows other parts than the object has, only the whole can be found.
            let fits = w.len() == c.len() && n.len() == c.len();
            for (i, c) in c.iter_mut().enumerate() {
                let new = if fits {
                    self.same(&w[i], &n[i], c)
                } else {
                    self.renumber(c)
                };
                if new != **c {
                    *c = Arc::new(new);
                }
            }
        }
        o
    }
    fn renumber(&mut self, o: &Object) -> Object {
        let mut o = o.clone();
        o.id = self.claim(Some(o.id));
        if let Kind::Group(c) = &mut o.kind {
            for c in c {
                let new = self.renumber(c);
                if new.id != c.id || new.children() != c.children() {
                    *c = Arc::new(new);
                }
            }
        }
        o
    }
    fn give_up(&mut self, was: &Object) {
        if let Some(v) = self.was_keys.get(&was.id).and_then(|k| self.free.get_mut(k)) {
            v.retain(|o| o.id != was.id);
        }
    }
    fn place(&mut self, id: ObjectId, now: &Object) {
        if let Some(r) = self.spans.get(&now.id) {
            self.places.push((id, r.clone()));
        }
    }
    fn list(&mut self, was: &'a [Arc<Object>], now: &[Arc<Object>]) -> Vec<Arc<Object>> {
        // Who each new object probably was: the same one, then one with the same name, then one in the same order.
        let mut hints: Vec<Option<&'a Arc<Object>>> = vec![None; now.len()];
        let mut left: Vec<&'a Arc<Object>> = was.iter().collect();
        let mut by_key: HashMap<u64, Vec<usize>> = HashMap::new();
        for (i, w) in was.iter().enumerate().rev() {
            by_key.entry(self.was_keys[&w.id]).or_default().push(i);
        }
        let mut taken = HashSet::new();
        for (i, n) in now.iter().enumerate() {
            if let Some(k) = by_key.get_mut(&self.now_keys[&n.id]).and_then(Vec::pop) {
                hints[i] = Some(&was[k]);
                taken.insert(was[k].id);
            }
        }
        left.retain(|w| !taken.contains(&w.id));
        let names: HashMap<&str, usize> = left
            .iter()
            .enumerate()
            .filter(|(_, w)| !w.name.is_empty())
            .map(|(i, w)| (w.name.as_str(), i))
            .collect();
        for (i, n) in now.iter().enumerate() {
            if hints[i].is_none()
                && let Some(w) = names.get(n.name.as_str()).map(|k| left[*k])
                && taken.insert(w.id)
            {
                hints[i] = Some(w);
            }
        }
        left.retain(|w| !taken.contains(&w.id));
        let open: Vec<usize> = (0..now.len()).filter(|i| hints[*i].is_none()).collect();
        if open.len() == left.len() {
            for (i, w) in open.into_iter().zip(left) {
                if discriminant(&w.kind) == discriminant(&now[i].kind) {
                    hints[i] = Some(w);
                }
            }
        }
        now.iter().zip(hints).map(|(n, w)| Arc::new(self.one(w, n))).collect()
    }
    fn one(&mut self, hint: Option<&'a Arc<Object>>, now: &Object) -> Object {
        let k = self.now_keys[&now.id];
        let found = match hint.filter(|w| self.was_keys[&w.id] == k) {
            Some(w) => Some(w),
            None => self.free.get(&k).and_then(|v| v.first()).copied(),
        };
        let old = self.old;
        if let Some(w) = found
            && let Some(orig) = self.from.get(&w.id).and_then(|id| old.get(*id))
        {
            return self.same(w, now, orig);
        }
        self.changed += 1;
        let orig = hint.and_then(|w| Some((w, old.get(*self.from.get(&w.id)?)?)));
        let Some((was, orig)) = orig else {
            return self.fresh(now);
        };
        self.give_up(was);
        // Where the source showed something else than the object, such as the shapes a live effect makes, the new
        // source counts as a whole.
        let faithful = discriminant(&was.kind) == discriminant(&orig.kind)
            && orig.combine.is_none()
            && orig.make.is_none()
            && (was.effects.len() == orig.effects.len())
            && was.looks.len() == orig.looks.iter().filter(|l| l.on).count()
            && was.children().len() == orig.children().len()
            && !orig
                .looks
                .iter()
                .any(|l| l.on && l.pen().is_some_and(crate::ink::is_special));
        let mut o = if faithful { (**orig).clone() } else { now.clone() };
        o.id = self.claim(Some(orig.id));
        self.place(o.id, now);
        if faithful {
            macro_rules! take {
                ($($f:ident),*) => { $(if now.$f != was.$f { o.$f = now.$f.clone(); })* };
            }
            take!(name, visible, locked, xform, opacity, blend, effects, clip, mask, attrs);
            if now.looks != was.looks {
                o.looks = now.looks.clone();
                o.style = None;
            }
        }
        match (&now.kind, &was.kind) {
            (Kind::Group(n), Kind::Group(w)) => o.kind = Kind::Group(self.list(w, n)),
            (n, w) if !faithful || n != w => o.kind = n.clone(),
            _ => {}
        }
        o
    }
    fn fresh(&mut self, now: &Object) -> Object {
        let mut o = now.clone();
        o.id = self.claim(None);
        self.place(o.id, now);
        if let Kind::Group(c) = &now.kind {
            o.kind = Kind::Group(self.list(&[], c));
        }
        o
    }
}

pub type Tint<'a> = &'a dyn Fn([f32; 3]) -> [f32; 3];
impl Source {
    /// The source holds sRGB colours; `f` brings them to those of the document, as in [`apply`].
    pub fn tinted(mut self, f: Tint) -> Self {
        for o in &mut self.read.art.objects {
            Arc::make_mut(o).recolor(&|c| f(c));
        }
        self
    }
    /// The innermost object at a place in the text.
    pub fn object_at(&self, at: usize) -> Option<ObjectId> {
        let all = self.places.iter().filter(|(_, r)| r.contains(&at));
        all.min_by_key(|(_, r)| r.len()).map(|p| p.0)
    }
}

/// The drawing after its source was changed to `text`. `xform` is where the drawing lies on the canvas now.
pub fn apply(old: &Art, before: &Source, text: &str, xform: &Mat3, tint: Option<Tint>) -> Result<Applied, String> {
    let mut now = read(text.as_bytes())?;
    if let Some(f) = tint {
        for o in &mut now.art.objects {
            Arc::make_mut(o).recolor(&|c| f(c));
        }
    }
    let was = &before.read;
    let by_start: HashMap<usize, ObjectId> = before.places.iter().map(|(id, r)| (r.start, *id)).collect();
    let from = was
        .places
        .iter()
        .filter_map(|(id, r)| Some((*id, *by_start.get(&r.start)?)))
        .collect();
    let (mut was_keys, mut now_keys) = (HashMap::new(), HashMap::new());
    for o in &was.art.objects {
        key(o, &mut was_keys);
    }
    for o in &now.art.objects {
        key(o, &mut now_keys);
    }
    fn gather<'a>(v: &'a [Arc<Object>], keys: &HashMap<ObjectId, u64>, out: &mut HashMap<u64, Vec<&'a Arc<Object>>>) {
        for o in v {
            out.entry(keys[&o.id]).or_default().push(o);
            gather(o.children(), keys, out);
        }
    }
    let mut free = HashMap::new();
    gather(&was.art.objects, &was_keys, &mut free);
    let mut j = Join {
        old,
        from,
        was_keys,
        now_keys,
        free,
        spans: now.places.iter().cloned().collect(),
        places: Vec::new(),
        used: HashSet::new(),
        next: old.next_id.max(old.walk().iter().map(|(_, o)| o.id).max().unwrap_or(0)),
        changed: 0,
    };
    let objects = j.list(&was.art.objects, &now.art.objects);
    let mut art = Art {
        objects,
        next_id: j.next,
        ..old.clone()
    };
    j.changed += old.walk().iter().filter(|(_, o)| !j.used.contains(&o.id)).count();
    let same_page = was.art.page.as_ref().map(|p| &p.attrs) == now.art.page.as_ref().map(|p| &p.attrs);
    let mut place = *xform;
    if !same_page {
        // The drawing keeps where the user moved it; only what the page itself says about its scale changes.
        let back = was.xform.inverse().ok_or("The page has no size")?;
        place = xform.then_after(&back).then_after(&now.xform);
        art.page = now.art.page.clone();
        j.changed += 1;
    }
    if !art.objects.iter().all(|o| o.is_sound()) {
        return Err("Some numbers in the source are too large".into());
    }
    let size = ((was.width, was.height) != (now.width, now.height)).then_some((now.width, now.height));
    let notes = now.notes.iter().map(Note::to_string).collect();
    Ok(Applied {
        art,
        xform: place,
        size,
        changed: j.changed,
        source: Source {
            text: text.into(),
            places: j.places,
            notes,
            read: now,
        },
    })
}

/// The box around everything an object shows, with its strokes and the reach of its effects.
pub fn seen(o: &Object) -> Option<kurbo::Rect> {
    fn reach(o: &Object) -> f64 {
        let own = o.effects.iter().filter(|e| e.on).map(|e| match &e.what {
            What::Pixels(e) => e.reach() as f64,
            _ => 0.0,
        });
        own.sum::<f64>() + o.children().iter().map(|c| reach(c)).fold(0.0, f64::max)
    }
    let p = plain(o, Depth::All, 1.0).ok()?;
    let r = reach(&p);
    Some(geometry::bounds(&p, kurbo::Affine::IDENTITY)?.inflate(r, r))
}

/// The chosen objects by themselves, on a page as large as they are.
pub fn part(a: &Art, ids: &[ObjectId], digits: usize, outlines: bool) -> Result<(String, Vec<String>), String> {
    let mut list = Vec::new();
    for id in a.outermost(ids) {
        let trail = a.trail(id);
        let Some((o, around)) = trail.split_last() else {
            continue;
        };
        let m = around
            .iter()
            .fold(kurbo::Affine::IDENTITY, |m, o| m * kurbo::Affine::new(o.xform));
        let mut o = (***o).clone();
        o.xform = (m * kurbo::Affine::new(o.xform)).as_coeffs();
        list.push(o);
    }
    let b = list
        .iter()
        .filter_map(seen)
        .reduce(|a, b| a.union(b))
        .filter(|b| b.width() > 0.0 && b.height() > 0.0)
        .ok_or("Nothing that can be seen is chosen")?;
    let n = |v: f64| super::write::num(v, digits);
    let mut art = Art::default();
    for o in list {
        art.add(o, None);
    }
    let (w, h) = ((b.width().ceil() as u32).max(1), (b.height().ceil() as u32).max(1));
    art.page = Some(Page {
        attrs: vec![
            ("width".into(), n(b.width())),
            ("height".into(), n(b.height())),
            ("viewBox".into(), [b.x0, b.y0, b.width(), b.height()].map(n).join(" ")),
        ],
        canvas: [w, h],
        xform: Mat3::IDENTITY.0,
    });
    let mut d = Document::new(w, h, yarumi_document::Depth::U8);
    d.push(super::layer("", art, Mat3::IDENTITY));
    let o = Options {
        digits,
        editable: false,
        outlines,
        ..Default::default()
    };
    Ok(write(&d, &o))
}

#[cfg(test)]
mod tests {
    use super::*;
    use yarumi_document::art::{Effect, Figure, Look, Paint, Pen};

    fn rect(name: &str, x: f64) -> Object {
        let mut o = Object::new(Kind::Shape(Figure::Rect {
            w: 10.123456,
            h: 10.0,
            corners: Default::default(),
        }));
        o.name = name.into();
        o.xform[4] = x;
        o.looks.push(Look::fill(Paint::Flat([1.0, 0.0, 0.0, 1.0])));
        o.looks[0].swatch = Some(7);
        o
    }
    /// A plain one, a group with a nameless one and a live star, and a line with uneven width.
    fn sample() -> Art {
        let mut a = Art::default();
        a.add(rect("one", 5.0), None);
        let mut star = Object::new(Kind::Shape(Figure::Polygon {
            r: 9.0,
            sides: 5,
            inner: 0.5,
        }));
        star.name = "star".into();
        star.looks.push(Look::fill(Paint::Flat([0.0, 1.0, 0.0, 1.0])));
        star.effects.push(Effect {
            on: true,
            what: What::Twist { angle: 20.0 },
        });
        let mut g = Object::new(Kind::Group(vec![Arc::new(rect("", 1.0)), Arc::new(star)]));
        g.name = "group".into();
        g.symbol = Some(3);
        a.add(g, None);
        let mut l = Object::new(Kind::Shape(Figure::Line { x: 30.0, y: 0.0 }));
        l.name = "line".into();
        l.looks.push(Look::stroke(
            Paint::Flat([0.0, 0.0, 0.0, 1.0]),
            Pen {
                width: 4.0,
                widths: vec![[0.0, 0.2], [1.0, 1.0]],
                ..Default::default()
            },
        ));
        a.add(l, None);
        a
    }
    fn change(a: &Art, from: &str, to: &str) -> Applied {
        let s = source(a, (100, 100), 3).unwrap();
        assert_eq!(s.text.matches(from).count(), 1, "{from} in {}", s.text);
        apply(a, &s, &s.text.replace(from, to), &Mat3::IDENTITY, None).unwrap()
    }
    fn named<'a>(a: &'a Art, n: &str) -> &'a Object {
        a.walk().into_iter().find(|(_, o)| o.name == n).unwrap().1
    }

    #[test]
    fn a_source_that_says_the_same_changes_nothing() {
        let a = sample();
        let s = source(&a, (100, 100), 3).unwrap();
        assert!(!s.text.contains("data-yarumi-mark") && !s.text.contains("data-yarumi-object"));
        let tidy = super::super::words::tidy_lines(&s.text).unwrap();
        for t in [s.text.clone(), s.text.replace("<g ", "<!-- hello -->\n<g "), tidy] {
            let r = apply(&a, &s, &t, &Mat3::IDENTITY, None).unwrap();
            assert_eq!(r.changed, 0);
            assert!(r.art == a);
            // Every object is found in the text again, by the same number.
            assert_eq!(r.source.places.len(), 5);
            let (id, at) = &r.source.places[0];
            assert_eq!(*id, named(&a, "one").id);
            assert!(t[at.clone()].starts_with("<rect") && t[at.clone()].contains("id=\"one\""));
        }
    }

    #[test]
    fn only_what_was_edited_changes() {
        let a = sample();
        let r = change(&a, "id=\"one\" x=\"5\"", "id=\"one\" x=\"6\"");
        let (o, n) = (named(&a, "one"), named(&r.art, "one"));
        assert_eq!((n.id, n.xform[4], r.changed), (o.id, 6.0, 1));
        // More digits than the source shows, and the swatch.
        assert_eq!((&n.kind, &n.looks), (&o.kind, &o.looks));
        assert!(named(&r.art, "group") == named(&a, "group"));

        let r = change(&a, "id=\"group\"", "id=\"group\" transform=\"translate(3 4)\"");
        let g = named(&r.art, "group");
        assert_eq!((g.xform[4], g.symbol), (3.0, Some(3)));
        assert!(named(&r.art, "star") == named(&a, "star"), "still live");

        // A live effect whose shapes are edited becomes what the source says.
        let r = change(&a, "id=\"star\"", "id=\"star\" stroke=\"blue\"");
        let s = named(&r.art, "star");
        assert!(s.effects.is_empty() && s.looks.len() == 2);
        assert_eq!(s.id, named(&a, "star").id);
    }

    #[test]
    fn elements_can_move_be_copied_and_vanish() {
        let a = sample();
        let s = source(&a, (100, 100), 3).unwrap();
        let of = |n: &str| {
            let id = named(&a, n).id;
            s.text[s.places.iter().find(|p| p.0 == id).unwrap().1.clone()].to_string()
        };
        let (one, star) = (of("one"), of("star"));
        // The star out of its group, and in front of everything.
        let t = s.text.replace(&star, "").replace(&one, &format!("{star}{one}"));
        let r = apply(&a, &s, &t, &Mat3::IDENTITY, None).unwrap();
        assert!(named(&r.art, "star") == named(&a, "star"));
        assert_eq!((r.art.objects.len(), named(&r.art, "group").children().len()), (4, 1));
        // Twice the same: one of them gets a new number.
        let t = s.text.replace(&one, &format!("{one}{one}"));
        let r = apply(&a, &s, &t, &Mat3::IDENTITY, None).unwrap();
        let ids: HashSet<_> = r.art.walk().iter().map(|(_, o)| o.id).collect();
        assert_eq!((r.art.walk().len(), ids.len()), (6, 6));
        assert!(r.art.next_id >= *ids.iter().max().unwrap());
        // A group and a copy of its part before it, which must not end up with one number.
        let t = s.text.replace(&one, &format!("{one}{star}"));
        let r = apply(&a, &s, &t, &Mat3::IDENTITY, None).unwrap();
        let ids: HashSet<_> = r.art.walk().iter().map(|(_, o)| o.id).collect();
        assert_eq!((r.art.walk().len(), ids.len()), (6, 6));
        let r = apply(&a, &s, &s.text.replace(&one, ""), &Mat3::IDENTITY, None).unwrap();
        assert_eq!((r.art.objects.len(), r.changed), (2, 1));
        assert!(apply(&a, &s, &s.text.replace("</svg>", ""), &Mat3::IDENTITY, None).is_err());
    }

    #[test]
    fn edited_texts_and_figures_win_over_the_saved_numbers() {
        let mut a = Art::default();
        let mut star = Object::new(Kind::Shape(Figure::Polygon {
            r: 9.0,
            sides: 5,
            inner: 0.5,
        }));
        star.name = "star".into();
        star.looks.push(Look::fill(Paint::Flat([0.0, 1.0, 0.0, 1.0])));
        a.add(star, None);
        let r = change(&a, "fill=\"#00ff00\"", "fill=\"red\"");
        assert!(matches!(
            named(&r.art, "star").kind,
            Kind::Shape(Figure::Polygon { .. })
        ));
        let s = source(&a, (100, 100), 3).unwrap();
        let at = s.text.find(" d=\"").unwrap() + 4;
        let end = at + s.text[at..].find('"').unwrap();
        let t = format!("{}M0 0L9 0L9 9Z{}", &s.text[..at], &s.text[end..]);
        let r = apply(&a, &s, &t, &Mat3::IDENTITY, None).unwrap();
        assert!(matches!(&named(&r.art, "star").kind, Kind::Shape(Figure::Path(c)) if c[0].nodes.len() == 3));

        let t = crate::TextSpec {
            text: "Hello\nyou".into(),
            tracking: 1.0,
            ..Default::default()
        };
        let mut a = Art::default();
        let mut o = Object::new(Kind::Text(serde_json::to_value(&t).unwrap()));
        o.name = "text".into();
        o.looks.push(Look::fill(Paint::Flat([0.0, 0.0, 0.0, 1.0])));
        a.add(o, None);
        let s = source(&a, (100, 100), 3).unwrap();
        let i = s.text.rfind("you").unwrap();
        let t = format!("{}all{}", &s.text[..i], &s.text[i + 3..]);
        let r = apply(&a, &s, &t, &Mat3::IDENTITY, None).unwrap();
        let shown = format!("{:?}", r.art);
        assert!(shown.contains("all") && !shown.contains("you"), "{shown}");
    }

    #[test]
    fn a_moved_drawing_follows_its_page() {
        let svg = "<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"48\" height=\"48\" viewBox=\"0 0 24 24\"><path id=\"p\" d=\"M0 0H9V9Z\"/></svg>";
        let d = read(svg.as_bytes()).unwrap();
        let s = source(&d.art, (999, 999), 3).unwrap();
        assert!(s.text.contains("viewBox=\"0 0 24 24\""));
        let moved = Mat3::translate(100.0, 0.0).then_after(&d.xform);
        let r = apply(&d.art, &s, &s.text.replace("0 0 24 24", "0 0 12 12"), &moved, None).unwrap();
        assert_eq!(r.xform.apply(1.0, 1.0), (104.0, 4.0));
        assert_eq!(r.size, None);
        let r = apply(
            &d.art,
            &s,
            &s.text.replace("width=\"48\"", "width=\"96\""),
            &moved,
            None,
        )
        .unwrap();
        assert_eq!(r.size, Some((96, 48)));
    }

    #[test]
    fn a_part_has_a_page_of_its_size() {
        let a = sample();
        let (t, _) = part(&a, &[named(&a, "one").id], 2, false).unwrap();
        assert!(t.contains("viewBox=\"5 0 10.12 10\""), "{t}");
        assert!(part(&a, &[], 2, false).is_err());
    }
}
