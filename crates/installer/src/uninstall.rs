//! yarumi-photo-uninstall, installed with Yarumi Photo (run from Settings → Apps on Windows). It removes the install
//! folder it belongs to, then the desktop integration (Start menu shortcut and Apps entry; Linux menu
//! entry, icon and ~/.local/bin link) if it points at that folder. Projects, photo library and settings are kept.
//!   yarumi-photo-uninstall [--silent]
//!
//! A running program cannot delete its own file on Windows, so there it copies itself to %TEMP% and
//! lets that copy (`--remove <dir>`) do the work once this one has exited.
#![cfg_attr(windows, windows_subsystem = "windows")]

use rfd::{MessageButtons, MessageDialog, MessageDialogResult, MessageLevel};
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::time::{Duration, Instant};
use yarumi_installer as inst;

fn tell(silent: bool, level: MessageLevel, text: &str) {
    if silent {
        eprintln!("yarumi-photo-uninstall: {text}");
    } else {
        MessageDialog::new()
            .set_title("Uninstall Yarumi Photo")
            .set_level(level)
            .set_description(text)
            .show();
    }
}

/// The second stage, run from %TEMP%: wait for the first to exit, then remove.
fn remove(dir: &Path, silent: bool) -> ExitCode {
    let deadline = Instant::now() + Duration::from_secs(20);
    let result = loop {
        match inst::remove(dir) {
            Ok(()) => break Ok(()),
            // Files stay locked for a moment after the first stage (or Yarumi Photo itself) exits.
            Err(_) if Instant::now() < deadline && dir.exists() => std::thread::sleep(Duration::from_millis(250)),
            Err(e) => break Err(e),
        }
    };
    match result {
        Ok(()) => {
            inst::shell::unregister(dir);
            tell(
                silent,
                MessageLevel::Info,
                "Yarumi Photo was removed. Your projects, photo library and settings were kept.",
            );
            ExitCode::SUCCESS
        }
        Err(e) => {
            tell(
                silent,
                MessageLevel::Error,
                &format!(
                    "Could not remove {}: {e}. Close Yarumi Photo and try again.",
                    dir.display()
                ),
            );
            ExitCode::FAILURE
        }
    }
}

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let silent = args.iter().any(|a| a == "--silent");
    if let Some(i) = args.iter().position(|a| a == "--remove") {
        return match args.get(i + 1) {
            Some(d) => remove(Path::new(d), silent),
            None => ExitCode::FAILURE,
        };
    }

    let Ok(exe) = std::env::current_exe() else {
        return ExitCode::FAILURE;
    };
    let Some(dir) = inst::package_root(&exe) else {
        return ExitCode::FAILURE;
    };
    if !dir.join(inst::MARKER).is_file() {
        tell(
            silent,
            MessageLevel::Error,
            &format!(
                "{} is not an installed Yarumi Photo folder; nothing was removed.",
                dir.display()
            ),
        );
        return ExitCode::FAILURE;
    }
    if !silent {
        let answer = MessageDialog::new()
            .set_title("Uninstall Yarumi Photo")
            .set_description(format!(
                "Remove Yarumi Photo from {}?\n\nYour projects, photo library and settings are kept.",
                dir.display()
            ))
            .set_buttons(MessageButtons::YesNo)
            .show();
        if answer != MessageDialogResult::Yes {
            return ExitCode::SUCCESS;
        }
    }
    if let Some(p) = inst::shell::running_from(&dir) {
        tell(
            silent,
            MessageLevel::Warning,
            &format!("{} is running. Close Yarumi Photo, then uninstall again.", p.display()),
        );
        return ExitCode::FAILURE;
    }
    if !cfg!(windows) {
        return remove(&dir, silent);
    }
    // shortcut: the %TEMP% copy (about 1 MB) is left behind; Windows' temp cleanup removes it.
    let copy: PathBuf = std::env::temp_dir().join(format!("yarumi-photo-uninstall-{}.exe", std::process::id()));
    let mut cmd = std::process::Command::new(&copy);
    cmd.arg("--remove").arg(&dir).current_dir(std::env::temp_dir());
    if silent {
        cmd.arg("--silent");
    }
    match std::fs::copy(&exe, &copy).and_then(|_| cmd.spawn()) {
        Ok(_) => ExitCode::SUCCESS,
        Err(e) => {
            tell(
                silent,
                MessageLevel::Error,
                &format!("Could not start the uninstaller: {e}"),
            );
            ExitCode::FAILURE
        }
    }
}
