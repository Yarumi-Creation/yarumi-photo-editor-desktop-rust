//! The `.yphoto` project file: a SQLite database holding the document as JSON plus one compressed blob per tile.
//! Tiles are keyed by the BLAKE3 hash of their contents, so saving again only writes what changed, identical tiles
//! are stored once, and damage is detected on opening. Format notes: `docs/PROJECT_FORMAT.md`.

use rayon::prelude::*;
use rusqlite::{Connection, OpenFlags, OptionalExtension, params};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use yarumi_document::layer::MAX_EDGE;
use yarumi_document::plane::PlaneTile;
use yarumi_document::tile::{Pixels, TILE_AREA};
use yarumi_document::{Document, Layer, LayerKind, Plane, Tile, TileCoord, TileMap};

pub const EXTENSION: &str = "yphoto";
/// Raised when older versions could no longer read the file correctly.
///
/// 1: up to 0.1.0. 2: vector drawings, what they share, artboards, and texts set in ways the older program would
/// drop. Nothing that version 1 holds has changed its meaning, so its files need no conversion, and documents without
/// any of these are still written as version 1 for the older program.
pub const VERSION: i32 = 2;
fn version_for(d: &Document) -> i32 {
    // Written only when they are not as usual.
    const TEXT: [&str; 11] = [
        "stretch", "features", "rise", "spans", "gap", "first", "indent", "height", "columns", "start", "flip",
    ];
    let text = |s: &yarumi_document::layer::Source| s.kind == "text" && TEXT.iter().any(|k| s.spec.get(k).is_some());
    let drawing =
        |l: &Layer| matches!(&l.kind, LayerKind::Derived { source, .. } if source.art.is_some() || text(source));
    let more = !d.kit.is_empty() || !d.boards.is_empty();
    if more || d.stored().iter().any(|l| drawing(l)) {
        2
    } else {
        1
    }
}
/// "YPHO", stored in the SQLite header.
const APP_ID: i32 = 0x5950_484F;

#[derive(Debug, thiserror::Error)]
pub enum ProjectError {
    #[error("{0}")]
    Io(#[from] std::io::Error),
    #[error("The project file is damaged or is not a project: {0}")]
    Database(#[from] rusqlite::Error),
    #[error("The project file is damaged: {0}")]
    Damaged(String),
    #[error("This project was made by a newer version of Yarumi (format {0})")]
    Newer(i32),
}
type Result<T> = std::result::Result<T, ProjectError>;
fn damaged(s: impl Into<String>) -> ProjectError {
    ProjectError::Damaged(s.into())
}

type Hash = [u8; 32];

#[derive(Serialize, Deserialize)]
struct Tiles {
    /// `[x, y, hash]`, the hash in hexadecimal.
    tiles: Vec<(i32, i32, String)>,
    #[serde(default)]
    outside: u16,
}

#[derive(Serialize, Deserialize)]
struct Manifest {
    app: String,
    document: Document,
    /// Pixels by layer id.
    pixels: BTreeMap<u64, Tiles>,
    masks: BTreeMap<u64, Tiles>,
    selection: Option<Tiles>,
    saved_selections: Vec<(String, Tiles)>,
}

fn raw(p: &Pixels) -> (u8, &[u8]) {
    match p {
        Pixels::U8(p) => (1, bytemuck::cast_slice(p)),
        Pixels::U16(p) => (2, bytemuck::cast_slice(p)),
        Pixels::F32(p) => (3, bytemuck::cast_slice(p)),
    }
}
/// Bytes with a leading type tag: 1-3 pixels at 8, 16, 32 bits, 4 a 16-bit plane. Little endian.
fn blob(tag: u8, data: &[u8]) -> (Hash, Vec<u8>) {
    let mut v = Vec::with_capacity(data.len() + 1);
    v.push(tag);
    v.extend_from_slice(data);
    (*blake3::hash(&v).as_bytes(), v)
}
fn hex(h: &Hash) -> String {
    h.iter().map(|b| format!("{b:02x}")).collect()
}
fn unhex(s: &str) -> Option<Hash> {
    if s.len() != 64 || !s.is_ascii() {
        return None;
    }
    let mut h = [0; 32];
    for (i, b) in h.iter_mut().enumerate() {
        *b = u8::from_str_radix(&s[2 * i..2 * i + 2], 16).ok()?;
    }
    Some(h)
}

/// Remembers which hashes belong to which tiles, so repeated saves need not hash unchanged tiles again.
#[derive(Default)]
pub struct Saver {
    known: HashMap<u64, Hash>,
}

enum Part<'a> {
    Pixels(&'a Arc<Tile>),
    Plane(&'a Arc<PlaneTile>),
}
impl Part<'_> {
    fn id(&self) -> u64 {
        match self {
            Part::Pixels(t) => t.id,
            Part::Plane(t) => t.id,
        }
    }
    fn blob(&self) -> (Hash, Vec<u8>) {
        match self {
            Part::Pixels(t) => {
                let (tag, d) = raw(&t.pixels);
                blob(tag, d)
            }
            Part::Plane(t) => blob(4, bytemuck::cast_slice(&t.data)),
        }
    }
}

impl Saver {
    /// Save the document. The file is changed in one transaction: after a crash or full disk it still holds the
    /// previous version. `Save as` onto another existing project replaces it completely.
    pub fn save(&mut self, doc: &Document, path: &Path) -> Result<()> {
        let mut parts: Vec<Part> = Vec::new();
        for l in doc.stored() {
            if let Some(t) = l.source_tiles() {
                parts.extend(t.tiles.values().map(Part::Pixels));
            }
            if let Some(m) = &l.mask {
                parts.extend(m.plane.tiles.values().map(Part::Plane));
            }
        }
        for p in doc.selection.iter().chain(doc.saved_selections.iter().map(|s| &s.1)) {
            parts.extend(p.tiles.values().map(Part::Plane));
        }

        let fresh = !path.exists() || std::fs::metadata(path)?.len() == 0;
        let mut db = Connection::open(path)?;
        if fresh {
            db.execute_batch("PRAGMA auto_vacuum = INCREMENTAL;")?;
        } else {
            check(&db)?;
        }
        // One file on disk with a rollback journal beside it only while saving.
        db.execute_batch("PRAGMA journal_mode = DELETE; PRAGMA synchronous = FULL;")?;
        let tx = db.transaction()?;
        let version = version_for(doc);
        tx.execute_batch(&format!(
            "PRAGMA application_id = {APP_ID}; PRAGMA user_version = {version};
             CREATE TABLE IF NOT EXISTS manifest (id INTEGER PRIMARY KEY CHECK (id = 1), json TEXT NOT NULL);
             CREATE TABLE IF NOT EXISTS tile (hash BLOB PRIMARY KEY, data BLOB NOT NULL) WITHOUT ROWID;"
        ))?;
        let have: HashSet<Hash> = tx
            .prepare("SELECT hash FROM tile")?
            .query_map([], |r| r.get::<_, Hash>(0))?
            .collect::<std::result::Result<_, _>>()?;
        {
            let mut insert = tx.prepare("INSERT OR IGNORE INTO tile VALUES (?1, ?2)")?;
            // A batch at a time keeps the compressed copies from piling up in memory.
            for batch in parts.chunks(256) {
                let known = &self.known;
                let made: Vec<_> = batch
                    .par_iter()
                    .filter(|p| known.get(&p.id()).is_none_or(|h| !have.contains(h)))
                    .map(|p| {
                        let (h, data) = p.blob();
                        let packed = if have.contains(&h) {
                            Ok(None)
                        } else {
                            zstd::bulk::compress(&data, 3).map(Some)
                        };
                        packed.map(|d| (p.id(), h, d))
                    })
                    .collect::<std::io::Result<_>>()?;
                for (id, h, d) in made {
                    self.known.insert(id, h);
                    if let Some(d) = d {
                        insert.execute(params![h, d])?;
                    }
                }
            }
        }
        let refs = |list: Vec<(TileCoord, u64)>, outside| Tiles {
            tiles: list
                .into_iter()
                .map(|((x, y), id)| (x, y, hex(&self.known[&id])))
                .collect(),
            outside,
        };
        let plane = |p: &Plane| refs(p.tiles.iter().map(|(c, t)| (*c, t.id)).collect(), p.outside);
        let mut m = Manifest {
            app: format!("Yarumi Photo {}", env!("CARGO_PKG_VERSION")),
            document: doc.clone(),
            pixels: BTreeMap::new(),
            masks: BTreeMap::new(),
            selection: doc.selection.as_ref().map(plane),
            saved_selections: doc
                .saved_selections
                .iter()
                .map(|(n, p)| (n.clone(), plane(p)))
                .collect(),
        };
        for l in doc.stored() {
            if let Some(t) = l.source_tiles() {
                m.pixels
                    .insert(l.id, refs(t.tiles.iter().map(|(c, t)| (*c, t.id)).collect(), 0));
            }
            if let Some(k) = &l.mask {
                m.masks.insert(l.id, plane(&k.plane));
            }
        }
        let json = serde_json::to_string(&m).map_err(|e| damaged(e.to_string()))?;
        tx.execute("INSERT OR REPLACE INTO manifest VALUES (1, ?1)", [json])?;
        let used: HashSet<Hash> = parts.iter().map(|p| self.known[&p.id()]).collect();
        {
            let mut del = tx.prepare("DELETE FROM tile WHERE hash = ?1")?;
            for h in have.difference(&used) {
                del.execute([h])?;
            }
        }
        tx.commit()?;
        db.execute_batch("PRAGMA incremental_vacuum;")?;
        Ok(())
    }
}

fn check(db: &Connection) -> Result<()> {
    let id: i32 = db.query_row("PRAGMA application_id", [], |r| r.get(0))?;
    if id != APP_ID {
        return Err(damaged("it was not made by Yarumi Photo"));
    }
    let v: i32 = db.query_row("PRAGMA user_version", [], |r| r.get(0))?;
    if v > VERSION {
        Err(ProjectError::Newer(v))
    } else {
        Ok(())
    }
}

pub fn load(path: &Path) -> Result<Document> {
    let journal = PathBuf::from(format!("{}-journal", path.display()));
    // An interrupted save leaves a journal that SQLite must be allowed to roll back.
    let flags = if journal.exists() {
        OpenFlags::SQLITE_OPEN_READ_WRITE
    } else {
        OpenFlags::SQLITE_OPEN_READ_ONLY
    };
    let db = Connection::open_with_flags(path, flags)?;
    // The file may come from anyone: do not run schema-defined code, and verify page structure.
    db.execute_batch("PRAGMA trusted_schema = OFF; PRAGMA cell_size_check = ON;")?;
    check(&db)?;
    let json: String = db
        .query_row("SELECT json FROM manifest WHERE id = 1", [], |r| r.get(0))
        .optional()?
        .ok_or_else(|| damaged("the document is missing"))?;
    let mut m: Manifest = serde_json::from_str(&json).map_err(|e| damaged(e.to_string()))?;
    let d = &mut m.document;
    if d.width == 0 || d.height == 0 || d.width > MAX_EDGE || d.height > MAX_EDGE {
        return Err(damaged("the canvas size is not possible"));
    }

    let mut wanted: Vec<Hash> = Vec::new();
    let lists = m
        .pixels
        .values()
        .chain(m.masks.values())
        .chain(&m.selection)
        .chain(m.saved_selections.iter().map(|s| &s.1));
    for t in lists.flat_map(|t| &t.tiles) {
        wanted.push(unhex(&t.2).ok_or_else(|| damaged("bad tile reference"))?);
    }
    wanted.sort_unstable();
    wanted.dedup();
    let mut found: HashMap<Hash, (u8, Vec<u8>)> = HashMap::with_capacity(wanted.len());
    let mut get = db.prepare("SELECT data FROM tile WHERE hash = ?1")?;
    for batch in wanted.chunks(256) {
        let packed: Vec<(Hash, Vec<u8>)> = batch
            .iter()
            .map(|h| {
                get.query_row([h], |r| r.get(0))
                    .optional()?
                    .map(|d| (*h, d))
                    .ok_or_else(|| damaged("a tile is missing"))
            })
            .collect::<Result<_>>()?;
        let open: Vec<_> = packed
            .into_par_iter()
            .map(|(h, p)| {
                // The limit is the largest legal tile, so a crafted file cannot expand without bound.
                let d =
                    zstd::bulk::decompress(&p, TILE_AREA * 16 + 1).map_err(|_| damaged("a tile cannot be unpacked"))?;
                if *blake3::hash(&d).as_bytes() != h {
                    return Err(damaged("a tile's checksum is wrong"));
                }
                let tag = *d.first().ok_or_else(|| damaged("an empty tile"))?;
                Ok((h, (tag, d)))
            })
            .collect::<Result<_>>()?;
        found.extend(open);
    }

    let mut pixel_cache: HashMap<Hash, Arc<Tile>> = HashMap::new();
    let mut pixels = |t: &Tiles| -> Result<TileMap> {
        let mut map = BTreeMap::new();
        for (x, y, h) in &t.tiles {
            let h = unhex(h).ok_or_else(|| damaged("bad tile reference"))?;
            let tile = match pixel_cache.get(&h) {
                Some(t) => t.clone(),
                None => {
                    let (tag, d) = &found[&h];
                    let size = |n: usize| {
                        if d.len() == n * TILE_AREA + 1 {
                            Ok(&d[1..])
                        } else {
                            Err(damaged("a tile has the wrong size"))
                        }
                    };
                    let p = match tag {
                        1 => Pixels::U8(bytemuck::pod_collect_to_vec::<u8, [u8; 4]>(size(4)?).into()),
                        2 => Pixels::U16(bytemuck::pod_collect_to_vec::<u8, [u16; 4]>(size(8)?).into()),
                        3 => {
                            let v: Vec<[f32; 4]> = bytemuck::pod_collect_to_vec(size(16)?);
                            if v.iter().flatten().any(|v| !v.is_finite()) {
                                return Err(damaged("a tile holds impossible values"));
                            }
                            Pixels::F32(v.into())
                        }
                        _ => return Err(damaged("a tile has an unknown type")),
                    };
                    let t = Tile::new(p);
                    pixel_cache.insert(h, t.clone());
                    t
                }
            };
            map.insert((*x, *y), tile);
        }
        Ok(TileMap { tiles: Arc::new(map) })
    };
    let plane = |t: &Tiles| -> Result<Plane> {
        let mut map = BTreeMap::new();
        for (x, y, h) in &t.tiles {
            let (tag, d) = &found[&unhex(h).ok_or_else(|| damaged("bad tile reference"))?];
            if *tag != 4 || d.len() != TILE_AREA * 2 + 1 {
                return Err(damaged("a mask tile has the wrong size"));
            }
            map.insert(
                (*x, *y),
                PlaneTile::new(bytemuck::pod_collect_to_vec::<u8, u16>(&d[1..]).into()),
            );
        }
        Ok(Plane {
            tiles: Arc::new(map),
            outside: t.outside,
        })
    };

    fn fill(
        l: &mut Layer,
        m: &(BTreeMap<u64, Tiles>, BTreeMap<u64, Tiles>),
        pixels: &mut impl FnMut(&Tiles) -> Result<TileMap>,
        plane: &impl Fn(&Tiles) -> Result<Plane>,
        depth: usize,
    ) -> Result<()> {
        if depth > 64 {
            return Err(damaged("groups are nested too deeply"));
        }
        l.opacity = if l.opacity.is_finite() {
            l.opacity.clamp(0.0, 1.0)
        } else {
            1.0
        };
        l.effects.iter_mut().for_each(|e| e.validate());
        match &mut l.kind {
            LayerKind::Raster(t) | LayerKind::Derived { tiles: t, .. } => {
                if let Some(p) = m.0.get(&l.id) {
                    *t = pixels(p)?;
                }
            }
            LayerKind::Group(c) => {
                for c in c {
                    fill(Arc::make_mut(c), m, pixels, plane, depth + 1)?;
                }
            }
            LayerKind::Adjustment(a) => a.validate(),
            LayerKind::Fill(_) | LayerKind::Gradient(_) => {}
        }
        if let Some(k) = &mut l.mask {
            k.plane = plane(m.1.get(&l.id).ok_or_else(|| damaged("a mask is missing"))?)?;
        }
        Ok(())
    }
    let maps = (std::mem::take(&mut m.pixels), std::mem::take(&mut m.masks));
    let d = &mut m.document;
    for l in d.layers.iter_mut().chain(d.refs.iter_mut().map(|r| &mut r.layer)) {
        fill(Arc::make_mut(l), &maps, &mut pixels, &plane, 0)?;
    }
    m.document.selection = m.selection.as_ref().map(plane).transpose()?;
    for (n, t) in &m.saved_selections {
        m.document.saved_selections.push((n.clone(), plane(t)?));
    }
    m.document.repair();
    Ok(m.document)
}

#[cfg(test)]
mod tests {
    use super::*;
    use yarumi_document::composite::flatten;
    use yarumi_document::effects::{Effect, EffectKind};
    use yarumi_document::*;

    fn sample(depth: Depth) -> Document {
        let mut r = Raster::new(700, 300);
        r.data
            .iter_mut()
            .enumerate()
            .for_each(|(i, p)| *p = [(i % 700) as f32 / 699.0, 0.3, (i % 13) as f32 / 12.0, 1.0]);
        let mut d = Document::from_raster("Photo", &r, depth);
        let mut l = Layer::new("Adjust", LayerKind::Adjustment(Adjustment::new(AdjustKind::Invert)));
        l.mask = Some(Mask::new(Plane::generate(Rect::new(0, 0, 350, 300), |x, _| {
            x as f32 / 350.0
        })));
        let mut inner = Layer::new("Fill", LayerKind::Fill([0.1, 0.2, 0.3, 0.4]));
        inner.blend = BlendMode::SoftLight;
        d.push(Layer::new(
            "Group",
            LayerKind::Group(vec![Arc::new(l), Arc::new(inner)]),
        ));
        d.selection = Some(Plane::generate(Rect::new(5, 5, 50, 50), |_, _| 1.0));
        d.saved_selections.push(("sky".into(), Plane::solid(0.5)));
        d
    }

    #[test]
    fn round_trip_is_exact_at_every_depth() {
        let dir = tempfile::tempdir().unwrap();
        for depth in [Depth::U8, Depth::U16, Depth::F32] {
            let p = dir.path().join(format!("{depth:?}.yphoto"));
            let mut d = sample(depth);
            d.layer_mut(1).unwrap().effects.push(Effect::new(EffectKind::Grain));
            Saver::default().save(&d, &p).unwrap();
            let b = load(&p).unwrap();
            assert_eq!(flatten(&d), flatten(&b));
            assert_eq!(b.layer(1).unwrap().effects, d.layer(1).unwrap().effects);
            assert_eq!(b.selection_at(10, 10), 1.0);
            assert_eq!(b.saved_selections[0].0, "sky");
            assert_eq!(b.saved_selections[0].1.outside, d.saved_selections[0].1.outside);
        }
    }

    #[test]
    fn pages_films_guides_and_references_come_back() {
        use yarumi_document::{anim, assist, book, layer::Reference, palette::Palette};
        let dir = tempfile::tempdir().unwrap();
        let p = dir.path().join("a.yphoto");
        let mut d = sample(Depth::U16);
        book::add_page(&mut d);
        book::add_page(&mut d);
        anim::add_track(&mut d, "Film", 0);
        d.assists
            .push(assist::Assist::new(assist::Kind::Perspective2, 700.0, 300.0));
        d.palette = Some(Palette {
            colors: vec![[1, 2, 3]],
            ..Default::default()
        });
        let mut r = Raster::new(30, 20);
        r.data.fill([0.2, 0.4, 0.6, 1.0]);
        let mut l = Layer::new("Tree", LayerKind::Raster(TileMap::from_raster(Depth::U8, &r)));
        d.assign_ids(&mut l);
        d.refs.push(Reference {
            layer: Arc::new(l),
            width: 30,
            height: 20,
            x: 900.0,
            y: 10.0,
            scale: 2.0,
            angle: 5.0,
            opacity: 0.5,
            shown: true,
        });
        Saver::default().save(&d, &p).unwrap();
        let b = load(&p).unwrap();
        assert_eq!(
            (&b.book, &b.anim, &b.assists, &b.palette),
            (&d.book, &d.anim, &d.assists, &d.palette)
        );
        assert_eq!(b.refs[0].x, 900.0);
        let px = b.refs[0]
            .layer
            .source_tiles()
            .unwrap()
            .to_raster(Rect::new(0, 0, 30, 20));
        assert!((px.data[599][2] - 0.6).abs() < 0.01);
        assert_eq!(flatten(&d), flatten(&b), "references are not part of the picture");
        // A film whose layers are gone is mended, not refused.
        d.layers.pop();
        Saver::default().save(&d, &p).unwrap();
        assert!(load(&p).unwrap().anim.unwrap().tracks.is_empty());
    }

    #[test]
    fn saving_again_adds_only_changed_tiles_and_drops_unused_ones() {
        let dir = tempfile::tempdir().unwrap();
        let p = dir.path().join("a.yphoto");
        let mut e = Editor::new(sample(Depth::U8), "New");
        let mut s = Saver::default();
        s.save(e.doc(), &p).unwrap();
        let hashes = || -> HashSet<Hash> {
            let db = Connection::open(&p).unwrap();
            let mut q = db.prepare("SELECT hash FROM tile").unwrap();
            q.query_map([], |r| r.get(0)).unwrap().map(|r| r.unwrap()).collect()
        };
        let before = hashes();
        let sel = Plane::generate(Rect::new(0, 0, 10, 10), |_, _| 1.0);
        let t = edit::fill_pixels(e.doc(), 1, &sel, |_, _| [1.0; 4]).unwrap();
        e.execute(Command::SetPixels {
            id: 1,
            name: "Fill",
            tiles: t,
        })
        .unwrap();
        s.save(e.doc(), &p).unwrap();
        let after = hashes();
        assert_eq!(
            (after.difference(&before).count(), before.difference(&after).count()),
            (1, 1)
        );
        assert_eq!(flatten(&load(&p).unwrap()), flatten(e.doc()));
        // A different document over the same file.
        Saver::default().save(&Document::new(5, 5, Depth::U8), &p).unwrap();
        assert!(hashes().is_empty());
    }

    #[test]
    fn damage_is_reported_not_shown() {
        let dir = tempfile::tempdir().unwrap();
        let p = dir.path().join("a.yphoto");
        Saver::default().save(&sample(Depth::U8), &p).unwrap();
        {
            let db = Connection::open(&p).unwrap();
            let packed = zstd::bulk::compress(&[1u8; 4 * TILE_AREA + 1], 3).unwrap();
            db.execute(
                "UPDATE tile SET data = ?1 WHERE hash = (SELECT min(hash) FROM tile)",
                [packed],
            )
            .unwrap();
        }
        assert!(matches!(load(&p), Err(ProjectError::Damaged(_))));
        Connection::open(&p)
            .unwrap()
            .execute_batch("PRAGMA user_version = 99")
            .unwrap();
        assert!(matches!(load(&p), Err(ProjectError::Newer(99))));
        std::fs::write(&p, b"hello").unwrap();
        assert!(load(&p).is_err());
        // Never write into something that is not a project.
        let other = dir.path().join("b.db");
        Connection::open(&other)
            .unwrap()
            .execute_batch("CREATE TABLE x(y)")
            .unwrap();
        assert!(Saver::default().save(&sample(Depth::U8), &other).is_err());
    }

    /// A file written by 0.1.0 itself.
    #[test]
    fn files_of_version_1_open_as_they_were() {
        let dir = tempfile::tempdir().unwrap();
        let p = dir.path().join("a.yphoto");
        std::fs::write(&p, include_bytes!("../tests/version1.yphoto")).unwrap();
        let d = load(&p).unwrap();
        assert_eq!((d.width, d.height, d.layers.len()), (90, 60, 2));
        let LayerKind::Derived { source, .. } = &d.layers[1].kind else {
            panic!("not a shape")
        };
        assert_eq!(source.kind, "shape");
        assert_eq!(source.spec["figure"]["Rect"]["w"], 40.0);
        assert!(source.art.is_none());
        assert_eq!(flatten(&d).data[20 * 90 + 20], [1.0, 128.0 / 255.0, 0.0, 1.0]);
        // Written again without a drawing it is still a file the older program opens.
        Saver::default().save(&d, &p).unwrap();
        let version = |p: &Path| -> i32 {
            Connection::open(p)
                .unwrap()
                .query_row("PRAGMA user_version", [], |r| r.get(0))
                .unwrap()
        };
        assert_eq!(version(&p), 1);
        let mut d = d;
        if let LayerKind::Derived { source, .. } = &d.layers[1].kind {
            let mut text = source.clone();
            text.kind = "text".into();
            text.spec = serde_json::json!({ "text": "a" });
            let of = |s: &yarumi_document::layer::Source| {
                let mut d = d.clone();
                if let LayerKind::Derived { source, .. } = &mut Arc::make_mut(&mut d.layers[1]).kind {
                    *source = s.clone();
                }
                version_for(&d)
            };
            assert_eq!(of(&text), 1);
            text.spec["columns"] = 2.into();
            assert_eq!(of(&text), 2);
        }
        let mut a = art::Art::default();
        let mut o = art::Object::new(art::Kind::Shape(art::Figure::Ellipse { w: 30.0, h: 20.0 }));
        o.looks.push(art::Look::fill(art::Paint::Flat([0.0, 0.0, 1.0, 1.0])));
        a.add(o.clone(), None);
        // Damaged numbers and an object that cannot be drawn.
        let twice = a.objects[0].clone();
        a.objects.push(twice);
        o.xform[0] = 1e300;
        a.objects.push(Arc::new(o));
        if let LayerKind::Derived { source, .. } = &mut Arc::make_mut(&mut d.layers[1]).kind {
            source.art = Some(Arc::new(a));
        }
        Saver::default().save(&d, &p).unwrap();
        assert_eq!(version(&p), 2);
        let back = load(&p).unwrap();
        let LayerKind::Derived { source, .. } = &back.layers[1].kind else {
            panic!("not a drawing")
        };
        let ids: Vec<_> = source.art.as_ref().unwrap().objects.iter().map(|o| o.id).collect();
        assert_eq!(ids, [1, 2]);
    }
}
