//! Per-user install of Yarumi Photo: put the package into a folder (unpacked from the setup program, or copied
//! from the portable folder the CLI installer sits in), register it with the desktop (Windows: Start menu
//! shortcut and Settings → Apps entry; Linux: desktop entry, icon and ~/.local/bin/yarumi-photo) and take it
//! away again. Nothing here needs administrator rights, and projects, photo library and settings are never touched.

use std::cell::Cell;
use std::io::{self, Read};
use std::path::{Path, PathBuf};

/// Desktop integration with the same functions on every system: `integrate`, `unregister`,
/// `running_from` (and `describe`, saying what `integrate` adds).
#[cfg(windows)]
pub mod shell;
#[cfg(target_os = "linux")]
#[path = "xdg.rs"]
pub mod shell;
#[cfg(not(any(windows, target_os = "linux")))]
pub mod shell {
    use std::path::{Path, PathBuf};
    pub const DESCRIBE: &str = "nothing (no desktop integration on this system)";
    pub fn integrate(_: &Path, _: u64) -> Result<(), String> {
        Ok(())
    }
    pub fn unregister(_: &Path) {}
    pub fn registered(_: &Path) -> bool {
        false
    }
    pub fn running_from(_: &Path) -> Option<PathBuf> {
        None
    }
}

/// Written into every install; only folders that have it (or are empty) are ever replaced or removed.
pub const MARKER: &str = "yarumi-photo-install.txt";
#[cfg(windows)]
pub const APP_EXE: &str = "yarumi-photo.exe";
#[cfg(not(windows))]
pub const APP_EXE: &str = "bin/yarumi-photo";
#[cfg(windows)]
pub const UNINSTALL_EXE: &str = "yarumi-photo-uninstall.exe";
#[cfg(not(windows))]
pub const UNINSTALL_EXE: &str = "bin/yarumi-photo-uninstall";
pub const VERSION: &str = env!("CARGO_PKG_VERSION");
/// Reverse-DNS id used for the Linux desktop entry, icon, AppStream and Flatpak.
pub const APP_ID: &str = "io.github.Yarumi_Creation.YarumiPhoto";

/// Where a per-user install goes: %LOCALAPPDATA%\Programs\Yarumi Photo on Windows, ~/.local/opt/yarumi-photo elsewhere.
pub fn default_dir() -> PathBuf {
    if cfg!(windows) {
        std::env::var_os("LOCALAPPDATA")
            .map(PathBuf::from)
            .unwrap_or_else(std::env::temp_dir)
            .join("Programs")
            .join("Yarumi Photo")
    } else {
        std::env::var_os("HOME")
            .map(PathBuf::from)
            .unwrap_or_else(std::env::temp_dir)
            .join(".local/opt/yarumi-photo")
    }
}

/// The root of the Yarumi Photo folder a program of the package runs from (the folder holding APP_EXE).
pub fn package_root(exe: &Path) -> Option<PathBuf> {
    exe.ancestors()
        .skip(1)
        .find(|d| d.join(APP_EXE).is_file())
        .map(Path::to_path_buf)
}

fn refuse(msg: String) -> io::Error {
    io::Error::other(msg)
}

/// A folder Yarumi Photo may install into: missing, empty, or an earlier Yarumi Photo install. Never unknown data.
pub fn check_target(dir: &Path) -> io::Result<()> {
    if !dir.is_absolute() {
        return Err(refuse(format!("{} is not a full path", dir.display())));
    }
    if !dir.exists() {
        return Ok(());
    }
    if !dir.is_dir() {
        return Err(refuse(format!("{} is a file", dir.display())));
    }
    if dir.join(MARKER).is_file() || std::fs::read_dir(dir)?.next().is_none() {
        return Ok(());
    }
    Err(refuse(format!(
        "{} already holds other files and is not a Yarumi Photo install; choose another folder",
        dir.display()
    )))
}

/// Counts how much of the compressed payload has been read, for the progress bar.
struct Counting<'a> {
    data: &'a [u8],
    pos: &'a Cell<usize>,
}

impl Read for Counting<'_> {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        let n = (&self.data[self.pos.get()..]).read(buf)?;
        self.pos.set(self.pos.get() + n);
        Ok(n)
    }
}

/// Unpacks `payload` (a .tar.gz of the Yarumi Photo folder) into `dir`, replacing an earlier install there.
/// `progress` gets 0..=1. Returns the installed size in KiB.
pub fn install(payload: &[u8], dir: &Path, mut progress: impl FnMut(f32)) -> io::Result<u64> {
    if payload.is_empty() {
        return Err(refuse(
            "this setup was built without Yarumi Photo inside it (no YARUMI_SETUP_PAYLOAD)".into(),
        ));
    }
    prepare(dir, "yarumi-photo-setup")?;
    let pos = Cell::new(0);
    let reader = Counting {
        data: payload,
        pos: &pos,
    };
    let mut archive = tar::Archive::new(flate2::read::GzDecoder::new(reader));
    let mut files = 0;
    for entry in archive.entries()? {
        // unpack_in refuses paths that would leave `dir` (absolute or with ..).
        if entry?.unpack_in(dir)? {
            files += 1;
        }
        progress(pos.get() as f32 / payload.len() as f32);
    }
    let _ = files;
    finish(dir, progress)
}

/// Copies the portable Yarumi Photo folder `src` into `dir`, replacing an earlier install there.
/// `progress` gets 0..=1. Returns the installed size in KiB.
pub fn install_from(src: &Path, dir: &Path, mut progress: impl FnMut(f32)) -> io::Result<u64> {
    if !src.join(APP_EXE).is_file() {
        return Err(refuse(format!("{} has no {APP_EXE}", src.display())));
    }
    let (s, d) = (std::fs::canonicalize(src)?, dir.to_path_buf());
    if std::fs::canonicalize(&d).is_ok_and(|d| d == s || d.starts_with(&s) || s.starts_with(&d)) {
        return Err(refuse(format!("{} is the folder being installed", dir.display())));
    }
    check_target(dir)?;
    if let Some(p) = in_use(dir) {
        return Err(refuse(format!("{} is in use; close Yarumi Photo first", p.display())));
    }
    // Copied beside the target and swapped in at the end: a failed update leaves the earlier install working.
    let files = list(&s);
    let new = beside(dir, "new");
    let copied = prepare(&new, "yarumi-photo-install").and_then(|()| {
        for (i, rel) in files.iter().enumerate() {
            let (from, to) = (s.join(rel), new.join(rel));
            if let Some(parent) = to.parent() {
                std::fs::create_dir_all(parent)?;
            }
            copy_entry(&from, &to)?;
            progress((i + 1) as f32 / files.len().max(1) as f32);
        }
        swap(&new, dir)
    });
    if let Err(e) = copied {
        let _ = std::fs::remove_dir_all(&new);
        return Err(e);
    }
    finish(dir, progress)
}

/// Puts the folder `new` in place of `dir`, or leaves `dir` as it was.
fn swap(new: &Path, dir: &Path) -> io::Result<()> {
    let old = beside(dir, "removing");
    let had = dir.exists();
    if had {
        rename(dir, &old)?;
    }
    if let Err(e) = rename(new, dir) {
        if had {
            rename(&old, dir)?;
        }
        return Err(e);
    }
    let _ = std::fs::remove_dir_all(&old);
    Ok(())
}

/// Virus scanners hold freshly written files for a moment, and Windows then refuses to rename their folder.
fn rename(from: &Path, to: &Path) -> io::Result<()> {
    for _ in 0..20 {
        if std::fs::rename(from, to).is_ok() {
            return Ok(());
        }
        std::thread::sleep(std::time::Duration::from_millis(250));
    }
    std::fs::rename(from, to)
}

/// A hidden sibling of `dir` for work in progress.
fn beside(dir: &Path, what: &str) -> PathBuf {
    let name = dir
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default();
    dir.with_file_name(format!(".{name}-{what}-{}", std::process::id()))
}

/// Relative paths of the files (and links) under `root`, without an install marker.
fn list(root: &Path) -> Vec<PathBuf> {
    fn walk(root: &Path, p: &Path, out: &mut Vec<PathBuf>) {
        for e in std::fs::read_dir(p).into_iter().flatten().flatten() {
            let path = e.path();
            match e.file_type() {
                Ok(t) if t.is_dir() => walk(root, &path, out),
                Ok(_) => out.extend(path.strip_prefix(root).ok().map(Path::to_path_buf)),
                Err(_) => {}
            }
        }
    }
    let mut out = Vec::new();
    walk(root, root, &mut out);
    out.retain(|p| p != Path::new(MARKER));
    out
}

#[cfg(unix)]
fn copy_entry(from: &Path, to: &Path) -> io::Result<()> {
    // Library symlinks (libfoo.so.1 -> libfoo.so.1.2) stay links.
    if std::fs::symlink_metadata(from)?.file_type().is_symlink() {
        return std::os::unix::fs::symlink(std::fs::read_link(from)?, to);
    }
    std::fs::copy(from, to).map(|_| ())
}

#[cfg(not(unix))]
fn copy_entry(from: &Path, to: &Path) -> io::Result<()> {
    std::fs::copy(from, to).map(|_| ())
}

/// Checks the target, clears an earlier install and writes the marker (first, so a failed or
/// interrupted install can be retried or removed).
fn prepare(dir: &Path, by: &str) -> io::Result<()> {
    check_target(dir)?;
    if dir.exists() {
        discard(dir).map_err(|e| {
            refuse(format!(
                "could not replace the earlier install in {} ({e}); close Yarumi Photo and try again",
                dir.display()
            ))
        })?;
    }
    std::fs::create_dir_all(dir)?;
    std::fs::write(dir.join(MARKER), format!("Yarumi Photo {VERSION} installed by {by}\n"))
}

fn finish(dir: &Path, mut progress: impl FnMut(f32)) -> io::Result<u64> {
    if !dir.join(APP_EXE).is_file() {
        return Err(refuse(format!("the package has no {APP_EXE}")));
    }
    progress(1.0);
    Ok(size_kib(dir))
}

fn size_kib(dir: &Path) -> u64 {
    fn walk(p: &Path) -> u64 {
        std::fs::read_dir(p)
            .into_iter()
            .flatten()
            .flatten()
            .map(|e| match e.file_type() {
                Ok(t) if t.is_dir() => walk(&e.path()),
                _ => e.metadata().map_or(0, |m| m.len()),
            })
            .sum()
    }
    walk(dir) / 1024
}

/// Removes an install folder, only if it carries the marker.
pub fn remove(dir: &Path) -> io::Result<()> {
    if !dir.join(MARKER).is_file() {
        return Err(refuse(format!(
            "{} is not a Yarumi Photo install (no {MARKER}); nothing removed",
            dir.display()
        )));
    }
    discard(dir)
}

/// A program running from `dir` (Yarumi Photo itself). Windows still lets its folder be renamed, and Linux
/// would delete it from under the running program, so this is checked before anything is deleted.
/// Processes are asked, not files: opening files to test them makes virus scanners lock them in turn.
fn in_use(dir: &Path) -> Option<PathBuf> {
    shell::running_from(dir)
}

/// Deletes a folder, but only when nothing in it is in use, so an install is never left half removed.
/// The folder is renamed aside first, so a failure part-way leaves a clearly named leftover, not a
/// broken install.
fn discard(dir: &Path) -> io::Result<()> {
    if let Some(p) = in_use(dir) {
        return Err(refuse(format!("{} is in use; close Yarumi Photo first", p.display())));
    }
    let trash = beside(dir, "removing");
    std::fs::rename(dir, &trash)?;
    std::fs::remove_dir_all(&trash)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn package(files: &[(&str, &[u8])]) -> Vec<u8> {
        let gz = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::fast());
        let mut b = tar::Builder::new(gz);
        for (name, data) in files {
            let mut h = tar::Header::new_gnu();
            h.set_size(data.len() as u64);
            h.set_mode(0o644);
            h.set_cksum();
            b.append_data(&mut h, name, *data).unwrap();
        }
        b.into_inner().unwrap().finish().unwrap()
    }

    #[test]
    fn installs_reinstalls_and_removes_only_its_own_folders() {
        let root = std::env::temp_dir().join(format!("yarumi-photo-installer-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let dir = root.join("Yarumi Photo");
        let pkg = package(&[(APP_EXE, b"exe"), ("licenses/a.txt", b"lic")]);

        let mut seen = Vec::new();
        install(&pkg, &dir, |p| seen.push(p)).unwrap();
        assert_eq!(std::fs::read(dir.join("licenses/a.txt")).unwrap(), b"lic");
        assert!(dir.join(MARKER).is_file());
        assert_eq!(seen.last(), Some(&1.0));
        assert!(seen.windows(2).all(|w| w[0] <= w[1]));

        // A reinstall replaces the earlier one, stale files included.
        std::fs::write(dir.join("stale.dll"), b"old").unwrap();
        install(&pkg, &dir, |_| {}).unwrap();
        assert!(!dir.join("stale.dll").exists());

        // Folders with other data are never replaced or removed.
        let other = root.join("Documents");
        std::fs::create_dir_all(&other).unwrap();
        std::fs::write(other.join("thesis.docx"), b"keep").unwrap();
        assert!(install(&pkg, &other, |_| {}).is_err());
        assert!(remove(&other).is_err());
        assert_eq!(std::fs::read(other.join("thesis.docx")).unwrap(), b"keep");

        // A package without the app is refused; so is an empty (payload-less) setup.
        assert!(install(&package(&[("readme.txt", b"x")]), &root.join("x"), |_| {}).is_err());
        assert!(install(&[], &root.join("y"), |_| {}).is_err());
        assert!(install(&pkg, Path::new("relative"), |_| {}).is_err());

        let portable = root.join("portable");
        std::fs::create_dir_all(portable.join("licenses")).unwrap();
        std::fs::create_dir_all(portable.join(APP_EXE).parent().unwrap()).unwrap();
        std::fs::write(portable.join(APP_EXE), b"exe2").unwrap();
        std::fs::write(portable.join("licenses/b.txt"), b"lic2").unwrap();

        // While a program runs from the install (here a copy of ping or sh standing in for Yarumi Photo)
        // nothing is deleted and the install stays whole.
        #[cfg(any(windows, target_os = "linux"))]
        {
            let exe = dir.join(APP_EXE);
            let (stand_in, args) = if cfg!(windows) {
                (r"C:\Windows\System32\PING.EXE", &["-n", "30", "127.0.0.1"][..])
            } else {
                // `; :` keeps sh itself running instead of exec-ing sleep.
                ("/bin/sh", &["-c", "sleep 30; :"][..])
            };
            std::fs::copy(stand_in, &exe).unwrap();
            let mut running = std::process::Command::new(&exe)
                .args(args)
                .stdout(std::process::Stdio::null())
                .spawn()
                .unwrap();
            std::thread::sleep(std::time::Duration::from_millis(300));
            assert!(remove(&dir).is_err());
            assert!(install(&pkg, &dir, |_| {}).is_err());
            assert!(install_from(&portable, &dir, |_| {}).is_err());
            assert!(dir.join(MARKER).is_file() && dir.join("licenses/a.txt").is_file());
            running.kill().unwrap();
            running.wait().unwrap();
        }

        // The CLI installer's path: copy a portable folder, refusing to copy it onto itself.
        assert_eq!(
            package_root(&portable.join(APP_EXE)).as_deref(),
            Some(portable.as_path())
        );
        install_from(&portable, &dir, |_| {}).unwrap();
        assert_eq!(std::fs::read(dir.join(APP_EXE)).unwrap(), b"exe2");
        assert!(dir.join("licenses/b.txt").is_file() && !dir.join("licenses/a.txt").exists());
        assert!(install_from(&portable, &portable, |_| {}).is_err());
        // A swap that cannot finish puts the earlier install back.
        assert!(swap(&root.join("missing"), &dir).is_err());
        assert_eq!(std::fs::read(dir.join(APP_EXE)).unwrap(), b"exe2");
        assert!(install_from(&root.join("Documents"), &root.join("z"), |_| {}).is_err());
        std::fs::remove_dir_all(&portable).unwrap();

        remove(&dir).unwrap();
        assert!(!dir.exists());
        assert_eq!(
            std::fs::read_dir(&root).unwrap().count(),
            2,
            "only Documents and x remain"
        );
        let _ = std::fs::remove_dir_all(&root);
    }
}
