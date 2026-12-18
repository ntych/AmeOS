// SPDX-License-Identifier: BSD-2-Clause
mod config;
mod lock;
mod notifications;
mod scene;
mod status;
mod wallpaper;
#[cfg(feature = "window")]
mod window;

use notifications::Urgency;
use scene::{Scene, Theme};
use status::SystemStatus;
use std::{
    error::Error,
    fs::File,
    io::{self, BufRead, BufWriter, IsTerminal, Write},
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
    let mut preview = None;
    let mut preview_notify = false;
    let mut preview_locked = false;
    let mut preview_power = false;
    let mut set_passcode = false;
    let mut clear_passcode = false;
    let mut args = std::env::args_os().skip(1);
    while let Some(arg) = args.next() {
        match arg.to_str() {
            Some("--theme") => {
                let value = args.next().ok_or("--theme requires a name")?;
                theme = Theme::parse(value.to_str().unwrap_or_default())
                    .ok_or("expected amaterasu, sakura or oled")?;
            }
            Some("--preview") => {
                preview = Some(PathBuf::from(
                    args.next().ok_or("--preview requires a PNG path")?,
                ));
            }
            Some("--preview-notify") => preview_notify = true,
            Some("--preview-locked") => preview_locked = true,
            Some("--preview-power") => preview_power = true,
            Some("--set-passcode") => set_passcode = true,
            Some("--clear-passcode") => clear_passcode = true,
            Some("--help" | "-h") => {
                println!(
                    "Usage: amede [--theme amaterasu|sakura|oled] [--preview PATH.png] [--preview-notify] [--preview-locked] [--preview-power]\n       amede --set-passcode | --clear-passcode"
                );
                return Ok(());
            }
            _ => return Err(format!("unknown argument {}", arg.to_string_lossy()).into()),
        }
    }
    if set_passcode && clear_passcode {
        return Err("--set-passcode and --clear-passcode are mutually exclusive".into());
    }
    if set_passcode {
        return run_set_passcode();
    }
    if clear_passcode {
        return run_clear_passcode();
    }

    let mut scene = Scene::new(theme)?;
    let now = Instant::now();
    if preview_notify {
        scene.status = SystemStatus::sample(now);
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
        scene.status = SystemStatus::sample(now);
        scene.power_menu = true;
    }
    if preview_locked {
        scene.lock.lock(now);
    }
    if let Some(path) = preview {
        return save_preview(&mut scene, &path, now);
    }
    #[cfg(feature = "window")]
    return window::run(scene);
    #[cfg(not(feature = "window"))]
    Err("this build requires --preview PATH.png".into())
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
    Ok(())
}

fn trim_line_end(s: &str) -> &str {
    s.trim_end_matches(['\r', '\n'])
}

#[cfg(unix)]
struct EchoGuard;

#[cfg(unix)]
impl EchoGuard {
    fn disable() -> Self {
        let _ = std::process::Command::new("stty").arg("-echo").status();
        Self
    }
}

#[cfg(unix)]
impl Drop for EchoGuard {
    fn drop(&mut self) {
        let _ = std::process::Command::new("stty").arg("echo").status();
    }
}

fn read_hidden_line(prompt: &str) -> Result<String, Box<dyn Error>> {
    let mut stderr = io::stderr();
    write!(stderr, "{prompt}")?;
    stderr.flush()?;
    #[cfg(unix)]
    let _guard = EchoGuard::disable();
    let mut line = String::new();
    io::stdin().lock().read_line(&mut line)?;
    #[cfg(unix)]
    {
        drop(_guard);
        writeln!(stderr)?;
    }
    Ok(trim_line_end(&line).to_owned())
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
