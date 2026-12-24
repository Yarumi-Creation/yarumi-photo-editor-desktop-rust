//! "Look for a newer version". Nothing is contacted before the user asks. Updating runs the same script as the
//! one-line install, built into the program: it downloads and checks the release while work goes on, and replaces the
//! program only after a restart is confirmed.

use crate::dialogs::Dialog;
use crate::params as p;
use crate::state::App;
use std::io::{BufRead, BufReader, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdin, Command, Stdio};

const REPO: &str = env!("CARGO_PKG_REPOSITORY");

/// Another address with the same layout; for trying an update before it is published.
fn repo() -> String {
    std::env::var("YARUMI_REPO_URL").unwrap_or_else(|_| REPO.into())
}

fn command(program: &str) -> Command {
    #[allow(unused_mut)]
    let mut c = Command::new(program);
    #[cfg(windows)]
    {
        // Without a console window flashing up.
        use std::os::windows::process::CommandExt;
        c.creation_flags(0x0800_0000);
    }
    c
}

fn parse(version: &str) -> Option<[u64; 3]> {
    let v: Vec<u64> = version
        .trim_start_matches('v')
        .split('.')
        .map(|n| n.parse().ok())
        .collect::<Option<_>>()?;
    v.try_into().ok()
}

/// The latest release's version: /releases/latest redirects to /releases/tag/v<version>. `None` before the first one.
fn latest() -> Result<Option<String>, String> {
    // Windows 10 and later bring curl; the full path keeps another curl on PATH out of it.
    let curl = std::env::var("SystemRoot").map_or_else(|_| "curl".into(), |r| format!(r"{r}\System32\curl.exe"));
    let out = command(&curl)
        .args([
            "-sSL",
            "--max-time",
            "20",
            "-o",
            if cfg!(windows) { "NUL" } else { "/dev/null" },
        ])
        .args(["-w", "%{url_effective}"])
        .arg(format!("{}/releases/latest", repo()))
        .stdin(Stdio::null())
        .output()
        .map_err(|e| format!("curl is needed to look for updates: {e}"))?;
    if !out.status.success() {
        return Err(String::from_utf8_lossy(&out.stderr).trim().to_string());
    }
    let url = String::from_utf8_lossy(&out.stdout);
    Ok(url
        .trim()
        .rsplit('/')
        .next()
        .map(|v| v.trim_start_matches('v').to_string())
        .filter(|v| parse(v).is_some()))
}

/// The folder of a per-user install, which can replace itself. Packages, the AppImage and portable copies cannot.
fn install_dir(exe: &Path) -> Option<PathBuf> {
    exe.ancestors()
        .skip(1)
        .take(2)
        .find(|d| d.join("yarumi-photo-install.txt").is_file())
        .map(Path::to_path_buf)
}

fn updater(dir: &Path, version: &str) -> std::io::Result<Child> {
    let mut c = if cfg!(windows) {
        let mut c = command("powershell.exe");
        c.args(["-NoProfile", "-NonInteractive", "-Command"])
            .arg(
                "try { & ([scriptblock]::Create($env:YARUMI_UPDATE_SCRIPT)) } \
                 catch { [Console]::Out.WriteLine($_.Exception.Message); exit 1 }",
            )
            .env("YARUMI_UPDATE_SCRIPT", include_str!("../../../install.ps1"));
        c
    } else {
        let mut c = command("sh");
        c.args(["-c", include_str!("../../../install.sh")]);
        c
    };
    c.env("YARUMI_VERSION", version)
        .env("YARUMI_UPDATE_PID", std::process::id().to_string())
        .env("YARUMI_UPDATE_DIR", dir)
        .env_remove("YARUMI_UPDATE_FAILED")
        .current_dir(std::env::temp_dir()) // Windows cannot replace a folder a program works in
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
}

/// Reads the script's output up to "ready" (downloaded, checked and unpacked), or returns its last line.
fn wait_ready(out: impl std::io::Read) -> Result<(), String> {
    let mut last = String::new();
    for line in BufReader::new(out).split(b'\n').map_while(Result::ok) {
        let line = String::from_utf8_lossy(&line);
        match line.trim() {
            "ready" => return Ok(()),
            "" => {}
            l => last = l.to_string(),
        }
    }
    Err(last)
}

impl App {
    pub fn check_updates(&mut self) {
        self.job(
            "Looking for a newer version",
            |_| latest(),
            |a, v| {
                let own = parse(env!("CARGO_PKG_VERSION"));
                match v {
                    None => a.message("No newer version", "Nothing has been released yet."),
                    Some(v) if parse(&v) <= own => a.message(
                        "No newer version",
                        &format!("Version {} is the latest.", env!("CARGO_PKG_VERSION")),
                    ),
                    Some(v) => a.offer(v),
                }
            },
        );
    }
    fn offer(&mut self, version: String) {
        let page = format!("{REPO}/releases/tag/v{version}");
        let dir = std::env::current_exe().ok().and_then(|e| install_dir(&e));
        let text = match dir {
            Some(_) => "It is downloaded and checked while you keep working.",
            None => "This copy was not put here by the installer, so get the new version the same way as this one.",
        };
        let v = vec![p::note(&format!("Version {version} is available. {text}"))];
        let see = page.clone();
        let d = match dir {
            Some(dir) => Dialog::new("A newer version", "Download", v, move |a, _| {
                a.download(dir.clone(), &version);
                Ok(())
            })
            .other("What is new", move |a| a.browse(&page)),
            None => Dialog::new("A newer version", "Open the page", v, move |a, _| {
                a.browse(&see);
                Ok(())
            }),
        };
        self.show(d);
    }
    fn download(&mut self, dir: PathBuf, version: &str) {
        let version = version.to_string();
        self.job(
            format!("Downloading version {version}"),
            move |_| {
                let mut c = updater(&dir, &version).map_err(|e| format!("The update could not be started: {e}"))?;
                let (stdin, stdout) = (c.stdin.take(), c.stdout.take());
                let r = stdout.map_or(Err(String::new()), wait_ready);
                std::thread::spawn(move || c.wait());
                r.map_err(|e| format!("The update could not be downloaded. {e}"))?;
                Ok(stdin)
            },
            |a, stdin: Option<ChildStdin>| {
                a.updater = stdin;
                a.show(
                    Dialog::new(
                        "The update is ready",
                        "Restart now",
                        vec![p::note("The program closes, is replaced and opens again. You are asked about unsaved work first. \"Later\" drops the download.")],
                        |a, _| {
                            a.quit();
                            Ok(())
                        },
                    )
                    .cancelled(|a| a.updater = None),
                );
            },
        );
    }
    /// Called when the program really closes: tells the waiting script to go on.
    pub fn hand_over(&mut self) {
        if let Some(mut s) = self.updater.take()
            && let Err(e) = s.write_all(b"go\n")
        {
            tracing::error!("the update stopped: {e}");
        }
    }
}

#[test]
fn versions_and_marked_installs() {
    assert!(parse("v0.10.0") > parse("0.9.9"));
    assert_eq!(parse("latest"), None);
    assert_eq!(parse("1.2.3.4"), None);
    assert!(wait_ready(&b"Downloading\n\nready\n"[..]).is_ok());
    assert_eq!(wait_ready(&b"Downloading\nno network\n"[..]), Err("no network".into()));
    let d = std::env::temp_dir().join(format!("yarumi-update-{}", std::process::id()));
    std::fs::create_dir_all(d.join("bin")).unwrap();
    assert_eq!(install_dir(&d.join("bin/yarumi-photo")), None);
    std::fs::write(d.join("yarumi-photo-install.txt"), "").unwrap();
    assert_eq!(install_dir(&d.join("bin/yarumi-photo")), Some(d.clone()));
    std::fs::remove_dir_all(d).unwrap();
}
