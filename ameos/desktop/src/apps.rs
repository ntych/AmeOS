// SPDX-License-Identifier: BSD-2-Clause
//! Freedesktop `.desktop` application discovery and safe direct execution.

use std::{
    collections::HashSet,
    env, fs,
    path::{Path, PathBuf},
};

/// Maximum number of discovered desktop applications shown in the launcher.
pub const MAX_LAUNCHER_APPS: usize = 4;
const MAX_DESKTOP_FILE_BYTES: u64 = 64 * 1024;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DesktopApp {
    pub id: String,
    pub name: String,
    pub exec: Vec<String>,
    pub terminal: bool,
}

impl DesktopApp {
    pub fn sample_list() -> Vec<Self> {
        vec![
            Self {
                id: "firefox.desktop".into(),
                name: "Firefox".into(),
                exec: vec!["firefox".into()],
                terminal: false,
            },
            Self {
                id: "thunar.desktop".into(),
                name: "Файлы (Thunar)".into(),
                exec: vec!["thunar".into()],
                terminal: false,
            },
            Self {
                id: "ame-settings.desktop".into(),
                name: "Настройки экрана".into(),
                exec: vec!["ame-display".into(), "status".into()],
                terminal: true,
            },
        ]
    }
}

/// Discover visible `Type=Application` `.desktop` entries across standard XDG
/// application directories, deduplicating by desktop ID (earlier dirs win).
pub fn discover_apps() -> Vec<DesktopApp> {
    let dirs = default_app_dirs();
    let lang = preferred_lang();
    let desktops = current_desktops();
    discover_apps_in_desktops(&dirs, lang.as_deref(), &desktops)
}

fn current_desktops() -> Vec<String> {
    if let Ok(raw) = env::var("XDG_CURRENT_DESKTOP") {
        let parsed: Vec<String> = raw
            .split(':')
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_owned)
            .collect();
        if !parsed.is_empty() {
            return parsed;
        }
    }
    vec!["AmeDE".into(), "Wayfire".into()]
}

fn default_app_dirs() -> Vec<PathBuf> {
    let mut dirs = Vec::new();
    if let Some(data_home) = env::var_os("XDG_DATA_HOME").filter(|v| !v.is_empty()) {
        dirs.push(PathBuf::from(data_home).join("applications"));
    } else if let Some(home) = env::var_os("HOME").filter(|v| !v.is_empty()) {
        dirs.push(PathBuf::from(home).join(".local/share/applications"));
    }

    let data_dirs = env::var_os("XDG_DATA_DIRS")
        .filter(|v| !v.is_empty())
        .unwrap_or_else(|| "/usr/local/share:/usr/share".into());
    for entry in env::split_paths(&data_dirs) {
        if !entry.as_os_str().is_empty() {
            dirs.push(entry.join("applications"));
        }
    }
    dirs
}

fn preferred_lang() -> Option<String> {
    for key in ["LC_ALL", "LC_MESSAGES", "LANG"] {
        if let Ok(val) = env::var(key) {
            let trimmed = val.trim();
            if !trimmed.is_empty() && trimmed != "C" && trimmed != "POSIX" {
                let base = trimmed.split(['.', '@']).next().unwrap_or_default().trim();
                if !base.is_empty() {
                    return Some(base.to_owned());
                }
            }
        }
    }
    None
}

#[cfg(test)]
pub fn discover_apps_in(dirs: &[PathBuf], lang: Option<&str>) -> Vec<DesktopApp> {
    let desktops = vec!["AmeDE".to_owned(), "Wayfire".to_owned()];
    discover_apps_in_desktops(dirs, lang, &desktops)
}

pub fn discover_apps_in_desktops(
    dirs: &[PathBuf],
    lang: Option<&str>,
    current_desktops: &[String],
) -> Vec<DesktopApp> {
    let mut seen_ids = HashSet::new();
    let mut apps = Vec::new();

    for dir in dirs {
        let Ok(entries) = fs::read_dir(dir) else {
            continue;
        };
        let mut paths: Vec<PathBuf> = entries
            .flatten()
            .map(|e| e.path())
            .filter(|p| p.extension().and_then(|e| e.to_str()) == Some("desktop"))
            .collect();
        paths.sort();

        for path in paths {
            let Some(id) = path.file_name().and_then(|n| n.to_str()).map(str::to_owned) else {
                continue;
            };
            if !seen_ids.insert(id.clone()) {
                continue;
            }
            // Skip own session/foot duplicates already present in dock chrome.
            if matches!(
                id.as_str(),
                "amede.desktop" | "foot.desktop" | "footclient.desktop"
            ) {
                continue;
            }
            let Ok(meta) = fs::metadata(&path) else {
                continue;
            };
            if !meta.is_file() || meta.len() > MAX_DESKTOP_FILE_BYTES {
                continue;
            }
            let Ok(content) = fs::read_to_string(&path) else {
                continue;
            };
            let location = path.to_string_lossy();
            if let Some(app) =
                parse_desktop_entry_for(&id, &location, &content, lang, current_desktops)
            {
                apps.push(app);
            }
        }
    }

    apps.sort_by(|a, b| {
        a.name
            .to_lowercase()
            .cmp(&b.name.to_lowercase())
            .then(a.id.cmp(&b.id))
    });
    apps.truncate(MAX_LAUNCHER_APPS);
    apps
}

#[cfg(test)]
pub fn parse_desktop_entry(id: &str, content: &str, lang: Option<&str>) -> Option<DesktopApp> {
    let desktops = vec!["AmeDE".to_owned(), "Wayfire".to_owned()];
    parse_desktop_entry_for(id, id, content, lang, &desktops)
}

pub fn parse_desktop_entry_for(
    id: &str,
    desktop_location: &str,
    content: &str,
    lang: Option<&str>,
    current_desktops: &[String],
) -> Option<DesktopApp> {
    let mut in_entry = false;
    let mut entry_type: Option<&str> = None;
    let mut name_default: Option<String> = None;
    let mut name_lang: Option<String> = None;
    let mut name_full_locale: Option<String> = None;
    let mut icon: Option<&str> = None;
    let mut exec_raw: Option<&str> = None;
    let mut try_exec: Option<&str> = None;
    let mut only_show_in: Option<&str> = None;
    let mut not_show_in: Option<&str> = None;
    let mut hidden = false;
    let mut no_display = false;
    let mut terminal = false;

    let short_lang = lang.and_then(|l| l.split('_').next());

    for raw in content.lines() {
        let line = raw.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        if line.starts_with('[') && line.ends_with(']') {
            in_entry = line == "[Desktop Entry]";
            continue;
        }
        if !in_entry {
            continue;
        }
        let Some((key, val)) = line.split_once('=') else {
            continue;
        };
        let key = key.trim();
        let val = val.trim();
        match key {
            "Type" => entry_type = Some(val),
            "Name" => name_default = sanitize_name(val),
            "Icon" => {
                icon = (!val.is_empty() && !val.chars().any(char::is_control)).then_some(val);
            }
            "Exec" => exec_raw = Some(val),
            "TryExec" => try_exec = Some(val),
            "OnlyShowIn" => only_show_in = Some(val),
            "NotShowIn" => not_show_in = Some(val),
            "Hidden" => hidden = val.eq_ignore_ascii_case("true"),
            "NoDisplay" => no_display = val.eq_ignore_ascii_case("true"),
            "Terminal" => terminal = val.eq_ignore_ascii_case("true"),
            _ if key.starts_with("Name[") && key.ends_with(']') => {
                let loc = &key[5..key.len() - 1];
                if lang == Some(loc) {
                    name_full_locale = sanitize_name(val);
                } else if short_lang == Some(loc) {
                    name_lang = sanitize_name(val);
                }
            }
            _ => {}
        }
    }

    if entry_type != Some("Application") || hidden || no_display {
        return None;
    }
    if let Some(list) = only_show_in {
        let entries: Vec<&str> = list
            .split(';')
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .collect();
        if !entries.is_empty()
            && !entries
                .iter()
                .any(|want| current_desktops.iter().any(|cur| cur == want))
        {
            return None;
        }
    }
    if let Some(list) = not_show_in {
        if list
            .split(';')
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .any(|deny| current_desktops.iter().any(|cur| cur == deny))
        {
            return None;
        }
    }
    if let Some(probe) = try_exec.filter(|s| !s.is_empty()) {
        if !executable_exists(probe) {
            return None;
        }
    }

    let name = name_full_locale.or(name_lang).or(name_default)?;
    let exec = parse_exec_line(exec_raw?, &name, icon, desktop_location)?;
    Some(DesktopApp {
        id: id.to_owned(),
        name,
        exec,
        terminal,
    })
}

fn sanitize_name(raw: &str) -> Option<String> {
    let cleaned: String = raw
        .chars()
        .map(|c| if c.is_control() { ' ' } else { c })
        .collect::<String>()
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ");
    (!cleaned.is_empty()).then_some(cleaned)
}

fn is_executable_file(path: &Path) -> bool {
    let Ok(meta) = fs::metadata(path) else {
        return false;
    };
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        meta.is_file() && meta.permissions().mode() & 0o111 != 0
    }
    #[cfg(not(unix))]
    {
        meta.is_file()
    }
}

fn executable_exists(name: &str) -> bool {
    let path = Path::new(name);
    if path.components().count() > 1 {
        return is_executable_file(path);
    }
    env::var_os("PATH").is_some_and(|paths| {
        env::split_paths(&paths).any(|dir| is_executable_file(&dir.join(name)))
    })
}

/// Tokenize a Freedesktop `Exec=` value without invoking a shell. Expands
/// metadata codes (`%c`, `%k`, `%i`) per the Desktop Entry Specification and
/// removes file/URL codes (`%f`, `%F`, `%u`, `%U`, etc.) on plain launches.
pub fn parse_exec_line(
    raw: &str,
    app_name: &str,
    icon: Option<&str>,
    desktop_location: &str,
) -> Option<Vec<String>> {
    if raw.chars().any(char::is_control) {
        return None;
    }
    let mut tokens = Vec::new();
    let mut current = String::new();
    let mut in_quotes = false;
    let mut chars = raw.chars().peekable();

    while let Some(ch) = chars.next() {
        if in_quotes {
            match ch {
                '"' => in_quotes = false,
                '\\' => current.push(chars.next()?),
                _ => current.push(ch),
            }
        } else {
            match ch {
                '"' => in_quotes = true,
                '\\' => current.push(chars.next()?),
                c if c.is_ascii_whitespace() => {
                    if !current.is_empty() {
                        tokens.push(std::mem::take(&mut current));
                    }
                }
                _ => current.push(ch),
            }
        }
    }
    if in_quotes {
        return None;
    }
    if !current.is_empty() {
        tokens.push(current);
    }

    let mut cleaned = Vec::with_capacity(tokens.len());
    for (idx, tok) in tokens.into_iter().enumerate() {
        if idx > 0 {
            if tok == "%i" {
                if let Some(icon_name) = icon {
                    cleaned.push("--icon".into());
                    cleaned.push(icon_name.to_owned());
                }
                continue;
            }
            if is_file_field_code(&tok) {
                continue;
            }
        }
        let expanded = expand_percent(&tok, app_name, desktop_location);
        if !expanded.is_empty() {
            cleaned.push(expanded);
        }
    }
    (!cleaned.is_empty()).then_some(cleaned)
}

fn is_file_field_code(tok: &str) -> bool {
    matches!(
        tok,
        "%f" | "%F" | "%u" | "%U" | "%d" | "%D" | "%n" | "%N" | "%v" | "%m"
    )
}

fn expand_percent(tok: &str, app_name: &str, desktop_location: &str) -> String {
    let mut out = String::with_capacity(tok.len());
    let mut chars = tok.chars().peekable();
    while let Some(ch) = chars.next() {
        if ch == '%' {
            match chars.peek().copied() {
                Some('%') => {
                    chars.next();
                    out.push('%');
                }
                Some('c') => {
                    chars.next();
                    out.push_str(app_name);
                }
                Some('k') => {
                    chars.next();
                    out.push_str(desktop_location);
                }
                Some('f' | 'F' | 'u' | 'U' | 'd' | 'D' | 'n' | 'N' | 'i' | 'v' | 'm') => {
                    chars.next();
                }
                _ => out.push('%'),
            }
        } else {
            out.push(ch);
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::{SystemTime, UNIX_EPOCH};

    #[test]
    fn parses_localized_desktop_entry_and_strips_field_codes() {
        let content = "\
[Desktop Entry]
Type=Application
Name=Web Browser
Name[ru]=Браузер Firefox
Exec=/usr/local/bin/firefox --new-window %u
Terminal=false

[Desktop Action new-private-window]
Name=Private
Exec=firefox --private-window
";
        let app = parse_desktop_entry("firefox.desktop", content, Some("ru_RU")).unwrap();
        assert_eq!(app.name, "Браузер Firefox");
        assert_eq!(app.exec, vec!["/usr/local/bin/firefox", "--new-window"]);
        assert!(!app.terminal);
    }

    #[test]
    fn skips_hidden_nodisplay_desktop_filtered_and_non_application_entries() {
        for bad in [
            "[Desktop Entry]\nType=Link\nName=Docs\nExec=firefox\n",
            "[Desktop Entry]\nType=Application\nName=Hidden\nExec=sh\nHidden=true\n",
            "[Desktop Entry]\nType=Application\nName=Helper\nExec=sh\nNoDisplay=true\n",
            "[Desktop Entry]\nType=Application\nName=GnomeOnly\nOnlyShowIn=GNOME;KDE;\nExec=gnome-tool\n",
            "[Desktop Entry]\nType=Application\nName=NotAme\nNotShowIn=AmeDE;XFCE;\nExec=other-tool\n",
            "[Desktop Entry]\nType=Application\nName=Missing\nTryExec=/nonexistent/ameos-bin\nExec=sh\n",
        ] {
            assert_eq!(parse_desktop_entry("bad.desktop", bad, None), None, "{bad}");
        }
        let matching =
            "[Desktop Entry]\nType=Application\nName=Wayfire Tool\nOnlyShowIn=Wayfire;Sway;\nExec=wf-tool\n";
        assert_eq!(
            parse_desktop_entry("wf.desktop", matching, None)
                .unwrap()
                .name,
            "Wayfire Tool"
        );
    }

    #[test]
    fn exec_parser_expands_metadata_codes_and_rejects_unterminated() {
        assert_eq!(
            parse_exec_line(
                r#"viewer --title %c --open %k %i --pct=100%% "FOO=bar baz" %F"#,
                "My Viewer",
                Some("viewer-icon"),
                "/usr/local/share/applications/viewer.desktop",
            ),
            Some(vec![
                "viewer".into(),
                "--title".into(),
                "My Viewer".into(),
                "--open".into(),
                "/usr/local/share/applications/viewer.desktop".into(),
                "--icon".into(),
                "viewer-icon".into(),
                "--pct=100%".into(),
                "FOO=bar baz".into(),
            ])
        );
        // %i expands to nothing when Icon is absent
        assert_eq!(
            parse_exec_line("viewer %i --ok", "Viewer", None, "viewer.desktop"),
            Some(vec!["viewer".into(), "--ok".into()])
        );
        assert_eq!(
            parse_exec_line("\"unterminated", "App", None, "a.desktop"),
            None
        );
        assert_eq!(parse_exec_line("bad\ncmd", "App", None, "a.desktop"), None);
    }

    #[test]
    fn discovery_respects_override_order_and_masks_hidden_entries() {
        let base = env::temp_dir().join(format!(
            "amede-apps-test-{}-{}",
            std::process::id(),
            SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        let user_dir = base.join("user");
        let sys_dir = base.join("sys");
        fs::create_dir_all(&user_dir).unwrap();
        fs::create_dir_all(&sys_dir).unwrap();

        fs::write(
            sys_dir.join("alpha.desktop"),
            "[Desktop Entry]\nType=Application\nName=System Alpha\nExec=alpha\n",
        )
        .unwrap();
        fs::write(
            user_dir.join("alpha.desktop"),
            "[Desktop Entry]\nType=Application\nName=User Alpha\nExec=alpha --user\n",
        )
        .unwrap();
        fs::write(
            sys_dir.join("masked.desktop"),
            "[Desktop Entry]\nType=Application\nName=Masked\nExec=masked\n",
        )
        .unwrap();
        fs::write(
            user_dir.join("masked.desktop"),
            "[Desktop Entry]\nType=Application\nName=Masked\nExec=masked\nNoDisplay=true\n",
        )
        .unwrap();
        fs::write(
            sys_dir.join("amede.desktop"),
            "[Desktop Entry]\nType=Application\nName=AmeDE\nExec=amede\n",
        )
        .unwrap();

        let apps = discover_apps_in(&[user_dir, sys_dir], Some("ru_RU"));
        assert_eq!(apps.len(), 1);
        assert_eq!(apps[0].name, "User Alpha");
        assert_eq!(apps[0].exec, vec!["alpha", "--user"]);

        let _ = fs::remove_dir_all(&base);
    }

    #[cfg(unix)]
    #[test]
    fn try_exec_requires_executable_permission_on_unix() {
        use std::os::unix::fs::PermissionsExt;
        let base = env::temp_dir().join(format!(
            "amede-tryexec-test-{}-{}",
            std::process::id(),
            SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        fs::create_dir_all(&base).unwrap();
        let non_exec = base.join("tool");
        fs::write(&non_exec, "#!/bin/sh\nexit 0\n").unwrap();
        fs::set_permissions(&non_exec, fs::Permissions::from_mode(0o644)).unwrap();
        assert!(!executable_exists(non_exec.to_str().unwrap()));

        fs::set_permissions(&non_exec, fs::Permissions::from_mode(0o755)).unwrap();
        assert!(executable_exists(non_exec.to_str().unwrap()));

        let _ = fs::remove_dir_all(&base);
    }
}
