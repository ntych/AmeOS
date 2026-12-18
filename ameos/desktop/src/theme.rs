// SPDX-License-Identifier: BSD-2-Clause
//! Unified AmeOS theme tokens loaded from `ameos/themes/*.theme` and
//! deterministic configuration renderers for `foot` and `Wayfire`.

use ame_gfx::Color;
use std::sync::OnceLock;

const AMATERASU_SPEC: &str = include_str!("../../themes/amaterasu.theme");
const SAKURA_SPEC: &str = include_str!("../../themes/sakura.theme");
const OLED_SPEC: &str = include_str!("../../themes/oled.theme");

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Theme {
    Amaterasu,
    Sakura,
    Oled,
}

impl Theme {
    pub const ALL: [Self; 3] = [Self::Amaterasu, Self::Sakura, Self::Oled];

    pub fn parse(name: &str) -> Option<Self> {
        let trimmed = name.trim();
        Self::ALL.into_iter().find(|theme| {
            theme.id().eq_ignore_ascii_case(trimmed) || theme.name().eq_ignore_ascii_case(trimmed)
        })
    }

    pub fn id(self) -> &'static str {
        match self {
            Self::Amaterasu => "amaterasu",
            Self::Sakura => "sakura",
            Self::Oled => "oled",
        }
    }

    pub fn name(self) -> &'static str {
        match self {
            Self::Amaterasu => "Amaterasu",
            Self::Sakura => "Sakura",
            Self::Oled => "OLED",
        }
    }

    pub fn palette(self) -> &'static ThemePalette {
        static AMATERASU: OnceLock<ThemePalette> = OnceLock::new();
        static SAKURA: OnceLock<ThemePalette> = OnceLock::new();
        static OLED: OnceLock<ThemePalette> = OnceLock::new();

        match self {
            Self::Amaterasu => AMATERASU.get_or_init(|| {
                parse_theme_spec(AMATERASU_SPEC).expect("valid embedded amaterasu.theme")
            }),
            Self::Sakura => SAKURA.get_or_init(|| {
                parse_theme_spec(SAKURA_SPEC).expect("valid embedded sakura.theme")
            }),
            Self::Oled => {
                OLED.get_or_init(|| parse_theme_spec(OLED_SPEC).expect("valid embedded oled.theme"))
            }
        }
    }

    pub fn accent(self) -> Color {
        self.palette().accent
    }
}

#[allow(dead_code)]
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ThemePalette {
    // Metadata
    pub id: String,
    pub name: String,
    pub oled_protection: bool,

    // Core UI surfaces & text
    pub bg: Color,
    pub surface: Color,
    pub surface_alt: Color,
    pub surface_hover: Color,
    pub surface_elevated: Color,
    pub icon_bg: Color,
    pub logo_inner: Color,
    pub border: Color,
    pub fg: Color,
    pub muted: Color,
    pub accent: Color,
    pub accent_soft: Color,

    // Semantic states
    pub ok: Color,
    pub warn: Color,
    pub danger: Color,
    pub danger_soft: Color,
    pub danger_text: Color,

    // Lock screen & OLED dim tokens
    pub lock_veil: Color,
    pub lock_card: Color,
    pub oled_dim_fg: Color,
    pub oled_dim_sub: Color,

    // Typography & spacing
    pub font_sans: String,
    pub font_mono: String,
    pub font_size_ui: u16,
    pub font_size_mono: u16,
    pub radius_panel: i32,
    pub radius_card: i32,
    pub radius_control: i32,
    pub spacing_unit: i32,

    // Procedural wallpaper
    pub wallpaper_sky: Color,
    pub wallpaper_horizon: Color,
    pub wallpaper_sun: Color,
    pub wallpaper_ridges: [Color; 4],

    // Terminal (foot)
    pub term_alpha: String,
    pub term_bg: Color,
    pub term_fg: Color,
    pub term_cursor_fg: Color,
    pub term_cursor_bg: Color,
    pub term_selection_fg: Color,
    pub term_selection_bg: Color,
    pub term_regular: [Color; 8],
    pub term_bright: [Color; 8],

    // Wayfire compositor
    pub wf_bg_color: Color,
    pub wf_active_color: Color,
    pub wf_inactive_color: Color,
    pub wf_border_size: u16,
}

/// Parses `#RRGGBB` or `#RRGGBBAA` into an `ame_gfx::Color`.
pub fn parse_hex_color(raw: &str) -> Result<Color, String> {
    let hex_str = raw
        .trim()
        .strip_prefix('#')
        .ok_or_else(|| format!("color must start with '#': {raw}"))?;
    if !hex_str.bytes().all(|b| b.is_ascii_hexdigit()) {
        return Err(format!("invalid hex digits in color: {raw}"));
    }
    match hex_str.len() {
        6 => {
            let r = u8::from_str_radix(&hex_str[0..2], 16).map_err(|e| e.to_string())?;
            let g = u8::from_str_radix(&hex_str[2..4], 16).map_err(|e| e.to_string())?;
            let b = u8::from_str_radix(&hex_str[4..6], 16).map_err(|e| e.to_string())?;
            Ok(Color::rgb(r, g, b))
        }
        8 => {
            let r = u8::from_str_radix(&hex_str[0..2], 16).map_err(|e| e.to_string())?;
            let g = u8::from_str_radix(&hex_str[2..4], 16).map_err(|e| e.to_string())?;
            let b = u8::from_str_radix(&hex_str[4..6], 16).map_err(|e| e.to_string())?;
            let a = u8::from_str_radix(&hex_str[6..8], 16).map_err(|e| e.to_string())?;
            Ok(Color::rgba(r, g, b, a))
        }
        _ => Err(format!("color must be #RRGGBB or #RRGGBBAA: {raw}")),
    }
}

/// Formats a color as lowercase 6-digit hex `rrggbb` (without `#`) for `foot.ini`.
pub fn format_hex_rrggbb(color: Color) -> String {
    format!("{:02x}{:02x}{:02x}", color.r, color.g, color.b)
}

/// Formats a color as Wayfire's space-separated RGBA floats (`0.000..1.000`)
/// using deterministic integer rounding `(v * 1000 + 127) / 255`.
pub fn format_wayfire_rgba(color: Color) -> String {
    fn channel(v: u8) -> String {
        let scaled = (u32::from(v) * 1000 + 127) / 255;
        format!("{}.{:03}", scaled / 1000, scaled % 1000)
    }
    format!(
        "{} {} {} {}",
        channel(color.r),
        channel(color.g),
        channel(color.b),
        channel(color.a)
    )
}

pub fn parse_theme_spec(spec: &str) -> Result<ThemePalette, String> {
    let mut entries = std::collections::BTreeMap::<String, String>::new();
    for (idx, raw_line) in spec.lines().enumerate() {
        let line = raw_line.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        let Some((key, value)) = line.split_once('=') else {
            return Err(format!("line {}: expected key=value", idx + 1));
        };
        let key = key.trim();
        let value = value.trim();
        if key.is_empty() {
            return Err(format!("line {}: empty key", idx + 1));
        }
        if value.chars().any(|c| c.is_control()) {
            return Err(format!("line {}: control characters not allowed", idx + 1));
        }
        entries.insert(key.to_owned(), value.to_owned());
    }

    let req = |k: &str| -> Result<&str, String> {
        entries
            .get(k)
            .map(String::as_str)
            .filter(|v| !v.is_empty())
            .ok_or_else(|| format!("missing theme token: {k}"))
    };
    let color = |k: &str| -> Result<Color, String> {
        parse_hex_color(req(k)?).map_err(|e| format!("{k}: {e}"))
    };
    let parse_u16 = |k: &str| -> Result<u16, String> {
        req(k)?
            .parse::<u16>()
            .map_err(|e| format!("{k}: invalid integer: {e}"))
    };
    let parse_i32 = |k: &str| -> Result<i32, String> {
        req(k)?
            .parse::<i32>()
            .map_err(|e| format!("{k}: invalid integer: {e}"))
    };
    let parse_bool = |k: &str| -> Result<bool, String> {
        match req(k)? {
            "true" => Ok(true),
            "false" => Ok(false),
            other => Err(format!("{k}: expected true or false, got {other}")),
        }
    };

    let id = req("id")?.to_owned();
    if !id
        .bytes()
        .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-' || b == b'_')
    {
        return Err(format!("id: invalid theme identifier: {id}"));
    }

    let term_alpha = req("term_alpha")?.to_owned();
    let alpha_val = term_alpha
        .parse::<f32>()
        .map_err(|e| format!("term_alpha: invalid float: {e}"))?;
    if !(0.0..=1.0).contains(&alpha_val) {
        return Err(format!("term_alpha must be within 0.0..=1.0: {term_alpha}"));
    }

    Ok(ThemePalette {
        id,
        name: req("name")?.to_owned(),
        oled_protection: parse_bool("oled_protection")?,

        bg: color("bg")?,
        surface: color("surface")?,
        surface_alt: color("surface_alt")?,
        surface_hover: color("surface_hover")?,
        surface_elevated: color("surface_elevated")?,
        icon_bg: color("icon_bg")?,
        logo_inner: color("logo_inner")?,
        border: color("border")?,
        fg: color("fg")?,
        muted: color("muted")?,
        accent: color("accent")?,
        accent_soft: color("accent_soft")?,

        ok: color("ok")?,
        warn: color("warn")?,
        danger: color("danger")?,
        danger_soft: color("danger_soft")?,
        danger_text: color("danger_text")?,

        lock_veil: color("lock_veil")?,
        lock_card: color("lock_card")?,
        oled_dim_fg: color("oled_dim_fg")?,
        oled_dim_sub: color("oled_dim_sub")?,

        font_sans: req("font_sans")?.to_owned(),
        font_mono: req("font_mono")?.to_owned(),
        font_size_ui: parse_u16("font_size_ui")?,
        font_size_mono: parse_u16("font_size_mono")?,
        radius_panel: parse_i32("radius_panel")?,
        radius_card: parse_i32("radius_card")?,
        radius_control: parse_i32("radius_control")?,
        spacing_unit: parse_i32("spacing_unit")?,

        wallpaper_sky: color("wallpaper_sky")?,
        wallpaper_horizon: color("wallpaper_horizon")?,
        wallpaper_sun: color("wallpaper_sun")?,
        wallpaper_ridges: [
            color("wallpaper_ridge_1")?,
            color("wallpaper_ridge_2")?,
            color("wallpaper_ridge_3")?,
            color("wallpaper_ridge_4")?,
        ],

        term_alpha,
        term_bg: color("term_bg")?,
        term_fg: color("term_fg")?,
        term_cursor_fg: color("term_cursor_fg")?,
        term_cursor_bg: color("term_cursor_bg")?,
        term_selection_fg: color("term_selection_fg")?,
        term_selection_bg: color("term_selection_bg")?,
        term_regular: [
            color("term_regular0")?,
            color("term_regular1")?,
            color("term_regular2")?,
            color("term_regular3")?,
            color("term_regular4")?,
            color("term_regular5")?,
            color("term_regular6")?,
            color("term_regular7")?,
        ],
        term_bright: [
            color("term_bright0")?,
            color("term_bright1")?,
            color("term_bright2")?,
            color("term_bright3")?,
            color("term_bright4")?,
            color("term_bright5")?,
            color("term_bright6")?,
            color("term_bright7")?,
        ],

        wf_bg_color: color("wf_bg_color")?,
        wf_active_color: color("wf_active_color")?,
        wf_inactive_color: color("wf_inactive_color")?,
        wf_border_size: parse_u16("wf_border_size")?,
    })
}

/// Renders a standalone `foot` theme include file (`~/.config/foot/ameos-theme.ini`)
/// compatible with `foot` 1.26+ (`[colors-dark]` + `cursor=`).
pub fn render_foot_theme(p: &ThemePalette) -> String {
    let mut out = String::with_capacity(640);
    out.push_str("# Generated automatically by AmeOS theme sync — do not edit manually.\n");
    out.push_str(&format!("# Theme: {} ({})\n\n", p.name, p.id));
    out.push_str("[main]\n");
    out.push_str(&format!("font={}:size={}\n", p.font_mono, p.font_size_mono));
    out.push_str("initial-color-theme=dark\n\n");
    out.push_str("[colors-dark]\n");
    out.push_str(&format!("alpha={}\n", p.term_alpha));
    out.push_str(&format!("background={}\n", format_hex_rrggbb(p.term_bg)));
    out.push_str(&format!("foreground={}\n", format_hex_rrggbb(p.term_fg)));
    out.push_str(&format!(
        "cursor={} {}\n",
        format_hex_rrggbb(p.term_cursor_fg),
        format_hex_rrggbb(p.term_cursor_bg)
    ));
    out.push_str(&format!(
        "selection-foreground={}\n",
        format_hex_rrggbb(p.term_selection_fg)
    ));
    out.push_str(&format!(
        "selection-background={}\n",
        format_hex_rrggbb(p.term_selection_bg)
    ));
    for (idx, c) in p.term_regular.iter().enumerate() {
        out.push_str(&format!("regular{idx}={}\n", format_hex_rrggbb(*c)));
    }
    for (idx, c) in p.term_bright.iter().enumerate() {
        out.push_str(&format!("bright{idx}={}\n", format_hex_rrggbb(*c)));
    }
    out
}

/// Renders a minimal default `foot.ini` referencing the synced theme file.
pub fn render_foot_bootstrap(include_path: &str) -> Result<String, String> {
    if include_path.is_empty() || include_path.contains(['\n', '\r']) {
        return Err("invalid foot include path".to_owned());
    }
    Ok(format!(
        "# AmeOS default foot configuration.\n\
         # Customize freely; keep the include line for automatic AmeDE theme sync.\n\n\
         [main]\n\
         include={include_path}\n"
    ))
}

/// Renders a standalone Wayfire theme fragment (`~/.config/wayfire/ameos-theme.ini`).
pub fn render_wayfire_theme_fragment(p: &ThemePalette) -> String {
    format!(
        "# Generated automatically by AmeOS theme sync — do not edit manually.\n\
         # Theme: {} ({})\n\n\
         [core]\n\
         background_color = {}\n\n\
         [decoration]\n\
         active_color = {}\n\
         inactive_color = {}\n\
         border_size = {}\n",
        p.name,
        p.id,
        format_wayfire_rgba(p.wf_bg_color),
        format_wayfire_rgba(p.wf_active_color),
        format_wayfire_rgba(p.wf_inactive_color),
        p.wf_border_size
    )
}

/// Parses a Wayfire section header, ignoring trailing inline `#` comments.
fn parse_wayfire_section(line: &str) -> Option<String> {
    let uncommented = line.split('#').next().unwrap_or(line).trim();
    if uncommented.starts_with('[') && uncommented.ends_with(']') && uncommented.len() >= 2 {
        let inner = &uncommented[1..uncommented.len() - 1];
        if !inner.contains(']') {
            return Some(inner.trim().to_ascii_lowercase());
        }
    }
    None
}

/// Preserves an inline comment suffix (`[ \t]+[#;].*$`) from an assignment line.
fn inline_comment_suffix(line: &str) -> &str {
    let Some(eq) = line.find('=') else {
        return "";
    };
    let rest = &line[eq + 1..];
    let bytes = rest.as_bytes();
    for (idx, &b) in bytes.iter().enumerate() {
        if (b == b'#' || b == b';')
            && idx > 0
            && (bytes[idx - 1] == b' ' || bytes[idx - 1] == b'\t')
        {
            let mut start = idx - 1;
            while start > 0 && (bytes[start - 1] == b' ' || bytes[start - 1] == b'\t') {
                start -= 1;
            }
            return &rest[start..];
        }
    }
    ""
}

/// Surgically updates only AmeOS theme keys (`[core].background_color` and
/// `[decoration].{active_color,inactive_color,border_size}`) inside an existing
/// `wayfire.ini`, preserving all user sections, comments, and formatting.
pub fn update_wayfire_ini(existing: &str, p: &ThemePalette) -> String {
    let bg_line = format!("background_color = {}", format_wayfire_rgba(p.wf_bg_color));
    let active_line = format!("active_color = {}", format_wayfire_rgba(p.wf_active_color));
    let inactive_line = format!(
        "inactive_color = {}",
        format_wayfire_rgba(p.wf_inactive_color)
    );
    let border_line = format!("border_size = {}", p.wf_border_size);

    let mut out: Vec<String> = Vec::new();
    let mut section = String::new();
    let mut saw_core = false;
    let mut saw_decoration = false;
    let mut wrote_bg = false;
    let mut wrote_active = false;
    let mut wrote_inactive = false;
    let mut wrote_border = false;

    let flush_section = |sec: &str,
                         out: &mut Vec<String>,
                         wrote_bg: &mut bool,
                         wrote_active: &mut bool,
                         wrote_inactive: &mut bool,
                         wrote_border: &mut bool| {
        let mut to_insert: Vec<String> = Vec::new();
        if sec == "core" && !*wrote_bg {
            to_insert.push(bg_line.clone());
            *wrote_bg = true;
        } else if sec == "decoration" {
            if !*wrote_active {
                to_insert.push(active_line.clone());
                *wrote_active = true;
            }
            if !*wrote_inactive {
                to_insert.push(inactive_line.clone());
                *wrote_inactive = true;
            }
            if !*wrote_border {
                to_insert.push(border_line.clone());
                *wrote_border = true;
            }
        }
        if to_insert.is_empty() {
            return;
        }
        // Insert before trailing blank lines so inter-section spacing is preserved.
        let mut trailing_blanks = Vec::new();
        while out.last().is_some_and(|l| l.trim().is_empty()) {
            trailing_blanks.push(out.pop().unwrap());
        }
        out.extend(to_insert);
        trailing_blanks.reverse();
        out.extend(trailing_blanks);
    };

    for raw_line in existing.lines() {
        let line = raw_line.trim_end_matches('\r');
        let trimmed = line.trim();
        if let Some(next_sec) = parse_wayfire_section(line) {
            flush_section(
                &section,
                &mut out,
                &mut wrote_bg,
                &mut wrote_active,
                &mut wrote_inactive,
                &mut wrote_border,
            );
            section = next_sec;
            if section == "core" {
                saw_core = true;
            } else if section == "decoration" {
                saw_decoration = true;
            }
            out.push(line.to_owned());
            continue;
        }

        if !trimmed.starts_with('#') && !trimmed.starts_with(';') {
            if let Some((k, _)) = line.split_once('=') {
                let key = k.trim();
                let suffix = inline_comment_suffix(line);
                if section == "core" && key == "background_color" {
                    out.push(format!("{bg_line}{suffix}"));
                    wrote_bg = true;
                    continue;
                }
                if section == "decoration" {
                    if key == "active_color" {
                        out.push(format!("{active_line}{suffix}"));
                        wrote_active = true;
                        continue;
                    }
                    if key == "inactive_color" {
                        out.push(format!("{inactive_line}{suffix}"));
                        wrote_inactive = true;
                        continue;
                    }
                    if key == "border_size" {
                        out.push(format!("{border_line}{suffix}"));
                        wrote_border = true;
                        continue;
                    }
                }
            }
        }

        out.push(line.to_owned());
    }

    flush_section(
        &section,
        &mut out,
        &mut wrote_bg,
        &mut wrote_active,
        &mut wrote_inactive,
        &mut wrote_border,
    );

    if !saw_core {
        if !out.is_empty() && !out.last().unwrap().trim().is_empty() {
            out.push(String::new());
        }
        out.push("[core]".to_owned());
        out.push(bg_line);
    }
    if !saw_decoration {
        if !out.is_empty() && !out.last().unwrap().trim().is_empty() {
            out.push(String::new());
        }
        out.push("[decoration]".to_owned());
        out.push(active_line);
        out.push(inactive_line);
        out.push(border_line);
    }

    let mut result = out.join("\n");
    if !result.ends_with('\n') {
        result.push('\n');
    }
    result
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn embedded_themes_parse_and_match_identities() {
        for theme in Theme::ALL {
            let p = theme.palette();
            assert_eq!(p.id, theme.id());
            assert_eq!(p.name, theme.name());
            assert_eq!(p.oled_protection, theme == Theme::Oled);
            assert_eq!(Theme::parse(&p.id), Some(theme));
            assert_eq!(Theme::parse(&p.name), Some(theme));
        }
        assert_eq!(Theme::Oled.palette().bg, Color::rgb(0, 0, 0));
        assert_eq!(Theme::Oled.palette().term_bg, Color::rgb(0, 0, 0));
        assert_eq!(Theme::Oled.palette().term_alpha, "1.00");
        assert_eq!(Theme::Oled.palette().wf_border_size, 1);
    }

    #[test]
    fn parse_hex_color_handles_rgb_and_rgba() {
        assert_eq!(parse_hex_color("#100f23").unwrap(), Color::rgb(16, 15, 35));
        assert_eq!(
            parse_hex_color("#120e1ce0").unwrap(),
            Color::rgba(18, 14, 28, 224)
        );
        assert!(parse_hex_color("100f23").is_err());
        assert!(parse_hex_color("#12345").is_err());
        assert!(parse_hex_color("#gggggg").is_err());
    }

    #[test]
    fn format_wayfire_rgba_uses_deterministic_rounding() {
        assert_eq!(
            format_wayfire_rgba(Color::rgba(16, 15, 35, 255)),
            "0.063 0.059 0.137 1.000"
        );
        assert_eq!(
            format_wayfire_rgba(Color::rgba(0, 0, 0, 255)),
            "0.000 0.000 0.000 1.000"
        );
        assert_eq!(
            format_wayfire_rgba(Color::rgba(190, 165, 255, 255)),
            "0.745 0.647 1.000 1.000"
        );
    }

    #[test]
    fn render_foot_theme_contains_expected_sections_and_colors() {
        let out = render_foot_theme(Theme::Sakura.palette());
        assert!(out.contains("[main]\nfont=DejaVu Sans Mono:size=11\ninitial-color-theme=dark"));
        assert!(out.contains("[colors-dark]\nalpha=0.94\nbackground=1d1122\nforeground=fff3f7"));
        assert!(out.contains("cursor=1d1122 ffb1c8\n"));
        assert!(out.contains("regular0=2c1a33\n"));
        assert!(out.contains("bright7=ffffff\n"));
    }

    #[test]
    fn update_wayfire_ini_preserves_user_settings_and_is_idempotent() {
        let input = "\
# User Wayfire config
[core]
plugins = autostart move resize decoration
xwayland = true

[input]
kb_layout = us,ru

[decoration]
title_height = 24
font = DejaVu Sans
active_color = 0.100 0.100 0.100 1.000

[autostart]
amede = amede
";
        let once = update_wayfire_ini(input, Theme::Sakura.palette());
        assert!(once.contains("# User Wayfire config"));
        assert!(once.contains("plugins = autostart move resize decoration"));
        assert!(once.contains("kb_layout = us,ru"));
        assert!(once.contains("title_height = 24"));
        assert!(once.contains("font = DejaVu Sans"));
        assert!(once.contains("amede = amede"));
        assert!(once.contains("background_color = 0.129 0.075 0.157 1.000"));
        assert!(once.contains("active_color = 1.000 0.694 0.784 1.000"));
        assert!(once.contains("inactive_color = 0.302 0.173 0.282 1.000"));
        assert!(once.contains("border_size = 2"));

        let twice = update_wayfire_ini(&once, Theme::Sakura.palette());
        assert_eq!(once, twice);
    }

    #[test]
    fn update_wayfire_ini_appends_missing_decoration_section_without_title_height() {
        let input = "[core]\nplugins = autostart\n\n[input] # keyboard\nkb_layout = us\n";
        let updated = update_wayfire_ini(input, Theme::Oled.palette());
        assert!(updated.contains("plugins = autostart\nbackground_color = 0.000 0.000 0.000 1.000\n\n[input] # keyboard\n"));
        assert!(updated.contains("[decoration]\nactive_color = "));
        assert!(!updated.contains("title_height"));
        assert!(updated.contains("border_size = 1\n"));
    }

    #[test]
    fn update_wayfire_ini_updates_duplicate_keys_and_preserves_inline_comments() {
        let input = "\
[core]
  background_color=old  # keep
background_color = second

[decoration]
active_color = old1 # c1
active_color = old2
";
        let updated = update_wayfire_ini(input, Theme::Sakura.palette());
        assert!(updated.contains("background_color = 0.129 0.075 0.157 1.000  # keep\n"));
        assert!(updated.contains("background_color = 0.129 0.075 0.157 1.000\n"));
        assert!(!updated.contains("second"));
        assert!(updated.contains("active_color = 1.000 0.694 0.784 1.000 # c1\n"));
        assert!(updated.contains("active_color = 1.000 0.694 0.784 1.000\n"));
        assert!(!updated.contains("old2"));
    }

    #[test]
    fn reject_invalid_theme_spec() {
        assert!(parse_theme_spec("id=bad/path\nname=Bad\n").is_err());
        assert!(parse_theme_spec("not-a-key-value-line\n").is_err());
    }
}
