//! yarumi-photo-setup.exe: installs the Yarumi Photo package embedded at build time for the current user.
//!   yarumi-photo-setup                      window: pick a folder, install, open Yarumi Photo
//!   yarumi-photo-setup --silent [--dir D]   no window; exit code 0 on success
//!   --no-shell-integration            skip the Start menu shortcut and the Settings → Apps entry
#![cfg_attr(windows, windows_subsystem = "windows")]

use std::path::{Path, PathBuf};
use std::process::ExitCode;
use yarumi_installer as inst;

static PAYLOAD: &[u8] = include_bytes!(env!("YARUMI_PAYLOAD"));

slint::slint! {
    #[edition = "1.19"]
    import { Button, LineEdit, Palette } from "std-widgets.slint";
    export component SetupWindow inherits Window {
        title: "Yarumi Photo Setup";
        icon: @image-url("../../assets/icons/yarumi-photo.png");
        width: 520px;
        height: 250px;
        background: #000;
        in property <string> version;
        in-out property <string> dir;
        in property <float> progress;
        in property <string> status;
        // 0 ready, 1 installing, 2 installed, 3 failed
        in property <int> stage;
        callback browse();
        callback install();
        callback launch();
        callback dismiss();
        init => { Palette.color-scheme = ColorScheme.dark; }
        VerticalLayout {
            padding: 22px;
            spacing: 12px;
            Text { text: "Install Yarumi Photo " + root.version; font-size: 20px; color: #fff; }
            Text {
                text: "For this user only; no administrator rights. Your projects, photo library and settings are never touched.";
                color: #a1a1aa;
                wrap: word-wrap;
            }
            HorizontalLayout {
                spacing: 8px;
                LineEdit {
                    text <=> root.dir;
                    enabled: root.stage == 0 || root.stage == 3;
                    accessible-label: "Install folder";
                }
                Button {
                    text: "Browse…";
                    enabled: root.stage == 0 || root.stage == 3;
                    clicked => { root.browse(); }
                }
            }
            // Drawn here in Yarumi Photo's violet; the std-widgets accent (blue) cannot be changed.
            Rectangle {
                height: 6px;
                border-radius: 3px;
                background: #27272a;
                opacity: root.stage == 1 || root.stage == 2 ? 1 : 0;
                accessible-role: progress-indicator;
                accessible-value: Math.round(root.progress * 100) + "%";
                Rectangle {
                    x: 0;
                    width: parent.width * clamp(root.progress, 0, 1);
                    border-radius: 3px;
                    background: #8b5cf6;
                }
            }
            Text {
                text: root.status;
                wrap: word-wrap;
                color: root.stage == 3 ? #f87171 : #d4d4d8;
            }
            Rectangle { }
            HorizontalLayout {
                alignment: end;
                spacing: 8px;
                if root.stage == 2: Button {
                    text: "Open Yarumi Photo";
                    clicked => { root.launch(); }
                }
                Button {
                    text: root.stage == 2 ? "Close" : "Cancel";
                    enabled: root.stage != 1;
                    clicked => { root.dismiss(); }
                }
                if root.stage == 0 || root.stage == 3: Button {
                    text: "Install";
                    clicked => { root.install(); }
                }
            }
        }
    }
}

/// Install, then register with Windows unless told not to. Registration failures are reported but leave
/// a working install.
fn run(dir: &Path, shell: bool, progress: impl FnMut(f32)) -> Result<String, String> {
    let size = inst::install(PAYLOAD, dir, progress).map_err(|e| e.to_string())?;
    if !shell {
        return Ok(format!("Installed to {}", dir.display()));
    }
    if let Err(e) = inst::shell::integrate(dir, size) {
        return Ok(format!(
            "Installed to {}, but the Start menu / Apps entry could not be added: {e}",
            dir.display()
        ));
    }
    Ok(format!(
        "Installed to {}. Yarumi Photo is in the Start menu; remove it from Settings → Apps.",
        dir.display()
    ))
}

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let flag = |f: &str| args.iter().any(|a| a == f);
    let shell = !flag("--no-shell-integration");
    let dir = args
        .iter()
        .position(|a| a == "--dir")
        .and_then(|i| args.get(i + 1))
        .map(PathBuf::from)
        .unwrap_or_else(inst::default_dir);
    if flag("--silent") {
        return match run(&dir, shell, |_| {}) {
            Ok(_) => ExitCode::SUCCESS,
            Err(e) => {
                eprintln!("yarumi-photo-setup: {e}");
                ExitCode::FAILURE
            }
        };
    }

    let ui = SetupWindow::new().expect("setup window");
    ui.set_version(inst::VERSION.into());
    ui.set_dir(dir.display().to_string().into());
    if PAYLOAD.is_empty() {
        ui.set_stage(3);
        ui.set_status("This setup was built without Yarumi Photo inside it.".into());
    }
    let weak = ui.as_weak();
    ui.on_browse(move || {
        let ui = weak.unwrap();
        if let Some(parent) = rfd::FileDialog::new()
            .set_title("Install Yarumi Photo in…")
            .pick_folder()
        {
            // A chosen parent gets its own Yarumi Photo folder, so an install never lands among other files.
            ui.set_dir(parent.join("Yarumi Photo").display().to_string().into());
        }
    });
    let weak = ui.as_weak();
    ui.on_install(move || {
        let ui = weak.unwrap();
        let dir = PathBuf::from(ui.get_dir().as_str());
        ui.set_stage(1);
        ui.set_progress(0.0);
        ui.set_status(format!("Installing to {}…", dir.display()).into());
        let weak = ui.as_weak();
        std::thread::spawn(move || {
            let w = weak.clone();
            let result = run(&dir, shell, move |p| {
                let w = w.clone();
                let _ = slint::invoke_from_event_loop(move || {
                    if let Some(ui) = w.upgrade() {
                        ui.set_progress(p);
                    }
                });
            });
            let _ = slint::invoke_from_event_loop(move || {
                if let Some(ui) = weak.upgrade() {
                    let (stage, msg) = match result {
                        Ok(m) => (2, m),
                        Err(e) => (3, format!("Not installed: {e}")),
                    };
                    ui.set_stage(stage);
                    ui.set_status(msg.into());
                }
            });
        });
    });
    let weak = ui.as_weak();
    ui.on_launch(move || {
        let ui = weak.unwrap();
        let dir = PathBuf::from(ui.get_dir().as_str());
        match std::process::Command::new(dir.join(inst::APP_EXE))
            .current_dir(&dir)
            .spawn()
        {
            Ok(_) => {
                let _ = ui.hide();
            }
            Err(e) => ui.set_status(format!("Could not start Yarumi Photo: {e}").into()),
        }
    });
    let weak = ui.as_weak();
    ui.on_dismiss(move || {
        let _ = weak.unwrap().hide();
    });
    ui.run().expect("setup window");
    ExitCode::SUCCESS
}
