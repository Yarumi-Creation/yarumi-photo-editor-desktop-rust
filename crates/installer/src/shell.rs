//! Start menu shortcut and the Settings → Apps (uninstall) entry, both for the current user only.
// The Win32 registry and COM shell-link calls have no safe wrapper in the `windows` crate.
#![allow(unsafe_code)]

use std::path::{Path, PathBuf};
use windows::Win32::Foundation::{CloseHandle, ERROR_SUCCESS, STILL_ACTIVE};
use windows::Win32::System::Com::{
    CLSCTX_INPROC_SERVER, COINIT_APARTMENTTHREADED, CoCreateInstance, CoInitializeEx, IPersistFile,
};
use windows::Win32::System::Diagnostics::ToolHelp::{
    CreateToolhelp32Snapshot, PROCESSENTRY32W, Process32FirstW, Process32NextW, TH32CS_SNAPPROCESS,
};
use windows::Win32::System::Registry::{
    HKEY, HKEY_CURRENT_USER, KEY_WRITE, REG_DWORD, REG_OPTION_NON_VOLATILE, REG_SZ, RRF_RT_REG_SZ, RegCloseKey,
    RegCreateKeyExW, RegDeleteTreeW, RegGetValueW, RegSetValueExW,
};
use windows::Win32::System::Threading::{
    GetCurrentProcessId, GetExitCodeProcess, OpenProcess, PROCESS_NAME_WIN32, PROCESS_QUERY_LIMITED_INFORMATION,
    QueryFullProcessImageNameW,
};
use windows::Win32::UI::Shell::{IShellLinkW, ShellLink};
use windows::core::{HSTRING, Interface, PWSTR, Result};

const KEY: &str = r"Software\Microsoft\Windows\CurrentVersion\Uninstall\Yarumi Photo";

/// What `integrate` adds, for the CLI installer's summary.
pub const DESCRIBE: &str = "a Start menu shortcut and a Settings → Apps entry";

/// Start menu shortcut and Settings → Apps entry for the install in `dir`.
pub fn integrate(dir: &Path, size_kib: u64) -> std::result::Result<(), String> {
    register(dir, size_kib)
        .and_then(|_| create_shortcut(dir))
        .map_err(|e| e.to_string())
}

/// The current user's Start menu Programs folder.
// shortcut: derived from %APPDATA% (where Windows keeps it unless redirected separately); use
// SHGetKnownFolderPath(FOLDERID_Programs) if a redirected Start menu is reported.
pub fn shortcut_path() -> Option<PathBuf> {
    let appdata = PathBuf::from(std::env::var_os("APPDATA")?);
    Some(appdata.join(r"Microsoft\Windows\Start Menu\Programs\Yarumi Photo.lnk"))
}

pub fn create_shortcut(dir: &Path) -> Result<()> {
    let Some(lnk) = shortcut_path() else {
        return Ok(());
    };
    unsafe {
        // S_FALSE (already initialised on this thread) is fine too.
        let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
        let link: IShellLinkW = CoCreateInstance(&ShellLink, None, CLSCTX_INPROC_SERVER)?;
        link.SetPath(&HSTRING::from(dir.join(crate::APP_EXE).as_os_str()))?;
        link.SetWorkingDirectory(&HSTRING::from(dir.as_os_str()))?;
        link.SetDescription(&HSTRING::from("Yarumi Photo, a photo editor"))?;
        link.cast::<IPersistFile>()?.Save(&HSTRING::from(lnk.as_os_str()), true)
    }
}

fn set(key: HKEY, name: &str, value: &str) -> Result<()> {
    let wide: Vec<u16> = value.encode_utf16().chain([0]).collect();
    let bytes: Vec<u8> = wide.iter().flat_map(|c| c.to_le_bytes()).collect();
    unsafe { RegSetValueExW(key, &HSTRING::from(name), None, REG_SZ, Some(&bytes)).ok() }
}

fn set_dword(key: HKEY, name: &str, value: u32) -> Result<()> {
    unsafe { RegSetValueExW(key, &HSTRING::from(name), None, REG_DWORD, Some(&value.to_le_bytes())).ok() }
}

/// Registers the install under Settings → Apps, with its uninstaller.
pub fn register(dir: &Path, size_kib: u64) -> Result<()> {
    let uninstall = dir.join(crate::UNINSTALL_EXE);
    let mut key = HKEY::default();
    unsafe {
        RegCreateKeyExW(
            HKEY_CURRENT_USER,
            &HSTRING::from(KEY),
            None,
            None,
            REG_OPTION_NON_VOLATILE,
            KEY_WRITE,
            None,
            &mut key,
            None,
        )
        .ok()?;
    }
    let result = (|| {
        set(key, "DisplayName", "Yarumi Photo")?;
        set(key, "DisplayVersion", crate::VERSION)?;
        set(key, "Publisher", "Yarumi Creation")?;
        set(key, "InstallLocation", &dir.display().to_string())?;
        set(key, "DisplayIcon", &dir.join(crate::APP_EXE).display().to_string())?;
        set(key, "UninstallString", &format!("\"{}\"", uninstall.display()))?;
        set(
            key,
            "QuietUninstallString",
            &format!("\"{}\" --silent", uninstall.display()),
        )?;
        set_dword(key, "NoModify", 1)?;
        set_dword(key, "NoRepair", 1)?;
        set_dword(key, "EstimatedSize", u32::try_from(size_kib).unwrap_or(u32::MAX))
    })();
    unsafe {
        let _ = RegCloseKey(key);
    }
    result
}

/// The folder the Settings → Apps entry points at, if there is one.
pub fn registered_dir() -> Option<PathBuf> {
    let mut buf = vec![0u16; 1024];
    let mut len = (buf.len() * 2) as u32;
    let status = unsafe {
        RegGetValueW(
            HKEY_CURRENT_USER,
            &HSTRING::from(KEY),
            &HSTRING::from("InstallLocation"),
            RRF_RT_REG_SZ,
            None,
            Some(buf.as_mut_ptr().cast()),
            Some(&mut len),
        )
    };
    if status != ERROR_SUCCESS {
        return None;
    }
    let chars = (len as usize / 2).saturating_sub(1);
    Some(PathBuf::from(String::from_utf16_lossy(&buf[..chars])))
}

/// Whether the shortcut and the Apps entry belong to the install in `dir`.
pub fn registered(dir: &Path) -> bool {
    registered_dir().is_some_and(|d| same_dir(&d, dir))
}

/// Removes the shortcut and the Apps entry, but only when they belong to the install in `dir`.
pub fn unregister(dir: &Path) {
    if !registered(dir) {
        return;
    }
    unsafe {
        let _ = RegDeleteTreeW(HKEY_CURRENT_USER, &HSTRING::from(KEY));
    }
    if let Some(lnk) = shortcut_path() {
        let _ = std::fs::remove_file(lnk);
    }
}

/// The program file of a process (other than this one) that runs from inside `dir`.
pub fn running_from(dir: &Path) -> Option<PathBuf> {
    let prefix = format!("{}\\", norm(dir));
    let me = unsafe { GetCurrentProcessId() };
    let snap = unsafe { CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0) }.ok()?;
    let mut entry = PROCESSENTRY32W {
        dwSize: size_of::<PROCESSENTRY32W>() as u32,
        ..Default::default()
    };
    let mut found = None;
    let mut more = unsafe { Process32FirstW(snap, &mut entry) }.is_ok();
    while more && found.is_none() {
        if entry.th32ProcessID != me
            && let Ok(h) = unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, entry.th32ProcessID) }
        {
            let mut buf = [0u16; 1024];
            let mut len = buf.len() as u32;
            let ok =
                unsafe { QueryFullProcessImageNameW(h, PROCESS_NAME_WIN32, PWSTR(buf.as_mut_ptr()), &mut len) }.is_ok();
            // Exited processes stay listed while anyone holds a handle to them; they lock nothing.
            let mut code = 0u32;
            let alive = unsafe { GetExitCodeProcess(h, &mut code) }.is_ok() && code == STILL_ACTIVE.0 as u32;
            if ok && alive {
                let path = PathBuf::from(String::from_utf16_lossy(&buf[..len as usize]));
                if norm(&path).starts_with(&prefix) {
                    found = Some(path);
                }
            }
            unsafe {
                let _ = CloseHandle(h);
            }
        }
        more = unsafe { Process32NextW(snap, &mut entry) }.is_ok();
    }
    unsafe {
        let _ = CloseHandle(snap);
    }
    found
}

fn norm(p: &Path) -> String {
    p.to_string_lossy().trim_end_matches('\\').to_lowercase()
}

fn same_dir(a: &Path, b: &Path) -> bool {
    norm(a) == norm(b)
}
