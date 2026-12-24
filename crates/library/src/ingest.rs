//! Copying photographs from cards and folders, and file names made from templates.

use crate::{LibraryError, Scanned};
use std::io::Write;
use std::path::{Path, PathBuf};
use yarumi_formats::exif_info::PhotoInfo;

/// Fill in `{name} {date} {time} {year} {month} {day} {camera} {lens} {iso} {rating} {counter} {counter:4}`.
/// Values cannot introduce folders; only slashes written in the template do.
pub fn template(t: &str, path: &Path, info: &PhotoInfo, rating: i64, counter: usize) -> Result<String, String> {
    let taken: Vec<&str> = info
        .taken
        .as_deref()
        .unwrap_or("")
        .split([':', ' ', '-', 'T'])
        .collect();
    let part = |i: usize, alt: &str| {
        taken
            .get(i)
            .filter(|v| !v.is_empty())
            .map_or(alt.to_string(), |v| v.to_string())
    };
    let clean = |s: &str| -> String {
        s.trim()
            .chars()
            .map(|c| {
                if c.is_control() || "/\\:*?\"<>|".contains(c) {
                    '-'
                } else {
                    c
                }
            })
            .collect()
    };
    let mut out = String::new();
    let mut rest = t;
    while let Some(i) = rest.find('{') {
        out.push_str(&rest[..i]);
        let end = rest[i..].find('}').ok_or("A { has no matching }")? + i;
        let word = &rest[i + 1..end];
        let (word, arg) = word.split_once(':').unwrap_or((word, ""));
        let v = match word {
            "name" => clean(&path.file_stem().unwrap_or_default().to_string_lossy()),
            "year" => part(0, "undated"),
            "month" => part(1, "00"),
            "day" => part(2, "00"),
            "date" => format!("{}-{}-{}", part(0, "undated"), part(1, "00"), part(2, "00")),
            "time" => format!("{}{}{}", part(3, "00"), part(4, "00"), part(5, "00")),
            "camera" => clean(info.model.as_deref().unwrap_or("unknown camera")),
            "lens" => clean(info.lens.as_deref().unwrap_or("unknown lens")),
            "iso" => info.iso.map_or("0".into(), |v| v.to_string()),
            "rating" => rating.to_string(),
            "counter" => format!("{counter:0w$}", w = arg.parse::<usize>().unwrap_or(3).min(12)),
            w => return Err(format!("Unknown placeholder {{{w}}}")),
        };
        out.push_str(&clean(&v));
        rest = &rest[end + 1..];
    }
    out.push_str(rest);
    if out.split(['/', '\\']).any(|p| p.trim() == "..") {
        return Err("The name template must not leave its folder".into());
    }
    let parts: Vec<&str> = out
        .split(['/', '\\'])
        .map(|p| p.trim().trim_end_matches('.'))
        .filter(|p| !p.is_empty())
        .collect();
    if parts.is_empty() || parts.iter().any(|p| p.contains(':')) {
        return Err("The name template does not give a usable file name".into());
    }
    Ok(parts.join("/"))
}

/// First free name: `a.jpg`, `a-2.jpg`, …
pub fn free_name(p: PathBuf) -> PathBuf {
    if !p.exists() {
        return p;
    }
    let stem = p.file_stem().unwrap_or_default().to_string_lossy().into_owned();
    let ext = p
        .extension()
        .map(|e| format!(".{}", e.to_string_lossy()))
        .unwrap_or_default();
    (2..)
        .map(|i| p.with_file_name(format!("{stem}-{i}{ext}")))
        .find(|p| !p.exists())
        .unwrap_or(p)
}

#[derive(Debug, Clone)]
pub struct Options {
    pub to: PathBuf,
    /// Template below `to`, without extension.
    pub names: String,
    pub backup: Option<PathBuf>,
    /// Delete each source after its copy has been verified.
    pub remove_source: bool,
}

/// Copy, then read the copy back and compare its hash. Nothing is ever overwritten.
fn copy_checked(from: &Path, to: &Path, hash: &str) -> Result<PathBuf, LibraryError> {
    let dir = to
        .parent()
        .ok_or_else(|| LibraryError::Invalid("no target folder".into()))?;
    std::fs::create_dir_all(dir)?;
    let mut t = tempfile::NamedTempFile::new_in(dir)?;
    std::io::copy(&mut std::fs::File::open(from)?, &mut t)?;
    t.flush()?;
    t.as_file().sync_all()?;
    let mut h = blake3::Hasher::new();
    h.update_reader(std::fs::File::open(t.path())?)?;
    if h.finalize().to_hex().as_str() != hash {
        return Err(LibraryError::Invalid(format!(
            "{} did not copy correctly",
            from.display()
        )));
    }
    let mut target = free_name(to.to_path_buf());
    loop {
        match t.persist_noclobber(&target) {
            Ok(_) => return Ok(target),
            Err(e) if e.error.kind() == std::io::ErrorKind::AlreadyExists => {
                t = e.file;
                target = free_name(to.to_path_buf());
            }
            Err(e) => return Err(e.error.into()),
        }
    }
}

/// Bring one scanned photo (and its sidecar) to its place. The result describes the copy.
pub fn ingest(s: &Scanned, o: &Options, counter: usize) -> Result<Scanned, LibraryError> {
    let name = template(&o.names, &s.path, &s.info, s.side.rating, counter).map_err(LibraryError::Invalid)?;
    let ext = s
        .path
        .extension()
        .map(|e| e.to_string_lossy().into_owned())
        .unwrap_or_default();
    let file = format!("{name}.{ext}");
    let to = copy_checked(&s.path, &o.to.join(&file), &s.hash)?;
    if let Some(b) = &o.backup {
        copy_checked(&s.path, &b.join(&file), &s.hash)?;
    }
    if let Some(x) = crate::xmp::sidecar_path(&s.path) {
        let target = to.with_extension("xmp");
        if !target.exists() {
            std::fs::copy(&x, target)?;
        }
    }
    if o.remove_source {
        std::fs::remove_file(&s.path)?;
    }
    Ok(Scanned { path: to, ..s.clone() })
}
