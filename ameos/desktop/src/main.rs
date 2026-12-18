// SPDX-License-Identifier: BSD-2-Clause
mod apps;
mod config;
mod lock;
mod notifications;
mod scene;
mod status;
mod theme;
mod wallpaper;
#[cfg(feature = "window")]
mod window;

use notifications::Urgency;
use scene::{Scene, Theme};
use status::SystemStatus;
use std::{
    error::Error,
    fs::File,
    io::{self, BufRead, BufWriter, IsTerminal},
    path::{Path, PathBuf},
    time::Instant,
};

fn main() {
    if let Err(error) = run() {
        eprintln!("AmeDE: {error}");
        std::process::exit(1);
    }
}

fn run() -> Result<(), Box<dyn Error>> {
    let mut theme = config::load_theme().unwrap_or(Theme::Amaterasu);
    let mut explicit_theme = false;
    let mut preview = None;
    let mut preview_notify = false;
    let mut preview_locked = false;
    let mut preview_power = false;
    let mut preview_control = false;
    let mut preview_launcher = false;
    let mut set_passcode = false;
    let mut clear_passcode = false;
    let mut sync_theme = false;
    let mut args = std::env::args_os().skip(1);
    while let Some(arg) = args.next() {
        match arg.to_str() {
            Some("--theme") => {
                let value = args.next().ok_or("--theme requires a name")?;
                theme = Theme::parse(value.to_str().unwrap_or_default())
                    .ok_or("expected amaterasu, sakura or oled")?;
                explicit_theme = true;
            }
            Some("--preview") => {
                preview = Some(PathBuf::from(
                    args.next().ok_or("--preview requires a PNG path")?,
                ));
            }
            Some("--preview-notify") => preview_notify = true,
            Some("--preview-locked") => preview_locked = true,
            Some("--preview-power") => preview_power = true,
            Some("--preview-control") => preview_control = true,
            Some("--preview-launcher") => preview_launcher = true,
            Some("--set-passcode") => set_passcode = true,
            Some("--clear-passcode") => clear_passcode = true,
            Some("--sync-theme") => sync_theme = true,
            Some("--help" | "-h") => {
                println!(
                    "Usage: amede [--theme amaterasu|sakura|oled] [--preview PATH.png] [--preview-notify] [--preview-locked] [--preview-power | --preview-control | --preview-launcher]\n       amede [--theme amaterasu|sakura|oled] --sync-theme\n       amede --set-passcode | --clear-passcode"
                );
                return Ok(());
            }
            _ => return Err(format!("unknown argument {}", arg.to_string_lossy()).into()),
        }
    }
    if set_passcode && clear_passcode {
        return Err("--set-passcode and --clear-passcode are mutually exclusive".into());
    }
    if [preview_power, preview_control, preview_launcher]
        .into_iter()
        .filter(|&flag| flag)
        .count()
        > 1
    {
        return Err(
            "--preview-power, --preview-control, and --preview-launcher are mutually exclusive"
                .into(),
        );
    }
    if sync_theme
        && (set_passcode
            || clear_passcode
            || preview.is_some()
            || preview_notify
            || preview_locked
            || preview_power
            || preview_control
            || preview_launcher)
    {
        return Err("--sync-theme cannot be combined with passcode or preview flags".into());
    }
    if set_passcode {
        return run_set_passcode();
    }
    if clear_passcode {
        return run_clear_passcode();
    }
    if sync_theme {
        config::sync_theme(theme)?;
        println!(
            "AmeDE: тема {} синхронизирована (AmeDE, foot, Wayfire)",
            theme.name()
        );
        return Ok(());
    }

    let mut scene = Scene::new(theme)?;
    let now = Instant::now();
    if preview_notify {
        scene.status.current = SystemStatus::sample(now);
        scene.notify("AmeOS", "Добро пожаловать в AmeDE", Urgency::Low, now);
        scene.notify(
            "Сеть",
            "Интерфейс подключён, адрес получен по DHCP",
            Urgency::Normal,
            now,
        );
        scene.notify(
            "Питание",
            "Низкий заряд батареи — подключите зарядное устройство",
            Urgency::Critical,
            now,
        );
    }
    if preview_power {
        scene.status.current = SystemStatus::sample(now);
        scene.power_menu = true;
    }
    if preview_control {
        scene.status.current = SystemStatus::sample(now);
        scene.control_center = true;
    }
    if preview_launcher {
        scene.status.current = SystemStatus::sample(now);
        if scene.apps.is_empty() {
            scene.apps = apps::DesktopApp::sample_list();
        }
        scene.launcher = true;
    }
    if preview_locked {
        scene.lock.lock(now);
    }
    if let Some(path) = preview {
        return save_preview(&mut scene, &path, now);
    }
    #[cfg(feature = "window")]
    {
        if !explicit_theme && config::save_and_sync_theme(scene.theme) {
            scene.record_synced_theme(scene.theme);
        }
        window::run(scene)
    }
    #[cfg(not(feature = "window"))]
    {
        let _ = explicit_theme;
        Err("this build requires --preview PATH.png".into())
    }
}

fn run_set_passcode() -> Result<(), Box<dyn Error>> {
    let path = lock::default_hash_path()
        .ok_or("cannot determine lock.hash path (set XDG_CONFIG_HOME or HOME)")?;
    let stdin = io::stdin();
    let passcode = if stdin.is_terminal() {
        let first = read_hidden_line("Введите новый код доступа: ")?;
        let second = read_hidden_line("Повторите код доступа: ")?;
        if first != second {
            return Err("введённые коды доступа не совпадают".into());
        }
        first
    } else {
        let mut line = String::new();
        stdin.lock().read_line(&mut line)?;
        trim_line_end(&line).to_owned()
    };
    lock::set_passcode_to(&path, &passcode)?;
    println!("AmeDE: код доступа сохранён в {}", path.display());
    if std::env::var_os("AMEDE_LOCK_PASSCODE").is_some_and(|v| !v.is_empty()) {
        eprintln!(
            "AmeDE: внимание — задана переменная AMEDE_LOCK_PASSCODE, она имеет приоритет над lock.hash"
        );
    }
    Ok(())
}

fn run_clear_passcode() -> Result<(), Box<dyn Error>> {
    let path = lock::default_hash_path()
        .ok_or("cannot determine lock.hash path (set XDG_CONFIG_HOME or HOME)")?;
    if lock::clear_passcode_at(&path)? {
        println!("AmeDE: файл кода доступа удалён ({})", path.display());
    } else {
        println!("AmeDE: код доступа не был задан ({})", path.display());
    }
    if std::env::var_os("AMEDE_LOCK_PASSCODE").is_some_and(|v| !v.is_empty()) {
        eprintln!(
            "AmeDE: внимание — задана переменная AMEDE_LOCK_PASSCODE, она продолжит действовать до снятия"
        );
    }
    Ok(())
}

fn trim_line_end(s: &str) -> &str {
    s.trim_end_matches(['\r', '\n'])
}

#[cfg(unix)]
struct EchoGuard {
    saved_state: String,
}

#[cfg(unix)]
impl EchoGuard {
    fn disable() -> Result<Self, Box<dyn Error>> {
        let saved = std::process::Command::new("stty")
            .arg("-g")
            .env_remove("AMEDE_LOCK_PASSCODE")
            .output()
            .map_err(|err| format!("failed to read terminal settings via stty: {err}"))?;
        if !saved.status.success() {
            return Err(
                "cannot read terminal settings via stty; pipe passcode via stdin instead".into(),
            );
        }
        let saved_state = String::from_utf8_lossy(&saved.stdout).trim().to_owned();
        if saved_state.is_empty() {
            return Err("empty terminal settings from stty -g".into());
        }
        let status = std::process::Command::new("stty")
            .arg("-echo")
            .env_remove("AMEDE_LOCK_PASSCODE")
            .status()
            .map_err(|err| format!("failed to disable terminal echo via stty: {err}"))?;
        if !status.success() {
            let _ = std::process::Command::new("stty")
                .arg(&saved_state)
                .env_remove("AMEDE_LOCK_PASSCODE")
                .status();
            return Err("cannot disable terminal echo; pipe passcode via stdin instead".into());
        }
        Ok(Self { saved_state })
    }
}

#[cfg(unix)]
impl Drop for EchoGuard {
    fn drop(&mut self) {
        let _ = std::process::Command::new("stty")
            .arg(&self.saved_state)
            .env_remove("AMEDE_LOCK_PASSCODE")
            .status();
    }
}

fn read_hidden_line(prompt: &str) -> Result<String, Box<dyn Error>> {
    #[cfg(not(unix))]
    {
        let _ = prompt;
        Err(
            "interactive hidden passcode prompt requires a POSIX terminal; pipe passcode via stdin"
                .into(),
        )
    }
    #[cfg(unix)]
    {
        use std::io::Write;
        let mut stderr = io::stderr();
        write!(stderr, "{prompt}")?;
        stderr.flush()?;
        let guard = EchoGuard::disable()?;
        let mut line = String::new();
        let read_res = io::stdin().lock().read_line(&mut line);
        drop(guard);
        let _ = writeln!(stderr);
        read_res?;
        Ok(trim_line_end(&line).to_owned())
    }
}

fn save_preview(scene: &mut Scene, path: &Path, now: Instant) -> Result<(), Box<dyn Error>> {
    let (width, height) = (1100, 700);
    let mut pixels = vec![0; scene::pixel_count(width, height)?];
    scene.draw(width, height, &mut pixels, None, now)?;
    let file = BufWriter::new(File::create(path)?);
    let mut encoder = png::Encoder::new(file, width, height);
    encoder.set_color(png::ColorType::Rgb);
    encoder.set_depth(png::BitDepth::Eight);
    let rgb: Vec<_> = pixels
        .iter()
        .flat_map(|&p| [(p >> 16) as u8, (p >> 8) as u8, p as u8])
        .collect();
    encoder.write_header()?.write_image_data(&rgb)?;
    Ok(())
}
