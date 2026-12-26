//! Layers and the document itself.

use crate::effects::Effect;
use crate::transform::Mat3;
use crate::{Adjustment, BlendMode, Depth, Plane, Raster, Rect, Rgba, TILE, TileMap};
use serde::{Deserialize, Serialize};
use std::sync::Arc;

pub type LayerId = u64;

/// Largest canvas edge accepted from files or dialogs.
pub const MAX_EDGE: u32 = 65_536;

/// How stored numbers relate to light.
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
pub enum ColorSpace {
    #[default]
    Srgb,
    /// sRGB primaries, linear light; used by HDR sources.
    LinearSrgb,
    /// Any RGB space described by an embedded ICC profile.
    Icc(Arc<Vec<u8>>),
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Mask {
    #[serde(skip)]
    pub plane: Plane,
    pub enabled: bool,
    /// 1 = full effect, 0 = the mask hides nothing.
    pub density: f32,
}

impl Mask {
    pub fn new(plane: Plane) -> Self {
        Self {
            plane,
            enabled: true,
            density: 1.0,
        }
    }
    pub fn effective(&self, v: f32) -> f32 {
        1.0 - self.density * (1.0 - v)
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub enum GradientShape {
    Linear,
    Radial,
}

/// Gradient between two points in canvas coordinates.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Gradient {
    pub shape: GradientShape,
    pub from: [f32; 2],
    pub to: [f32; 2],
    pub start: Rgba,
    pub end: Rgba,
}

impl Gradient {
    pub fn eval(&self, x: f32, y: f32) -> Rgba {
        let d = [self.to[0] - self.from[0], self.to[1] - self.from[1]];
        let q = [x - self.from[0], y - self.from[1]];
        let len2 = (d[0] * d[0] + d[1] * d[1]).max(1e-6);
        let t = match self.shape {
            GradientShape::Linear => (q[0] * d[0] + q[1] * d[1]) / len2,
            GradientShape::Radial => ((q[0] * q[0] + q[1] * q[1]) / len2).sqrt(),
        }
        .clamp(0.0, 1.0);
        std::array::from_fn(|i| self.start[i] + (self.end[i] - self.start[i]) * t)
    }
}

/// Editable origin of a layer whose pixels are computed elsewhere (text, shapes, developed photographs).
/// `kind` names the renderer, `spec` is its own versioned JSON; pixels are kept so a file opens correctly even
/// where the renderer (a font, a RAW file) is missing.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Source {
    pub kind: String,
    pub spec: serde_json::Value,
    /// Applied by the renderer to its own output.
    pub xform: Mat3,
    /// The pixels no longer match `spec` and `xform` exactly and should be rendered again.
    #[serde(skip)]
    pub stale: bool,
    /// The objects of a drawing; `spec` is then empty.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub art: Option<Arc<crate::art::Art>>,
    /// What the renderer keeps about the pixels it made, to draw only what changed next time.
    #[serde(skip)]
    pub drawn: Drawn,
}

#[derive(Clone, Default)]
pub struct Drawn(pub Option<Arc<dyn std::any::Any + Send + Sync>>);
/// Two sources are the same whatever was drawn of them.
impl PartialEq for Drawn {
    fn eq(&self, _: &Self) -> bool {
        true
    }
}
impl std::fmt::Debug for Drawn {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        f.write_str("Drawn")
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub enum LayerKind {
    Raster(#[serde(skip)] TileMap),
    Fill(Rgba),
    Gradient(Gradient),
    Adjustment(Adjustment),
    /// Bottom to top. Groups are isolated: children blend among themselves first.
    Group(Vec<Arc<Layer>>),
    Derived {
        source: Source,
        #[serde(skip)]
        tiles: TileMap,
    },
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Layer {
    pub id: LayerId,
    pub name: String,
    pub visible: bool,
    pub locked: bool,
    pub opacity: f32,
    pub blend: BlendMode,
    /// Clipped to the nearest unclipped layer below.
    pub clip: bool,
    /// Where the layer's (0, 0) lies on the canvas; moves its mask too.
    pub offset: (i32, i32),
    pub mask: Option<Mask>,
    pub kind: LayerKind,
    #[serde(default)]
    pub effects: Vec<Effect>,
    /// Pixels with `effects` applied, and what they were computed from. See [`crate::effects`].
    #[serde(skip)]
    pub fx: Option<(u64, TileMap)>,
}

impl Layer {
    pub fn new(name: impl Into<String>, kind: LayerKind) -> Self {
        Self {
            id: 0,
            name: name.into(),
            visible: true,
            locked: false,
            opacity: 1.0,
            blend: BlendMode::Normal,
            clip: false,
            offset: (0, 0),
            mask: None,
            kind,
            effects: Vec::new(),
            fx: None,
        }
    }
    /// Stored pixels before effects.
    pub fn source_tiles(&self) -> Option<&TileMap> {
        match &self.kind {
            LayerKind::Raster(t) | LayerKind::Derived { tiles: t, .. } => Some(t),
            _ => None,
        }
    }
    /// Pixels to composite.
    pub fn tiles(&self) -> Option<&TileMap> {
        self.fx.as_ref().map(|f| &f.1).or_else(|| self.source_tiles())
    }
    pub fn children(&self) -> &[Arc<Layer>] {
        if let LayerKind::Group(c) = &self.kind { c } else { &[] }
    }
    pub fn is_adjustment(&self) -> bool {
        matches!(self.kind, LayerKind::Adjustment(_))
    }
    pub fn active_mask(&self) -> Option<&Mask> {
        self.mask.as_ref().filter(|m| m.enabled)
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Document {
    pub width: u32,
    pub height: u32,
    pub depth: Depth,
    pub color: ColorSpace,
    pub dpi: f32,
    /// Bottom to top.
    pub layers: Vec<Arc<Layer>>,
    #[serde(skip)]
    pub selection: Option<Plane>,
    #[serde(skip)]
    pub saved_selections: Vec<(String, Plane)>,
    /// Raw EXIF block of the source photograph, passed on when exporting.
    #[serde(default)]
    pub exif: Option<Arc<Vec<u8>>>,
    /// Rulers, perspective and mirrors for drawing.
    #[serde(default)]
    pub assists: Vec<crate::assist::Assist>,
    #[serde(default)]
    pub palette: Option<crate::palette::Palette>,
    #[serde(default)]
    pub anim: Option<crate::anim::Anim>,
    #[serde(default)]
    pub book: Option<crate::book::Book>,
    /// Swatches, styles and symbols of the drawings.
    #[serde(default, skip_serializing_if = "crate::kit::Kit::is_empty")]
    pub kit: crate::kit::Kit,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub boards: Vec<crate::kit::Artboard>,
    /// Pictures to look at while drawing; never part of the picture itself.
    #[serde(default)]
    pub refs: Vec<Reference>,
    pub next_id: LayerId,
}

/// A picture pinned over or beside the canvas.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Reference {
    /// Its pixels, always 8 bits sRGB, as a raster layer.
    pub layer: Arc<Layer>,
    pub width: u32,
    pub height: u32,
    /// Middle, in canvas pixels.
    pub x: f64,
    pub y: f64,
    pub scale: f64,
    pub angle: f64,
    pub opacity: f32,
    /// Drawn with the canvas, or only kept on the board.
    pub shown: bool,
}

impl Document {
    pub fn new(width: u32, height: u32, depth: Depth) -> Self {
        Self {
            width,
            height,
            depth,
            color: if depth == Depth::F32 {
                ColorSpace::LinearSrgb
            } else {
                ColorSpace::Srgb
            },
            dpi: 72.0,
            layers: Vec::new(),
            selection: None,
            saved_selections: Vec::new(),
            exif: None,
            assists: Vec::new(),
            palette: None,
            anim: None,
            book: None,
            kit: Default::default(),
            boards: Vec::new(),
            refs: Vec::new(),
            next_id: 1,
        }
    }
    /// One raster layer holding `r`.
    pub fn from_raster(name: &str, r: &Raster, depth: Depth) -> Self {
        let mut d = Self::new(r.width, r.height, depth);
        d.push(Layer::new(name, LayerKind::Raster(TileMap::from_raster(depth, r))));
        d
    }
    pub fn canvas(&self) -> Rect {
        Rect::new(0, 0, self.width as i32, self.height as i32)
    }
    /// Values above one are meaningful.
    pub fn hdr(&self) -> bool {
        self.depth == Depth::F32
    }
    pub fn push(&mut self, mut l: Layer) -> LayerId {
        self.assign_ids(&mut l);
        let id = l.id;
        self.layers.push(Arc::new(l));
        id
    }
    /// Give a layer and its children fresh ids.
    pub fn assign_ids(&mut self, l: &mut Layer) {
        l.id = self.next_id;
        self.next_id += 1;
        if let LayerKind::Group(c) = &mut l.kind {
            for l in c {
                self.assign_ids(Arc::make_mut(l));
            }
        }
    }
    pub fn layer(&self, id: LayerId) -> Option<&Layer> {
        fn find(list: &[Arc<Layer>], id: LayerId) -> Option<&Layer> {
            list.iter()
                .find_map(|l| if l.id == id { Some(&**l) } else { find(l.children(), id) })
        }
        find(&self.layers, id)
    }
    pub fn layer_mut(&mut self, id: LayerId) -> Option<&mut Layer> {
        let (list, i) = self.siblings_mut(id)?;
        Some(Arc::make_mut(&mut list[i]))
    }
    /// The list holding a layer, and its index there. Clones only the groups on the path.
    pub fn siblings_mut(&mut self, id: LayerId) -> Option<(&mut Vec<Arc<Layer>>, usize)> {
        fn has(l: &Layer, id: LayerId) -> bool {
            l.children().iter().any(|c| c.id == id || has(c, id))
        }
        let mut list = &mut self.layers;
        loop {
            if let Some(i) = list.iter().position(|l| l.id == id) {
                return Some((list, i));
            }
            let i = list.iter().position(|l| has(l, id))?;
            match &mut Arc::make_mut(&mut list[i]).kind {
                LayerKind::Group(c) => list = c,
                _ => return None,
            }
        }
    }
    /// Every layer, top first, with its nesting level: the order of a layers panel.
    pub fn walk(&self) -> Vec<(usize, &Layer)> {
        fn go<'a>(list: &'a [Arc<Layer>], level: usize, out: &mut Vec<(usize, &'a Layer)>) {
            for l in list.iter().rev() {
                out.push((level, l));
                go(l.children(), level + 1, out);
            }
        }
        let mut out = Vec::new();
        go(&self.layers, 0, &mut out);
        out
    }
    /// Layers of the document and the pixels of its references: everything whose tiles must be stored.
    pub fn stored(&self) -> Vec<&Layer> {
        let own = self.walk().into_iter().map(|(_, l)| l);
        own.chain(self.refs.iter().map(|r| &*r.layer)).collect()
    }
    /// Drop what refers to layers that are gone, and values no program would write.
    pub fn repair(&mut self) {
        let mut a = self.anim.take();
        if let Some(a) = &mut a {
            a.repair(|id| self.layer(id).is_some());
        }
        self.anim = a;
        let mut b = self.book.take();
        if let Some(b) = &mut b {
            b.repair(|id| self.layers.iter().any(|l| l.id == id));
        }
        self.book = b.filter(|b| !b.pages.is_empty());
        if let Some(i) = self.book.as_ref().map(|b| b.current) {
            crate::book::go(self, i);
        }
        fn art(l: &mut Arc<Layer>) {
            let has = match &l.kind {
                LayerKind::Derived { source, .. } => source.art.is_some(),
                LayerKind::Group(_) => true,
                _ => false,
            };
            if !has {
                return;
            }
            match &mut Arc::make_mut(l).kind {
                LayerKind::Derived { source, .. } => {
                    if let Some(a) = &mut source.art {
                        Arc::make_mut(a).repair();
                    }
                }
                LayerKind::Group(c) => c.iter_mut().for_each(art),
                _ => {}
            }
        }
        self.layers.iter_mut().for_each(art);
        self.assists.retain(crate::assist::Assist::is_sound);
        self.boards.retain(crate::kit::Artboard::is_sound);
        self.kit.repair();
        self.refs.retain(|r| {
            [r.x, r.y, r.scale, r.angle, r.opacity as f64]
                .iter()
                .all(|v| v.is_finite())
                && r.scale > 0.0
        });
    }
    pub fn selection_at(&self, x: i32, y: i32) -> f32 {
        self.selection.as_ref().map_or(1.0, |s| s.get(x, y))
    }
}

/// Which 256-pixel canvas tiles look different between two versions.
#[derive(Debug, Clone, PartialEq)]
pub enum Dirty {
    All,
    Tiles(std::collections::BTreeSet<(i32, i32)>),
}

/// Compare two versions by identity of shared parts; cheap because unchanged layers are the same allocation.
pub fn diff(a: &Document, b: &Document) -> Dirty {
    fn list(a: &[Arc<Layer>], b: &[Arc<Layer>], canvas: Rect, out: &mut Vec<Rect>) -> bool {
        if a.len() != b.len() {
            return false;
        }
        a.iter().zip(b).all(|(x, y)| {
            if Arc::ptr_eq(x, y) {
                return true;
            }
            if x.id != y.id || x.clip != y.clip {
                return false;
            }
            let props = x.visible == y.visible
                && x.opacity == y.opacity
                && x.blend == y.blend
                && x.offset == y.offset
                && x.mask.as_ref().map(|m| (m.enabled, m.density, m.plane.outside))
                    == y.mask.as_ref().map(|m| (m.enabled, m.density, m.plane.outside));
            if let (Some(tx), Some(ty)) = (x.tiles(), y.tiles()) {
                let t = TILE as i32;
                let whole = |l: &Layer, m: &TileMap| m.tile_bounds().offset(l.offset.0, l.offset.1);
                if !props {
                    out.extend([whole(x, tx).intersect(&canvas), whole(y, ty).intersect(&canvas)]);
                    return true;
                }
                let mut changed = Vec::new();
                if !Arc::ptr_eq(&tx.tiles, &ty.tiles) {
                    let id = |m: &TileMap, c| m.tiles.get(c).map(|t| t.id);
                    changed.extend(
                        tx.tiles
                            .keys()
                            .chain(ty.tiles.keys())
                            .filter(|c| id(tx, c) != id(ty, c)),
                    );
                }
                if let (Some(mx), Some(my)) = (&x.mask, &y.mask)
                    && !Arc::ptr_eq(&mx.plane.tiles, &my.plane.tiles)
                {
                    let id = |m: &Plane, c| m.tiles.get(c).map(|t| t.id);
                    let (mx, my) = (&mx.plane, &my.plane);
                    changed.extend(
                        mx.tiles
                            .keys()
                            .chain(my.tiles.keys())
                            .filter(|c| id(mx, c) != id(my, c)),
                    );
                }
                out.extend(changed.into_iter().map(|(cx, cy)| {
                    Rect::new(cx * t, cy * t, (cx + 1) * t, (cy + 1) * t).offset(x.offset.0, x.offset.1)
                }));
                return true;
            }
            match (&x.kind, &y.kind) {
                (LayerKind::Group(cx), LayerKind::Group(cy)) if props && x.mask.is_none() && y.mask.is_none() => {
                    list(cx, cy, canvas, out)
                }
                _ => false,
            }
        })
    }
    let mut rects = Vec::new();
    if (a.width, a.height, a.depth) != (b.width, b.height, b.depth)
        || !list(&a.layers, &b.layers, b.canvas(), &mut rects)
    {
        return Dirty::All;
    }
    Dirty::Tiles(rects.iter().flat_map(|r| r.intersect(&b.canvas()).tiles()).collect())
}
