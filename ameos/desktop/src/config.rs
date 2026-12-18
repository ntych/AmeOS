// SPDX-License-Identifier: BSD-2-Clause
//! Persistent configuration and cross-component theme synchronization for AmeDE.
//!
//! Theme preference is stored in `$XDG_CONFIG_HOME/amede/theme` (or
//! `~/.config/amede/theme`). Synchronizing a theme also updates:
//! - `$XDG_CONFIG_HOME/foot/ameos-theme.ini` (and bootstraps `foot.ini` if absent)
//! - `$XDG_CONFIG_HOME/wayfire/ameos-theme.ini` (and updates the user's
//!   `wayfire.ini` / `wayfire-amede.ini` theme keys non-destructively)

use crate::theme::{
    render_foot_bootstrap, render_foot_theme, render_wayfire_theme_fragment, update_wayfire_ini,
    Theme,
};
use std::{
    fs::{self, OpenOptions},
    io::{self, ErrorKind, Write},
    path::{Path, PathBuf},
    sync::atomic::{AtomicU64, Ordering},
    time::{SystemTime, UNIX_EPOCH},
};

const DEFAULT_WAYFIRE_SYSTEM_CONFIG: &str = "/etc/xdg/wayfire/wayfire-amede.ini";

fn home_dir() -> Option<PathBuf> {
    std::env::var_os("HOME")
        .filter(|v| !v.is_empty())
        .or_else(|| std::env::var_os("USERPROFILE").filter(|v| !v.is_empty()))
        .map(PathBuf::from)
}

pub fn xdg_config_home() -> Option<PathBuf> {
    if let Some(dir) = std::env::var_os("XDG_CONFIG_HOME").filter(|v| !v.is_empty()) {
        Some(PathBuf::from(dir))
    } else {
        Some(home_dir()?.join(".config"))
    }
}

fn config_dir() -> Option<PathBuf> {
    Some(xdg_config_home()?.join("amede"))
}

/// Path to the persisted AmeDE theme file (`$XDG_CONFIG_HOME/amede/theme`).
pub fn theme_file_path() -> Option<PathBuf> {
    Some(config_dir()?.join("theme"))
}

/// Reads the saved theme. Returns `None` if the file is missing or unreadable.
pub fn load_theme() -> Option<Theme> {
    load_theme_from(&config_dir()?)
}

pub fn load_theme_from_file(path: &Path) -> Option<Theme> {
    let content = fs::read_to_string(path).ok()?;
    Theme::parse(content.trim())
}

fn load_theme_from(dir: &Path) -> Option<Theme> {
    load_theme_from_file(&dir.join("theme"))
}

/// Saves the current theme selection atomically. Silently ignores failures.
#[cfg_attr(not(feature = "window"), allow(dead_code))]
pub fn save_theme(theme: Theme) {
    let Some(dir) = config_dir() else { return };
    let _ = save_theme_to(&dir, theme);
}

fn save_theme_to(dir: &Path, theme: Theme) -> io::Result<()> {
    write_atomic(&dir.join("theme"), &format!("{}\n", theme.name()))
}

/// Saves `theme` to `$XDG_CONFIG_HOME/amede/theme` and synchronizes `foot` and
/// `Wayfire` configuration files.
pub fn sync_theme(theme: Theme) -> Result<(), String> {
    let xdg = xdg_config_home()
        .ok_or("cannot determine XDG_CONFIG_HOME (set XDG_CONFIG_HOME or HOME)")?;
    let wf_default = std::env::var_os("AMEOS_WAYFIRE_DEFAULT")
        .filter(|v| !v.is_empty())
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from(DEFAULT_WAYFIRE_SYSTEM_CONFIG));
    let wf_override = std::env::var_os("WAYFIRE_CONFIG_FILE")
        .filter(|v| !v.is_empty())
        .map(PathBuf::from);
    sync_theme_to_xdg(&xdg, Some(&wf_default), wf_override.as_deref(), theme)
}

/// Best-effort wrapper around `sync_theme` for GUI theme switching.
#[cfg_attr(not(feature = "window"), allow(dead_code))]
pub fn save_and_sync_theme(theme: Theme) {
    if let Err(err) = sync_theme(theme) {
        eprintln!("AmeDE: theme sync: {err}");
        save_theme(theme);
    }
}

/// Synchronizes `amede/theme`, `foot`, and `Wayfire` configs under `xdg_config_home`.
pub fn sync_theme_to_xdg(
    xdg_config_home: &Path,
    wayfire_system_default: Option<&Path>,
    wayfire_override: Option<&Path>,
    theme: Theme,
) -> Result<(), String> {
    let palette = theme.palette();

    // 1. Persist AmeDE theme selection atomically.
    save_theme_to(&xdg_config_home.join("amede"), theme)
        .map_err(|e| format!("failed to save amede theme: {e}"))?;

    // 2. Write foot/ameos-theme.ini FIRST so any include= always resolves.
    let foot_dir = xdg_config_home.join("foot");
    let foot_theme_path = foot_dir.join("ameos-theme.ini");
    write_atomic(&foot_theme_path, &render_foot_theme(palette))
        .map_err(|e| format!("failed to write {}: {e}", foot_theme_path.display()))?;

    // 3. Bootstrap foot/foot.ini ONLY if it does not already exist.
    let foot_ini_path = foot_dir.join("foot.ini");
    if let Some(include_str) = foot_theme_path.to_str() {
        if let Ok(bootstrap) = render_foot_bootstrap(include_str) {
            create_if_missing(&foot_ini_path, &bootstrap)
                .map_err(|e| format!("failed to create {}: {e}", foot_ini_path.display()))?;
        }
    }

    // 4. Write Wayfire theme fragment.
    let wf_dir = xdg_config_home.join("wayfire");
    let wf_fragment_path = wf_dir.join("ameos-theme.ini");
    write_atomic(&wf_fragment_path, &render_wayfire_theme_fragment(palette))
        .map_err(|e| format!("failed to write {}: {e}", wf_fragment_path.display()))?;

    // 5. Update user Wayfire config non-destructively (never mutating system defaults).
    sync_wayfire_user_config(&wf_dir, wayfire_system_default, wayfire_override, palette)?;

    Ok(())
}

fn same_file_path(a: &Path, b: &Path) -> bool {
    if a == b {
        return true;
    }
    match (fs::canonicalize(a), fs::canonicalize(b)) {
        (Ok(ca), Ok(cb)) => ca == cb,
        _ => false,
    }
}

fn sync_wayfire_user_config(
    wf_dir: &Path,
    wayfire_system_default: Option<&Path>,
    wayfire_override: Option<&Path>,
    palette: &crate::theme::ThemePalette,
) -> Result<(), String> {
    if let Some(override_path) = wayfire_override {
        if let Some(sys_default) = wayfire_system_default {
            if same_file_path(override_path, sys_default) {
                return Ok(());
            }
        }
        if override_path.is_file() {
            match fs::read_to_string(override_path) {
                Ok(existing) => {
                    let updated = update_wayfire_ini(&existing, palette);
                    if let Err(err) = write_atomic(override_path, &updated) {
                        if err.kind() != ErrorKind::PermissionDenied {
                            return Err(format!(
                                "failed to update {}: {err}",
                                override_path.display()
                            ));
                        }
                    }
                }
                Err(err) if err.kind() == ErrorKind::PermissionDenied => {}
                Err(err) => {
                    return Err(format!("failed to read {}: {err}", override_path.display()));
                }
            }
            return Ok(());
        }
        return Ok(());
    }

    let user_ini = wf_dir.join("wayfire.ini");
    let legacy_ini = wf_dir.join("wayfire-amede.ini");
    if user_ini.is_file() {
        let existing = fs::read_to_string(&user_ini)
            .map_err(|e| format!("failed to read {}: {e}", user_ini.display()))?;
        let updated = update_wayfire_ini(&existing, palette);
        write_atomic(&user_ini, &updated)
            .map_err(|e| format!("failed to update {}: {e}", user_ini.display()))?;
    } else if legacy_ini.is_file() {
        let existing = fs::read_to_string(&legacy_ini)
            .map_err(|e| format!("failed to read {}: {e}", legacy_ini.display()))?;
        let updated = update_wayfire_ini(&existing, palette);
        write_atomic(&legacy_ini, &updated)
            .map_err(|e| format!("failed to update {}: {e}", legacy_ini.display()))?;
    } else if let Some(sys_default) = wayfire_system_default.filter(|p| p.is_file()) {
        let base = fs::read_to_string(sys_default)
            .map_err(|e| format!("failed to read {}: {e}", sys_default.display()))?;
        let updated = update_wayfire_ini(&base, palette);
        write_atomic(&user_ini, &updated)
            .map_err(|e| format!("failed to create {}: {e}", user_ini.display()))?;
    }

    Ok(())
}

fn create_if_missing(path: &Path, content: &str) -> io::Result<()> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)?;
    }
    match OpenOptions::new().write(true).create_new(true).open(path) {
        Ok(mut file) => {
            if let Err(err) = file
                .write_all(content.as_bytes())
                .and_then(|()| file.flush())
            {
                drop(file);
                let _ = fs::remove_file(path);
                return Err(err);
            }
            Ok(())
        }
        Err(err) if err.kind() == ErrorKind::AlreadyExists => Ok(()),
        Err(err) => Err(err),
    }
}

fn write_atomic(path: &Path, content: &str) -> io::Result<()> {
    let parent = path
        .parent()
        .ok_or_else(|| io::Error::new(ErrorKind::InvalidInput, "path has no parent directory"))?;
    fs::create_dir_all(parent)?;

    static NONCE: AtomicU64 = AtomicU64::new(0);
    let pid = std::process::id();
    let base_name = path
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("config");

    for _ in 0..16 {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_nanos() as u64;
        let seq = NONCE.fetch_add(1, Ordering::Relaxed);
        let tmp = parent.join(format!(".{base_name}.{pid}.{nanos:x}.{seq:x}.tmp"));
        match OpenOptions::new().write(true).create_new(true).open(&tmp) {
            Ok(mut file) => {
                let write_res = file
                    .write_all(content.as_bytes())
                    .and_then(|()| file.flush());
                drop(file);
                if let Err(err) = write_res {
                    let _ = fs::remove_file(&tmp);
                    return Err(err);
                }
                if let Err(err) = fs::rename(&tmp, path) {
                    let _ = fs::remove_file(&tmp);
                    return Err(err);
                }
                return Ok(());
            }
            Err(err) if err.kind() == ErrorKind::AlreadyExists => continue,
            Err(err) => return Err(err),
        }
    }

    Err(io::Error::new(
        ErrorKind::AlreadyExists,
        "failed to allocate temporary config file",
    ))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicUsize, Ordering};

    struct TestDir(PathBuf);

    impl TestDir {
        fn new() -> Self {
            static NEXT: AtomicUsize = AtomicUsize::new(0);
            let path = std::env::temp_dir().join(format!(
                "amede-theme-{}-{}-{}",
                std::process::id(),
                SystemTime::now()
                    .duration_since(UNIX_EPOCH)
                    .unwrap()
                    .as_nanos(),
                NEXT.fetch_add(1, Ordering::Relaxed)
            ));
            fs::create_dir(&path).unwrap();
            Self(path)
        }
    }

    impl Drop for TestDir {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn round_trips_all_themes_and_creates_config_directory() {
        let temp = TestDir::new();
        let dir = temp.0.join("amede");
        for theme in Theme::ALL {
            save_theme_to(&dir, theme).unwrap();
            assert_eq!(load_theme_from(&dir), Some(theme));
        }
    }

    #[test]
    fn missing_or_invalid_theme_falls_back() {
        let temp = TestDir::new();
        assert_eq!(load_theme_from(&temp.0), None);
        for value in ["", "unknown-theme", "\u{fffd}"] {
            fs::write(temp.0.join("theme"), value).unwrap();
            assert_eq!(load_theme_from(&temp.0), None);
        }
    }

    #[test]
    fn accepts_trailing_newline() {
        let temp = TestDir::new();
        fs::write(temp.0.join("theme"), "sakura\n").unwrap();
        assert_eq!(load_theme_from(&temp.0), Some(Theme::Sakura));
    }

    #[test]
    fn save_reports_unusable_config_directory() {
        let temp = TestDir::new();
        let dir = temp.0.join("not-a-directory");
        fs::write(&dir, "keep").unwrap();
        assert!(save_theme_to(&dir, Theme::Sakura).is_err());
        assert_eq!(fs::read_to_string(dir).unwrap(), "keep");
    }

    #[test]
    fn sync_bootstraps_foot_and_wayfire_and_preserves_user_edits() {
        let temp = TestDir::new();
        let xdg = temp.0.join("xdg");
        let sys_wf = temp.0.join("sys-wayfire.ini");
        fs::write(
            &sys_wf,
            "[core]\nplugins = autostart move resize decoration\nxwayland = true\n\n[autostart]\namede = amede\n",
        )
        .unwrap();

        sync_theme_to_xdg(&xdg, Some(&sys_wf), None, Theme::Sakura).unwrap();

        assert_eq!(
            fs::read_to_string(xdg.join("amede/theme")).unwrap(),
            "Sakura\n"
        );
        let foot_theme = fs::read_to_string(xdg.join("foot/ameos-theme.ini")).unwrap();
        assert!(foot_theme.contains("background=1d1122\n"));
        assert!(foot_theme.contains("cursor=1d1122 ffb1c8\n"));

        let foot_ini = fs::read_to_string(xdg.join("foot/foot.ini")).unwrap();
        assert!(foot_ini.contains("include="));
        assert!(foot_ini.contains("ameos-theme.ini"));

        let wf_frag = fs::read_to_string(xdg.join("wayfire/ameos-theme.ini")).unwrap();
        assert!(wf_frag.contains("active_color = 1.000 0.694 0.784 1.000\n"));

        let wf_user = fs::read_to_string(xdg.join("wayfire/wayfire.ini")).unwrap();
        assert!(wf_user.contains("amede = amede"));
        assert!(wf_user.contains("active_color = 1.000 0.694 0.784 1.000"));
        assert!(wf_user.contains("border_size = 2"));

        // Customize foot.ini and wayfire.ini and switch to OLED: user edits must survive.
        fs::write(
            xdg.join("foot/foot.ini"),
            "# custom foot\n[main]\npad=8x8\n",
        )
        .unwrap();
        fs::write(
            xdg.join("wayfire/wayfire.ini"),
            "# custom wayfire\n[core]\nplugins = autostart move resize decoration\n\n[decoration]\ntitle_height = 22\nactive_color = 1.000 0.694 0.784 1.000\n",
        )
        .unwrap();

        sync_theme_to_xdg(&xdg, Some(&sys_wf), None, Theme::Oled).unwrap();

        assert_eq!(
            fs::read_to_string(xdg.join("foot/foot.ini")).unwrap(),
            "# custom foot\n[main]\npad=8x8\n"
        );
        let foot_oled = fs::read_to_string(xdg.join("foot/ameos-theme.ini")).unwrap();
        assert!(foot_oled.contains("alpha=1.00\nbackground=000000\n"));

        let wf_oled = fs::read_to_string(xdg.join("wayfire/wayfire.ini")).unwrap();
        assert!(wf_oled.contains("# custom wayfire"));
        assert!(wf_oled.contains("title_height = 22"));
        assert!(wf_oled.contains("background_color = 0.000 0.000 0.000 1.000"));
        assert!(wf_oled.contains("border_size = 1"));

        // System default file must never be mutated.
        assert!(!fs::read_to_string(&sys_wf).unwrap().contains("border_size"));
    }

    #[test]
    fn sync_does_not_mutate_system_default_when_passed_as_override() {
        let temp = TestDir::new();
        let xdg = temp.0.join("xdg");
        let sys_wf = temp.0.join("wayfire-amede.ini");
        let original = "[core]\nplugins = autostart\n";
        fs::write(&sys_wf, original).unwrap();

        sync_theme_to_xdg(&xdg, Some(&sys_wf), Some(&sys_wf), Theme::Oled).unwrap();
        assert_eq!(fs::read_to_string(&sys_wf).unwrap(), original);
        assert!(xdg.join("wayfire/ameos-theme.ini").is_file());
    }
}
