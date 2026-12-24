//! yarumi-photo-install: the terminal installer that ships inside the portable Yarumi Photo folder (Windows .zip,
//! Linux .tar.gz). It copies that folder to a per-user location and adds the desktop integration.
//!
//!   yarumi-photo-install [--dir DIR] [--no-shell-integration] [-y]   install the folder this program is in
//!   yarumi-photo-install --uninstall [--dir DIR] [-y]                remove an install
//!   yarumi-photo-install --help | --version
//!
//! Nothing needs administrator rights or root, and projects, photo library and settings are never touched.

use std::io::{BufRead, IsTerminal, Write};
use std::path::PathBuf;
use std::process::ExitCode;
use std::time::{Duration, Instant};
use yarumi_installer as inst;

const HELP: &str = "\
yarumi-photo-install — per-user installer for Yarumi Photo

Usage:
  yarumi-photo-install [--dir DIR] [--no-shell-integration] [-y]   install the Yarumi Photo folder this program is in
  yarumi-photo-install --uninstall [--dir DIR] [-y]                remove an install
  yarumi-photo-install --help | --version

Options:
  --dir DIR                 install folder (default: %LOCALAPPDATA%\\Programs\\Yarumi Photo on Windows,
                            ~/.local/opt/yarumi-photo on Linux)
  --no-shell-integration    skip the Start menu / Apps entry (Windows) or the menu entry,
                            icon and ~/.local/bin/yarumi-photo link (Linux)
  -y, --yes                 do not ask for confirmation
  --update                  like -y, keeping the desktop entries as they are (used by Yarumi Photo itself)
";

struct Args {
    dir: PathBuf,
    shell: bool,
    yes: bool,
    uninstall: bool,
}

fn parse() -> Result<Option<Args>, String> {
    let mut args = Args {
        dir: inst::default_dir(),
        shell: true,
        yes: false,
        uninstall: false,
    };
    let mut update = false;
    let mut it = std::env::args().skip(1);
    while let Some(a) = it.next() {
        match a.as_str() {
            "-h" | "--help" => {
                print!("{HELP}");
                return Ok(None);
            }
            "-V" | "--version" => {
                println!("yarumi-photo-install {}", inst::VERSION);
                return Ok(None);
            }
            "--dir" => {
                let d = PathBuf::from(it.next().ok_or("--dir needs a folder")?);
                args.dir = std::path::absolute(&d).map_err(|e| format!("{}: {e}", d.display()))?;
            }
            "--no-shell-integration" => args.shell = false,
            "-y" | "--yes" => args.yes = true,
            "--update" => update = true,
            "--uninstall" => args.uninstall = true,
            other => return Err(format!("unknown option {other} (see --help)")),
        }
    }
    if update {
        args.yes = true;
        args.shell = inst::shell::registered(&args.dir);
    }
    Ok(Some(args))
}

/// Asks a yes/no question; without a terminal to ask on, only -y proceeds.
fn confirm(question: &str, yes: bool) -> bool {
    if yes {
        return true;
    }
    if !std::io::stdin().is_terminal() {
        eprintln!("{question}\nNo terminal to ask on; run again with -y to proceed.");
        return false;
    }
    print!("{question} [Y/n] ");
    let _ = std::io::stdout().flush();
    let mut line = String::new();
    if std::io::stdin().lock().read_line(&mut line).is_err() {
        return false;
    }
    matches!(line.trim().to_lowercase().as_str(), "" | "y" | "yes")
}

fn bar(p: f32) {
    let done = (p.clamp(0.0, 1.0) * 30.0).round() as usize;
    eprint!(
        "\r  [{}{}] {:>3.0}%",
        "#".repeat(done),
        " ".repeat(30 - done),
        p * 100.0
    );
    let _ = std::io::stderr().flush();
}

fn install(args: &Args) -> Result<(), String> {
    let exe = std::env::current_exe().map_err(|e| e.to_string())?;
    let src = inst::package_root(&exe).ok_or_else(|| {
        format!(
            "{} is not inside a Yarumi Photo folder (no {} next to it)",
            exe.display(),
            inst::APP_EXE
        )
    })?;
    println!("Yarumi Photo {} installer", inst::VERSION);
    println!("  from  {}", src.display());
    println!("  to    {}", args.dir.display());
    if args.shell {
        println!("  adds  {}", inst::shell::DESCRIBE);
    }
    if !confirm("Install?", args.yes) {
        return Err("not installed".into());
    }
    let size = inst::install_from(&src, &args.dir, bar).map_err(|e| e.to_string())?;
    eprintln!();
    if args.shell
        && let Err(e) = inst::shell::integrate(&args.dir, size)
    {
        println!("Installed, but the desktop integration could not be added: {e}");
        return Ok(());
    }
    println!("Installed Yarumi Photo {} ({} MB).", inst::VERSION, size / 1024);
    if args.shell {
        if cfg!(windows) {
            println!("Start it from the Start menu; remove it from Settings → Apps or with --uninstall.");
        } else {
            println!("Start it from the application menu or run `yarumi-photo` (~/.local/bin must be on PATH);");
            println!("remove it with `yarumi-photo-install --uninstall`.");
        }
    }
    Ok(())
}

fn uninstall(args: &Args) -> Result<(), String> {
    let dir = &args.dir;
    if !dir.join(inst::MARKER).is_file() {
        return Err(format!(
            "{} is not a Yarumi Photo install; nothing removed",
            dir.display()
        ));
    }
    if let Some(p) = inst::shell::running_from(dir) {
        return Err(format!("{} is running; close Yarumi Photo first", p.display()));
    }
    if !confirm(
        &format!(
            "Remove Yarumi Photo from {}? Projects, photo library and settings are kept.",
            dir.display()
        ),
        args.yes,
    ) {
        return Err("nothing removed".into());
    }
    let exe = std::env::current_exe().map_err(|e| e.to_string())?;
    if cfg!(windows) && exe.starts_with(dir) {
        // This program is part of the install and cannot delete itself: hand over to the uninstaller,
        // which finishes from a copy in %TEMP%, and wait for it.
        let status = std::process::Command::new(dir.join(inst::UNINSTALL_EXE))
            .arg("--silent")
            .status()
            .map_err(|e| e.to_string())?;
        if !status.success() {
            return Err("the uninstaller failed".into());
        }
        let deadline = Instant::now() + Duration::from_secs(30);
        while dir.exists() && Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(250));
        }
        if dir.exists() {
            return Err(format!(
                "{} is still there; close Yarumi Photo and try again",
                dir.display()
            ));
        }
    } else {
        inst::remove(dir).map_err(|e| e.to_string())?;
        inst::shell::unregister(dir);
    }
    println!(
        "Yarumi Photo was removed from {}. Projects, photo library and settings were kept.",
        dir.display()
    );
    Ok(())
}

fn main() -> ExitCode {
    let args = match parse() {
        Ok(Some(a)) => a,
        Ok(None) => return ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("yarumi-photo-install: {e}");
            return ExitCode::from(2);
        }
    };
    let result = if args.uninstall {
        uninstall(&args)
    } else {
        install(&args)
    };
    match result {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("yarumi-photo-install: {e}");
            ExitCode::FAILURE
        }
    }
}
