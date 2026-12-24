//! Linux desktop integration for a per-user install, following the XDG specifications: a desktop entry
//! and icon under $XDG_DATA_HOME (~/.local/share) and a `yarumi-photo` link in ~/.local/bin.

use std::path::{Path, PathBuf};

/// What `integrate` adds, for the CLI installer's summary.
pub const DESCRIBE: &str = "an application menu entry, its icon and ~/.local/bin/yarumi-photo";

/// Key in the desktop entry naming the install it belongs to.
const OWNER_KEY: &str = "X-YarumiPhoto-Install=";

fn home() -> Option<PathBuf> {
    std::env::var_os("HOME").map(PathBuf::from)
}

fn data_home() -> Option<PathBuf> {
    std::env::var_os("XDG_DATA_HOME")
        .map(PathBuf::from)
        .filter(|p| p.is_absolute())
        .or_else(|| home().map(|h| h.join(".local/share")))
}

fn desktop_file() -> Option<PathBuf> {
    data_home().map(|d| d.join("applications").join(format!("{}.desktop", crate::APP_ID)))
}

fn icon_file() -> Option<PathBuf> {
    data_home().map(|d| d.join(format!("icons/hicolor/256x256/apps/{}.png", crate::APP_ID)))
}

fn bin_link() -> Option<PathBuf> {
    home().map(|h| h.join(".local/bin/yarumi-photo"))
}

/// A path quoted for a desktop entry's Exec key (Desktop Entry Specification, "The Exec key").
fn quote_exec(p: &Path) -> String {
    let mut s = String::from("\"");
    for c in p.to_string_lossy().chars() {
        if matches!(c, '"' | '`' | '$' | '\\') {
            s.push('\\');
        }
        s.push(c);
    }
    s.push('"');
    // Backslashes are also escapes in the string value itself, so they are doubled once more.
    s.replace('\\', "\\\\")
}

fn desktop_entry(dir: &Path) -> String {
    format!(
        "[Desktop Entry]\nType=Application\nName=Yarumi Photo\nGenericName=Photo Editor\n\
         Comment=Native photo editor and photo library\nExec={} %F\nIcon={}\nTerminal=false\n\
         Categories=Graphics;Photography;2DGraphics;RasterGraphics;\nKeywords=photo;image;editor;raw;develop;library;\n\
         StartupWMClass=yarumi-photo\n{OWNER_KEY}{}\n",
        quote_exec(&dir.join(crate::APP_EXE)),
        crate::APP_ID,
        dir.display()
    )
}

/// Menu entry, icon and ~/.local/bin/yarumi-photo for the install in `dir`. An existing ~/.local/bin/yarumi-photo
/// that is not a link into a Yarumi Photo install is left alone.
pub fn integrate(dir: &Path, _size_kib: u64) -> Result<(), String> {
    let (desktop, icon, link) = match (desktop_file(), icon_file(), bin_link()) {
        (Some(d), Some(i), Some(l)) => (d, i, l),
        _ => return Err("HOME is not set".into()),
    };
    let write = |path: &Path, f: &dyn Fn(&Path) -> std::io::Result<()>| -> Result<(), String> {
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent).map_err(|e| format!("{}: {e}", parent.display()))?;
        }
        f(path).map_err(|e| format!("{}: {e}", path.display()))
    };
    write(&desktop, &|p| std::fs::write(p, desktop_entry(dir)))?;
    let packaged_icon = dir.join(format!("share/icons/hicolor/256x256/apps/{}.png", crate::APP_ID));
    if packaged_icon.is_file() {
        write(&icon, &|p| std::fs::copy(&packaged_icon, p).map(|_| ()))?;
    }
    let ours = |l: &Path| std::fs::read_link(l).is_ok_and(|t| t.ends_with(crate::APP_EXE));
    if std::fs::symlink_metadata(&link).is_err() || ours(&link) {
        let _ = std::fs::remove_file(&link);
        write(&link, &|p| std::os::unix::fs::symlink(dir.join(crate::APP_EXE), p))?;
    }
    Ok(())
}

/// The install the menu entry belongs to, if there is one.
pub fn registered_dir() -> Option<PathBuf> {
    let text = std::fs::read_to_string(desktop_file()?).ok()?;
    text.lines().find_map(|l| l.strip_prefix(OWNER_KEY)).map(PathBuf::from)
}

/// Whether the menu entry belongs to the install in `dir`.
pub fn registered(dir: &Path) -> bool {
    registered_dir().as_deref() == Some(dir)
}

/// Removes the menu entry, icon and link, but only when they belong to the install in `dir`.
pub fn unregister(dir: &Path) {
    if registered(dir) {
        for p in [desktop_file(), icon_file()].into_iter().flatten() {
            let _ = std::fs::remove_file(p);
        }
    }
    if let Some(link) = bin_link()
        && std::fs::read_link(&link).is_ok_and(|t| t.starts_with(dir))
    {
        let _ = std::fs::remove_file(link);
    }
}

/// The program file of a process (other than this one) that runs from inside `dir`.
pub fn running_from(dir: &Path) -> Option<PathBuf> {
    let me = std::process::id().to_string();
    std::fs::read_dir("/proc").ok()?.flatten().find_map(|e| {
        let name = e.file_name();
        let name = name.to_str()?;
        if !name.bytes().all(|b| b.is_ascii_digit()) || name == me {
            return None;
        }
        // Processes of other users cannot be read; they cannot run from a per-user install anyway.
        let exe = std::fs::read_link(e.path().join("exe")).ok()?;
        exe.starts_with(dir).then_some(exe)
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn exec_paths_are_quoted_for_desktop_entries() {
        assert_eq!(quote_exec(Path::new("/home/a b/x")), "\"/home/a b/x\"");
        // A literal $ becomes \$ in Exec, written as \\$ in the file.
        assert_eq!(quote_exec(Path::new("/h/$x\"y")), "\"/h/\\\\$x\\\\\"y\"");
        let e = desktop_entry(Path::new("/home/u/.local/opt/yarumi-photo"));
        assert!(
            e.contains("Exec=\"/home/u/.local/opt/yarumi-photo/bin/yarumi-photo\" %F"),
            "{e}"
        );
        assert!(
            e.contains("X-YarumiPhoto-Install=/home/u/.local/opt/yarumi-photo"),
            "{e}"
        );
    }
}
