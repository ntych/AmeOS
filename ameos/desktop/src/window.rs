// SPDX-License-Identifier: BSD-2-Clause
use crate::{
    lock::UnlockResult,
    notifications::Urgency,
    scene::{pixel_count, Action, Layout, Scene, Theme},
};
use std::{error::Error, num::NonZeroU32, process::Command, rc::Rc, time::Instant};
use winit::{
    application::ApplicationHandler,
    dpi::{LogicalSize, PhysicalPosition},
    event::{ElementState, Modifiers, MouseButton, WindowEvent},
    event_loop::{ActiveEventLoop, ControlFlow, EventLoop},
    keyboard::{Key, NamedKey},
    window::{Window, WindowId},
};

pub fn run(scene: Scene) -> Result<(), Box<dyn Error>> {
    let event_loop = EventLoop::new()?;
    let mut app = Desktop {
        scene,
        view: None,
        pointer: None,
        modifiers: Modifiers::default(),
        error: None,
    };
    event_loop.run_app(&mut app)?;
    match app.error {
        Some(error) => Err(error),
        None => Ok(()),
    }
}

struct Desktop {
    scene: Scene,
    view: Option<View>,
    pointer: Option<PhysicalPosition<f64>>,
    modifiers: Modifiers,
    error: Option<Box<dyn Error>>,
}

struct View {
    window: Rc<Window>,
    surface: softbuffer::Surface<Rc<Window>, Rc<Window>>,
}

impl View {
    fn new(event_loop: &ActiveEventLoop) -> Result<Self, Box<dyn Error>> {
        let window = Rc::new(
            event_loop.create_window(
                Window::default_attributes()
                    .with_title("AmeDE")
                    .with_inner_size(LogicalSize::new(1100.0, 700.0))
                    .with_min_inner_size(LogicalSize::new(640.0, 420.0)),
            )?,
        );
        let context = softbuffer::Context::new(Rc::clone(&window))?;
        let surface = softbuffer::Surface::new(&context, Rc::clone(&window))?;
        window.request_redraw();
        Ok(Self { window, surface })
    }

    fn action_at(
        &self,
        pointer: Option<PhysicalPosition<f64>>,
        scene: &Scene,
        now: Instant,
    ) -> Option<Action> {
        let point = pointer?;
        let size = self.window.inner_size();
        pixel_count(size.width, size.height).ok()?;
        Layout::new(size.width, size.height).hit(point.x, point.y, scene, now)
    }

    fn redraw(
        &mut self,
        scene: &mut Scene,
        pointer: Option<PhysicalPosition<f64>>,
    ) -> Result<(), Box<dyn Error>> {
        let size = self.window.inner_size();
        let (Some(width), Some(height)) =
            (NonZeroU32::new(size.width), NonZeroU32::new(size.height))
        else {
            return Ok(());
        };
        pixel_count(size.width, size.height)?;
        let now = Instant::now();
        let hover = self.action_at(pointer, scene, now);
        self.surface.resize(width, height)?;
        let mut buffer = self.surface.buffer_mut()?;
        scene.draw(size.width, size.height, &mut buffer, hover, now)?;
        self.window.pre_present_notify();
        buffer.present()?;
        Ok(())
    }
}

impl Desktop {
    fn request_redraw(&self) {
        if let Some(view) = &self.view {
            view.window.request_redraw();
        }
    }

    fn activate(&mut self, action: Option<Action>, now: Instant) {
        if self.scene.lock.is_locked() {
            if action == Some(Action::UnlockButton) {
                let _ = self.scene.lock.submit(now);
                self.request_redraw();
            }
            return;
        }

        match action {
            Some(Action::Theme(theme)) => {
                self.scene.theme = theme;
                crate::config::save_theme(theme);
                self.scene.notify(
                    "Тема",
                    format!("Выбрана тема {}", theme.name()),
                    Urgency::Low,
                    now,
                );
            }
            Some(Action::Launcher) => self.scene.launcher = !self.scene.launcher,
            Some(Action::Terminal) => {
                self.scene.launcher = false;
                if let Err(error) = launch_terminal() {
                    eprintln!("AmeDE: terminal: {error}");
                    self.scene.notify(
                        "Терминал",
                        "Не удалось запустить терминал",
                        Urgency::Critical,
                        now,
                    );
                }
            }
            Some(Action::TestNotification) => {
                self.scene.launcher = false;
                self.scene.notify(
                    "AmeDE",
                    "Система уведомлений работает (нажмите, чтобы скрыть)",
                    Urgency::Normal,
                    now,
                );
            }
            Some(Action::ToggleDnd) => {
                self.scene.launcher = false;
                let enabled = self.scene.notifications.toggle_do_not_disturb();
                if !enabled {
                    self.scene.notify(
                        "Уведомления",
                        "Режим «Не беспокоить» отключён",
                        Urgency::Low,
                        now,
                    );
                }
            }
            Some(Action::Lock) => {
                self.scene.launcher = false;
                self.scene.lock.lock(now);
            }
            Some(Action::DismissNotification(id)) => {
                self.scene.notifications.dismiss(id);
            }
            Some(Action::UnlockButton) => {}
            None => {
                if self.scene.launcher {
                    self.scene.launcher = false;
                } else {
                    self.scene.notifications.dismiss_latest();
                }
            }
        }
        self.request_redraw();
    }

    fn handle_locked_key(&mut self, key: &Key, now: Instant) {
        let mut redraw = false;
        match key.as_ref() {
            Key::Named(NamedKey::Enter) => {
                if self.scene.lock.submit(now) == UnlockResult::Unlocked {
                    self.scene.record_activity(now);
                }
                redraw = true;
            }
            Key::Named(NamedKey::Space) if !self.scene.lock.requires_passcode() => {
                if self.scene.lock.submit(now) == UnlockResult::Unlocked {
                    self.scene.record_activity(now);
                }
                redraw = true;
            }
            Key::Named(NamedKey::Space) => {
                redraw = self.scene.lock.push_char(' ', now);
            }
            Key::Named(NamedKey::Backspace) => {
                redraw = self.scene.lock.backspace(now);
            }
            Key::Named(NamedKey::Escape) => {
                self.scene.lock.clear_input();
                redraw = true;
            }
            Key::Character(text) => {
                let state = self.modifiers.state();
                if !state.control_key() && !state.alt_key() && !state.super_key() {
                    for ch in text.chars() {
                        redraw |= self.scene.lock.push_char(ch, now);
                    }
                }
            }
            _ => {}
        }
        if redraw {
            self.request_redraw();
        }
    }
}

impl ApplicationHandler for Desktop {
    fn resumed(&mut self, event_loop: &ActiveEventLoop) {
        if self.view.is_none() {
            match View::new(event_loop) {
                Ok(view) => self.view = Some(view),
                Err(error) => {
                    self.error = Some(error);
                    event_loop.exit();
                }
            }
        }
    }

    fn about_to_wait(&mut self, event_loop: &ActiveEventLoop) {
        let now = Instant::now();
        if self.scene.tick(now) {
            self.request_redraw();
        }
        match self.scene.next_deadline(now) {
            Some(deadline) => event_loop.set_control_flow(ControlFlow::WaitUntil(deadline)),
            None => event_loop.set_control_flow(ControlFlow::Wait),
        }
    }

    fn window_event(&mut self, event_loop: &ActiveEventLoop, id: WindowId, event: WindowEvent) {
        let Some(view) = &mut self.view else { return };
        if view.window.id() != id {
            return;
        }
        let now = Instant::now();
        match event {
            WindowEvent::CloseRequested => event_loop.exit(),
            WindowEvent::ModifiersChanged(new_mods) => self.modifiers = new_mods,
            WindowEvent::Resized(_) | WindowEvent::ScaleFactorChanged { .. } => {
                view.window.request_redraw()
            }
            WindowEvent::RedrawRequested => {
                if let Err(error) = view.redraw(&mut self.scene, self.pointer) {
                    self.error = Some(error);
                    event_loop.exit();
                }
            }
            WindowEvent::CursorMoved { position, .. } => {
                let was_idle = !matches!(
                    self.scene.lock.idle_state(self.scene.theme, now),
                    crate::lock::IdleState::Active | crate::lock::IdleState::Locked
                );
                let previous = view.action_at(self.pointer, &self.scene, now);
                self.pointer = Some(position);
                self.scene.record_activity(now);
                if was_idle || previous != view.action_at(self.pointer, &self.scene, now) {
                    view.window.request_redraw();
                }
            }
            WindowEvent::CursorLeft { .. } => {
                self.pointer = None;
                view.window.request_redraw();
            }
            WindowEvent::MouseInput {
                state: ElementState::Pressed,
                button: MouseButton::Left,
                ..
            } => {
                self.scene.record_activity(now);
                let action = view.action_at(self.pointer, &self.scene, now);
                self.activate(action, now);
            }
            WindowEvent::KeyboardInput { event, .. } if event.state == ElementState::Pressed => {
                self.scene.record_activity(now);
                if self.scene.lock.is_locked() {
                    self.handle_locked_key(&event.logical_key, now);
                } else if !event.repeat {
                    match event.logical_key.as_ref() {
                        Key::Named(NamedKey::Escape) => self.activate(None, now),
                        Key::Named(NamedKey::F2) => self.activate(Some(Action::Launcher), now),
                        Key::Character("1") => {
                            self.activate(Some(Action::Theme(Theme::Amaterasu)), now)
                        }
                        Key::Character("2") => {
                            self.activate(Some(Action::Theme(Theme::Sakura)), now)
                        }
                        Key::Character("3") => self.activate(Some(Action::Theme(Theme::Oled)), now),
                        Key::Character("t" | "T") => self.activate(Some(Action::Terminal), now),
                        Key::Character("l" | "L") => self.activate(Some(Action::Lock), now),
                        Key::Character("d" | "D") => self.activate(Some(Action::ToggleDnd), now),
                        Key::Character("n" | "N") => {
                            self.activate(Some(Action::TestNotification), now)
                        }
                        _ => {}
                    }
                }
            }
            _ => {}
        }
    }
}

fn launch_terminal() -> std::io::Result<()> {
    let default = if cfg!(windows) {
        "cmd.exe"
    } else if std::env::var_os("WAYLAND_DISPLAY").is_some() {
        "foot"
    } else {
        "xterm"
    };
    let terminal = std::env::var_os("AMEDE_TERMINAL").unwrap_or_else(|| default.into());
    let mut command = Command::new(terminal);
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        command.creation_flags(0x10); // CREATE_NEW_CONSOLE
    }
    let mut child = command.spawn()?;
    std::thread::spawn(move || {
        let _ = child.wait();
    });
    Ok(())
}
