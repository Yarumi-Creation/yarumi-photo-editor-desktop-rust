//! The photo catalog: an SQLite file that refers to photographs where they are. Originals are only read; ratings,
//! albums and develop settings live here (and in XMP sidecars when asked for).

pub mod ingest;
pub mod xmp;

use rusqlite::types::Value;
use rusqlite::{Connection, OptionalExtension, params};
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};
use yarumi_formats::exif_info::PhotoInfo;

#[derive(Debug, thiserror::Error)]
pub enum LibraryError {
    #[error("The catalog could not be read or written: {0}")]
    Db(#[from] rusqlite::Error),
    #[error("{0}")]
    Io(#[from] std::io::Error),
    #[error("This catalog was made by a newer version")]
    Newer,
    #[error("{0}")]
    Invalid(String),
}
type Result<T> = std::result::Result<T, LibraryError>;

const VERSION: i32 = 1;

#[derive(Debug, Clone, Default, PartialEq)]
pub struct Photo {
    pub id: i64,
    pub path: PathBuf,
    pub name: String,
    pub size: i64,
    pub width: i64,
    pub height: i64,
    pub format: String,
    pub info: PhotoInfo,
    pub rating: i64,
    /// 1 picked, -1 rejected.
    pub flag: i64,
    /// 0 none, then red, yellow, green, blue, purple.
    pub label: i64,
    /// Develop settings as JSON.
    pub settings: Option<String>,
    pub copy_of: Option<i64>,
    pub title: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum Sort {
    #[default]
    Taken,
    Name,
    Imported,
    Rating,
    Edited,
    Size,
}

/// Conditions that must all hold. Saved as JSON for smart albums.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Filter {
    /// Words looked for in name, camera, lens, title and keywords.
    pub text: String,
    /// Photos in this folder and below it.
    pub folder: Option<String>,
    pub album: Option<i64>,
    pub min_rating: i64,
    pub flag: Option<i64>,
    pub label: Option<i64>,
    pub format: Option<String>,
    pub camera: Option<String>,
    pub lens: Option<String>,
    /// Inclusive, like "2025-06-01".
    pub from: Option<String>,
    pub to: Option<String>,
    pub iso: Option<(i64, i64)>,
    pub edited: Option<bool>,
    pub gps: Option<bool>,
    /// Edited or opened lately, newest first.
    pub recent: bool,
    /// Files whose contents occur more than once.
    pub duplicates: bool,
    pub import: Option<i64>,
    pub sort: Sort,
    pub ascending: bool,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Album {
    pub id: i64,
    pub name: String,
    pub parent: Option<i64>,
    pub smart: Option<Filter>,
    pub count: i64,
}

pub struct Library {
    db: Connection,
}

pub fn now() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_secs() as i64)
}

/// Paths are stored with forward slashes so folder prefixes work alike everywhere.
fn key(p: &Path) -> String {
    let s = p.to_string_lossy();
    if cfg!(windows) {
        s.trim_start_matches(r"\\?\").replace('\\', "/")
    } else {
        s.into_owned()
    }
}

fn like(s: &str) -> String {
    s.replace('\\', "\\\\").replace('%', "\\%").replace('_', "\\_")
}

const COLUMNS: &str = "p.id, p.path, p.name, p.size, p.width, p.height, p.format, p.make, p.camera, p.lens, p.iso, \
                       p.aperture, p.shutter, p.focal, p.taken, p.lat, p.lon, p.rating, p.flag, p.label, p.settings, \
                       p.copy_of, p.title";

fn photo(r: &rusqlite::Row) -> rusqlite::Result<Photo> {
    Ok(Photo {
        id: r.get(0)?,
        path: r.get::<_, String>(1)?.into(),
        name: r.get(2)?,
        size: r.get(3)?,
        width: r.get(4)?,
        height: r.get(5)?,
        format: r.get(6)?,
        info: PhotoInfo {
            make: r.get(7)?,
            model: r.get(8)?,
            lens: r.get(9)?,
            iso: r.get(10)?,
            aperture: r.get(11)?,
            shutter: r.get(12)?,
            focal: r.get(13)?,
            taken: r.get(14)?,
            gps: r.get::<_, Option<f64>>(15)?.zip(r.get(16)?),
        },
        rating: r.get(17)?,
        flag: r.get(18)?,
        label: r.get(19)?,
        settings: r.get(20)?,
        copy_of: r.get(21)?,
        title: r.get(22)?,
    })
}

/// Everything read from a file before it enters the catalog; made off the UI thread.
#[derive(Debug, Clone)]
pub struct Scanned {
    pub path: PathBuf,
    pub size: i64,
    pub hash: String,
    pub width: i64,
    pub height: i64,
    pub info: PhotoInfo,
    pub side: xmp::Sidecar,
}

pub fn supported(path: &Path) -> bool {
    yarumi_develop::is_raw(path) || yarumi_formats::format_for(path).is_some_and(|f| f.read)
}

/// Hash the file and read its facts.
pub fn scan(path: &Path) -> Result<Scanned> {
    let path = std::path::absolute(path)?;
    let mut h = blake3::Hasher::new();
    h.update_reader(std::fs::File::open(&path)?)?;
    let size = std::fs::metadata(&path)?.len() as i64;
    let info = yarumi_develop::photo::read_info(&path).unwrap_or_default();
    let (width, height) = yarumi_formats::dimensions(&path).unwrap_or((0, 0));
    let side = xmp::sidecar_path(&path).and_then(|p| xmp::read(&p)).unwrap_or_default();
    Ok(Scanned {
        size,
        hash: h.finalize().to_hex().to_string(),
        width: width.into(),
        height: height.into(),
        info,
        side,
        path,
    })
}

/// Pictures in a folder, sorted; hidden files and unknown types are skipped.
pub fn find_photos(dir: &Path, recursive: bool) -> Vec<PathBuf> {
    let mut out = Vec::new();
    let mut todo = vec![dir.to_path_buf()];
    while let Some(d) = todo.pop() {
        for e in std::fs::read_dir(&d).into_iter().flatten().flatten() {
            let hidden = e.file_name().to_string_lossy().starts_with('.');
            // Links are not followed, so loops cannot occur.
            match e.file_type() {
                Ok(t) if t.is_dir() && recursive && !hidden => todo.push(e.path()),
                Ok(t) if t.is_file() && !hidden && supported(&e.path()) => out.push(e.path()),
                _ => {}
            }
        }
    }
    out.sort();
    out
}

impl Library {
    pub fn open(path: &Path) -> Result<Self> {
        if let Some(d) = path.parent() {
            std::fs::create_dir_all(d)?;
        }
        Self::setup(Connection::open(path)?)
    }
    pub fn in_memory() -> Result<Self> {
        Self::setup(Connection::open_in_memory()?)
    }
    fn setup(db: Connection) -> Result<Self> {
        db.busy_timeout(std::time::Duration::from_secs(5))?;
        db.pragma_update(None, "journal_mode", "WAL")?;
        db.pragma_update(None, "foreign_keys", true)?;
        let v: i32 = db.query_row("PRAGMA user_version", [], |r| r.get(0))?;
        if v > VERSION {
            return Err(LibraryError::Newer);
        }
        db.execute_batch(&format!(
            "BEGIN;
             CREATE TABLE IF NOT EXISTS photos (
               id INTEGER PRIMARY KEY, path TEXT NOT NULL, name TEXT NOT NULL, folder TEXT NOT NULL,
               size INTEGER NOT NULL, hash TEXT NOT NULL, width INTEGER NOT NULL, height INTEGER NOT NULL,
               format TEXT NOT NULL, make TEXT, camera TEXT, lens TEXT, iso INTEGER, aperture REAL, shutter REAL,
               focal REAL, taken TEXT, lat REAL, lon REAL, rating INTEGER NOT NULL DEFAULT 0,
               flag INTEGER NOT NULL DEFAULT 0, label INTEGER NOT NULL DEFAULT 0, title TEXT NOT NULL DEFAULT '',
               settings TEXT, edited INTEGER, imported INTEGER NOT NULL, batch INTEGER NOT NULL,
               copy_of INTEGER REFERENCES photos(id) ON DELETE CASCADE, look INTEGER);
             CREATE UNIQUE INDEX IF NOT EXISTS photos_path ON photos(path) WHERE copy_of IS NULL;
             CREATE INDEX IF NOT EXISTS photos_folder ON photos(folder);
             CREATE INDEX IF NOT EXISTS photos_hash ON photos(hash);
             CREATE INDEX IF NOT EXISTS photos_taken ON photos(taken);
             CREATE TABLE IF NOT EXISTS keywords (
               photo INTEGER NOT NULL REFERENCES photos(id) ON DELETE CASCADE, word TEXT NOT NULL COLLATE NOCASE,
               PRIMARY KEY (photo, word)) WITHOUT ROWID;
             CREATE INDEX IF NOT EXISTS keywords_word ON keywords(word);
             CREATE TABLE IF NOT EXISTS albums (
               id INTEGER PRIMARY KEY, name TEXT NOT NULL, parent INTEGER REFERENCES albums(id) ON DELETE CASCADE,
               smart TEXT);
             CREATE TABLE IF NOT EXISTS album_photos (
               album INTEGER NOT NULL REFERENCES albums(id) ON DELETE CASCADE,
               photo INTEGER NOT NULL REFERENCES photos(id) ON DELETE CASCADE, PRIMARY KEY (album, photo)) WITHOUT ROWID;
             CREATE TABLE IF NOT EXISTS imports (id INTEGER PRIMARY KEY, time INTEGER NOT NULL, source TEXT NOT NULL);
             CREATE TABLE IF NOT EXISTS thumbs (
               photo INTEGER PRIMARY KEY REFERENCES photos(id) ON DELETE CASCADE, stamp TEXT NOT NULL, data BLOB NOT NULL);
             PRAGMA user_version = {VERSION};
             COMMIT;"
        ))?;
        Ok(Self { db })
    }

    pub fn new_import(&self, source: &str) -> Result<i64> {
        self.db.execute(
            "INSERT INTO imports (time, source) VALUES (?1, ?2)",
            params![now(), source],
        )?;
        Ok(self.db.last_insert_rowid())
    }
    pub fn imports(&self) -> Result<Vec<(i64, i64, String, i64)>> {
        let mut q = self.db.prepare(
            "SELECT i.id, i.time, i.source, count(p.id) FROM imports i JOIN photos p ON p.batch = i.id GROUP BY i.id \
             ORDER BY i.id DESC LIMIT 20",
        )?;
        let v = q
            .query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)))?
            .collect::<rusqlite::Result<_>>()?;
        Ok(v)
    }
    /// Add many photos at once; returns the new ones.
    pub fn add_many(&self, list: &[Scanned], source: &str) -> Result<Vec<i64>> {
        // Dropping an unfinished transaction rolls it back.
        let t = self.db.unchecked_transaction()?;
        let batch = self.new_import(source)?;
        let mut ids = Vec::new();
        for s in list {
            ids.extend(self.add(s, batch)?);
        }
        t.commit()?;
        Ok(ids)
    }
    pub fn has_hash(&self, hash: &str) -> Result<bool> {
        Ok(self
            .db
            .query_row("SELECT EXISTS(SELECT 1 FROM photos WHERE hash = ?1)", [hash], |r| {
                r.get(0)
            })?)
    }

    /// Add a scanned file. `None` when that path is already known.
    pub fn add(&self, s: &Scanned, batch: i64) -> Result<Option<i64>> {
        let path = key(&s.path);
        let folder = path.rsplit_once('/').map_or("", |f| f.0).to_string();
        let name = s.path.file_name().unwrap_or_default().to_string_lossy();
        let format = if yarumi_develop::is_raw(&s.path) {
            "RAW".to_string()
        } else {
            yarumi_formats::format_for(&s.path)
                .map_or("Other", |f| f.name)
                .to_string()
        };
        let i = &s.info;
        let n = self.db.execute(
            "INSERT OR IGNORE INTO photos (path, name, folder, size, hash, width, height, format, make, camera, lens, \
             iso, aperture, shutter, focal, taken, lat, lon, rating, label, title, imported, batch) \
             VALUES (?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11,?12,?13,?14,?15,?16,?17,?18,?19,?20,?21,?22,?23)",
            params![
                path,
                name,
                folder,
                s.size,
                s.hash,
                s.width,
                s.height,
                format,
                i.make,
                i.model,
                i.lens,
                i.iso,
                i.aperture,
                i.shutter,
                i.focal,
                i.taken,
                i.gps.map(|g| g.0),
                i.gps.map(|g| g.1),
                s.side.rating,
                s.side.label,
                s.side.title,
                now(),
                batch
            ],
        )?;
        if n == 0 {
            return Ok(None);
        }
        let id = self.db.last_insert_rowid();
        self.add_keywords(&[id], &s.side.keywords)?;
        Ok(Some(id))
    }

    fn conditions(f: &Filter) -> (String, Vec<Value>) {
        let mut sql = String::from("1");
        let mut v: Vec<Value> = Vec::new();
        let mut and = |s: &str, args: Vec<Value>| {
            sql.push_str(" AND ");
            sql.push_str(s);
            v.extend(args);
        };
        for w in f.text.split_whitespace() {
            let w = format!("%{}%", like(w));
            and(
                "(p.name LIKE ? ESCAPE '\\' OR p.camera LIKE ? ESCAPE '\\' OR p.lens LIKE ? ESCAPE '\\' OR p.title \
                 LIKE ? ESCAPE '\\' OR EXISTS(SELECT 1 FROM keywords k WHERE k.photo = p.id AND k.word LIKE ? ESCAPE '\\'))",
                vec![
                    w.clone().into(),
                    w.clone().into(),
                    w.clone().into(),
                    w.clone().into(),
                    w.into(),
                ],
            );
        }
        if let Some(d) = &f.folder {
            and(
                "(p.folder = ? OR p.folder LIKE ? ESCAPE '\\')",
                vec![d.clone().into(), format!("{}/%", like(d)).into()],
            );
        }
        if let Some(a) = f.album {
            and(
                "p.id IN (SELECT photo FROM album_photos WHERE album = ?)",
                vec![a.into()],
            );
        }
        if f.min_rating > 0 {
            and("p.rating >= ?", vec![f.min_rating.into()]);
        }
        for (column, x) in [("flag", f.flag), ("label", f.label), ("batch", f.import)] {
            if let Some(x) = x {
                and(&format!("p.{column} = ?"), vec![x.into()]);
            }
        }
        for (column, x) in [("format", &f.format), ("camera", &f.camera), ("lens", &f.lens)] {
            if let Some(x) = x {
                and(&format!("p.{column} = ?"), vec![x.clone().into()]);
            }
        }
        if let Some(d) = &f.from {
            and("p.taken >= ?", vec![d.clone().into()]);
        }
        if let Some(d) = &f.to {
            and("p.taken <= ?", vec![format!("{d}~").into()]);
        }
        if let Some((a, b)) = f.iso {
            and("p.iso BETWEEN ? AND ?", vec![a.into(), b.into()]);
        }
        if let Some(e) = f.edited {
            and(
                if e {
                    "p.settings IS NOT NULL"
                } else {
                    "p.settings IS NULL"
                },
                vec![],
            );
        }
        if let Some(g) = f.gps {
            and(if g { "p.lat IS NOT NULL" } else { "p.lat IS NULL" }, vec![]);
        }
        if f.recent {
            and("p.edited IS NOT NULL", vec![]);
        }
        if f.duplicates {
            and(
                "p.copy_of IS NULL AND p.hash IN (SELECT hash FROM photos WHERE copy_of IS NULL GROUP BY hash HAVING count(*) > 1)",
                vec![],
            );
        }
        (sql, v)
    }

    /// Ids only, so even huge catalogs can be scrolled; rows are fetched as they come into view.
    pub fn ids(&self, f: &Filter) -> Result<Vec<i64>> {
        let (cond, v) = Self::conditions(f);
        let column = match f.sort {
            _ if f.recent => "p.edited",
            _ if f.duplicates => "p.hash",
            Sort::Taken => "coalesce(p.taken, '')",
            Sort::Name => "p.name COLLATE NOCASE",
            Sort::Imported => "p.imported",
            Sort::Rating => "p.rating",
            Sort::Edited => "coalesce(p.edited, 0)",
            Sort::Size => "p.size",
        };
        let dir = if f.ascending { "ASC" } else { "DESC" };
        let mut q = self.db.prepare(&format!(
            "SELECT p.id FROM photos p WHERE {cond} ORDER BY {column} {dir}, p.id {dir}"
        ))?;
        let ids = q
            .query_map(rusqlite::params_from_iter(v), |r| r.get(0))?
            .collect::<rusqlite::Result<_>>()?;
        Ok(ids)
    }
    pub fn count(&self, f: &Filter) -> Result<i64> {
        let (cond, v) = Self::conditions(f);
        Ok(self.db.query_row(
            &format!("SELECT count(*) FROM photos p WHERE {cond}"),
            rusqlite::params_from_iter(v),
            |r| r.get(0),
        )?)
    }
    pub fn get(&self, id: i64) -> Result<Option<Photo>> {
        let mut q = self
            .db
            .prepare_cached(&format!("SELECT {COLUMNS} FROM photos p WHERE p.id = ?1"))?;
        Ok(q.query_row([id], photo).optional()?)
    }
    pub fn by_path(&self, path: &Path) -> Result<Option<Photo>> {
        let mut q = self.db.prepare_cached(&format!(
            "SELECT {COLUMNS} FROM photos p WHERE p.path = ?1 AND p.copy_of IS NULL"
        ))?;
        Ok(q.query_row([key(path)], photo).optional()?)
    }

    fn each(&mut self, ids: &[i64], sql: &str, v: Value) -> Result<()> {
        let t = self.db.transaction()?;
        {
            let mut q = t.prepare(sql)?;
            for id in ids {
                q.execute(params![v, id])?;
            }
        }
        t.commit()?;
        Ok(())
    }
    pub fn set_rating(&mut self, ids: &[i64], v: i64) -> Result<()> {
        self.each(ids, "UPDATE photos SET rating = ?1 WHERE id = ?2", v.clamp(0, 5).into())
    }
    pub fn set_flag(&mut self, ids: &[i64], v: i64) -> Result<()> {
        self.each(ids, "UPDATE photos SET flag = ?1 WHERE id = ?2", v.clamp(-1, 1).into())
    }
    pub fn set_label(&mut self, ids: &[i64], v: i64) -> Result<()> {
        self.each(ids, "UPDATE photos SET label = ?1 WHERE id = ?2", v.clamp(0, 5).into())
    }
    pub fn set_title(&mut self, ids: &[i64], v: &str) -> Result<()> {
        self.each(ids, "UPDATE photos SET title = ?1 WHERE id = ?2", v.to_string().into())
    }
    /// Store develop settings; `None` returns the photo to its original look.
    pub fn set_settings(&mut self, ids: &[i64], json: Option<&str>) -> Result<()> {
        self.each(
            ids,
            "UPDATE photos SET settings = ?1 WHERE id = ?2",
            json.map_or(Value::Null, |j| j.to_string().into()),
        )?;
        self.each(ids, "UPDATE photos SET edited = ?1 WHERE id = ?2", now().into())
    }

    pub fn keywords(&self, id: i64) -> Result<Vec<String>> {
        let mut q = self
            .db
            .prepare_cached("SELECT word FROM keywords WHERE photo = ?1 ORDER BY word")?;
        let v = q.query_map([id], |r| r.get(0))?.collect::<rusqlite::Result<_>>()?;
        Ok(v)
    }
    pub fn add_keywords(&self, ids: &[i64], words: &[String]) -> Result<()> {
        let mut q = self
            .db
            .prepare_cached("INSERT OR IGNORE INTO keywords (photo, word) VALUES (?1, ?2)")?;
        for id in ids {
            for w in words.iter().map(|w| w.trim()).filter(|w| !w.is_empty()) {
                q.execute(params![id, w])?;
            }
        }
        Ok(())
    }
    pub fn set_keywords(&mut self, ids: &[i64], words: &[String]) -> Result<()> {
        for id in ids {
            self.db.execute("DELETE FROM keywords WHERE photo = ?1", [id])?;
        }
        self.add_keywords(ids, words)
    }

    pub fn albums(&self) -> Result<Vec<Album>> {
        let mut q = self.db.prepare(
            "SELECT a.id, a.name, a.parent, a.smart, (SELECT count(*) FROM album_photos x WHERE x.album = a.id) \
             FROM albums a ORDER BY a.name COLLATE NOCASE",
        )?;
        type Row = (i64, String, Option<i64>, Option<String>, i64);
        let rows: Vec<Row> = q
            .query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?)))?
            .collect::<rusqlite::Result<_>>()?;
        rows.into_iter()
            .map(|(id, name, parent, smart, count)| {
                let smart: Option<Filter> = smart.and_then(|s| serde_json::from_str(&s).ok());
                let count = match &smart {
                    Some(f) => self.count(f)?,
                    None => count,
                };
                Ok(Album {
                    id,
                    name,
                    parent,
                    smart,
                    count,
                })
            })
            .collect()
    }
    pub fn new_album(&self, name: &str, parent: Option<i64>, smart: Option<&Filter>) -> Result<i64> {
        let smart = smart.map(|f| serde_json::to_string(f).unwrap_or_default());
        self.db.execute(
            "INSERT INTO albums (name, parent, smart) VALUES (?1, ?2, ?3)",
            params![name, parent, smart],
        )?;
        Ok(self.db.last_insert_rowid())
    }
    pub fn rename_album(&self, id: i64, name: &str) -> Result<()> {
        self.db
            .execute("UPDATE albums SET name = ?1 WHERE id = ?2", params![name, id])?;
        Ok(())
    }
    /// Photos in it stay in the catalog.
    pub fn delete_album(&self, id: i64) -> Result<()> {
        self.db.execute("DELETE FROM albums WHERE id = ?1", [id])?;
        Ok(())
    }
    pub fn album_add(&mut self, album: i64, ids: &[i64]) -> Result<()> {
        self.each(
            ids,
            "INSERT OR IGNORE INTO album_photos (album, photo) VALUES (?1, ?2)",
            album.into(),
        )
    }
    pub fn album_remove(&mut self, album: i64, ids: &[i64]) -> Result<()> {
        self.each(
            ids,
            "DELETE FROM album_photos WHERE album = ?1 AND photo = ?2",
            album.into(),
        )
    }

    /// Folders holding photos, with their number.
    pub fn folders(&self) -> Result<Vec<(String, i64)>> {
        let mut q = self
            .db
            .prepare("SELECT folder, count(*) FROM photos GROUP BY folder ORDER BY folder")?;
        let v = q
            .query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?
            .collect::<rusqlite::Result<_>>()?;
        Ok(v)
    }
    /// Values in use, for filter lists.
    pub fn distinct(&self, column: &str) -> Result<Vec<String>> {
        if !["camera", "lens", "format"].contains(&column) {
            return Err(LibraryError::Invalid(format!("no list of {column}")));
        }
        let mut q = self.db.prepare(&format!(
            "SELECT DISTINCT {column} FROM photos WHERE {column} > '' ORDER BY 1"
        ))?;
        let v = q.query_map([], |r| r.get(0))?.collect::<rusqlite::Result<_>>()?;
        Ok(v)
    }

    /// A second set of settings for the same file.
    pub fn virtual_copy(&self, id: i64) -> Result<i64> {
        self.db.execute(
            "INSERT INTO photos (path, name, folder, size, hash, width, height, format, make, camera, lens, iso, \
             aperture, shutter, focal, taken, lat, lon, rating, flag, label, title, settings, edited, imported, batch, copy_of) \
             SELECT path, name, folder, size, hash, width, height, format, make, camera, lens, iso, aperture, shutter, \
             focal, taken, lat, lon, rating, flag, label, title, settings, edited, imported, batch, coalesce(copy_of, id) \
             FROM photos WHERE id = ?1",
            [id],
        )?;
        let new = self.db.last_insert_rowid();
        self.add_keywords(&[new], &self.keywords(id)?)?;
        Ok(new)
    }
    /// Forget photos. Files on disk are not touched.
    pub fn remove(&mut self, ids: &[i64]) -> Result<()> {
        let t = self.db.transaction()?;
        for id in ids {
            t.execute("DELETE FROM photos WHERE id = ?1", [id])?;
        }
        t.commit()?;
        Ok(())
    }
    /// Point one photo at a file's new place.
    pub fn relink(&self, id: i64, to: &Path) -> Result<()> {
        let old: String = self
            .db
            .query_row("SELECT path FROM photos WHERE id = ?1", [id], |r| r.get(0))?;
        self.move_path(&old, &key(&std::path::absolute(to)?))
    }
    fn move_path(&self, old: &str, new: &str) -> Result<()> {
        let (folder, name) = new.rsplit_once('/').unwrap_or(("", new));
        self.db.execute(
            "UPDATE photos SET path = ?1, folder = ?2, name = ?3 WHERE path = ?4",
            params![new, folder, name, old],
        )?;
        Ok(())
    }
    /// A folder was moved: fix every photo below it whose file exists at the new place. Returns how many.
    pub fn relink_folder(&self, old: &str, new: &Path) -> Result<usize> {
        let new = key(&std::path::absolute(new)?);
        let mut q = self
            .db
            .prepare("SELECT DISTINCT path FROM photos WHERE folder = ?1 OR folder LIKE ?2 ESCAPE '\\'")?;
        let paths: Vec<String> = q
            .query_map(params![old, format!("{}/%", like(old))], |r| r.get(0))?
            .collect::<rusqlite::Result<_>>()?;
        let mut n = 0;
        for p in paths {
            let to = format!("{new}{}", &p[old.len()..]);
            if Path::new(&to).is_file() {
                self.move_path(&p, &to)?;
                n += 1;
            }
        }
        Ok(n)
    }

    /// A cached JPEG preview, valid while `stamp` (settings and file size) is unchanged.
    pub fn thumb(&self, id: i64, stamp: &str) -> Result<Option<Vec<u8>>> {
        let mut q = self
            .db
            .prepare_cached("SELECT data FROM thumbs WHERE photo = ?1 AND stamp = ?2")?;
        Ok(q.query_row(params![id, stamp], |r| r.get(0)).optional()?)
    }
    /// `look` is a perceptual hash used to find near-duplicates.
    pub fn set_thumb(&self, id: i64, stamp: &str, data: &[u8], look: u64) -> Result<()> {
        self.db.execute(
            "INSERT OR REPLACE INTO thumbs (photo, stamp, data) VALUES (?1, ?2, ?3)",
            params![id, stamp, data],
        )?;
        self.db
            .execute("UPDATE photos SET look = ?1 WHERE id = ?2", params![look as i64, id])?;
        Ok(())
    }
    /// Photos that look like this one, by thumbnail; only those that already have one are compared.
    pub fn similar(&self, id: i64) -> Result<Vec<i64>> {
        let Some(own) = self
            .db
            .query_row("SELECT look FROM photos WHERE id = ?1", [id], |r| {
                r.get::<_, Option<i64>>(0)
            })
            .optional()?
            .flatten()
        else {
            return Ok(Vec::new());
        };
        let mut q = self.db.prepare("SELECT id, look FROM photos WHERE look IS NOT NULL")?;
        let mut v: Vec<(u32, i64)> = q
            .query_map([], |r| Ok((r.get::<_, i64>(0)?, r.get::<_, i64>(1)?)))?
            .filter_map(|r| r.ok())
            .map(|(i, l)| ((l ^ own).count_ones(), i))
            .filter(|(d, _)| *d <= 10)
            .collect();
        v.sort();
        Ok(v.into_iter().map(|(_, i)| i).collect())
    }
    /// Check the file, then write a copy next to it that can be restored by renaming.
    pub fn backup(&self, to: &Path) -> Result<()> {
        let ok: String = self.db.query_row("PRAGMA quick_check", [], |r| r.get(0))?;
        if ok != "ok" {
            return Err(LibraryError::Invalid(format!("the catalog is damaged: {ok}")));
        }
        let tmp = to.with_extension("tmp");
        let _ = std::fs::remove_file(&tmp);
        self.db.execute("VACUUM INTO ?1", [tmp.to_string_lossy()])?;
        std::fs::rename(&tmp, to)?;
        Ok(())
    }
}

/// Difference hash of a small picture: bit per horizontal brightness step on a 9 by 8 grid.
pub fn look(r: &yarumi_document::Raster) -> u64 {
    let s = yarumi_document::transform::resize(r, 9, 8);
    let l = |x: usize, y: usize| {
        yarumi_document::blend::lum([s.data[y * 9 + x][0], s.data[y * 9 + x][1], s.data[y * 9 + x][2]])
    };
    (0..64).fold(0, |h, i| h | ((l(i % 8 + 1, i / 8) > l(i % 8, i / 8)) as u64) << i)
}

#[cfg(test)]
mod tests;
