//! Documents with several pages of one size. Every page is a group layer; only the current one is visible, so painting,
//! undo, saving and exporting need to know nothing about pages.

use crate::{Document, Layer, LayerId, LayerKind, TileMap};
use serde::{Deserialize, Serialize};
use std::sync::Arc;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Book {
    /// The group layer of each page, in reading order.
    pub pages: Vec<LayerId>,
    pub current: usize,
    pub right_to_left: bool,
    /// Pixels at every edge that are cut off after printing.
    pub bleed: f32,
    /// Distance from the cut to where nothing important should be placed.
    pub margin: f32,
}

/// Make the whole document the first page, or add an empty page after the current one.
pub fn add_page(doc: &mut Document) -> LayerId {
    let n = doc.book.as_ref().map_or(1, |b| b.pages.len() + 1);
    let name = format!("Page {n}");
    if doc.book.is_none() {
        let mut g = Layer::new(name, LayerKind::Group(std::mem::take(&mut doc.layers)));
        g.id = doc.next_id;
        doc.next_id += 1;
        let id = g.id;
        doc.layers.push(Arc::new(g));
        doc.book = Some(Book {
            pages: vec![id],
            current: 0,
            right_to_left: false,
            bleed: 0.0,
            margin: 0.0,
        });
        return id;
    }
    let paper = Layer::new("Paper", LayerKind::Fill([1.0; 4]));
    let ink = Layer::new("Drawing", LayerKind::Raster(TileMap::default()));
    let id = doc.push(Layer::new(name, LayerKind::Group(vec![Arc::new(paper), Arc::new(ink)])));
    if let Some(b) = &mut doc.book {
        let at = (b.current + 1).min(b.pages.len());
        b.pages.insert(at, id);
        go(doc, at);
    }
    id
}

/// Show another page.
pub fn go(doc: &mut Document, page: usize) {
    let Some(b) = &mut doc.book else { return };
    b.current = page.min(b.pages.len().saturating_sub(1));
    let b = b.clone();
    for l in &mut doc.layers {
        if let Some(i) = b.pages.iter().position(|p| *p == l.id)
            && l.visible != (i == b.current)
        {
            Arc::make_mut(l).visible = i == b.current;
        }
    }
}

/// The document with only this page visible.
pub fn page(doc: &Document, i: usize) -> Document {
    let mut d = doc.clone();
    go(&mut d, i);
    d
}

impl Book {
    pub fn repair(&mut self, exists: impl Fn(LayerId) -> bool) {
        let now = self.pages.get(self.current).copied();
        self.pages.retain(|p| exists(*p));
        self.current = self
            .pages
            .iter()
            .position(|p| Some(*p) == now)
            .unwrap_or(self.current.min(self.pages.len().saturating_sub(1)));
        for v in [&mut self.bleed, &mut self.margin] {
            *v = if v.is_finite() { v.clamp(0.0, 10_000.0) } else { 0.0 };
        }
    }
    /// Pages as they lie side by side; the first stands alone, as in a printed book. Left to right as seen.
    pub fn spreads(&self) -> Vec<Vec<usize>> {
        let mut v: Vec<Vec<usize>> = Vec::new();
        for i in 0..self.pages.len() {
            if i % 2 == 0 && i > 0 {
                v.last_mut().unwrap_or(&mut Vec::new()).push(i);
            } else {
                v.push(vec![i]);
            }
        }
        if self.right_to_left {
            v.iter_mut().for_each(|s| s.reverse());
        }
        v
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::composite::flatten;
    use crate::{Command, Depth, Editor};

    #[test]
    fn pages_come_go_and_keep_their_pictures() {
        let mut d = Document::new(20, 20, Depth::U8);
        d.push(Layer::new("Red", LayerKind::Fill([1.0, 0.0, 0.0, 1.0])));
        add_page(&mut d);
        assert_eq!(flatten(&d).data[0], [1.0, 0.0, 0.0, 1.0]);
        let second = add_page(&mut d);
        add_page(&mut d);
        assert_eq!(d.book.as_ref().unwrap().current, 2);
        assert_eq!(flatten(&d).data[0], [1.0; 4]);
        assert_eq!(flatten(&page(&d, 0)).data[0], [1.0, 0.0, 0.0, 1.0]);
        let mut e = Editor::new(d, "Open");
        assert!(e.execute(Command::Flatten).is_err(), "would mix the pages");
        e.execute(Command::Delete(vec![second])).unwrap();
        let b = e.doc().book.clone().unwrap();
        assert_eq!((b.pages.len(), b.current), (2, 1));
        assert_eq!(b.spreads(), [vec![0], vec![1]]);
        let five = Book {
            pages: vec![1, 2, 3, 4, 5],
            right_to_left: true,
            ..b
        };
        assert_eq!(five.spreads(), [vec![0], vec![2, 1], vec![4, 3]]);
    }
}
