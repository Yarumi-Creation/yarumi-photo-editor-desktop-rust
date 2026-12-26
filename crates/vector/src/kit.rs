//! Keeping objects like the swatches, styles and symbols they refer to.

use crate::geometry;
use crate::text::{LETTERS, PARAGRAPHS, TextSpec};
use kurbo::{Affine, Rect, Shape as _};
use std::sync::Arc;
use yarumi_document::art::{Kind, Look, Object, ObjectId, Paint};
use yarumi_document::kit::{Kit, KitId, Named, Style, Swatch, Symbol, TextStyle};
use yarumi_document::{Document, Layer, LayerKind};

type List = Vec<Arc<Object>>;

fn holds(o: &Object, want: &dyn Fn(&Object) -> bool) -> bool {
    want(o) || o.children().iter().any(|c| holds(c, want))
}
/// Change the wanted objects of a list and copy nothing else. False when there are none.
fn visit(list: &mut List, want: &dyn Fn(&Object) -> bool, f: &mut dyn FnMut(&mut Object)) -> bool {
    let mut any = false;
    for o in list.iter_mut().filter(|o| holds(o, want)) {
        any = true;
        let o = Arc::make_mut(o);
        if want(o) {
            f(o);
        }
        if let Kind::Group(c) = &mut o.kind {
            visit(c, want, f);
        }
    }
    any
}
/// The same in every drawing and symbol of a document.
fn everywhere(d: &mut Document, want: &dyn Fn(&Object) -> bool, f: &mut dyn FnMut(&mut Object)) {
    fn layers(l: &mut Arc<Layer>, want: &dyn Fn(&Object) -> bool, f: &mut dyn FnMut(&mut Object)) {
        fn has(l: &Layer, want: &dyn Fn(&Object) -> bool) -> bool {
            match &l.kind {
                LayerKind::Group(c) => c.iter().any(|l| has(l, want)),
                LayerKind::Derived { source, .. } => source
                    .art
                    .as_ref()
                    .is_some_and(|a| a.objects.iter().any(|o| holds(o, want))),
                _ => false,
            }
        }
        if !has(l, want) {
            return;
        }
        match &mut Arc::make_mut(l).kind {
            LayerKind::Group(c) => c.iter_mut().for_each(|l| layers(l, want, f)),
            LayerKind::Derived { source, .. } => {
                if let Some(a) = &mut source.art {
                    let a = Arc::make_mut(a);
                    visit(&mut a.objects, want, f);
                    // Copies of a symbol's parts came without numbers.
                    a.repair();
                    source.stale = true;
                }
            }
            _ => {}
        }
    }
    d.layers.iter_mut().for_each(|l| layers(l, want, f));
    for s in &mut d.kit.symbols {
        visit(&mut s.parts, want, f);
    }
}

// ---- Swatches -----------------------------------------------------------------------------------------------------

fn uses(o: &Object, id: KitId) -> bool {
    o.looks.iter().any(|l| l.swatch == Some(id))
}
/// Give a fill or stroke the colours of a swatch. `frame` places a gradient that was none before.
pub fn paint(l: &mut Look, s: &Swatch, frame: Rect) {
    l.paint = match (&s.paint, &l.paint) {
        (Paint::Ramp(new), Paint::Ramp(old)) => {
            let mut r = new.clone();
            (r.xform, r.focus) = (old.xform, old.focus);
            Paint::Ramp(r)
        }
        (Paint::Ramp(new), _) => {
            let mut r = new.clone();
            r.xform = [frame.width(), 0.0, 0.0, frame.height(), frame.x0, frame.y0];
            Paint::Ramp(r)
        }
        (Paint::Tile(new), Paint::Tile(old)) => {
            let mut t = new.clone();
            Arc::make_mut(&mut t).xform = old.xform;
            Paint::Tile(t)
        }
        (Paint::Net(new), _) => {
            // A net has the size it was made with; it is stretched over the new object.
            let mut p = Paint::Net(new.clone());
            let r = crate::net::frame(new);
            let k = [r.width(), r.height()].map(|v| if v > 1e-9 { 1.0 / v } else { 1.0 });
            let m = Affine::translate((frame.x0, frame.y0))
                * Affine::scale_non_uniform(frame.width() * k[0], frame.height() * k[1])
                * Affine::translate((-r.x0, -r.y0));
            crate::make::place(&mut p, m);
            p
        }
        (p, _) => p.clone(),
    };
    l.swatch = Some(s.id);
}
fn frame(o: &Object) -> Rect {
    geometry::path(o).map_or(Rect::new(0.0, 0.0, 1.0, 1.0), |p| p.bounding_box())
}
/// Change a swatch and everything painted with it.
pub fn set_swatch(d: &mut Document, new: Swatch) {
    let Some(s) = d.kit.swatches.iter_mut().find(|s| s.id == new.id) else {
        return;
    };
    let same = s.paint == new.paint;
    *s = new.clone();
    if same {
        return;
    }
    for l in d.kit.styles.iter_mut().flat_map(|s| &mut s.looks) {
        if l.swatch == Some(new.id) {
            paint(l, &new, Rect::new(0.0, 0.0, 1.0, 1.0));
        }
    }
    everywhere(d, &|o| uses(o, new.id), &mut |o| {
        let f = frame(o);
        for l in o.looks.iter_mut().filter(|l| l.swatch == Some(new.id)) {
            paint(l, &new, f);
        }
    });
}
/// Objects keep the colours but no longer follow.
pub fn remove_swatch(d: &mut Document, id: KitId) {
    d.kit.swatches.retain(|s| s.id != id);
    let free = |l: &mut Look| {
        if l.swatch == Some(id) {
            l.swatch = None;
        }
    };
    d.kit.styles.iter_mut().flat_map(|s| &mut s.looks).for_each(free);
    everywhere(d, &|o| uses(o, id), &mut |o| o.looks.iter_mut().for_each(free));
}

// ---- Styles -------------------------------------------------------------------------------------------------------

/// A style that looks like an object.
pub fn style_of(o: &Object, id: KitId, name: &str) -> Style {
    let f = frame(o);
    Style {
        id,
        name: name.into(),
        looks: o.looks.clone(),
        opacity: o.opacity,
        blend: o.blend,
        effects: o.effects.clone(),
        frame: [f.x0, f.y0, f.width(), f.height()],
    }
}
pub fn dress(o: &mut Object, s: &Style) {
    let to = frame(o);
    let [x, y, w, h] = s.frame;
    let k = |a: f64, b: f64| if b.abs() > 1e-9 && a.abs() > 1e-9 { a / b } else { 1.0 };
    let m = Affine::translate((to.x0, to.y0))
        * Affine::scale_non_uniform(k(to.width(), w), k(to.height(), h))
        * Affine::translate((-x, -y));
    o.looks = s.looks.clone();
    for l in &mut o.looks {
        if let Paint::Ramp(r) = &mut l.paint {
            r.xform = (m * geometry::affine(&r.xform)).as_coeffs();
        }
    }
    o.effects.clone_from(&s.effects);
    (o.opacity, o.blend, o.style) = (s.opacity, s.blend, Some(s.id));
}
pub fn set_style(d: &mut Document, new: Style) {
    let Some(s) = d.kit.styles.iter_mut().find(|s| s.id == new.id) else {
        return;
    };
    let same = (&s.looks, &s.effects, s.opacity, s.blend) == (&new.looks, &new.effects, new.opacity, new.blend);
    *s = new.clone();
    if !same {
        everywhere(d, &|o| o.style == Some(new.id), &mut |o| dress(o, &new));
    }
}
pub fn remove_style(d: &mut Document, id: KitId) {
    d.kit.styles.retain(|s| s.id != id);
    everywhere(d, &|o| o.style == Some(id), &mut |o| o.style = None);
}

// ---- Text styles --------------------------------------------------------------------------------------------------

fn names(paragraph: bool) -> (&'static str, &'static [&'static str]) {
    if paragraph {
        ("para_style", &PARAGRAPHS)
    } else {
        ("char_style", &LETTERS)
    }
}
/// Whether an object is a text that follows a style.
pub fn follows(o: &Object, t: &TextStyle) -> bool {
    matches!(&o.kind, Kind::Text(v) if v[names(t.paragraph).0].as_u64() == Some(t.id))
}
pub fn text_style_of(s: &TextSpec, id: KitId, name: &str, paragraph: bool) -> TextStyle {
    let all = serde_json::to_value(s).unwrap_or_default();
    let list = names(paragraph).1.iter();
    TextStyle {
        id,
        name: name.into(),
        paragraph,
        values: list
            .filter_map(|k| Some((k.to_string(), all.get(*k)?.clone())))
            .collect(),
    }
}
/// Give a text a style. False for other objects.
pub fn dress_text(o: &mut Object, t: &TextStyle) -> bool {
    let Kind::Text(serde_json::Value::Object(v)) = &mut o.kind else {
        return false;
    };
    let (own, list) = names(t.paragraph);
    for k in list {
        // What a style does not say is as usual.
        match t.values.get(*k) {
            Some(x) => drop(v.insert(k.to_string(), x.clone())),
            None => drop(v.remove(*k)),
        }
    }
    v.insert(own.into(), t.id.into());
    true
}
pub fn set_text_style(d: &mut Document, new: TextStyle) {
    let Some(t) = d.kit.texts.iter_mut().find(|t| t.id == new.id) else {
        return;
    };
    t.clone_from(&new);
    everywhere(d, &|o| follows(o, &new), &mut |o| {
        dress_text(o, &new);
    });
}
pub fn remove_text_style(d: &mut Document, id: KitId) {
    let Some(i) = d.kit.texts.iter().position(|t| t.id == id) else {
        return;
    };
    let t = d.kit.texts.remove(i);
    everywhere(d, &|o| follows(o, &t), &mut |o| {
        if let Kind::Text(serde_json::Value::Object(v)) = &mut o.kind {
            v.remove(names(t.paragraph).0);
        }
    });
}

// ---- Symbols ------------------------------------------------------------------------------------------------------

/// Equal but for the numbers of the objects.
fn alike(a: &Object, b: &Object) -> bool {
    let rest = |o: &Object| {
        (
            o.visible,
            o.locked,
            o.xform,
            o.opacity,
            o.blend,
            o.combine,
            o.symbol,
            o.style,
            o.make.clone(),
        )
    };
    let more = |o: &Object| (o.name.clone(), o.clip.clone(), o.mask.clone());
    rest(a) == rest(b)
        && a.looks == b.looks
        && a.effects == b.effects
        && a.attrs == b.attrs
        && match (&a.kind, &b.kind) {
            (Kind::Group(x), Kind::Group(y)) => same(x, y),
            (x, y) => x == y,
        }
        && more(a) == more(b)
}
fn same(a: &[Arc<Object>], b: &[Arc<Object>]) -> bool {
    a.len() == b.len() && a.iter().zip(b).all(|(a, b)| Arc::ptr_eq(a, b) || alike(a, b))
}
/// Whether something holds a symbol, also inside other symbols.
fn reaches(kit: &Kit, list: &[Arc<Object>], id: KitId, depth: usize) -> bool {
    depth > 0
        && list.iter().any(|o| {
            o.symbol
                .is_some_and(|s| s == id || kit.symbol(s).is_some_and(|s| reaches(kit, &s.parts, id, depth - 1)))
                || reaches(kit, o.children(), id, depth - 1)
        })
}
/// Numbers are given anew where the parts are put.
fn blank(list: &[Arc<Object>]) -> List {
    let one = |o: &Arc<Object>| {
        let mut o = (**o).clone();
        o.id = 0;
        if let Kind::Group(c) = &mut o.kind {
            *c = blank(c);
        }
        Arc::new(o)
    };
    list.iter().map(one).collect()
}

/// Make a group a symbol. The group becomes the first of its copies.
pub fn new_symbol(kit: &mut Kit, g: &mut Object, name: &str) -> KitId {
    let id = kit.new_id();
    kit.symbols.push(Symbol {
        id,
        name: name.into(),
        tags: String::new(),
        parts: blank(g.children()),
    });
    g.symbol = Some(id);
    id
}
/// A copy of a symbol, to be added to a drawing.
pub fn copy_of(s: &Symbol) -> Object {
    let mut o = Object::new(Kind::Group(s.parts.clone()));
    o.name.clone_from(&s.name);
    o.symbol = Some(s.id);
    o
}
/// After a change in one copy of a symbol, change the symbol and all other copies. Called when a step is complete.
// shortcut: compares every copy with its symbol, remember which copy was entered if thousands of copies are used.
pub fn spread(d: &mut Document, layer: yarumi_document::LayerId) {
    let art = |d: &Document| match &d.layer(layer)?.kind {
        LayerKind::Derived { source, .. } => source.art.clone(),
        _ => None,
    };
    let Some(a) =
        art(d).filter(|a| !d.kit.symbols.is_empty() && a.objects.iter().any(|o| holds(o, &|o| o.symbol.is_some())))
    else {
        return;
    };
    // Innermost first: what they are in changes with them.
    let mut changed: Vec<(usize, KitId, ObjectId)> = Vec::new();
    for (level, o) in a.walk() {
        if let Some(s) = o.symbol.and_then(|s| d.kit.symbol(s))
            && !same(&s.parts, o.children())
        {
            changed.push((level, s.id, o.id));
        }
    }
    changed.sort_by_key(|c| std::cmp::Reverse(c.0));
    for (_, id, from) in changed {
        let Some(mut parts) = art(d).and_then(|a| Some(blank(a.get(from)?.children()))) else {
            continue;
        };
        // A symbol cannot be inside itself.
        let kit = d.kit.clone();
        let own = |o: &Object| {
            o.symbol
                .is_some_and(|s| s == id || kit.symbol(s).is_some_and(|s| reaches(&kit, &s.parts, id, 32)))
        };
        visit(&mut parts, &own, &mut |o| o.symbol = None);
        let Some(s) = d.kit.symbols.iter_mut().find(|s| s.id == id) else {
            continue;
        };
        s.parts.clone_from(&parts);
        everywhere(d, &|o| o.symbol == Some(id) && !same(o.children(), &parts), &mut |o| {
            // The one being worked on keeps the numbers of its parts, which are chosen.
            if o.id != from {
                o.kind = Kind::Group(parts.clone());
            }
        });
    }
}
pub fn remove_symbol(d: &mut Document, id: KitId) {
    d.kit.symbols.retain(|s| s.id != id);
    everywhere(d, &|o| o.symbol == Some(id), &mut |o| o.symbol = None);
}

// ---- Between documents --------------------------------------------------------------------------------------------

/// Take over from another document what `list` refers to, and change the references to the new numbers.
pub fn adopt(kit: &mut Kit, from: &Kit, list: &mut List) {
    fn wanted(o: &Object) -> bool {
        matches!(&o.kind, Kind::Text(v) if v["char_style"].is_u64() || v["para_style"].is_u64())
            || o.symbol.is_some()
            || o.style.is_some()
            || o.looks.iter().any(|l| l.swatch.is_some())
    }
    let swatch = |kit: &mut Kit, id: KitId| {
        let s = from.swatch(id)?;
        if let Some(k) = kit.swatches.iter().find(|k| (&k.name, &k.paint) == (&s.name, &s.paint)) {
            return Some(k.id);
        }
        let id = kit.new_id();
        kit.swatches.push(Swatch { id, ..s.clone() });
        Some(id)
    };
    let looks = |kit: &mut Kit, v: &mut Vec<Look>| {
        for l in v {
            l.swatch = l.swatch.and_then(|s| swatch(kit, s));
        }
    };
    visit(list, &wanted, &mut |o| {
        looks(kit, &mut o.looks);
        for t in from.texts.iter().filter(|t| follows(o, t)).cloned().collect::<Vec<_>>() {
            let twin = kit
                .texts
                .iter()
                .find(|k| (&k.name, k.paragraph, &k.values) == (&t.name, t.paragraph, &t.values));
            let id = twin.map(|k| k.id).unwrap_or_else(|| {
                let id = kit.new_id();
                kit.texts.push(TextStyle { id, ..t.clone() });
                id
            });
            if let Kind::Text(v) = &mut o.kind {
                v[names(t.paragraph).0] = id.into();
            }
        }
        o.style = o.style.and_then(|id| {
            let mut s = from.style(id)?.clone();
            looks(kit, &mut s.looks);
            if let Some(k) = kit.styles.iter().find(|k| (&k.name, &k.looks) == (&s.name, &s.looks)) {
                return Some(k.id);
            }
            s.id = kit.new_id();
            kit.styles.push(s);
            Some(kit.next_id)
        });
    });
    // Symbols after what they are made of, innermost first.
    fn symbols(kit: &mut Kit, from: &Kit, list: &mut List) {
        for o in list.iter_mut().filter(|o| holds(o, &|o| o.symbol.is_some())) {
            let o = Arc::make_mut(o);
            if let Kind::Group(c) = &mut o.kind {
                symbols(kit, from, c);
            }
            let Some(s) = o.symbol.take().and_then(|s| from.symbol(s)) else {
                continue;
            };
            let twin = kit
                .symbols
                .iter()
                .find(|k| k.name == s.name && same(&k.parts, o.children()));
            o.symbol = Some(match twin {
                Some(k) => k.id,
                None => {
                    let id = kit.new_id();
                    kit.symbols.push(Symbol {
                        id,
                        parts: blank(o.children()),
                        ..s.clone()
                    });
                    id
                }
            });
        }
    }
    symbols(kit, from, list);
}
/// Everything another document has to offer. Returns how many things are new.
pub fn import(kit: &mut Kit, from: &Kit) -> usize {
    let count = |k: &Kit| k.swatches.len() + k.styles.len() + k.symbols.len() + k.texts.len() + k.brushes.len();
    let was = count(kit);
    let mut list: List = from.symbols.iter().map(|s| Arc::new(copy_of(s))).collect();
    // Objects that show each style and swatch bring them along.
    for s in &from.styles {
        let mut o = Object::new(Kind::Group(Vec::new()));
        o.style = Some(s.id);
        list.push(Arc::new(o));
    }
    for s in &from.swatches {
        let mut l = Look::fill(s.paint.clone());
        l.swatch = Some(s.id);
        let mut o = Object::new(Kind::Group(Vec::new()));
        o.looks.push(l);
        list.push(Arc::new(o));
    }
    for t in &from.texts {
        let mut o = Object::new(Kind::Text(serde_json::json!({})));
        dress_text(&mut o, t);
        list.push(Arc::new(o));
    }
    adopt(kit, from, &mut list);
    for b in &from.brushes {
        if !kit.brushes.iter().any(|k| (&k.name, &k.brush) == (&b.name, &b.brush)) {
            let id = kit.new_id();
            kit.brushes.push(Named { id, ..b.clone() });
        }
    }
    count(kit) - was
}

#[cfg(test)]
mod tests {
    use super::*;
    use yarumi_document::art::{Art, Figure, Ramp, Stop};
    use yarumi_document::transform::Mat3;
    use yarumi_document::{Depth, LayerId};

    const RED: Paint = Paint::Flat([1.0, 0.0, 0.0, 1.0]);
    const BLUE: Paint = Paint::Flat([0.0, 0.0, 1.0, 1.0]);

    fn sq(w: f64, p: Paint) -> Object {
        let mut o = Object::new(Kind::Shape(Figure::Rect {
            w,
            h: w,
            corners: Default::default(),
        }));
        o.looks.push(Look::fill(p));
        o
    }
    fn doc(objects: Vec<Object>) -> (Document, LayerId) {
        let mut d = Document::new(100, 100, Depth::U8);
        let mut a = Art::default();
        for o in objects {
            a.add(o, None);
        }
        let id = d.push(crate::svg::layer("Drawing", a, Mat3::IDENTITY));
        (d, id)
    }
    fn art(d: &Document, id: LayerId) -> Arc<Art> {
        match &d.layer(id).unwrap().kind {
            LayerKind::Derived { source, .. } => source.art.clone().unwrap(),
            _ => panic!(),
        }
    }
    fn edit(d: &mut Document, id: LayerId, f: impl FnOnce(&mut Art)) {
        if let LayerKind::Derived { source, .. } = &mut d.layer_mut(id).unwrap().kind {
            f(Arc::make_mut(source.art.as_mut().unwrap()));
        }
    }

    #[test]
    fn a_swatch_changes_everything_painted_with_it() {
        let mut s = Swatch {
            id: 1,
            name: "Brand".into(),
            group: String::new(),
            paint: RED,
        };
        let mut o = sq(10.0, BLUE);
        paint(&mut o.looks[0], &s, Rect::ZERO);
        let (mut d, id) = doc(vec![o, sq(5.0, RED)]);
        d.kit.swatches.push(s.clone());
        s.paint = BLUE;
        set_swatch(&mut d, s.clone());
        let a = art(&d, id);
        assert_eq!(
            (&a.objects[0].looks[0].paint, &a.objects[1].looks[0].paint),
            (&BLUE, &RED)
        );
        remove_swatch(&mut d, 1);
        s.paint = RED;
        set_swatch(&mut d, s);
        assert_eq!(art(&d, id).objects[0].looks[0].paint, BLUE);
    }
    #[test]
    fn styles_fit_their_gradients() {
        let stops = [0.0, 1.0].map(|at| Stop { at, color: [at; 4] }).to_vec();
        let from = sq(10.0, Paint::Ramp(Ramp::between([0.0, 0.0], [10.0, 0.0], stops)));
        let s = style_of(&from, 1, "Shiny");
        let mut o = sq(40.0, RED);
        dress(&mut o, &s);
        let Paint::Ramp(r) = &o.looks[0].paint else { panic!() };
        assert_eq!((r.xform[0], o.style), (40.0, Some(1)));
        let (mut d, id) = doc(vec![o]);
        d.kit.styles.push(s.clone());
        set_style(&mut d, Style { opacity: 0.5, ..s });
        assert_eq!(art(&d, id).objects[0].opacity, 0.5);
    }
    #[test]
    fn texts_follow_their_style() {
        let of = |s: &TextSpec| Object::new(Kind::Text(serde_json::to_value(s).unwrap()));
        let mut s = TextSpec {
            text: "Head".into(),
            size: 80.0,
            leading: 2.0,
            ..Default::default()
        };
        let (mut d, layer) = doc(vec![of(&TextSpec::default()), of(&TextSpec::default())]);
        let id = d.kit.new_id();
        let t = text_style_of(&s, id, "Heading", false);
        d.kit.texts.push(t.clone());
        let first = art(&d, layer).objects[0].id;
        edit(&mut d, layer, |a| assert!(dress_text(a.get_mut(first).unwrap(), &t)));
        s.weight = 700;
        set_text_style(&mut d, text_style_of(&s, id, "Heading", false));
        let texts = |d: &Document| -> Vec<TextSpec> {
            art(d, layer)
                .objects
                .iter()
                .map(|o| geometry::text_of(o).unwrap())
                .collect()
        };
        let v = texts(&d);
        // Only the letters, and only of the one that follows.
        assert_eq!(
            (v[0].size, v[0].weight, v[0].leading, v[0].char_style),
            (80.0, 700, 1.2, Some(id))
        );
        assert_eq!(v[1], TextSpec::default());
        assert_eq!(import(&mut Kit::default(), &d.kit), 1);
        remove_text_style(&mut d, id);
        assert_eq!((texts(&d)[0].char_style, texts(&d)[0].size), (None, 80.0));
    }
    #[test]
    fn all_copies_of_a_symbol_follow() {
        let mut g = Object::new(Kind::Group(vec![Arc::new(sq(10.0, RED))]));
        let mut kit = Kit::default();
        let inner = new_symbol(&mut kit, &mut g, "Dot");
        // A second symbol that holds the first twice.
        let mut two = g.clone();
        two.xform[4] = 20.0;
        let mut h = Object::new(Kind::Group(vec![Arc::new(g.clone()), Arc::new(two)]));
        let outer = new_symbol(&mut kit, &mut h, "Pair");
        let (mut d, id) = doc(vec![g, h.clone(), h]);
        d.kit = kit;
        let before = d.kit.clone();
        spread(&mut d, id);
        assert_eq!(before, d.kit, "nothing was changed");
        // Change the square in one copy inside a pair.
        let one = art(&d, id).objects[1].children()[1].children()[0].id;
        edit(&mut d, id, |a| a.get_mut(one).unwrap().looks[0].paint = BLUE);
        spread(&mut d, id);
        let a = art(&d, id);
        let blue = a
            .walk()
            .iter()
            .filter(|(_, o)| o.looks.first().is_some_and(|l| l.paint == BLUE))
            .count();
        assert_eq!(blue, 5);
        assert_eq!(
            a.get(one).unwrap().looks[0].paint,
            BLUE,
            "the part that was changed kept its number"
        );
        let mut ids: Vec<ObjectId> = a.walk().iter().map(|(_, o)| o.id).collect();
        let n = ids.len();
        ids.sort_unstable();
        ids.dedup();
        assert_eq!(ids.len(), n);
        assert!(same(&d.kit.symbol(outer).unwrap().parts, a.objects[1].children()));
        // A symbol put into itself becomes a plain group there.
        let copy = copy_of(d.kit.symbol(outer).unwrap());
        let into = a.objects[0].id;
        edit(&mut d, id, |a| {
            a.add(copy, Some(into));
        });
        spread(&mut d, id);
        assert!(!reaches(&d.kit, &d.kit.symbol(inner).unwrap().parts, inner, 32));
        let deep = art(&d, id).walk().iter().map(|w| w.0).max().unwrap();
        assert!(deep < 6, "{deep}");
        remove_symbol(&mut d, inner);
        assert!(!art(&d, id).walk().iter().any(|(_, o)| o.symbol == Some(inner)));
    }
    #[test]
    fn another_document_takes_what_it_needs() {
        let mut from = Kit::default();
        let s = Swatch {
            id: from.new_id(),
            name: "Brand".into(),
            group: String::new(),
            paint: RED,
        };
        let mut o = sq(10.0, BLUE);
        paint(&mut o.looks[0], &s, Rect::ZERO);
        from.swatches.push(s);
        let mut g = Object::new(Kind::Group(vec![Arc::new(o)]));
        new_symbol(&mut from, &mut g, "Dot");
        let mut to = Kit {
            next_id: 40,
            ..Default::default()
        };
        let mut list = vec![Arc::new(g.clone())];
        adopt(&mut to, &from, &mut list);
        assert_eq!((list[0].symbol, to.swatches[0].id), (Some(42), 41));
        assert_eq!(list[0].children()[0].looks[0].swatch, Some(41));
        // Again brings nothing new.
        adopt(&mut to, &from, &mut vec![Arc::new(g)]);
        assert_eq!((to.symbols.len(), to.swatches.len()), (1, 1));
        assert_eq!((import(&mut to, &from), import(&mut Kit::default(), &from)), (0, 2));
    }
}
