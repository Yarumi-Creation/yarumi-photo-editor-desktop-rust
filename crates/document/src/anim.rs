//! Frame-by-frame animation. A track is a group layer whose children are its drawings; each drawing is shown for a
//! run of frames. Layers outside of tracks are background and stay. Playing, onion skins and exports all look at
//! documents made by [`at`], so no second drawing engine is involved.

use crate::composite::flatten;
use crate::transform::{Mat3, warp};
use crate::{Command, Document, Layer, LayerId, LayerKind, Raster, TileMap, edit};
use serde::{Deserialize, Serialize};
use std::sync::Arc;

pub const MAX_FRAMES: u32 = 100_000;

/// One drawing and the frames it is seen in.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct Cel {
    pub layer: LayerId,
    pub start: u32,
    pub len: u32,
}
impl Cel {
    pub fn end(&self) -> u32 {
        self.start + self.len
    }
}

/// A position of a track or the camera; between two of them it moves.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct Key {
    pub frame: u32,
    pub x: f64,
    pub y: f64,
    pub scale: f64,
    /// Degrees.
    pub angle: f64,
    pub opacity: f32,
    /// Starts and stops gently instead of moving evenly.
    pub ease: bool,
}
impl Key {
    pub fn still(frame: u32) -> Self {
        Self {
            frame,
            x: 0.0,
            y: 0.0,
            scale: 1.0,
            angle: 0.0,
            opacity: 1.0,
            ease: true,
        }
    }
    pub fn is_still(&self) -> bool {
        *self
            == Self {
                ease: self.ease,
                ..Key::still(self.frame)
            }
    }
    /// About the middle of the picture.
    pub fn matrix(&self, w: f64, h: f64) -> Mat3 {
        Mat3::translate(w / 2.0 + self.x, h / 2.0 + self.y)
            .then_after(&Mat3::rotate(self.angle))
            .then_after(&Mat3::scale(self.scale, self.scale))
            .then_after(&Mat3::translate(-w / 2.0, -h / 2.0))
    }
}
/// Where something with these keys is at a frame.
pub fn between(keys: &[Key], frame: u32) -> Key {
    let i = keys.partition_point(|k| k.frame <= frame);
    let still = Key::still(frame);
    let (Some(a), b) = (i.checked_sub(1).and_then(|i| keys.get(i)).or(keys.first()), keys.get(i)) else {
        return still;
    };
    let Some(b) = b.filter(|b| b.frame > a.frame) else {
        return Key { frame, ..*a };
    };
    let mut t = frame.saturating_sub(a.frame) as f64 / (b.frame - a.frame) as f64;
    if a.ease {
        t = t * t * (3.0 - 2.0 * t);
    }
    let f = |a: f64, b: f64| a + (b - a) * t;
    Key {
        frame,
        x: f(a.x, b.x),
        y: f(a.y, b.y),
        scale: f(a.scale, b.scale),
        angle: f(a.angle, b.angle),
        opacity: f(a.opacity as f64, b.opacity as f64) as f32,
        ease: a.ease,
    }
}
/// Set or replace the key at its frame.
pub fn put_key(keys: &mut Vec<Key>, k: Key) {
    match keys.binary_search_by_key(&k.frame, |k| k.frame) {
        Ok(i) => keys[i] = k,
        Err(i) => keys.insert(i, k),
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Track {
    /// The group layer.
    pub group: LayerId,
    /// In order, never overlapping.
    pub cels: Vec<Cel>,
    #[serde(default)]
    pub keys: Vec<Key>,
}
impl Track {
    pub fn cel_at(&self, frame: u32) -> Option<&Cel> {
        self.cels.iter().find(|c| c.start <= frame && frame < c.end())
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct Onion {
    pub on: bool,
    pub before: u32,
    pub after: u32,
    pub opacity: f32,
    pub tint: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Anim {
    pub fps: f32,
    pub length: u32,
    pub looped: bool,
    pub onion: Onion,
    pub tracks: Vec<Track>,
    /// Moves everything against the frame.
    #[serde(default)]
    pub camera: Vec<Key>,
}
impl Default for Anim {
    fn default() -> Self {
        Self {
            fps: 12.0,
            length: 24,
            looped: true,
            onion: Onion {
                on: true,
                before: 1,
                after: 1,
                opacity: 0.35,
                tint: true,
            },
            tracks: Vec::new(),
            camera: Vec::new(),
        }
    }
}

impl Anim {
    pub fn track_of(&self, layer: LayerId) -> Option<usize> {
        self.tracks
            .iter()
            .position(|t| t.group == layer || t.cels.iter().any(|c| c.layer == layer))
    }
    /// The last frame that shows a drawing, plus one.
    pub fn used(&self) -> u32 {
        self.tracks
            .iter()
            .flat_map(|t| t.cels.last().map(|c| c.end()))
            .max()
            .unwrap_or(0)
    }
    /// Equal for frames that look the same.
    pub fn look(&self, frame: u32) -> String {
        let keys = |k: &[Key]| {
            let k = between(k, frame);
            [k.x, k.y, k.scale, k.angle, k.opacity as f64]
        };
        let of = |t: &Track| (t.cel_at(frame).map(|c| c.layer), keys(&t.keys));
        format!(
            "{:?}{:?}",
            self.tracks.iter().map(of).collect::<Vec<_>>(),
            keys(&self.camera)
        )
    }
    /// Show a cel for another number of frames; later ones make room.
    pub fn expose(&mut self, track: usize, cel: usize, len: u32) {
        let Some(t) = self.tracks.get_mut(track) else { return };
        let Some(c) = t.cels.get_mut(cel) else { return };
        c.len = len.clamp(1, MAX_FRAMES);
        let mut end = c.end();
        for c in &mut t.cels[cel + 1..] {
            c.start = c.start.max(end);
            end = c.end();
        }
        self.length = self.length.max(end).min(MAX_FRAMES);
    }
    /// Move a cel to another first frame, as far as its neighbours allow.
    pub fn slide(&mut self, track: usize, cel: usize, start: u32) {
        let Some(t) = self.tracks.get_mut(track) else { return };
        let lo = cel.checked_sub(1).map_or(0, |i| t.cels[i].end());
        let hi = t.cels.get(cel + 1).map_or(MAX_FRAMES, |c| c.start);
        if let Some(c) = t.cels.get_mut(cel) {
            c.start = start.clamp(lo, hi.saturating_sub(c.len).max(lo));
            self.length = self.length.max(c.end());
        }
    }
    /// Everything from `frame` on happens one frame later; what is shown there stays one longer.
    pub fn insert_frame(&mut self, frame: u32) {
        for t in &mut self.tracks {
            for c in &mut t.cels {
                if c.start > frame {
                    c.start += 1;
                } else if frame < c.end() {
                    c.len += 1;
                }
            }
        }
        let keys = self.tracks.iter_mut().map(|t| &mut t.keys).chain([&mut self.camera]);
        keys.flatten().filter(|k| k.frame > frame).for_each(|k| k.frame += 1);
        self.length = (self.length + 1).min(MAX_FRAMES);
    }
    /// Returns the drawings that are no longer seen at all.
    pub fn remove_frame(&mut self, frame: u32) -> Vec<LayerId> {
        let mut gone = Vec::new();
        for t in &mut self.tracks {
            t.cels.retain_mut(|c| {
                if c.start > frame {
                    c.start -= 1;
                } else if frame < c.end() {
                    c.len -= 1;
                }
                if c.len == 0 {
                    gone.push(c.layer);
                }
                c.len > 0
            });
        }
        for keys in self.tracks.iter_mut().map(|t| &mut t.keys).chain([&mut self.camera]) {
            keys.retain(|k| k.frame != frame);
            keys.iter_mut().filter(|k| k.frame > frame).for_each(|k| k.frame -= 1);
        }
        self.length = (self.length - 1).max(1);
        gone
    }
    /// Files may hold anything.
    pub fn repair(&mut self, exists: impl Fn(LayerId) -> bool) {
        self.fps = if self.fps.is_finite() {
            self.fps.clamp(1.0, 120.0)
        } else {
            12.0
        };
        self.length = self.length.clamp(1, MAX_FRAMES);
        self.tracks.retain(|t| exists(t.group));
        for t in &mut self.tracks {
            t.cels
                .retain(|c| exists(c.layer) && c.len > 0 && c.start < MAX_FRAMES && c.len <= MAX_FRAMES);
            t.cels.sort_by_key(|c| c.start);
            let mut end = 0;
            for c in &mut t.cels {
                c.start = c.start.max(end);
                end = c.end();
            }
        }
        for keys in self.tracks.iter_mut().map(|t| &mut t.keys).chain([&mut self.camera]) {
            keys.retain(|k| {
                [k.x, k.y, k.scale, k.angle, k.opacity as f64]
                    .iter()
                    .all(|v| v.is_finite() && v.abs() < 1e7)
                    && k.scale > 1e-4
            });
            keys.sort_by_key(|k| k.frame);
            keys.dedup_by_key(|k| k.frame);
        }
    }
}

/// Turn the document into an animation, or add a track to it. Returns the group and its first, empty drawing.
pub fn add_track(doc: &mut Document, name: &str, frame: u32) -> (LayerId, LayerId) {
    let cel = Layer::new("Drawing 1", LayerKind::Raster(TileMap::default()));
    let group = doc.push(Layer::new(name, LayerKind::Group(vec![Arc::new(cel)])));
    let first = doc.layer(group).map_or(0, |g| g.children()[0].id);
    let a = doc.anim.get_or_insert_default();
    let len = a.length.saturating_sub(frame).max(1);
    a.tracks.push(Track {
        group,
        cels: vec![Cel {
            layer: first,
            start: frame,
            len,
        }],
        keys: Vec::new(),
    });
    (group, first)
}

/// A new drawing that starts at `frame`: empty, or a copy of the one seen there. It takes over the frames up to the
/// next drawing.
pub fn add_cel(doc: &mut Document, track: usize, frame: u32, copy: bool) -> Option<LayerId> {
    let t = doc.anim.as_ref()?.tracks.get(track)?.clone();
    let seen = t.cels.iter().position(|c| c.start <= frame && frame < c.end());
    if seen.is_some_and(|i| t.cels[i].start == frame && t.cels[i].len == 1) {
        // No room inside a drawing one frame long: the new one goes after it.
        let i = seen?;
        let at = frame + 1;
        if t.cels.get(i + 1).is_some_and(|n| n.start == at) {
            let a = doc.anim.as_mut()?;
            a.tracks[track].cels[i + 1..].iter_mut().for_each(|c| c.start += 1);
            a.length = a.length.max(a.used());
        }
        return new_cel(doc, track, at, 1, copy.then_some(t.cels[i].layer));
    }
    let next = t.cels.iter().find(|c| c.start > frame).map(|c| c.start);
    let from = seen.map(|i| t.cels[i].layer);
    if let Some(i) = seen {
        let c = t.cels[i];
        let at = if c.start == frame { frame + 1 } else { frame };
        let len = c.end() - at;
        doc.anim.as_mut()?.tracks[track].cels[i].len = at - c.start;
        return new_cel(doc, track, at, len, from.filter(|_| copy));
    }
    let end = next.unwrap_or(doc.anim.as_ref()?.length.max(frame + 1));
    // In a gap, "copy" means the drawing before it.
    let before = t.cels.iter().rfind(|c| c.end() <= frame).map(|c| c.layer);
    new_cel(doc, track, frame, end - frame, before.filter(|_| copy))
}
fn new_cel(doc: &mut Document, track: usize, start: u32, len: u32, from: Option<LayerId>) -> Option<LayerId> {
    let t = &doc.anim.as_ref()?.tracks[track];
    let (group, n) = (t.group, t.cels.len() + 1);
    let mut l = match from.and_then(|f| doc.layer(f)) {
        Some(l) => l.clone(),
        None => Layer::new("", LayerKind::Raster(TileMap::default())),
    };
    l.name = format!("Drawing {n}");
    doc.assign_ids(&mut l);
    let id = l.id;
    let LayerKind::Group(c) = &mut doc.layer_mut(group)?.kind else {
        return None;
    };
    c.push(Arc::new(l));
    let a = doc.anim.as_mut()?;
    let cels = &mut a.tracks[track].cels;
    let at = cels.partition_point(|c| c.start < start);
    cels.insert(at, Cel { layer: id, start, len });
    a.length = a.length.max(start + len);
    Some(id)
}

/// The document as it looks at a frame. `moving` applies the keys of the tracks (not the camera's).
pub fn at(doc: &Document, frame: u32, moving: bool) -> Document {
    let mut d = doc.clone();
    let Some(a) = &doc.anim else { return d };
    for t in &a.tracks {
        let now = t.cel_at(frame).map(|c| c.layer);
        if let Some(LayerKind::Group(list)) = d.layer_mut(t.group).map(|g| &mut g.kind) {
            for l in list {
                let shown = !t.cels.iter().any(|c| c.layer == l.id) || now == Some(l.id);
                if l.visible && !shown {
                    Arc::make_mut(l).visible = false;
                }
            }
        }
        let k = between(&t.keys, frame);
        if !moving || k.is_still() {
            continue;
        }
        if let Some(g) = d.layer_mut(t.group) {
            g.opacity *= k.opacity.clamp(0.0, 1.0);
            g.locked = false;
        }
        let whole = k.scale == 1.0 && k.angle == 0.0 && k.x.fract() == 0.0 && k.y.fract() == 0.0;
        let id = t.group;
        let cmd = if whole {
            let (dx, dy) = (k.x as i32, k.y as i32);
            Command::Move { id, dx, dy }
        } else {
            // Only what is seen is worth moving.
            if let Some(LayerKind::Group(list)) = d.layer_mut(id).map(|g| &mut g.kind) {
                list.retain(|l| l.visible);
            }
            Command::Transform {
                id,
                matrix: k.matrix(doc.width as f64, doc.height as f64),
            }
        };
        let _ = edit::apply(&mut d, cmd);
    }
    d
}

/// Like [`at`], with the drawings before and after shining through under the current ones.
pub fn with_onion(doc: &Document, frame: u32, only: Option<usize>) -> Document {
    let mut d = at(doc, frame, false);
    let Some(a) = doc.anim.as_ref().filter(|a| a.onion.on) else {
        return d;
    };
    let mut fresh = LayerId::MAX - 1_000_000;
    let mut next = || {
        fresh += 1;
        fresh
    };
    for (_, t) in a
        .tracks
        .iter()
        .enumerate()
        .filter(|(i, _)| only.is_none_or(|o| o == *i))
    {
        let here = t.cels.iter().position(|c| c.start <= frame && frame < c.end());
        let after = here.map_or_else(|| t.cels.partition_point(|c| c.start <= frame), |i| i + 1);
        let before = here.unwrap_or(after);
        let mut ghosts = Vec::new();
        let mut add = |i: usize, step: u32, tint: [f32; 4]| {
            let Some(l) = t.cels.get(i).and_then(|c| doc.layer(c.layer)) else {
                return;
            };
            let mut l = l.clone();
            (l.id, l.visible) = (next(), true);
            let mut inner = vec![Arc::new(l)];
            if a.onion.tint {
                let mut f = Layer::new("", LayerKind::Fill(tint));
                (f.id, f.clip, f.opacity) = (next(), true, 0.75);
                inner.push(Arc::new(f));
            }
            let mut g = Layer::new("", LayerKind::Group(inner));
            (g.id, g.opacity) = (next(), a.onion.opacity.clamp(0.0, 1.0) / step as f32);
            ghosts.push(Arc::new(g));
        };
        for s in (1..=a.onion.after.min(8)).rev() {
            add(after + s as usize - 1, s, [0.1, 0.45, 0.95, 1.0]);
        }
        for s in (1..=a.onion.before.min(8)).rev() {
            if let Some(i) = before.checked_sub(s as usize) {
                add(i, s, [0.95, 0.2, 0.25, 1.0]);
            }
        }
        if let Some(LayerKind::Group(list)) = d.layer_mut(t.group).map(|g| &mut g.kind) {
            list.splice(0..0, ghosts);
        }
    }
    d
}

/// One finished frame, seen through the camera.
pub fn render(doc: &Document, frame: u32) -> Raster {
    let mut d = at(doc, frame, true);
    crate::effects::refresh(&mut d);
    let r = flatten(&d);
    let k = doc
        .anim
        .as_ref()
        .map_or(Key::still(frame), |a| between(&a.camera, frame));
    let (w, h) = (doc.width as f64, doc.height as f64);
    let Some(m) = (!k.is_still()).then(|| k.matrix(w, h).inverse()).flatten() else {
        return r;
    };
    let t = warp(&TileMap::from_raster(doc.depth, &r), &m, doc.depth, Some(doc.canvas()));
    t.map_or(r, |t| t.to_raster(doc.canvas()))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Depth, Editor};

    fn dot(doc: &mut Document, id: LayerId, x: i32, c: [f32; 3]) {
        let area = crate::Rect::new(x, 10, x + 10, 20);
        let t = TileMap::generate(doc.depth, area, |_, _| [c[0], c[1], c[2], 1.0]);
        doc.layer_mut(id).unwrap().kind = LayerKind::Raster(t);
    }
    fn film() -> Document {
        let mut d = Document::new(100, 40, Depth::U8);
        d.push(Layer::new("Paper", LayerKind::Fill([1.0; 4])));
        d.anim = Some(Anim {
            length: 6,
            ..Default::default()
        });
        let (_, a) = add_track(&mut d, "Ball", 0);
        dot(&mut d, a, 10, [1.0, 0.0, 0.0]);
        let b = add_cel(&mut d, 0, 2, false).unwrap();
        dot(&mut d, b, 30, [0.0, 1.0, 0.0]);
        let c = add_cel(&mut d, 0, 4, true).unwrap();
        dot(&mut d, c, 50, [0.0, 0.0, 1.0]);
        d
    }
    fn times(d: &Document) -> Vec<(u32, u32)> {
        d.anim.as_ref().unwrap().tracks[0]
            .cels
            .iter()
            .map(|c| (c.start, c.len))
            .collect()
    }

    #[test]
    fn every_frame_shows_its_own_drawing() {
        let d = film();
        assert_eq!(times(&d), [(0, 2), (2, 2), (4, 2)]);
        for f in 0..6 {
            let r = render(&d, f);
            for (i, x) in [15, 35, 55].into_iter().enumerate() {
                let painted = r.clamped(x, 15) != [1.0; 4];
                assert_eq!(painted, f as usize / 2 == i, "frame {f}, drawing {i}");
            }
        }
        let a = d.anim.as_ref().unwrap();
        assert_eq!(a.look(0), a.look(1));
        assert_ne!(a.look(1), a.look(2));
    }

    #[test]
    fn exposure_and_frames_keep_their_order() {
        let mut d = film();
        let a = d.anim.as_mut().unwrap();
        a.expose(0, 0, 5);
        assert_eq!(a.length, 9);
        assert_eq!(times(&d), [(0, 5), (5, 2), (7, 2)]);
        let a = d.anim.as_mut().unwrap();
        a.insert_frame(5);
        assert_eq!(a.length, 10);
        assert_eq!(times(&d), [(0, 5), (5, 3), (8, 2)]);
        let a = d.anim.as_mut().unwrap();
        assert!(a.remove_frame(9).is_empty());
        a.slide(0, 1, 0);
        assert_eq!(a.tracks[0].cels[1].start, 5, "stops at its neighbour");
        assert_eq!(a.remove_frame(8).len(), 1, "the last drawing is seen nowhere now");
        // A drawing one frame long is followed by the next, not cut.
        let mut d = film();
        d.anim.as_mut().unwrap().expose(0, 0, 1);
        add_cel(&mut d, 0, 0, true);
        assert_eq!(times(&d), [(0, 1), (1, 1), (2, 2), (4, 2)]);
    }

    #[test]
    fn keys_move_tracks_and_camera_exactly() {
        let mut d = film();
        let a = d.anim.as_mut().unwrap();
        let to = |frame, x| Key {
            x,
            ease: false,
            ..Key::still(frame)
        };
        a.tracks[0].keys = vec![to(0, 0.0), to(4, 40.0)];
        assert_eq!(between(&a.tracks[0].keys, 1).x, 10.0);
        assert_eq!(between(&a.tracks[0].keys, 9).x, 40.0);
        assert!(render(&d, 1).clamped(25, 15)[1] < 0.1, "moved by ten pixels");
        assert_eq!(
            at(&d, 1, false)
                .layer(d.anim.as_ref().unwrap().tracks[0].group)
                .unwrap()
                .offset,
            (0, 0)
        );
        // The camera going right moves the picture left.
        let a = d.anim.as_mut().unwrap();
        a.tracks[0].keys.clear();
        a.camera = vec![to(0, 5.0)];
        let r = render(&d, 0);
        assert!(r.clamped(7, 15)[1] < 0.1 && r.clamped(17, 15)[1] > 0.9);
    }

    #[test]
    fn onion_skins_are_only_seen_not_kept() {
        let d = film();
        let o = with_onion(&d, 2, None);
        let r = flatten(&o);
        assert!(
            r.clamped(15, 15)[1] < 0.95 && r.clamped(15, 15)[0] > 0.9,
            "before, reddish"
        );
        assert!(
            r.clamped(55, 15)[0] < 0.95 && r.clamped(55, 15)[2] > 0.9,
            "after, bluish"
        );
        assert_eq!(r.clamped(35, 15), [0.0, 1.0, 0.0, 1.0]);
        assert_eq!(d.walk().len() + 6, o.walk().len());
    }

    #[test]
    fn deleting_layers_keeps_the_film_sound() {
        let d = film();
        let first = d.anim.as_ref().unwrap().tracks[0].cels[0].layer;
        let group = d.anim.as_ref().unwrap().tracks[0].group;
        let mut e = Editor::new(d, "Open");
        e.execute(Command::Delete(vec![first])).unwrap();
        assert_eq!(times(e.doc()), [(2, 2), (4, 2)]);
        assert!(e.execute(Command::Flatten).is_err());
        e.execute(Command::Delete(vec![group])).unwrap();
        assert!(e.doc().anim.as_ref().unwrap().tracks.is_empty());
        e.undo();
        assert_eq!(times(e.doc()), [(2, 2), (4, 2)]);
    }
}
