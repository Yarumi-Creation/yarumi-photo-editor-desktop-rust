//! Commands and history. Every change to a document goes through [`Editor::execute`] (or a live edit that ends in
//! [`Editor::commit`]), which records a step. A step is a whole document value; steps share unchanged tiles, so a
//! brush stroke costs only the tiles it touched.

use crate::composite::{flatten_area, unpremultiply};
use crate::effects::Effect;
use crate::layer::{ColorSpace, GradientShape, MAX_EDGE, Source};
use crate::transform::{self, Mat3};
use crate::*;
use std::collections::HashSet;
use std::sync::Arc;

#[derive(Debug, thiserror::Error, PartialEq)]
pub enum EditError {
    #[error("The layer no longer exists")]
    NoLayer,
    #[error("The layer \"{0}\" is locked")]
    Locked(String),
    #[error("{0}")]
    Invalid(&'static str),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Place {
    Above,
    Below,
    /// On top inside a group.
    Inside,
}

#[derive(Debug, Clone)]
pub enum Command {
    Add {
        layer: Box<Layer>,
        above: Option<LayerId>,
    },
    Delete(Vec<LayerId>),
    Duplicate(LayerId),
    Rename(LayerId, String),
    SetVisible(LayerId, bool),
    /// Show one layer only, or everything when it already is the only one.
    Isolate(LayerId),
    SetLocked(LayerId, bool),
    SetOpacity(LayerId, f32),
    SetBlend(LayerId, BlendMode),
    SetClip(LayerId, bool),
    SetMask(LayerId, Option<Mask>),
    Move {
        id: LayerId,
        dx: i32,
        dy: i32,
    },
    Reorder {
        id: LayerId,
        target: LayerId,
        place: Place,
    },
    /// One position up or down among its siblings.
    Shift(LayerId, bool),
    Group(Vec<LayerId>),
    Ungroup(LayerId),
    MergeDown(LayerId),
    Flatten,
    Rasterize(LayerId),
    SetAdjustment(LayerId, Adjustment),
    SetFill(LayerId, Rgba),
    SetGradient(LayerId, layer::Gradient),
    SetEffects(LayerId, Vec<Effect>),
    /// Replace a raster layer's pixels.
    SetPixels {
        id: LayerId,
        name: &'static str,
        tiles: TileMap,
    },
    SetSource {
        id: LayerId,
        source: Source,
        tiles: TileMap,
    },
    Select {
        name: &'static str,
        plane: Option<Plane>,
    },
    SaveSelection(String),
    LoadSelection(usize),
    DeleteSelection(usize),
    /// Also enlarges the canvas; pixels outside are kept.
    Crop(Rect),
    ResizeImage(u32, u32),
    RotateCanvas(u8),
    /// Straighten or perspective crop: map everything through a matrix onto a canvas of a new size.
    WarpCanvas {
        matrix: Mat3,
        width: u32,
        height: u32,
    },
    FlipCanvas {
        horizontal: bool,
    },
    FlipLayer {
        id: LayerId,
        horizontal: bool,
    },
    Transform {
        id: LayerId,
        matrix: Mat3,
    },
    SetDepth(Depth),
    /// Declare how the numbers are to be read; pixels are unchanged.
    AssignProfile(ColorSpace),
    /// Pixels already converted by the colour engine, paired with their new space.
    Converted {
        space: ColorSpace,
        doc: Box<Document>,
    },
    SetDpi(f32),
}

impl Command {
    pub fn name(&self) -> String {
        use Command::*;
        match self {
            Add { layer, .. } => format!("Add {}", layer.name),
            Delete(_) => "Delete layer".into(),
            Duplicate(_) => "Duplicate layer".into(),
            Rename(..) => "Rename layer".into(),
            SetVisible(_, true) => "Show layer".into(),
            SetVisible(_, false) => "Hide layer".into(),
            Isolate(_) => "Isolate layer".into(),
            SetLocked(_, true) => "Lock layer".into(),
            SetLocked(_, false) => "Unlock layer".into(),
            SetOpacity(..) => "Opacity".into(),
            SetBlend(..) => "Blend mode".into(),
            SetClip(..) => "Clipping".into(),
            SetMask(_, Some(_)) => "Layer mask".into(),
            SetMask(_, None) => "Delete mask".into(),
            Move { .. } => "Move".into(),
            Reorder { .. } | Shift(..) => "Reorder layers".into(),
            Group(_) => "Group layers".into(),
            Ungroup(_) => "Ungroup".into(),
            MergeDown(_) => "Merge down".into(),
            Flatten => "Flatten image".into(),
            Rasterize(_) => "Rasterize layer".into(),
            SetAdjustment(_, a) => a.kind.label().into(),
            SetFill(..) => "Fill colour".into(),
            SetGradient(..) => "Gradient".into(),
            SetEffects(..) => "Effects".into(),
            SetPixels { name, .. } | Select { name, .. } => (*name).into(),
            SetSource { source, .. } => format!("Edit {}", source.kind),
            SaveSelection(_) => "Save selection".into(),
            LoadSelection(_) => "Load selection".into(),
            DeleteSelection(_) => "Delete saved selection".into(),
            Crop(_) => "Crop".into(),
            ResizeImage(..) => "Image size".into(),
            RotateCanvas(_) => "Rotate canvas".into(),
            WarpCanvas { .. } => "Crop and straighten".into(),
            FlipCanvas { .. } => "Flip canvas".into(),
            FlipLayer { .. } => "Flip layer".into(),
            Transform { .. } => "Transform".into(),
            SetDepth(_) => "Bit depth".into(),
            AssignProfile(_) => "Assign profile".into(),
            Converted { .. } => "Convert profile".into(),
            SetDpi(_) => "Resolution".into(),
        }
    }
}

/// Move a layer, and everything in it.
fn shift(l: &mut Layer, dx: i32, dy: i32) {
    l.offset = (l.offset.0 + dx, l.offset.1 + dy);
    if let LayerKind::Group(c) = &mut l.kind {
        c.iter_mut().for_each(|l| shift(Arc::make_mut(l), dx, dy));
    }
}

/// Drawings hold more than their pixels show; a changed canvas may uncover it.
fn uncover(l: &mut Arc<Layer>) {
    match &mut Arc::make_mut(l).kind {
        LayerKind::Derived { source, .. } if source.art.is_some() => source.stale = true,
        LayerKind::Group(c) => c.iter_mut().for_each(uncover),
        _ => {}
    }
}

/// How a geometric change is applied to pixels.
enum Geometry {
    Free(Mat3),
    /// Lossless; `inverse` gives the source pixel of a destination pixel.
    Exact {
        forward: Mat3,
        inverse: Box<dyn Fn(i32, i32) -> (i32, i32) + Sync>,
    },
}

impl Geometry {
    fn matrix(&self) -> &Mat3 {
        match self {
            Geometry::Free(m) | Geometry::Exact { forward: m, .. } => m,
        }
    }
    /// Apply in canvas coordinates; layer offsets end up as zero.
    fn apply(&self, l: &mut Layer, depth: Depth, canvas: Rect) -> Result<(), EditError> {
        let off = l.offset;
        let to_canvas = Mat3::translate(off.0 as f64, off.1 as f64);
        let m = self.matrix().then_after(&to_canvas);
        let bad = EditError::Invalid("That transform cannot be applied");
        if let Some(mask) = &mut l.mask {
            let b = mask.plane.tile_bounds();
            let area = if mask.plane.outside > 0 {
                m.bounds(b).union(&canvas)
            } else {
                m.bounds(b)
            };
            if !mask.plane.tiles.is_empty() {
                mask.plane = match self {
                    Geometry::Free(_) => transform::warp_plane(&mask.plane, &m, area).ok_or(bad)?,
                    Geometry::Exact { inverse, .. } => {
                        let src = mask.plane.clone();
                        let mut p = Plane::generate(area, |x, y| {
                            let (a, b) = inverse(x, y);
                            src.get(a - off.0, b - off.1)
                        });
                        p.outside = src.outside;
                        p
                    }
                };
            }
        }
        let warp = |t: &TileMap| match self {
            Geometry::Free(_) => {
                transform::warp(t, &m, depth, None).ok_or(EditError::Invalid("That transform cannot be applied"))
            }
            Geometry::Exact { inverse, .. } => Ok(transform::permute(t, m.bounds(t.bounds()), depth, |x, y| {
                let (a, b) = inverse(x, y);
                (a - off.0, b - off.1)
            })),
        };
        match &mut l.kind {
            LayerKind::Raster(t) => *t = warp(t)?,
            LayerKind::Derived { source, tiles } => {
                *tiles = warp(tiles)?;
                source.xform = m.then_after(&source.xform);
                source.stale = true;
            }
            LayerKind::Gradient(g) => {
                for p in [&mut g.from, &mut g.to] {
                    let q = m.apply(p[0] as f64, p[1] as f64);
                    *p = [q.0 as f32, q.1 as f32];
                }
            }
            LayerKind::Group(c) => {
                for l in c {
                    self.apply(Arc::make_mut(l), depth, canvas)?;
                }
            }
            LayerKind::Fill(_) | LayerKind::Adjustment(_) => {}
        }
        l.offset = (0, 0);
        Ok(())
    }
}

fn apply_canvas(d: &mut Document, w: u32, h: u32, g: &Geometry) -> Result<(), EditError> {
    (d.width, d.height) = (w, h);
    let (depth, canvas) = (d.depth, d.canvas());
    for l in &mut d.layers {
        g.apply(Arc::make_mut(l), depth, canvas)?;
    }
    let turn = |p: &Plane| match g {
        Geometry::Free(m) => transform::warp_plane(p, m, canvas).unwrap_or_default(),
        Geometry::Exact { inverse, .. } => Plane::generate(canvas, |x, y| {
            let (a, b) = inverse(x, y);
            p.get(a, b)
        }),
    };
    d.selection = d.selection.as_ref().map(turn);
    d.saved_selections.iter_mut().for_each(|s| s.1 = turn(&s.1));
    Ok(())
}

fn flip(horizontal: bool, extent: i32) -> Geometry {
    if horizontal {
        Geometry::Exact {
            forward: Mat3([-1.0, 0.0, extent as f64, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0]),
            inverse: Box::new(move |x, y| (extent - 1 - x, y)),
        }
    } else {
        Geometry::Exact {
            forward: Mat3([1.0, 0.0, 0.0, 0.0, -1.0, extent as f64, 0.0, 0.0, 1.0]),
            inverse: Box::new(move |x, y| (x, extent - 1 - y)),
        }
    }
}

/// Bounds of what a layer draws, on the canvas. Unbounded kinds fill it.
pub fn layer_bounds(l: &Layer, canvas: Rect) -> Rect {
    match &l.kind {
        LayerKind::Group(c) => c
            .iter()
            .fold(Rect::new(0, 0, 0, 0), |r, l| r.union(&layer_bounds(l, canvas))),
        _ => l.tiles().map_or(canvas, |t| t.bounds().offset(l.offset.0, l.offset.1)),
    }
}

/// Render some layers on their own into a new raster layer.
fn bake(d: &Document, layers: Vec<Arc<Layer>>) -> TileMap {
    let area = layers
        .iter()
        .fold(Rect::new(0, 0, 0, 0), |r, l| r.union(&layer_bounds(l, d.canvas())));
    let mut tmp = Document::new(d.width, d.height, d.depth);
    tmp.layers = layers;
    let r = flatten_area(&tmp, area);
    let w = area.width() as usize;
    TileMap::generate(d.depth, area, |x, y| {
        r.data[(y - area.y0) as usize * w + (x - area.x0) as usize]
    })
}

pub fn apply(d: &mut Document, cmd: Command) -> Result<Option<LayerId>, EditError> {
    let studio = d.anim.is_some() || d.book.is_some();
    if studio && matches!(cmd, Command::Flatten) {
        return Err(EditError::Invalid(
            "This would merge all pages or drawings into one picture. Export instead, or merge layers one by one",
        ));
    }
    // Guides and pinned pictures lie on the canvas and follow it.
    let (w, h) = (d.width as f64, d.height as f64);
    let moved = match &cmd {
        Command::Crop(r) => Some(Mat3::translate(-r.x0 as f64, -r.y0 as f64)),
        Command::ResizeImage(nw, nh) => Some(Mat3::scale(*nw as f64 / w, *nh as f64 / h)),
        Command::RotateCanvas(1) => Some(Mat3([0.0, -1.0, h, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0])),
        Command::RotateCanvas(2) => Some(Mat3([-1.0, 0.0, w, 0.0, -1.0, h, 0.0, 0.0, 1.0])),
        Command::RotateCanvas(3) => Some(Mat3([0.0, 1.0, 0.0, -1.0, 0.0, w, 0.0, 0.0, 1.0])),
        Command::WarpCanvas { matrix, .. } => Some(*matrix),
        Command::FlipCanvas { horizontal: true } => Some(Mat3([-1.0, 0.0, w, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0])),
        Command::FlipCanvas { horizontal: false } => Some(Mat3([1.0, 0.0, 0.0, 0.0, -1.0, h, 0.0, 0.0, 1.0])),
        _ => None,
    };
    let r = change(d, cmd)?;
    if let Some(m) = moved {
        for p in d.assists.iter_mut().flat_map(|a| &mut a.points) {
            (p[0], p[1]) = m.apply(p[0], p[1]);
        }
        for r in &mut d.refs {
            (r.x, r.y) = m.apply(r.x, r.y);
        }
        d.boards.iter_mut().for_each(|b| b.transform(&m));
    }
    if studio {
        d.repair();
    }
    Ok(r)
}

fn change(d: &mut Document, cmd: Command) -> Result<Option<LayerId>, EditError> {
    use Command::*;
    use EditError::*;
    fn get(d: &mut Document, id: LayerId) -> Result<&mut Layer, EditError> {
        d.layer_mut(id).ok_or(NoLayer)
    }
    fn unlocked(d: &mut Document, id: LayerId) -> Result<&mut Layer, EditError> {
        let l = get(d, id)?;
        if l.locked { Err(Locked(l.name.clone())) } else { Ok(l) }
    }
    let mut result = None;
    match cmd {
        Add { layer, above } => {
            let mut l = *layer;
            d.assign_ids(&mut l);
            result = Some(l.id);
            let l = Arc::new(l);
            match above.and_then(|a| d.siblings_mut(a)) {
                Some((list, i)) => list.insert(i + 1, l),
                None => d.layers.push(l),
            }
        }
        Delete(ids) => {
            for &id in &ids {
                unlocked(d, id)?;
            }
            for id in ids {
                // A child may already have gone with its group.
                if let Some((list, i)) = d.siblings_mut(id) {
                    list.remove(i);
                }
            }
        }
        Duplicate(id) => {
            let mut l = d.layer(id).ok_or(NoLayer)?.clone();
            l.name += " copy";
            d.assign_ids(&mut l);
            result = Some(l.id);
            let (list, i) = d.siblings_mut(id).ok_or(NoLayer)?;
            list.insert(i + 1, Arc::new(l));
        }
        Rename(id, name) => get(d, id)?.name = name,
        SetVisible(id, v) => get(d, id)?.visible = v,
        Isolate(id) => {
            let (list, i) = d.siblings_mut(id).ok_or(NoLayer)?;
            let alone = list.iter().enumerate().all(|(k, l)| l.visible == (k == i));
            for (k, l) in list.iter_mut().enumerate() {
                Arc::make_mut(l).visible = alone || k == i;
            }
        }
        SetLocked(id, v) => get(d, id)?.locked = v,
        SetOpacity(id, v) => get(d, id)?.opacity = if v.is_finite() { v.clamp(0.0, 1.0) } else { 1.0 },
        SetBlend(id, b) => get(d, id)?.blend = b,
        SetClip(id, v) => get(d, id)?.clip = v,
        SetMask(id, m) => unlocked(d, id)?.mask = m,
        Move { id, dx, dy } => shift(unlocked(d, id)?, dx, dy),
        Reorder { id, target, place } => {
            let moved = d.layer(id).ok_or(NoLayer)?;
            fn inside(l: &Layer, id: LayerId) -> bool {
                l.id == id || l.children().iter().any(|c| inside(c, id))
            }
            if inside(moved, target) {
                return if id == target {
                    Ok(None)
                } else {
                    Err(Invalid("A group cannot be moved into itself"))
                };
            }
            let (list, i) = d.siblings_mut(id).ok_or(NoLayer)?;
            let l = list.remove(i);
            if place == Place::Inside {
                match &mut get(d, target)?.kind {
                    LayerKind::Group(c) => c.push(l),
                    _ => return Err(Invalid("Only groups can hold other layers")),
                }
            } else {
                let (list, i) = d.siblings_mut(target).ok_or(NoLayer)?;
                list.insert(if place == Place::Above { i + 1 } else { i }, l);
            }
        }
        Shift(id, up) => {
            let (list, i) = d.siblings_mut(id).ok_or(NoLayer)?;
            if up && i + 1 < list.len() {
                list.swap(i, i + 1);
            } else if !up && i > 0 {
                list.swap(i, i - 1);
            }
        }
        Group(ids) => {
            let first = *ids.first().ok_or(Invalid("Select layers to group"))?;
            let id = d.next_id;
            d.next_id += 1;
            // Layers from other groups than the first one's stay where they are.
            let (list, _) = d.siblings_mut(first).ok_or(NoLayer)?;
            let top = list.iter().rposition(|l| ids.contains(&l.id)).ok_or(NoLayer)?;
            let anchor = list[..=top].iter().filter(|l| !ids.contains(&l.id)).count();
            let (inner, rest): (Vec<_>, Vec<_>) = std::mem::take(list).into_iter().partition(|l| ids.contains(&l.id));
            *list = rest;
            let mut g = Layer::new("Group", LayerKind::Group(inner));
            g.id = id;
            list.insert(anchor, Arc::new(g));
            result = Some(id);
        }
        Ungroup(id) => {
            let l = unlocked(d, id)?;
            if l.mask.is_some() || l.opacity < 1.0 || l.blend != BlendMode::Normal {
                return Err(Invalid(
                    "This group has its own mask, opacity or blend mode. Merge it, or reset them first",
                ));
            }
            let LayerKind::Group(c) = std::mem::replace(&mut l.kind, LayerKind::Group(Vec::new())) else {
                return Err(Invalid("Only groups can be ungrouped"));
            };
            let (list, i) = d.siblings_mut(id).ok_or(NoLayer)?;
            list.splice(i..=i, c);
        }
        MergeDown(id) => {
            unlocked(d, id)?;
            let (list, i) = d.siblings_mut(id).ok_or(NoLayer)?;
            if i == 0 {
                return Err(Invalid("There is no layer below to merge with"));
            }
            let (lower, upper) = (list[i - 1].clone(), list[i].clone());
            if lower.is_adjustment() || (lower.clip && !upper.clip) {
                return Err(Invalid("Select a layer above a normal layer to merge"));
            }
            if lower.locked {
                return Err(Locked(lower.name.clone()));
            }
            let (mut a, b) = ((*lower).clone(), (*upper).clone());
            (a.blend, a.clip) = (BlendMode::Normal, false);
            let tiles = bake(d, vec![Arc::new(a), Arc::new(b)]);
            let mut l = Layer::new(lower.name.clone(), LayerKind::Raster(tiles));
            (l.id, l.blend, l.clip) = (lower.id, lower.blend, lower.clip);
            result = Some(l.id);
            let (list, i) = d.siblings_mut(id).ok_or(NoLayer)?;
            list.splice(i - 1..=i, [Arc::new(l)]);
        }
        Flatten => {
            let r = composite::flatten(d);
            d.layers.clear();
            result = Some(d.push(Layer::new(
                "Background",
                LayerKind::Raster(TileMap::from_raster(d.depth, &r)),
            )));
        }
        Rasterize(id) => {
            let l = unlocked(d, id)?;
            if l.is_adjustment() {
                return Err(Invalid("An adjustment has no pixels of its own to rasterize"));
            }
            let l = l.clone();
            let mut plain = l.clone();
            (plain.blend, plain.opacity, plain.clip, plain.mask) = (BlendMode::Normal, 1.0, false, None);
            let tiles = bake(d, vec![Arc::new(plain)]);
            let l = get(d, id)?;
            if let Some(m) = &mut l.mask {
                // The mask was relative to the offset that is now part of the pixels.
                let (p, o) = (m.plane.clone(), l.offset);
                if o != (0, 0) && !p.tiles.is_empty() {
                    let b = p.tile_bounds().offset(o.0, o.1);
                    m.plane = Plane::generate(b, |x, y| p.get(x - o.0, y - o.1));
                    m.plane.outside = p.outside;
                }
            }
            l.offset = (0, 0);
            l.kind = LayerKind::Raster(tiles);
            l.effects.clear();
            l.fx = None;
        }
        SetAdjustment(id, mut a) => {
            a.validate();
            match &mut get(d, id)?.kind {
                LayerKind::Adjustment(x) => *x = a,
                _ => return Err(Invalid("Not an adjustment layer")),
            }
        }
        SetFill(id, c) => match &mut get(d, id)?.kind {
            LayerKind::Fill(x) => *x = c,
            _ => return Err(Invalid("Not a fill layer")),
        },
        SetGradient(id, g) => match &mut get(d, id)?.kind {
            LayerKind::Gradient(x) => *x = g,
            _ => return Err(Invalid("Not a gradient layer")),
        },
        SetEffects(id, mut e) => {
            e.iter_mut().for_each(Effect::validate);
            let l = get(d, id)?;
            if l.source_tiles().is_none() {
                return Err(Invalid("Effects need a layer with pixels, text or shapes"));
            }
            l.effects = e;
            if l.effects.iter().all(|e| !e.enabled) {
                l.fx = None;
            }
        }
        SetPixels { id, tiles, .. } => match &mut unlocked(d, id)?.kind {
            LayerKind::Raster(t) => *t = tiles,
            _ => return Err(Invalid("Rasterize this layer before editing its pixels")),
        },
        SetSource { id, source, tiles } => match &mut unlocked(d, id)?.kind {
            LayerKind::Derived { source: s, tiles: t } => (*s, *t) = (source, tiles),
            _ => return Err(Invalid("Not an editable text, shape or photo layer")),
        },
        Select { plane, .. } => d.selection = plane.filter(|p| !p.is_empty()),
        SaveSelection(name) => {
            let p = d.selection.clone().ok_or(Invalid("Nothing is selected"))?;
            d.saved_selections.push((name, p));
        }
        LoadSelection(i) => {
            d.selection = Some(d.saved_selections.get(i).ok_or(Invalid("No such selection"))?.1.clone());
        }
        DeleteSelection(i) => {
            if i >= d.saved_selections.len() {
                return Err(Invalid("No such selection"));
            }
            d.saved_selections.remove(i);
        }
        Crop(r) => {
            check_size(r.width() as u32, r.height() as u32)?;
            (d.width, d.height) = (r.width() as u32, r.height() as u32);
            for l in &mut d.layers {
                shift(Arc::make_mut(l), -r.x0, -r.y0);
                uncover(l);
            }
            let canvas = d.canvas();
            let moved = |p: &Plane| Plane::generate(canvas, |x, y| p.get(x + r.x0, y + r.y0));
            d.selection = d.selection.as_ref().map(moved).filter(|p| !p.is_empty());
            d.saved_selections.iter_mut().for_each(|s| s.1 = moved(&s.1));
        }
        ResizeImage(w, h) => {
            check_size(w, h)?;
            let old = d.canvas();
            let m = Mat3::scale(w as f64 / d.width as f64, h as f64 / d.height as f64);
            // Pictures that fill the canvas exactly get the better separable resampler.
            let whole: Vec<_> = d
                .layers
                .iter()
                .enumerate()
                .filter_map(|(i, l)| match &l.kind {
                    LayerKind::Raster(t) if l.offset == (0, 0) && t.bounds() == old => {
                        let r = transform::resize(&t.to_raster(old), w, h);
                        Some((i, TileMap::from_raster(d.depth, &r)))
                    }
                    _ => None,
                })
                .collect();
            apply_canvas(d, w, h, &Geometry::Free(m))?;
            for (i, t) in whole {
                Arc::make_mut(&mut d.layers[i]).kind = LayerKind::Raster(t);
            }
        }
        RotateCanvas(turns) => {
            let (w, h) = (d.width as i32, d.height as i32);
            let (nw, nh, g) = match turns % 4 {
                1 => (
                    h,
                    w,
                    Geometry::Exact {
                        forward: Mat3([0.0, -1.0, h as f64, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0]),
                        inverse: Box::new(move |x, y| (y, h - 1 - x)),
                    },
                ),
                2 => (
                    w,
                    h,
                    Geometry::Exact {
                        forward: Mat3([-1.0, 0.0, w as f64, 0.0, -1.0, h as f64, 0.0, 0.0, 1.0]),
                        inverse: Box::new(move |x, y| (w - 1 - x, h - 1 - y)),
                    },
                ),
                3 => (
                    h,
                    w,
                    Geometry::Exact {
                        forward: Mat3([0.0, 1.0, 0.0, -1.0, 0.0, w as f64, 0.0, 0.0, 1.0]),
                        inverse: Box::new(move |x, y| (w - 1 - y, x)),
                    },
                ),
                _ => return Ok(None),
            };
            apply_canvas(d, nw as u32, nh as u32, &g)?;
        }
        WarpCanvas { matrix, width, height } => {
            check_size(width, height)?;
            apply_canvas(d, width, height, &Geometry::Free(matrix))?;
        }
        FlipCanvas { horizontal } => {
            let (w, h) = (d.width, d.height);
            apply_canvas(d, w, h, &flip(horizontal, if horizontal { w } else { h } as i32))?;
        }
        FlipLayer { id, horizontal } => {
            let (depth, canvas) = (d.depth, d.canvas());
            let l = unlocked(d, id)?;
            let b = layer_bounds(l, canvas);
            // Mirror about the layer's own centre: x -> x0 + x1 - 1 - x.
            let extent = if horizontal { b.x0 + b.x1 } else { b.y0 + b.y1 };
            flip(horizontal, extent).apply(l, depth, canvas)?;
        }
        Transform { id, matrix } => {
            let (depth, canvas) = (d.depth, d.canvas());
            let l = unlocked(d, id)?;
            let b = matrix.bounds(layer_bounds(l, canvas));
            if b.width() > 4 * MAX_EDGE as i32 || b.height() > 4 * MAX_EDGE as i32 {
                return Err(Invalid("The result would be too large"));
            }
            Geometry::Free(matrix).apply(l, depth, canvas)?;
        }
        SetDepth(depth) => {
            if d.depth == Depth::F32 || depth == Depth::F32 {
                // Float documents are linear light; integer ones are gamma encoded.
                let (to_linear, from_linear) = (depth == Depth::F32, d.depth == Depth::F32);
                if to_linear != from_linear {
                    if to_linear && matches!(d.color, ColorSpace::Icc(_)) {
                        return Err(Invalid("Convert to sRGB before switching to 32-bit float"));
                    }
                    convert_layers(d, depth, &|c| {
                        if to_linear {
                            c.map(srgb_to_linear)
                        } else {
                            c.map(linear_to_srgb)
                        }
                    });
                    d.color = if to_linear {
                        ColorSpace::LinearSrgb
                    } else {
                        ColorSpace::Srgb
                    };
                }
            } else {
                convert_layers(d, depth, &|c| c);
            }
            d.depth = depth;
        }
        AssignProfile(c) => {
            if d.depth == Depth::F32 {
                return Err(Invalid("32-bit documents are always linear sRGB"));
            }
            d.color = c;
        }
        Converted { space, doc } => {
            *d = *doc;
            d.color = space;
        }
        SetDpi(v) => d.dpi = if v.is_finite() { v.clamp(1.0, 9600.0) } else { 72.0 },
    }
    Ok(result)
}

/// Map every stored colour of a document through `f` and store the result at `depth`.
pub fn convert_layers(d: &mut Document, depth: Depth, f: &(dyn Fn([f32; 3]) -> [f32; 3] + Sync)) {
    fn go(l: &mut Layer, depth: Depth, f: &(dyn Fn([f32; 3]) -> [f32; 3] + Sync)) {
        let px = |p: Rgba| {
            let c = f([p[0], p[1], p[2]]);
            [c[0], c[1], c[2], p[3]]
        };
        let tiles = |t: &TileMap| {
            use rayon::prelude::*;
            let v: Vec<_> = t
                .tiles
                .par_iter()
                .map(|(&c, t)| {
                    let buf: Vec<Rgba> = t.pixels.to_f32().into_iter().map(px).collect();
                    (c, Tile::new(tile::Pixels::from_f32(depth, &buf)))
                })
                .collect();
            TileMap {
                tiles: Arc::new(v.into_iter().collect()),
            }
        };
        l.fx = None;
        match &mut l.kind {
            LayerKind::Raster(t) => *t = tiles(t),
            LayerKind::Derived { source, tiles: t } => {
                *t = tiles(t);
                source.drawn = Default::default();
            }
            LayerKind::Fill(c) => *c = px(*c),
            LayerKind::Gradient(g) => (g.start, g.end) = (px(g.start), px(g.end)),
            LayerKind::Group(c) => c.iter_mut().for_each(|l| go(Arc::make_mut(l), depth, f)),
            LayerKind::Adjustment(_) => {}
        }
    }
    d.layers.iter_mut().for_each(|l| go(Arc::make_mut(l), depth, f));
}

pub fn srgb_to_linear(v: f32) -> f32 {
    if v <= 0.040_45 {
        v / 12.92
    } else {
        ((v + 0.055) / 1.055).powf(2.4)
    }
}
pub fn linear_to_srgb(v: f32) -> f32 {
    if v <= 0.003_130_8 {
        v * 12.92
    } else {
        1.055 * v.powf(1.0 / 2.4) - 0.055
    }
}

fn check_size(w: u32, h: u32) -> Result<(), EditError> {
    if w == 0 || h == 0 || w > MAX_EDGE || h > MAX_EDGE {
        return Err(EditError::Invalid(
            "The size must be between 1 and 65536 pixels per side",
        ));
    }
    Ok(())
}

pub struct Step {
    pub name: String,
    pub doc: Arc<Document>,
    merge: Option<u64>,
}

/// A document with its history.
pub struct Editor {
    steps: Vec<Step>,
    pos: usize,
    live: Option<Arc<Document>>,
    revision: u64,
    saved: Option<Arc<Document>>,
    pub snapshots: Vec<(String, Arc<Document>)>,
    pub max_steps: usize,
    pub max_bytes: usize,
}

impl Editor {
    pub fn new(doc: Document, name: &str) -> Self {
        Self {
            steps: vec![Step {
                name: name.into(),
                doc: Arc::new(doc),
                merge: None,
            }],
            pos: 0,
            live: None,
            revision: 0,
            saved: None,
            snapshots: Vec::new(),
            max_steps: 200,
            max_bytes: 4 << 30,
        }
    }
    /// What to show: the live edit in progress, or the current step.
    pub fn doc(&self) -> &Arc<Document> {
        self.live.as_ref().unwrap_or(&self.steps[self.pos].doc)
    }
    /// The last recorded state, ignoring a live edit.
    pub fn committed(&self) -> &Arc<Document> {
        &self.steps[self.pos].doc
    }
    pub fn steps(&self) -> &[Step] {
        &self.steps
    }
    pub fn position(&self) -> usize {
        self.pos
    }
    pub fn mark_saved(&mut self) {
        self.saved = Some(self.committed().clone());
    }
    /// Saving failed after all: the document counts as changed.
    pub fn mark_unsaved(&mut self) {
        self.saved = None;
    }
    pub fn is_modified(&self) -> bool {
        !self.saved.as_ref().is_some_and(|s| Arc::ptr_eq(s, self.committed()))
    }

    /// Differs after every change to what is shown. Addresses do not: changes in place keep them, new documents reuse them.
    pub fn revision(&self) -> u64 {
        self.revision
    }

    fn push(&mut self, name: String, doc: Document, merge: Option<u64>) {
        self.revision += 1;
        self.live = None;
        self.steps.truncate(self.pos + 1);
        let merged = merge.is_some() && self.steps[self.pos].merge == merge && self.pos > 0;
        if merged {
            self.steps.pop();
        }
        self.steps.push(Step {
            name,
            doc: Arc::new(doc),
            merge,
        });
        self.pos = self.steps.len() - 1;
        while self.steps.len() > self.max_steps.max(2) || (self.steps.len() > 2 && self.bytes() > self.max_bytes) {
            self.steps.remove(0);
            self.pos -= 1;
        }
    }
    /// Memory held by all steps, counting shared tiles once.
    pub fn bytes(&self) -> usize {
        let (mut maps, mut seen, mut total) = (HashSet::new(), HashSet::new(), 0);
        for s in &self.steps {
            for (_, l) in s.doc.walk() {
                for m in [l.source_tiles(), l.fx.as_ref().map(|f| &f.1)].into_iter().flatten() {
                    if maps.insert(Arc::as_ptr(&m.tiles)) {
                        for t in m.tiles.values() {
                            if seen.insert(t.id) {
                                total += t.pixels.depth().bytes_per_pixel() * tile::TILE_AREA;
                            }
                        }
                    }
                }
            }
        }
        total
    }

    /// Run a command as one undoable step. Returns the layer it created, if any.
    pub fn execute(&mut self, cmd: Command) -> Result<Option<LayerId>, EditError> {
        self.run(cmd, None)
    }
    /// Like `execute`, but consecutive calls with the same key become one step (slider drags).
    pub fn execute_merged(&mut self, cmd: Command, key: u64) -> Result<Option<LayerId>, EditError> {
        self.run(cmd, Some(key))
    }
    fn run(&mut self, cmd: Command, merge: Option<u64>) -> Result<Option<LayerId>, EditError> {
        let name = cmd.name();
        let mut doc = (**self.committed()).clone();
        let r = apply(&mut doc, cmd)?;
        self.push(name, doc, merge);
        Ok(r)
    }
    /// End a run of merged commands, so the next one starts a new step.
    pub fn end_merge(&mut self) {
        self.steps[self.pos].merge = None;
    }

    /// Change what is shown without recording it (a stroke or drag in progress).
    pub fn edit_live(&mut self, f: impl FnOnce(&mut Document)) {
        self.revision += 1;
        let cur = self.live.take().unwrap_or_else(|| self.committed().clone());
        let mut doc = Arc::unwrap_or_clone(cur);
        f(&mut doc);
        self.live = Some(Arc::new(doc));
    }
    pub fn is_live(&self) -> bool {
        self.live.is_some()
    }
    /// Record the live edit as one step.
    pub fn commit(&mut self, name: &str) {
        if let Some(d) = self.live.take() {
            self.push(name.into(), Arc::unwrap_or_clone(d), None);
        }
    }
    pub fn cancel_live(&mut self) {
        self.revision += 1;
        self.live = None;
    }
    /// Fill in computed pixels (effects, rendered text) without making a history step.
    pub fn patch(&mut self, f: impl FnOnce(&mut Document)) {
        self.revision += 1;
        let was_saved = !self.is_modified();
        let slot = match &mut self.live {
            Some(l) => l,
            None => &mut self.steps[self.pos].doc,
        };
        f(Arc::make_mut(slot));
        if was_saved && self.live.is_none() {
            self.mark_saved();
        }
    }

    pub fn undo(&mut self) -> bool {
        self.revision += 1;
        self.live = None;
        self.end_merge();
        let can = self.pos > 0;
        self.pos -= can as usize;
        can
    }
    pub fn redo(&mut self) -> bool {
        self.revision += 1;
        self.live = None;
        let can = self.pos + 1 < self.steps.len();
        self.pos += can as usize;
        can
    }
    pub fn go_to(&mut self, step: usize) {
        self.revision += 1;
        self.live = None;
        self.end_merge();
        self.pos = step.min(self.steps.len() - 1);
    }
    pub fn snapshot(&mut self, name: String) {
        self.snapshots.push((name, self.committed().clone()));
    }
    /// Return to a snapshot as a new step, so this can be undone too.
    pub fn restore(&mut self, i: usize) {
        if let Some((n, d)) = self.snapshots.get(i) {
            let (n, d) = (format!("Snapshot: {n}"), (**d).clone());
            self.push(n, d, None);
        }
    }
    /// Go back to what is on disk, as an undoable step.
    pub fn revert(&mut self) -> bool {
        let Some(d) = self.saved.clone() else { return false };
        self.push("Revert".into(), (*d).clone(), None);
        self.saved = Some(self.committed().clone());
        true
    }
}

/// Fill the selection (or everything) of a raster layer with a per-pixel colour, for the bucket and gradient tools.
pub fn fill_pixels(
    d: &Document,
    id: LayerId,
    area: &Plane,
    color: impl Fn(i32, i32) -> Rgba + Sync,
) -> Option<TileMap> {
    use rayon::prelude::*;
    let l = d.layer(id)?;
    let LayerKind::Raster(src) = &l.kind else { return None };
    let (off, canvas) = (l.offset, d.canvas());
    let r = if area.outside > 0 {
        canvas
    } else {
        area.tile_bounds().intersect(&canvas)
    };
    let new: Vec<_> = r
        .offset(-off.0, -off.1)
        .tiles()
        .collect::<Vec<_>>()
        .into_par_iter()
        .map(|c| {
            let mut px = src.tile_f32(c);
            for (i, p) in px.iter_mut().enumerate() {
                let x = c.0 * TILE as i32 + (i % TILE) as i32 + off.0;
                let y = c.1 * TILE as i32 + (i / TILE) as i32 + off.1;
                let k = area.get(x, y);
                if k > 0.0 && canvas.contains(x, y) {
                    let s = color(x, y);
                    let b = [p[0] * p[3], p[1] * p[3], p[2] * p[3], p[3]];
                    *p = unpremultiply(blend::over(
                        b,
                        [s[0], s[1], s[2]],
                        s[3] * k,
                        BlendMode::Normal,
                        false,
                        d.hdr(),
                    ));
                }
            }
            (c, Tile::new(tile::Pixels::from_f32(d.depth, &px)))
        })
        .collect();
    let mut t = src.clone();
    t.set(new);
    Some(t)
}

/// Remove the selected part of a raster layer.
pub fn clear_pixels(d: &Document, id: LayerId, area: &Plane) -> Option<TileMap> {
    let l = d.layer(id)?;
    let LayerKind::Raster(src) = &l.kind else { return None };
    let mut t = src.clone();
    let new: Vec<_> = src
        .tiles
        .iter()
        .map(|(&c, tile)| {
            let mut px = tile.pixels.to_f32();
            for (i, p) in px.iter_mut().enumerate() {
                let x = c.0 * TILE as i32 + (i % TILE) as i32 + l.offset.0;
                let y = c.1 * TILE as i32 + (i / TILE) as i32 + l.offset.1;
                p[3] *= 1.0 - area.get(x, y);
            }
            (c, Tile::new(tile::Pixels::from_f32(d.depth, &px)))
        })
        .collect();
    t.set(new);
    Some(t)
}

/// A gradient ready to use in [`fill_pixels`].
pub fn linear_gradient(from: [f32; 2], to: [f32; 2], start: Rgba, end: Rgba, radial: bool) -> layer::Gradient {
    layer::Gradient {
        shape: if radial {
            GradientShape::Radial
        } else {
            GradientShape::Linear
        },
        from,
        to,
        start,
        end,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::composite::flatten;

    fn photo() -> Document {
        let mut r = Raster::new(300, 200);
        for (i, p) in r.data.iter_mut().enumerate() {
            *p = [(i % 300) as f32 / 299.0, (i / 300) as f32 / 199.0, 0.5, 1.0];
        }
        Document::from_raster("Photo", &r, Depth::U8)
    }
    fn fill(name: &str, c: Rgba) -> Command {
        Command::Add {
            layer: Box::new(Layer::new(name, LayerKind::Fill(c))),
            above: None,
        }
    }

    #[test]
    fn every_change_has_its_own_revision() {
        let mut e = Editor::new(photo(), "Open");
        let mut last = e.revision();
        let mut changed = |e: &Editor| {
            assert_ne!(e.revision(), last);
            last = e.revision();
        };
        e.patch(|d| d.width = 100);
        changed(&e);
        e.edit_live(|d| d.width = 90);
        e.edit_live(|d| d.width = 80);
        changed(&e);
        e.commit("Narrow");
        changed(&e);
        e.undo();
        changed(&e);
    }

    #[test]
    fn undo_redo_restores_exact_pixels() {
        let mut e = Editor::new(photo(), "Open");
        let start = flatten(e.doc());
        let cmds = vec![
            fill("Red", [1.0, 0.0, 0.0, 0.5]),
            Command::SetBlend(2, BlendMode::Multiply),
            Command::Crop(Rect::new(10, 20, 200, 150)),
            Command::RotateCanvas(1),
            Command::FlipCanvas { horizontal: true },
            Command::ResizeImage(90, 77),
            Command::SetDepth(Depth::U16),
            Command::Flatten,
        ];
        let mut seen = vec![start];
        for c in cmds {
            e.execute(c).unwrap();
            seen.push(flatten(e.doc()));
        }
        for want in seen.iter().rev().skip(1) {
            assert!(e.undo());
            assert_eq!(&flatten(e.doc()), want);
        }
        assert!(!e.undo());
        for want in &seen[1..] {
            assert!(e.redo());
            assert_eq!(&flatten(e.doc()), want);
        }
        assert!(!e.redo());
    }

    #[test]
    fn merged_commands_are_one_step_and_history_is_bounded() {
        let mut e = Editor::new(photo(), "Open");
        for i in 0..50 {
            e.execute_merged(Command::SetOpacity(1, i as f32 / 50.0), 7).unwrap();
        }
        assert_eq!(e.steps().len(), 2);
        e.end_merge();
        e.execute_merged(Command::SetOpacity(1, 0.1), 7).unwrap();
        assert_eq!(e.steps().len(), 3);
        e.max_steps = 5;
        for _ in 0..20 {
            e.execute(Command::SetOpacity(1, 0.5)).unwrap();
        }
        assert_eq!((e.steps().len(), e.position()), (5, 4));
    }

    #[test]
    fn untouched_tiles_are_shared_between_steps() {
        let mut e = Editor::new(photo(), "Open");
        let one = e.bytes();
        e.execute(Command::Rename(1, "x".into())).unwrap();
        e.execute(Command::Duplicate(1)).unwrap();
        assert_eq!(e.bytes(), one);
    }

    #[test]
    fn saved_state_and_live_edits() {
        let mut e = Editor::new(photo(), "Open");
        e.mark_saved();
        e.edit_live(|d| d.layer_mut(1).unwrap().opacity = 0.2);
        assert_eq!(e.doc().layer(1).unwrap().opacity, 0.2);
        e.cancel_live();
        assert!(!e.is_modified());
        e.edit_live(|d| d.layer_mut(1).unwrap().opacity = 0.2);
        e.commit("Test");
        assert!(e.is_modified());
        e.undo();
        assert!(!e.is_modified());
        e.redo();
        assert!(e.revert() && !e.is_modified());
        assert_eq!(e.doc().layer(1).unwrap().opacity, 1.0);
    }

    #[test]
    fn grouping_ordering_and_locks() {
        let mut e = Editor::new(photo(), "Open");
        for n in ["a", "b", "c"] {
            e.execute(fill(n, [0.0, 0.0, 1.0, 0.3])).unwrap();
        }
        let names = |e: &Editor| {
            e.doc()
                .walk()
                .iter()
                .map(|(n, l)| format!("{n}{}", l.name))
                .collect::<Vec<_>>()
        };
        let before = flatten(e.doc());
        let g = e.execute(Command::Group(vec![2, 3])).unwrap().unwrap();
        assert_eq!(names(&e), ["0c", "0Group", "1b", "1a", "0Photo"]);
        let inner = e.execute(Command::Group(vec![2])).unwrap().unwrap();
        assert_eq!(names(&e), ["0c", "0Group", "1b", "1Group", "2a", "0Photo"]);
        // Isolated groups of normal layers look the same as before, up to 8-bit-free float rounding.
        assert!(
            flatten(e.doc())
                .data
                .iter()
                .zip(&before.data)
                .all(|(a, b)| (a[2] - b[2]).abs() < 1e-5)
        );
        assert!(
            e.execute(Command::Reorder {
                id: g,
                target: inner,
                place: Place::Inside
            })
            .is_err()
        );
        e.execute(Command::Reorder {
            id: 4,
            target: g,
            place: Place::Inside,
        })
        .unwrap();
        e.execute(Command::Ungroup(g)).unwrap();
        assert_eq!(names(&e), ["0c", "0b", "0Group", "1a", "0Photo"]);
        e.execute(Command::SetLocked(1, true)).unwrap();
        assert_eq!(
            e.execute(Command::Delete(vec![1])),
            Err(EditError::Locked("Photo".into()))
        );
        assert_eq!(e.execute(Command::Delete(vec![99])), Err(EditError::NoLayer));
    }

    #[test]
    fn merging_looks_the_same() {
        let mut e = Editor::new(photo(), "Open");
        e.execute(Command::SetDepth(Depth::U16)).unwrap();
        e.execute(fill("Red", [1.0, 0.2, 0.0, 0.5])).unwrap();
        e.execute(Command::SetBlend(2, BlendMode::Overlay)).unwrap();
        let before = flatten(e.doc());
        e.execute(Command::MergeDown(2)).unwrap();
        assert_eq!(e.doc().layers.len(), 1);
        let after = flatten(e.doc());
        assert!(
            after
                .data
                .iter()
                .zip(&before.data)
                .all(|(a, b)| (0..4).all(|i| (a[i] - b[i]).abs() < 1e-4))
        );
    }

    #[test]
    fn quarter_turns_and_flips_come_back_exactly() {
        let mut e = Editor::new(photo(), "Open");
        e.execute(Command::Move { id: 1, dx: 13, dy: -7 }).unwrap();
        let start = flatten(e.doc());
        for _ in 0..4 {
            e.execute(Command::RotateCanvas(1)).unwrap();
        }
        assert_eq!(flatten(e.doc()), start);
        e.execute(Command::RotateCanvas(3)).unwrap();
        e.execute(Command::RotateCanvas(1)).unwrap();
        e.execute(Command::FlipLayer {
            id: 1,
            horizontal: true,
        })
        .unwrap();
        e.execute(Command::FlipLayer {
            id: 1,
            horizontal: true,
        })
        .unwrap();
        assert_eq!(flatten(e.doc()), start);
    }

    #[test]
    fn cropping_keeps_what_is_outside() {
        let mut e = Editor::new(photo(), "Open");
        let start = flatten(e.doc());
        e.execute(Command::Crop(Rect::new(50, 50, 100, 100))).unwrap();
        e.execute(Command::Crop(Rect::new(-50, -50, 250, 150))).unwrap();
        assert_eq!(flatten(e.doc()), start);
        assert!(e.execute(Command::Crop(Rect::new(5, 5, 5, 9))).is_err());
    }

    #[test]
    fn diff_finds_only_changed_tiles() {
        use crate::layer::{Dirty, diff};
        let mut e = Editor::new(photo(), "Open");
        let a = e.doc().clone();
        let mut sel = Plane::generate(Rect::new(260, 10, 270, 20), |_, _| 1.0);
        sel.outside = 0;
        let t = fill_pixels(&a, 1, &sel, |_, _| [0.0, 0.0, 0.0, 1.0]).unwrap();
        e.execute(Command::SetPixels {
            id: 1,
            name: "Fill",
            tiles: t,
        })
        .unwrap();
        assert_eq!(diff(&a, e.doc()), Dirty::Tiles([(1, 0)].into()));
        assert_eq!(
            e.doc().layer(1).unwrap().tiles().unwrap().get(265, 15),
            [0.0, 0.0, 0.0, 1.0]
        );
        e.execute(Command::Rename(1, "z".into())).unwrap();
        e.execute(Command::SetBlend(1, BlendMode::Screen)).unwrap();
        assert_eq!(diff(&a, e.doc()), Dirty::Tiles([(0, 0), (1, 0)].into()));
        assert_eq!(diff(e.doc(), e.doc()), Dirty::Tiles(Default::default()));
        e.execute(fill("n", [0.0; 4])).unwrap();
        assert_eq!(diff(&a, e.doc()), Dirty::All);
    }

    #[test]
    fn float_conversion_is_linear_light() {
        let mut e = Editor::new(photo(), "Open");
        let before = flatten(e.doc());
        e.execute(Command::SetDepth(Depth::F32)).unwrap();
        assert_eq!(e.doc().color, ColorSpace::LinearSrgb);
        let mid = flatten(e.doc()).data[150];
        assert!((mid[0] - srgb_to_linear(before.data[150][0])).abs() < 1e-5);
        e.execute(Command::SetDepth(Depth::U8)).unwrap();
        assert_eq!(flatten(e.doc()), before);
    }
}
