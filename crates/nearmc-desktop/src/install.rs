//! Installing nearmc on Windows from the downloaded `nearmc-desktop.exe`
//! itself: started from anywhere else, it offers to install itself for the
//! current user, or to update the installed copy. No installer program.
//!
//! Installed means: `%LOCALAPPDATA%\Programs\nearmc` with `nearmc-desktop.exe`
//! (and `nearmc.exe` when it lies beside), that folder in the user's `Path`,
//! a Start menu shortcut, and an entry in Settings > Apps whose Uninstall
//! runs `nearmc-desktop.exe --uninstall`. Settings stay when uninstalling.

use std::path::{Path, PathBuf};

/// This build's version.
pub const VERSION: &str = env!("CARGO_PKG_VERSION");
/// Settings > Apps > Uninstall.
pub const UNINSTALL_FLAG: &str = "--uninstall";
/// Install (or update) without the window.
pub const INSTALL_FLAG: &str = "--install";

/// The programs an installation holds; the first one is this program.
const PROGRAMS: [&str; 2] = ["nearmc-desktop.exe", "nearmc.exe"];

/// What the running exe can do about the installed copy.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Offer {
    Install,
    Update { from: String },
}

#[must_use]
pub fn install_dir() -> Option<PathBuf> {
    std::env::var_os("LOCALAPPDATA").map(|dir| PathBuf::from(dir).join("Programs").join("nearmc"))
}

fn same_path(a: &Path, b: &Path) -> bool {
    a.to_string_lossy().eq_ignore_ascii_case(&b.to_string_lossy())
}

/// `0.10.0` > `0.9.2`; unparsable parts count as 0.
fn version_key(version: &str) -> [u64; 3] {
    let mut key = [0; 3];
    for (slot, part) in key.iter_mut().zip(version.trim().trim_start_matches('v').split(['.', '-', '+'])) {
        *slot = part.parse().unwrap_or(0);
    }
    key
}

/// A build from the source tree (`target\release`), not a download.
fn is_dev_build(exe: &Path) -> bool {
    exe.to_string_lossy().to_ascii_lowercase().replace('/', "\\").contains("\\target\\")
}

/// What to offer, given where this exe runs from, the installed copy and
/// its version.
fn decide(current: &Path, installed: &Path, installed_exists: bool, installed_version: Option<&str>) -> Option<Offer> {
    if same_path(current, installed) || is_dev_build(current) {
        return None;
    }
    if !installed_exists {
        return Some(Offer::Install);
    }
    let from = installed_version.unwrap_or("0").to_owned();
    (version_key(&from) < version_key(VERSION)).then_some(Offer::Update { from })
}

/// The offer for this exe, if any (only on Windows).
#[must_use]
pub fn offer() -> Option<Offer> {
    if !cfg!(windows) {
        return None;
    }
    let current = std::env::current_exe().ok()?;
    let installed = install_dir()?.join(PROGRAMS[0]);
    decide(&current, &installed, installed.is_file(), registry::installed_version().as_deref())
}

#[cfg_attr(not(windows), allow(dead_code, reason = "the Path is changed on Windows only"))]
/// `dir` added to a `Path` value (`;` between folders) unless it is there.
fn path_with(path: &str, dir: &str) -> Option<String> {
    let has = path.split(';').any(|p| p.trim_end_matches('\\').eq_ignore_ascii_case(dir.trim_end_matches('\\')));
    if has {
        return None;
    }
    let path = path.trim_end_matches(';');
    Some(if path.is_empty() { dir.to_owned() } else { format!("{path};{dir}") })
}

#[cfg_attr(not(windows), allow(dead_code, reason = "the Path is changed on Windows only"))]
/// `dir` taken out of a `Path` value.
fn path_without(path: &str, dir: &str) -> Option<String> {
    let kept: Vec<&str> = path
        .split(';')
        .filter(|p| !p.trim_end_matches('\\').eq_ignore_ascii_case(dir.trim_end_matches('\\')))
        .collect();
    let joined = kept.join(";");
    (joined != path).then_some(joined)
}

/// Installs (or updates to) this exe and `nearmc.exe` beside it; returns
/// the folder. Fails while an installed copy runs (Windows keeps running
/// programs locked).
///
/// # Errors
/// A message for the user.
pub fn install() -> Result<PathBuf, String> {
    let current = std::env::current_exe().map_err(|e| format!("nearmc-desktop.exe: {e}"))?;
    let from = current.parent().ok_or("nearmc-desktop.exe has no folder")?;
    let dir = install_dir().ok_or("LOCALAPPDATA is not set")?;
    std::fs::create_dir_all(&dir).map_err(|e| format!("{}: {e}", dir.display()))?;
    for (index, name) in PROGRAMS.iter().enumerate() {
        let source = if index == 0 { current.clone() } else { from.join(name) };
        if !source.is_file() {
            continue;
        }
        let target = dir.join(name);
        std::fs::copy(&source, &target).map_err(|e| format!("{}: {e}", target.display()))?;
    }
    let exe = dir.join(PROGRAMS[0]);
    shortcut(&exe, &dir)?;
    registry::register(&exe, &dir)?;
    registry::add_to_path(&dir)?;
    Ok(dir)
}

fn start_menu_shortcut() -> Option<PathBuf> {
    std::env::var_os("APPDATA")
        .map(|dir| PathBuf::from(dir).join(r"Microsoft\Windows\Start Menu\Programs").join("nearmc.lnk"))
}

#[cfg(windows)]
fn shortcut(target: &Path, dir: &Path) -> Result<(), String> {
    let Some(path) = start_menu_shortcut() else { return Ok(()) };
    let error = |e: mslnk::MSLinkError| format!("Start menu: {e}");
    let mut link = mslnk::ShellLink::new(target).map_err(error)?;
    link.set_working_dir(Some(dir.to_string_lossy().into_owned()));
    link.set_name(Some("nearmc – two-panel file manager".to_owned()));
    link.set_icon_location(Some(target.to_string_lossy().into_owned()));
    link.create_lnk(&path).map_err(error)
}

#[cfg(not(windows))]
#[allow(clippy::unnecessary_wraps, reason = "the same signature as on Windows")]
fn shortcut(_target: &Path, _dir: &Path) -> Result<(), String> {
    let _ = start_menu_shortcut;
    Ok(())
}

/// `nearmc-desktop.exe --uninstall` (Settings > Apps has asked already):
/// removes the shortcut, the entry, the `Path` folder and the programs.
pub fn uninstall() {
    if let Some(path) = start_menu_shortcut() {
        let _ = std::fs::remove_file(path);
    }
    registry::unregister();
    let Some(dir) = install_dir() else { return };
    let _ = registry::remove_from_path(&dir);
    // This exe lies in the folder and cannot delete itself while it runs:
    // a hidden cmd removes the folder once it has ended.
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt as _;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        let script = format!("ping -n 3 127.0.0.1 >nul & rmdir /s /q \"{}\"", dir.display());
        let _ = std::process::Command::new("cmd.exe")
            .args(["/d", "/c"])
            .raw_arg(script)
            .creation_flags(CREATE_NO_WINDOW)
            .spawn();
    }
}

#[cfg(windows)]
mod registry {
    use std::borrow::Cow;
    use std::path::Path;

    use winreg::enums::{HKEY_CURRENT_USER, KEY_READ, KEY_WRITE, RegType};
    use winreg::{RegKey, RegValue};

    const APPS: &str = r"Software\Microsoft\Windows\CurrentVersion\Uninstall\nearmc";

    pub fn installed_version() -> Option<String> {
        RegKey::predef(HKEY_CURRENT_USER).open_subkey(APPS).and_then(|key| key.get_value("DisplayVersion")).ok()
    }

    pub fn register(exe: &Path, dir: &Path) -> Result<(), String> {
        let error = |e: std::io::Error| format!("Settings > Apps: {e}");
        let (key, _) = RegKey::predef(HKEY_CURRENT_USER).create_subkey(APPS).map_err(error)?;
        let exe_text = exe.to_string_lossy().into_owned();
        let size_kb = std::fs::read_dir(dir)
            .map(|entries| entries.filter_map(Result::ok).filter_map(|e| e.metadata().ok()).map(|m| m.len()).sum())
            .map_or(0, |bytes: u64| u32::try_from(bytes / 1024).unwrap_or(u32::MAX));
        let strings = [
            ("DisplayName", "nearmc".to_owned()),
            ("DisplayVersion", super::VERSION.to_owned()),
            ("Publisher", "nearmc".to_owned()),
            ("URLInfoAbout", "https://github.com/clusk/nearmc".to_owned()),
            ("DisplayIcon", exe_text.clone()),
            ("InstallLocation", dir.to_string_lossy().into_owned()),
            ("UninstallString", format!("\"{exe_text}\" {}", super::UNINSTALL_FLAG)),
        ];
        for (name, value) in strings {
            key.set_value(name, &value).map_err(error)?;
        }
        for (name, value) in [("NoModify", 1u32), ("NoRepair", 1u32), ("EstimatedSize", size_kb)] {
            key.set_value(name, &value).map_err(error)?;
        }
        Ok(())
    }

    pub fn unregister() {
        let _ = RegKey::predef(HKEY_CURRENT_USER).delete_subkey_all(APPS);
    }

    /// The user's `Path` as text, with its type (`REG_EXPAND_SZ` keeps
    /// `%USERPROFILE%` working, so it is written back as it was).
    fn read_path(key: &RegKey) -> (String, RegType) {
        match key.get_raw_value("Path") {
            Ok(value) => {
                let units: Vec<u16> = value.bytes.as_chunks::<2>().0.iter().map(|c| u16::from_le_bytes(*c)).collect();
                let text = String::from_utf16_lossy(&units).trim_end_matches('\0').to_owned();
                (text, value.vtype)
            }
            Err(_) => (String::new(), RegType::REG_EXPAND_SZ),
        }
    }

    fn write_path(key: &RegKey, text: &str, vtype: RegType) -> Result<(), String> {
        let bytes: Vec<u8> = text.encode_utf16().chain([0]).flat_map(u16::to_le_bytes).collect();
        key.set_raw_value("Path", &RegValue { bytes: Cow::Owned(bytes), vtype }).map_err(|e| format!("Path: {e}"))?;
        announce();
        Ok(())
    }

    /// Tells Explorer the environment changed, so that new terminals see
    /// the new `Path` (.NET broadcasts `WM_SETTINGCHANGE` for us, no
    /// `unsafe` here).
    fn announce() {
        use std::os::windows::process::CommandExt as _;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        let script = "[Environment]::SetEnvironmentVariable('NEARMC_INSTALL', $null, 'User')";
        let _ = std::process::Command::new("powershell.exe")
            .args(["-NoProfile", "-NonInteractive", "-Command", script])
            .creation_flags(CREATE_NO_WINDOW)
            .status();
    }

    fn environment() -> Result<RegKey, String> {
        RegKey::predef(HKEY_CURRENT_USER)
            .open_subkey_with_flags("Environment", KEY_READ | KEY_WRITE)
            .map_err(|e| format!("Path: {e}"))
    }

    pub fn add_to_path(dir: &Path) -> Result<(), String> {
        let key = environment()?;
        let (path, vtype) = read_path(&key);
        match super::path_with(&path, &dir.to_string_lossy()) {
            Some(new) => write_path(&key, &new, vtype),
            None => Ok(()),
        }
    }

    pub fn remove_from_path(dir: &Path) -> Result<(), String> {
        let key = environment()?;
        let (path, vtype) = read_path(&key);
        match super::path_without(&path, &dir.to_string_lossy()) {
            Some(new) => write_path(&key, &new, vtype),
            None => Ok(()),
        }
    }
}

#[cfg(not(windows))]
#[allow(clippy::unnecessary_wraps, reason = "the same signatures as on Windows")]
mod registry {
    use std::path::Path;

    pub fn installed_version() -> Option<String> {
        None
    }

    pub fn register(_exe: &Path, _dir: &Path) -> Result<(), String> {
        Ok(())
    }

    pub fn unregister() {}

    pub fn add_to_path(_dir: &Path) -> Result<(), String> {
        Ok(())
    }

    pub fn remove_from_path(_dir: &Path) -> Result<(), String> {
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn versions_compare_numerically() {
        assert!(version_key("0.10.0") > version_key("0.9.3"));
        assert_eq!(version_key("v1.2.0"), version_key("1.2"));
        assert!(version_key("garbage") < version_key("0.0.1"));
    }

    #[test]
    fn offers_install_update_or_nothing() {
        let installed = Path::new(r"C:\Users\x\AppData\Local\Programs\nearmc\nearmc-desktop.exe");
        let download = Path::new(r"C:\Users\x\Downloads\nearmc-v1\nearmc-desktop.exe");
        assert_eq!(decide(download, installed, false, None), Some(Offer::Install));
        assert_eq!(decide(download, installed, true, Some("0.0.1")), Some(Offer::Update { from: "0.0.1".into() }));
        assert_eq!(decide(download, installed, true, Some(VERSION)), None);
        assert_eq!(decide(installed, installed, true, Some("0.0.1")), None);
        let dev = Path::new(r"C:\src\nearmc\target\release\nearmc-desktop.exe");
        assert_eq!(decide(dev, installed, false, None), None);
    }

    #[test]
    fn the_folder_in_path() {
        let dir = r"C:\Users\x\AppData\Local\Programs\nearmc";
        assert_eq!(path_with("", dir).as_deref(), Some(dir));
        assert_eq!(path_with(r"%USERPROFILE%\bin;", dir), Some(format!(r"%USERPROFILE%\bin;{dir}")));
        assert_eq!(path_with(&format!(r"C:\a;{}\", dir.to_uppercase()), dir), None);
        assert_eq!(path_without(&format!(r"C:\a;{dir};C:\b"), dir).as_deref(), Some(r"C:\a;C:\b"));
        assert_eq!(path_without(r"C:\a", dir), None);
    }
}
