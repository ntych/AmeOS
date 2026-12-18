// SPDX-License-Identifier: BSD-2-Clause
pub use crate::theme::Theme;
use crate::theme::ThemePalette;
use crate::{
    apps::{self, DesktopApp},
    config,
    lock::{IdleState, LockScreen},
    notifications::{close_button_rect, toast_rect, NotificationCenter, Urgency},
    status::{format_uptime, StatusPoller, SystemStatus},
};
use ame_gfx::{Canvas, Color, Rect};
use fontdue::{Font, FontSettings};
use std::{
    error::Error,
    path::PathBuf,
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};

const SPOOL_POLL_INTERVAL: Duration = Duration::from_secs(1);
const STATUS_POLL_INTERVAL: Duration = Duration::from_secs(10);

pub fn pixel_count(width: u32, height: u32) -> Result<usize, &'static str> {
    width
        .checked_mul(height)
        .filter(|&size| (1..=16_777_216).contains(&size))
        .map(|size| size as usize)
        .ok_or("unsupported frame dimensions")
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PowerAction {
    Suspend,
    Reboot,
    Shutdown,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Action {
    Theme(Theme),
    Launcher,
    Terminal,
    #[cfg_attr(not(feature = "window"), allow(dead_code))]
    TestNotification,
    ToggleDnd,
    Lock,
    ControlCenter,
    VolumeDown,
    VolumeUp,
    ToggleMute,
    BrightnessDown,
    BrightnessUp,
    LaunchApp(usize),
    PowerMenu,
    SessionLogout,
    SystemPower(PowerAction),
    PopupSurface,
    DismissNotification(u64),
    UnlockButton,
}

#[derive(Clone, Copy)]
pub struct Layout {
    scale: f64,
    width: i32,
    height: i32,
}

impl Layout {
    pub fn new(width: u32, height: u32) -> Self {
        let scale = (f64::from(width) / 1100.0).min(f64::from(height) / 700.0);
        Self {
            scale,
            width: (f64::from(width) / scale) as i32,
            height: (f64::from(height) / scale) as i32,
        }
    }

    fn pixel(self, value: i32) -> i32 {
        (f64::from(value) * self.scale).round() as i32
    }

    fn rect(self, rect: Rect) -> Rect {
        let x = self.pixel(rect.x);
        let y = self.pixel(rect.y);
        Rect::new(
            x,
            y,
            (self.pixel(rect.x + rect.width as i32) - x) as u32,
            (self.pixel(rect.y + rect.height as i32) - y) as u32,
        )
    }

    fn power_button(self) -> Rect {
        Rect::new(self.width - 82, 24, 52, 34)
    }

    fn lock_button(self) -> Rect {
        Rect::new(self.width - 164, 24, 74, 34)
    }

    fn dnd_button(self) -> Rect {
        Rect::new(self.width - 258, 24, 86, 34)
    }

    fn status_button(self) -> Rect {
        Rect::new(self.width - 434, 24, 168, 34)
    }

    fn clock_pill(self) -> Rect {
        Rect::new(self.width / 2 - 38, 24, 76, 34)
    }

    fn theme_button(self, index: usize) -> Rect {
        Rect::new(160 + 96 * index as i32, 24, 90, 34)
    }

    fn power_menu(self) -> Rect {
        Rect::new(self.width - 256, 74, 226, 260)
    }

    fn power_menu_item(self, index: i32) -> Rect {
        let r = self.power_menu();
        Rect::new(r.x + 10, r.y + 38 + index * 43, r.width - 20, 38)
    }

    fn control_center(self) -> Rect {
        Rect::new(self.width - 434, 74, 340, 368)
    }

    fn cc_audio_card(self) -> Rect {
        let r = self.control_center();
        Rect::new(r.x + 12, r.y + 40, r.width - 24, 76)
    }

    fn cc_vol_down(self) -> Rect {
        let c = self.cc_audio_card();
        Rect::new(c.x + 12, c.y + 44, 88, 24)
    }

    fn cc_vol_mute(self) -> Rect {
        let c = self.cc_audio_card();
        Rect::new(c.x + 108, c.y + 44, 100, 24)
    }

    fn cc_vol_up(self) -> Rect {
        let c = self.cc_audio_card();
        Rect::new(c.x + 216, c.y + 44, 88, 24)
    }

    fn cc_brightness_card(self) -> Rect {
        let r = self.control_center();
        Rect::new(r.x + 12, r.y + 124, r.width - 24, 74)
    }

    fn cc_bright_down(self) -> Rect {
        let c = self.cc_brightness_card();
        Rect::new(c.x + 12, c.y + 42, 142, 24)
    }

    fn cc_bright_up(self) -> Rect {
        let c = self.cc_brightness_card();
        Rect::new(c.x + 162, c.y + 42, 142, 24)
    }

    fn cc_system_card(self) -> Rect {
        let r = self.control_center();
        Rect::new(r.x + 12, r.y + 206, r.width - 24, 102)
    }

    fn cc_dnd_button(self) -> Rect {
        let r = self.control_center();
        Rect::new(r.x + 12, r.y + 318, 152, 36)
    }

    fn cc_terminal_button(self) -> Rect {
        let r = self.control_center();
        Rect::new(r.x + 176, r.y + 318, 152, 36)
    }

    fn dock_button(self, index: i32) -> Rect {
        Rect::new(
            self.width / 2 - 159 + index * 158,
            self.height - 82,
            152,
            52,
        )
    }

    fn launcher(self, app_count: usize) -> Rect {
        let extra = if app_count > 0 {
            28 + app_count as i32 * 40
        } else {
            0
        };
        let height = 200 + extra;
        let y = (self.height - 105 - height).max(74);
        Rect::new(self.width / 2 - 166, y, 332, height as u32)
    }

    fn launcher_item(self, app_count: usize, index: i32) -> Rect {
        let r = self.launcher(app_count);
        Rect::new(r.x + 12, r.y + 42 + index * 50, r.width - 24, 44)
    }

    fn launcher_app_item(self, app_count: usize, index: usize) -> Rect {
        let r = self.launcher(app_count);
        Rect::new(r.x + 12, r.y + 216 + index as i32 * 40, r.width - 24, 34)
    }

    fn lock_card(self, shift: (i32, i32)) -> Rect {
        Rect::new(
            self.width / 2 - 190 + shift.0,
            self.height / 2 - 135 + shift.1,
            380,
            270,
        )
    }

    fn unlock_button(self, shift: (i32, i32)) -> Rect {
        let card = self.lock_card(shift);
        Rect::new(card.x + 90, card.y + 206, 200, 42)
    }

    #[cfg_attr(not(feature = "window"), allow(dead_code))]
    pub fn hit(self, x: f64, y: f64, scene: &Scene, now: Instant) -> Option<Action> {
        let px = x.floor() as i32;
        let py = y.floor() as i32;

        // While locked, block every desktop surface and only allow the Unlock button
        // (and nothing at all while the OLED blackout screen is displayed).
        if scene.lock.is_locked() {
            if scene.lock.idle_state(scene.theme, now) == IdleState::OledBlanked {
                return None;
            }
            let shift = scene.lock.oled_shift(scene.theme, now);
            return self
                .rect(self.unlock_button(shift))
                .contains(px, py)
                .then_some(Action::UnlockButton);
        }

        // Control Center dropdown is painted above the power menu, notifications,
        // and desktop chrome, so hit-testing checks it first to match visual z-order.
        if scene.control_center && self.rect(self.control_center()).contains(px, py) {
            for (rect, action) in [
                (self.cc_vol_down(), Action::VolumeDown),
                (self.cc_vol_mute(), Action::ToggleMute),
                (self.cc_vol_up(), Action::VolumeUp),
                (self.cc_bright_down(), Action::BrightnessDown),
                (self.cc_bright_up(), Action::BrightnessUp),
                (self.cc_dnd_button(), Action::ToggleDnd),
                (self.cc_terminal_button(), Action::Terminal),
            ] {
                if self.rect(rect).contains(px, py) {
                    return Some(action);
                }
            }
            return Some(Action::PopupSurface);
        }

        // Power & session dropdown sits above notifications and desktop chrome.
        // Consume every hit inside its bounding rectangle so clicks on the
        // header, padding, or row gaps never dismiss a toast underneath.
        if scene.power_menu && self.rect(self.power_menu()).contains(px, py) {
            for (idx, action) in [
                (0, Action::Lock),
                (1, Action::SessionLogout),
                (2, Action::SystemPower(PowerAction::Suspend)),
                (3, Action::SystemPower(PowerAction::Reboot)),
                (4, Action::SystemPower(PowerAction::Shutdown)),
            ] {
                if self.rect(self.power_menu_item(idx)).contains(px, py) {
                    return Some(action);
                }
            }
            return Some(Action::PopupSurface);
        }

        // Notification toasts sit above desktop chrome (clicking close or card dismisses).
        for (index, notif) in scene.notifications.visible().into_iter().enumerate() {
            let toast = toast_rect(self.width, index);
            if self.rect(toast).contains(px, py) {
                return Some(Action::DismissNotification(notif.id));
            }
        }

        if self.rect(self.power_button()).contains(px, py) {
            return Some(Action::PowerMenu);
        }
        if self.rect(self.lock_button()).contains(px, py) {
            return Some(Action::Lock);
        }
        if self.rect(self.dnd_button()).contains(px, py) {
            return Some(Action::ToggleDnd);
        }
        if self.rect(self.status_button()).contains(px, py) {
            return Some(Action::ControlCenter);
        }
        for (index, theme) in Theme::ALL.into_iter().enumerate() {
            if self.rect(self.theme_button(index)).contains(px, py) {
                return Some(Action::Theme(theme));
            }
        }
        let app_count = scene.apps.len();
        if scene.launcher && self.rect(self.launcher(app_count)).contains(px, py) {
            if self.rect(self.launcher_item(app_count, 0)).contains(px, py) {
                return Some(Action::Terminal);
            }
            if self.rect(self.launcher_item(app_count, 1)).contains(px, py) {
                return Some(Action::ControlCenter);
            }
            if self.rect(self.launcher_item(app_count, 2)).contains(px, py) {
                return Some(Action::Lock);
            }
            for idx in 0..app_count {
                if self
                    .rect(self.launcher_app_item(app_count, idx))
                    .contains(px, py)
                {
                    return Some(Action::LaunchApp(idx));
                }
            }
            return Some(Action::PopupSurface);
        }
        if self.rect(self.dock_button(0)).contains(px, py) {
            Some(Action::Launcher)
        } else if self.rect(self.dock_button(1)).contains(px, py) {
            Some(Action::Terminal)
        } else {
            None
        }
    }
}

pub struct Scene {
    pub theme: Theme,
    pub launcher: bool,
    pub power_menu: bool,
    pub control_center: bool,
    pub pending_power: Option<PowerAction>,
    pub notifications: NotificationCenter,
    pub lock: LockScreen,
    pub status: StatusPoller,
    pub apps: Vec<DesktopApp>,
    spool_path: Option<PathBuf>,
    spool_dir: Option<PathBuf>,
    theme_file: Option<PathBuf>,
    last_theme_file_value: Option<Theme>,
    last_spool_poll: Instant,
    last_minute_bucket: u64,
    last_oled_shift: (i32, i32),
    font: Font,
    background: Vec<u32>,
    background_key: Option<(u32, u32, Theme)>,
}

impl Scene {
    pub fn new(theme: Theme) -> Result<Self, Box<dyn Error>> {
        let now = Instant::now();
        let lock = LockScreen::new(now)?;
        let font = Font::from_bytes(load_font()?, FontSettings::default())?;
        Ok(Self {
            theme,
            launcher: false,
            power_menu: false,
            control_center: false,
            pending_power: None,
            notifications: NotificationCenter::new(),
            lock,
            // Start empty and let background StatusPoller fill readings without
            // blocking startup or the window event loop.
            status: StatusPoller::new(SystemStatus::empty()),
            apps: apps::discover_apps(),
            spool_path: NotificationCenter::default_spool_path(),
            spool_dir: NotificationCenter::default_spool_dir(),
            theme_file: config::theme_file_path(),
            last_theme_file_value: config::theme_file_path()
                .as_deref()
                .and_then(config::load_theme_from_file),
            last_spool_poll: now,
            last_minute_bucket: current_minute_bucket(),
            last_oled_shift: (0, 0),
            font,
            background: Vec::new(),
            background_key: None,
        })
    }

    #[cfg(test)]
    fn with_lock(theme: Theme, lock: LockScreen, now: Instant) -> Result<Self, Box<dyn Error>> {
        let font = Font::from_bytes(load_font()?, FontSettings::default())?;
        Ok(Self {
            theme,
            launcher: false,
            power_menu: false,
            control_center: false,
            pending_power: None,
            notifications: NotificationCenter::new(),
            lock,
            status: StatusPoller::new(SystemStatus::empty()),
            apps: Vec::new(),
            spool_path: None,
            spool_dir: None,
            theme_file: None,
            last_theme_file_value: None,
            last_spool_poll: now,
            last_minute_bucket: current_minute_bucket(),
            last_oled_shift: (0, 0),
            font,
            background: Vec::new(),
            background_key: None,
        })
    }

    pub fn close_popups(&mut self) {
        self.launcher = false;
        self.power_menu = false;
        self.control_center = false;
        self.pending_power = None;
    }

    #[cfg_attr(not(feature = "window"), allow(dead_code))]
    pub fn record_synced_theme(&mut self, theme: Theme) {
        self.last_theme_file_value = Some(theme);
    }

    pub fn notify(
        &mut self,
        title: impl Into<String>,
        body: impl Into<String>,
        urgency: Urgency,
        now: Instant,
    ) -> u64 {
        self.notifications.push(title, body, urgency, now)
    }

    /// Engage auto-lock immediately if the inactivity timeout has already
    /// elapsed before processing new input.
    #[cfg_attr(not(feature = "window"), allow(dead_code))]
    pub fn check_overdue_lock(&mut self, now: Instant) -> bool {
        if self.lock.check_overdue_lock(now) {
            self.close_popups();
            return true;
        }
        false
    }

    #[cfg_attr(not(feature = "window"), allow(dead_code))]
    pub fn record_activity(&mut self, now: Instant) -> bool {
        self.lock.record_activity(self.theme, now)
    }

    /// Advance timers (notification expiry, external spool intake, idle
    /// auto-lock, dimming, OLED blanking, pixel shift, lock-screen clock).
    /// Returns `true` when the visual scene changed and needs a redraw.
    #[cfg_attr(not(feature = "window"), allow(dead_code))]
    pub fn tick(&mut self, now: Instant) -> bool {
        let mut notif_changed = self.notifications.prune_expired(now);
        let mut external_theme_changed = false;

        if now.saturating_duration_since(self.last_spool_poll) >= SPOOL_POLL_INTERVAL {
            self.last_spool_poll = now;
            if let Some(path) = &self.spool_path {
                if self.notifications.poll_spool_file(path, now) > 0 {
                    notif_changed = true;
                }
            }
            if let Some(dir) = &self.spool_dir {
                if self.notifications.poll_spool_dir(dir, now) > 0 {
                    notif_changed = true;
                }
            }
            if let Some(path) = &self.theme_file {
                if let Some(disk_theme) = config::load_theme_from_file(path) {
                    if self.last_theme_file_value != Some(disk_theme) {
                        self.last_theme_file_value = Some(disk_theme);
                        if self.theme != disk_theme {
                            self.theme = disk_theme;
                            external_theme_changed = true;
                        }
                    }
                }
            }
        }

        let mut changed = external_theme_changed;
        if self.lock.tick(self.theme, now) {
            if self.lock.is_locked() {
                self.close_popups();
            }
            changed = true;
        }

        let is_oled_blanked = self.lock.idle_state(self.theme, now) == IdleState::OledBlanked;
        if notif_changed && !is_oled_blanked {
            changed = true;
        }

        if !self.lock.is_locked() && self.status.tick(now, STATUS_POLL_INTERVAL) {
            changed = true;
        }

        let minute = current_minute_bucket();
        if minute != self.last_minute_bucket {
            self.last_minute_bucket = minute;
            changed = true;
        }

        if self.lock.is_locked() {
            let shift = self.lock.oled_shift(self.theme, now);
            if shift != self.last_oled_shift {
                self.last_oled_shift = shift;
                changed = true;
            }
        }

        changed
    }

    /// Next instant at which `tick()` may have work to perform.
    #[cfg_attr(not(feature = "window"), allow(dead_code))]
    pub fn next_deadline(&self, now: Instant) -> Option<Instant> {
        let mut earliest: Option<Instant> = None;
        let mut consider = |candidate: Option<Instant>| {
            if let Some(t) = candidate {
                earliest = Some(match earliest {
                    Some(cur) => cur.min(t),
                    None => t,
                });
            }
        };

        consider(self.notifications.next_expiry());
        consider(self.lock.next_deadline(self.theme, now));
        if !self.lock.is_locked() {
            consider(self.status.next_deadline(now, STATUS_POLL_INTERVAL));
            let secs_now = SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap_or_default()
                .as_secs();
            let to_next_min = 60 - (secs_now % 60);
            consider(now.checked_add(Duration::from_secs(to_next_min)));
        }
        if self.spool_path.is_some() || self.spool_dir.is_some() || self.theme_file.is_some() {
            consider(self.last_spool_poll.checked_add(SPOOL_POLL_INTERVAL));
        }
        earliest
    }

    pub fn draw(
        &mut self,
        width: u32,
        height: u32,
        pixels: &mut [u32],
        hover: Option<Action>,
        now: Instant,
    ) -> Result<(), Box<dyn Error>> {
        let len = pixel_count(width, height)?;
        let pixels = pixels.get_mut(..len).ok_or("short window buffer")?;

        let idle_state = self.lock.idle_state(self.theme, now);
        if idle_state == IdleState::OledBlanked {
            pixels.fill(0x0000_0000);
            let layout = Layout::new(width, height);
            let mut frame = Frame {
                canvas: Canvas::new(pixels, width, height, width as usize)?,
                width,
                height,
                layout,
                font: &self.font,
            };
            self.draw_oled_blank(&mut frame, layout, now);
            return Ok(());
        }

        let key = (width, height, self.theme);
        if self.background_key != Some(key) {
            self.background.resize(len, 0);
            crate::wallpaper::draw(self.theme, width, height, &mut self.background);
            self.background_key = Some(key);
        }
        pixels.copy_from_slice(&self.background);
        let layout = Layout::new(width, height);
        let mut frame = Frame {
            canvas: Canvas::new(pixels, width, height, width as usize)?,
            width,
            height,
            layout,
            font: &self.font,
        };
        let p = self.theme.palette();
        let fg = p.fg;
        let muted = p.muted;
        let accent = p.accent;
        let panel = p.surface;

        // Top panel
        frame.rounded(Rect::new(22, 16, (layout.width - 44) as u32, 50), 14, panel);
        frame.rounded(Rect::new(36, 28, 26, 26), 8, accent);
        frame.rounded(Rect::new(42, 35, 14, 12), 4, p.logo_inner);
        frame.rect(Rect::new(47, 37, 4, 8), accent);
        frame.text(74, 47, 20.0, fg, "AmeDE");

        for (index, theme) in Theme::ALL.into_iter().enumerate() {
            let r = layout.theme_button(index);
            let selected = theme == self.theme;
            if selected || hover == Some(Action::Theme(theme)) {
                frame.rounded(
                    r,
                    8,
                    Color {
                        a: if selected { 53 } else { 28 },
                        ..accent
                    },
                );
            }
            frame.rounded(Rect::new(r.x + 9, r.y + 13, 8, 8), 4, theme.accent());
            frame.text(
                r.x + 22,
                r.y + 22,
                12.0,
                if selected { fg } else { muted },
                theme.name(),
            );
        }

        // Top bar center: live clock pill
        let clock_rect = layout.clock_pill();
        let (time_str, _) = self.lock.format_now();
        frame.rounded(clock_rect, 8, Color::rgba(255, 255, 255, 16));
        frame.text_centered(
            clock_rect.x + clock_rect.width as i32 / 2,
            clock_rect.y + 22,
            14.0,
            fg,
            &time_str,
        );

        // Top bar right: system status / Control Center pill (network / volume / battery)
        let status_rect = layout.status_button();
        let status_label = self
            .status
            .current
            .compact_label()
            .unwrap_or_else(|| "Система".to_owned());
        if self.control_center || hover == Some(Action::ControlCenter) {
            frame.rounded(
                status_rect,
                8,
                Color {
                    a: if self.control_center { 52 } else { 32 },
                    ..accent
                },
            );
        } else {
            frame.rounded(status_rect, 8, Color::rgba(255, 255, 255, 12));
        }
        frame.text_clipped(
            status_rect.x + 10,
            status_rect.y + 22,
            status_rect.width as i32 - 20,
            11.5,
            if self.control_center { fg } else { muted },
            &status_label,
        );

        // Top bar: DND / Notifications toggle pill
        let dnd_rect = layout.dnd_button();
        let dnd = self.notifications.do_not_disturb();
        if dnd || hover == Some(Action::ToggleDnd) {
            frame.rounded(
                dnd_rect,
                8,
                Color {
                    a: if dnd { 60 } else { 28 },
                    ..if dnd { p.danger_soft } else { accent }
                },
            );
        }
        let active_notifs = self.notifications.active_count();
        let suppressed_notifs = self.notifications.suppressed_count();
        let dnd_label = if dnd {
            if suppressed_notifs > 0 {
                format!("Тихо ({suppressed_notifs})")
            } else {
                "Тихо".to_owned()
            }
        } else if active_notifs > 0 {
            format!("Увед. ({active_notifs})")
        } else {
            "Увед.".to_owned()
        };
        frame.text_clipped(
            dnd_rect.x + 8,
            dnd_rect.y + 22,
            dnd_rect.width as i32 - 14,
            12.0,
            if dnd { p.danger_text } else { fg },
            &dnd_label,
        );

        // Top bar: Lock button pill
        let lock_rect = layout.lock_button();
        if hover == Some(Action::Lock) {
            frame.rounded(lock_rect, 8, Color { a: 40, ..accent });
        }
        frame.rounded(
            Rect::new(lock_rect.x + 8, lock_rect.y + 15, 10, 9),
            2,
            accent,
        );
        frame.rounded(
            Rect::new(lock_rect.x + 10, lock_rect.y + 10, 6, 6),
            3,
            accent,
        );
        frame.text(lock_rect.x + 23, lock_rect.y + 22, 12.0, fg, "Замок");

        // Top bar: Power & Session menu pill
        let pwr_rect = layout.power_button();
        if self.power_menu || hover == Some(Action::PowerMenu) {
            frame.rounded(
                pwr_rect,
                8,
                Color {
                    a: if self.power_menu { 60 } else { 36 },
                    ..p.danger_soft
                },
            );
        }
        let pwr_cx = pwr_rect.x + pwr_rect.width as i32 / 2;
        let pwr_cy = pwr_rect.y + pwr_rect.height as i32 / 2;
        let panel_opaque = Color { a: 255, ..panel };
        frame.rounded(Rect::new(pwr_cx - 8, pwr_cy - 8, 16, 16), 8, p.danger_soft);
        frame.rounded(Rect::new(pwr_cx - 5, pwr_cy - 5, 10, 10), 5, panel_opaque);
        frame.rect(Rect::new(pwr_cx - 3, pwr_cy - 9, 6, 5), panel_opaque);
        frame.rounded(Rect::new(pwr_cx - 1, pwr_cy - 10, 2, 8), 1, fg);

        // Bottom dock
        let left = layout.dock_button(0);
        frame.rounded(Rect::new(left.x - 7, left.y - 7, 324, 66), 17, panel);
        for (index, action, label) in [
            (0, Action::Launcher, "Приложения"),
            (1, Action::Terminal, "Терминал"),
        ] {
            let r = layout.dock_button(index);
            if hover == Some(action) || index == 0 && self.launcher {
                frame.rounded(r, 11, Color { a: 44, ..accent });
            }
            frame.rounded(Rect::new(r.x + 10, r.y + 10, 32, 32), 9, p.icon_bg);
            if index == 0 {
                for y in [0, 7] {
                    for x in [0, 7] {
                        frame.rounded(Rect::new(r.x + 20 + x, r.y + 20 + y, 5, 5), 1, accent);
                    }
                }
            } else {
                frame.text(r.x + 16, r.y + 32, 15.0, accent, ">_");
            }
            frame.text(r.x + 51, r.y + 32, 15.0, fg, label);
        }

        // Application launcher menu
        if self.launcher && !self.lock.is_locked() {
            let app_count = self.apps.len();
            let r = layout.launcher(app_count);
            frame.rounded(r, 16, Color { a: 248, ..panel });
            frame.text(r.x + 19, r.y + 29, 16.0, fg, "Приложения");
            for (idx, action, label, shortcut) in [
                (0, Action::Terminal, "Открыть терминал", "T"),
                (1, Action::ControlCenter, "Центр управления", "C"),
                (2, Action::Lock, "Заблокировать экран", "L"),
            ] {
                let item = layout.launcher_item(app_count, idx);
                let highlighted = hover == Some(action) || idx == 0;
                if highlighted {
                    frame.rounded(
                        item,
                        9,
                        Color {
                            a: if hover == Some(action) { 64 } else { 32 },
                            ..accent
                        },
                    );
                }
                frame.text(item.x + 12, item.y + 28, 15.0, fg, label);
                frame.text(item.x + 280, item.y + 28, 14.0, accent, shortcut);
            }
            if app_count > 0 {
                frame.rect(
                    Rect::new(r.x + 16, r.y + 193, r.width - 32, 1),
                    p.surface_elevated,
                );
                frame.text(r.x + 19, r.y + 209, 11.5, muted, "Установленные приложения");
                for (idx, app) in self.apps.iter().enumerate() {
                    let item = layout.launcher_app_item(app_count, idx);
                    let action = Action::LaunchApp(idx);
                    if hover == Some(action) {
                        frame.rounded(item, 8, Color { a: 52, ..accent });
                    } else {
                        frame.rounded(item, 8, p.surface_alt);
                    }
                    frame.rounded(Rect::new(item.x + 10, item.y + 13, 8, 8), 4, accent);
                    frame.text_clipped(
                        item.x + 26,
                        item.y + 22,
                        item.width as i32 - 38,
                        13.5,
                        fg,
                        &app.name,
                    );
                }
            }
        }

        // Notification toasts (never reveal notification text on lock screen)
        if !self.lock.is_locked() {
            self.draw_notifications(&mut frame, layout, hover, p);
        }

        // Power & session dropdown menu (rendered above toasts while unlocked)
        if self.power_menu && !self.lock.is_locked() {
            self.draw_power_menu(&mut frame, layout, hover, p);
        }

        // Control Center dropdown (rendered above toasts while unlocked)
        if self.control_center && !self.lock.is_locked() {
            self.draw_control_center(&mut frame, layout, hover, p);
        }

        // Idle dimming veil (especially important for OLED static chrome protection)
        if let IdleState::Dimmed { opacity } = idle_state {
            frame.fill_screen(Color::rgba(0, 0, 0, opacity));
        }

        // Lock screen overlay
        if self.lock.is_locked() {
            self.draw_lock_screen(&mut frame, layout, hover, now, p);
        }

        Ok(())
    }

    fn draw_power_menu(
        &self,
        frame: &mut Frame<'_>,
        layout: Layout,
        hover: Option<Action>,
        p: &ThemePalette,
    ) {
        let r = layout.power_menu();
        frame.rounded(
            r,
            14,
            Color {
                a: 248,
                ..p.surface
            },
        );
        frame.text(r.x + 16, r.y + 25, 14.0, p.muted, "Сеанс и питание");

        let items = [
            (0, Action::Lock, "Заблокировать", Some("L"), false),
            (
                1,
                Action::SessionLogout,
                "Завершить сеанс",
                Some("Q"),
                false,
            ),
            (
                2,
                Action::SystemPower(PowerAction::Suspend),
                "Сон",
                None,
                false,
            ),
            (
                3,
                Action::SystemPower(PowerAction::Reboot),
                if self.pending_power == Some(PowerAction::Reboot) {
                    "Подтвердить перезагрузку?"
                } else {
                    "Перезагрузка"
                },
                None,
                true,
            ),
            (
                4,
                Action::SystemPower(PowerAction::Shutdown),
                if self.pending_power == Some(PowerAction::Shutdown) {
                    "Подтвердить выключение?"
                } else {
                    "Выключение"
                },
                None,
                true,
            ),
        ];

        for (idx, action, label, shortcut, destructive) in items {
            let item = layout.power_menu_item(idx);
            let confirming = matches!(
                action,
                Action::SystemPower(p) if self.pending_power == Some(p)
            );
            let is_hovered = hover == Some(action);
            if confirming || is_hovered {
                let tint = if destructive { p.danger } else { p.accent };
                frame.rounded(
                    item,
                    8,
                    Color {
                        a: if confirming { 88 } else { 44 },
                        ..tint
                    },
                );
            }
            let text_color = if confirming {
                p.danger_text
            } else if destructive {
                p.danger_soft
            } else {
                p.fg
            };
            frame.text_clipped(
                item.x + 12,
                item.y + 24,
                item.width as i32 - 36,
                13.5,
                text_color,
                label,
            );
            if let Some(key) = shortcut {
                frame.text(
                    item.x + item.width as i32 - 22,
                    item.y + 24,
                    12.5,
                    p.accent,
                    key,
                );
            }
        }
    }

    fn draw_control_center(
        &self,
        frame: &mut Frame<'_>,
        layout: Layout,
        hover: Option<Action>,
        p: &ThemePalette,
    ) {
        let r = layout.control_center();
        frame.rounded(
            r,
            14,
            Color {
                a: 248,
                ..p.surface
            },
        );
        frame.text(r.x + 16, r.y + 26, 14.5, p.fg, "Центр управления");
        if let Some(os_name) = &self.status.current.os_name {
            frame.text_clipped(r.x + 188, r.y + 26, 136, 11.5, p.muted, os_name);
        }

        // Audio controls card
        let audio_card = layout.cc_audio_card();
        frame.rounded(audio_card, 10, p.surface_alt);
        let (vol_pct, muted) = match &self.status.current.audio {
            Some(a) => (a.percent, a.muted),
            None => (0, true),
        };
        let audio_label = match &self.status.current.audio {
            Some(a) if a.muted => format!("Без звука ({}%)", a.percent),
            Some(a) => format!("{}%", a.percent),
            None => "Нет микшера".to_owned(),
        };
        frame.text(audio_card.x + 12, audio_card.y + 20, 13.0, p.fg, "Звук");
        frame.text_clipped(
            audio_card.x + 180,
            audio_card.y + 20,
            124,
            12.0,
            if muted { p.danger_text } else { p.accent },
            &audio_label,
        );

        let bar_w = audio_card.width - 24;
        frame.rounded(
            Rect::new(audio_card.x + 12, audio_card.y + 30, bar_w, 6),
            3,
            p.surface_elevated,
        );
        let fill_w = (u32::from(vol_pct) * bar_w) / 100;
        if fill_w > 0 {
            frame.rounded(
                Rect::new(audio_card.x + 12, audio_card.y + 30, fill_w.max(6), 6),
                3,
                if muted { p.muted } else { p.accent },
            );
        }

        let mute_lbl = if muted {
            "Вкл. звук"
        } else {
            "Без звука"
        };
        for (btn, action, lbl) in [
            (layout.cc_vol_down(), Action::VolumeDown, "−5%"),
            (layout.cc_vol_mute(), Action::ToggleMute, mute_lbl),
            (layout.cc_vol_up(), Action::VolumeUp, "+5%"),
        ] {
            let is_hover = hover == Some(action);
            let bg = if is_hover {
                Color { a: 72, ..p.accent }
            } else {
                p.surface_elevated
            };
            frame.rounded(btn, 7, bg);
            frame.text_centered(btn.x + btn.width as i32 / 2, btn.y + 16, 12.0, p.fg, lbl);
        }

        // Brightness controls card (`backlight(8)` on FreeBSD)
        let bright_card = layout.cc_brightness_card();
        frame.rounded(bright_card, 10, p.surface_alt);
        let (bright_pct, bright_label) = match self.status.current.brightness {
            Some(pct) => (pct, format!("{pct}%")),
            None => (0, "Нет датчика".to_owned()),
        };
        frame.text(
            bright_card.x + 12,
            bright_card.y + 20,
            13.0,
            p.fg,
            "Яркость",
        );
        frame.text_clipped(
            bright_card.x + 180,
            bright_card.y + 20,
            124,
            12.0,
            if self.status.current.brightness.is_some() {
                p.accent
            } else {
                p.muted
            },
            &bright_label,
        );
        let b_bar_w = bright_card.width - 24;
        frame.rounded(
            Rect::new(bright_card.x + 12, bright_card.y + 29, b_bar_w, 6),
            3,
            p.surface_elevated,
        );
        let b_fill_w = (u32::from(bright_pct) * b_bar_w) / 100;
        if b_fill_w > 0 {
            frame.rounded(
                Rect::new(bright_card.x + 12, bright_card.y + 29, b_fill_w.max(6), 6),
                3,
                p.warn,
            );
        }
        for (btn, action, lbl) in [
            (layout.cc_bright_down(), Action::BrightnessDown, "−10%"),
            (layout.cc_bright_up(), Action::BrightnessUp, "+10%"),
        ] {
            let is_hover = hover == Some(action);
            let bg = if is_hover {
                Color { a: 72, ..p.accent }
            } else {
                p.surface_elevated
            };
            frame.rounded(btn, 7, bg);
            frame.text_centered(btn.x + btn.width as i32 / 2, btn.y + 16, 12.0, p.fg, lbl);
        }

        // Network, Battery, RAM & Uptime card
        let sys_card = layout.cc_system_card();
        frame.rounded(sys_card, 10, p.surface_alt);

        let (net_dot, net_text) = match &self.status.current.network {
            Some(n) if n.connected && n.is_wifi => (p.ok, format!("Wi-Fi · {}", n.iface)),
            Some(n) if n.connected => (p.ok, format!("Ethernet · {}", n.iface)),
            Some(n) => (p.danger_soft, format!("Отключено · {}", n.iface)),
            None => (p.muted, "Сеть: нет данных".to_owned()),
        };
        frame.rounded(
            Rect::new(sys_card.x + 12, sys_card.y + 14, 8, 8),
            4,
            net_dot,
        );
        frame.text_clipped(
            sys_card.x + 28,
            sys_card.y + 22,
            sys_card.width as i32 - 40,
            12.5,
            p.fg,
            &net_text,
        );

        let bat_part = match (&self.status.current.battery, self.status.current.ac_online) {
            (Some(b), _) if b.charging => format!("Батарея {}% (зарядка)", b.percent),
            (Some(b), Some(true)) => format!("Батарея {}% (от сети)", b.percent),
            (Some(b), _) => format!("Батарея {}%", b.percent),
            (None, Some(true)) => "Питание от сети".to_owned(),
            (None, Some(false)) => "От батареи (нет данных %)".to_owned(),
            (None, None) => "Питание: нет данных".to_owned(),
        };
        let pwr_line = match self.status.current.uptime_secs {
            Some(secs) => format!("{bat_part} · {}", format_uptime(secs)),
            None => bat_part,
        };
        frame.rounded(
            Rect::new(sys_card.x + 12, sys_card.y + 38, 8, 8),
            4,
            p.accent,
        );
        frame.text_clipped(
            sys_card.x + 28,
            sys_card.y + 46,
            sys_card.width as i32 - 40,
            12.0,
            p.muted,
            &pwr_line,
        );

        let (mem_text, mem_pct) = match self.status.current.memory {
            Some(m) => {
                let used_gb = m.used_mib as f64 / 1024.0;
                let total_gb = m.total_mib as f64 / 1024.0;
                let pct = m.percent();
                (
                    format!("ОЗУ: {used_gb:.1} / {total_gb:.1} ГБ ({pct}%)"),
                    pct,
                )
            }
            None => ("ОЗУ: нет данных".to_owned(), 0),
        };
        frame.text_clipped(
            sys_card.x + 12,
            sys_card.y + 70,
            sys_card.width as i32 - 24,
            12.0,
            p.fg,
            &mem_text,
        );
        let mem_bar_w = sys_card.width - 24;
        frame.rounded(
            Rect::new(sys_card.x + 12, sys_card.y + 80, mem_bar_w, 6),
            3,
            p.surface_elevated,
        );
        let mem_fill_w = (u32::from(mem_pct) * mem_bar_w) / 100;
        if mem_fill_w > 0 {
            let mem_color = if mem_pct >= 85 {
                p.danger
            } else if mem_pct >= 65 {
                p.warn
            } else {
                p.ok
            };
            frame.rounded(
                Rect::new(sys_card.x + 12, sys_card.y + 80, mem_fill_w.max(6), 6),
                3,
                mem_color,
            );
        }

        // Quick actions row
        let dnd_active = self.notifications.do_not_disturb();
        let dnd_btn = layout.cc_dnd_button();
        let dnd_bg = if dnd_active {
            Color {
                a: 72,
                ..p.danger_soft
            }
        } else if hover == Some(Action::ToggleDnd) {
            Color { a: 52, ..p.accent }
        } else {
            p.surface_alt
        };
        frame.rounded(dnd_btn, 9, dnd_bg);
        frame.text_centered(
            dnd_btn.x + dnd_btn.width as i32 / 2,
            dnd_btn.y + 23,
            12.5,
            if dnd_active { p.danger_text } else { p.fg },
            if dnd_active {
                "Тихо: вкл."
            } else {
                "Не беспокоить"
            },
        );

        let term_btn = layout.cc_terminal_button();
        let term_bg = if hover == Some(Action::Terminal) {
            Color { a: 52, ..p.accent }
        } else {
            p.surface_alt
        };
        frame.rounded(term_btn, 9, term_bg);
        frame.text_centered(
            term_btn.x + term_btn.width as i32 / 2,
            term_btn.y + 23,
            12.5,
            p.fg,
            "Терминал",
        );
    }

    fn draw_notifications(
        &self,
        frame: &mut Frame<'_>,
        layout: Layout,
        hover: Option<Action>,
        p: &ThemePalette,
    ) {
        for (index, notif) in self.notifications.visible().into_iter().enumerate() {
            let r = toast_rect(layout.width, index);
            let strip_color = match notif.urgency {
                Urgency::Critical => p.danger,
                Urgency::Normal => p.accent,
                Urgency::Low => p.muted,
            };
            let is_hovered = hover == Some(Action::DismissNotification(notif.id));
            frame.rounded(
                r,
                12,
                if is_hovered {
                    p.surface_hover
                } else {
                    p.surface_alt
                },
            );
            frame.rounded(
                Rect::new(r.x + 6, r.y + 10, 4, r.height - 20),
                2,
                strip_color,
            );

            let close = close_button_rect(r);
            if is_hovered {
                frame.rounded(
                    close,
                    6,
                    Color {
                        a: 48,
                        ..strip_color
                    },
                );
            }
            frame.text(close.x + 6, close.y + 16, 14.0, p.muted, "×");

            let text_max = r.width as i32 - 54;
            frame.text_clipped(r.x + 18, r.y + 26, text_max, 14.0, p.fg, &notif.title);
            if !notif.body.is_empty() {
                frame.text_clipped(r.x + 18, r.y + 49, text_max, 12.5, p.muted, &notif.body);
            }
        }
    }

    fn draw_lock_screen(
        &self,
        frame: &mut Frame<'_>,
        layout: Layout,
        hover: Option<Action>,
        now: Instant,
        p: &ThemePalette,
    ) {
        frame.fill_screen(p.lock_veil);

        let shift = self.lock.oled_shift(self.theme, now);
        let card = layout.lock_card(shift);
        frame.rounded(card, 18, p.lock_card);

        let (time_str, date_str) = self.lock.format_now();
        let card_cx = card.x + card.width as i32 / 2;
        frame.text_centered(card_cx, card.y + 62, 42.0, p.fg, &time_str);
        frame.text_centered(card_cx, card.y + 88, 14.0, p.muted, &date_str);

        let user_line = format!("Экран заблокирован · {}", self.lock.user_label());
        frame.text_clipped(
            card.x + 28,
            card.y + 122,
            card.width as i32 - 56,
            14.0,
            p.accent,
            &user_line,
        );

        // Passcode input field or quick-unlock hint
        let input_box = Rect::new(card.x + 28, card.y + 138, card.width - 56, 36);
        frame.rounded(input_box, 9, p.surface_elevated);
        if self.lock.requires_passcode() {
            let dots = if self.lock.input_len() == 0 {
                "Введите код доступа...".to_owned()
            } else {
                "•".repeat(self.lock.input_len().min(28))
            };
            let color = if self.lock.input_len() == 0 {
                p.muted
            } else {
                p.fg
            };
            frame.text_clipped(
                input_box.x + 12,
                input_box.y + 23,
                input_box.width as i32 - 24,
                14.0,
                color,
                &dots,
            );
        } else {
            frame.text_clipped(
                input_box.x + 12,
                input_box.y + 23,
                input_box.width as i32 - 24,
                13.0,
                p.muted,
                "Нажмите Enter для разблокировки",
            );
        }

        if let Some(status) = self.lock.status_message() {
            frame.text_clipped(
                card.x + 28,
                card.y + 194,
                card.width as i32 - 56,
                12.5,
                p.danger_soft,
                status,
            );
        } else if !self.notifications.is_empty() {
            let badge = format!("Скрытых уведомлений: {}", self.notifications.active_count());
            frame.text_clipped(
                card.x + 28,
                card.y + 194,
                card.width as i32 - 56,
                12.5,
                p.muted,
                &badge,
            );
        }

        let btn = layout.unlock_button(shift);
        let btn_color = Color {
            a: if hover == Some(Action::UnlockButton) {
                96
            } else {
                56
            },
            ..p.accent
        };
        frame.rounded(btn, 10, btn_color);
        frame.text_centered(
            btn.x + btn.width as i32 / 2,
            btn.y + 27,
            15.0,
            p.fg,
            "Разблокировать",
        );
    }

    fn draw_oled_blank(&self, frame: &mut Frame<'_>, layout: Layout, now: Instant) {
        let p = Theme::Oled.palette();
        let shift = self.lock.oled_shift(Theme::Oled, now);
        let (time_str, date_str) = self.lock.format_now();
        let cx = layout.width / 2 + shift.0;
        let cy = layout.height / 2 + shift.1;
        // Very dim text to prevent OLED pixel wear while still showing lock state.
        frame.text_centered(cx, cy, 42.0, p.oled_dim_fg, &time_str);
        frame.text_centered(cx, cy + 28, 14.0, p.oled_dim_sub, &date_str);
    }
}

fn current_minute_bucket() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs()
        / 60
}

struct Frame<'a> {
    canvas: Canvas<'a>,
    width: u32,
    height: u32,
    layout: Layout,
    font: &'a Font,
}

impl Frame<'_> {
    fn fill_screen(&mut self, color: Color) {
        self.canvas
            .rect(Rect::new(0, 0, self.width, self.height), color);
    }

    fn rect(&mut self, rect: Rect, color: Color) {
        self.canvas.rect(self.layout.rect(rect), color);
    }

    fn rounded(&mut self, rect: Rect, radius: i32, color: Color) {
        let r = self.layout.rect(rect);
        let radius = self
            .layout
            .pixel(radius)
            .min(r.width as i32 / 2)
            .min(r.height as i32 / 2);
        let height = r.height as i32;
        self.canvas.rect(
            Rect::new(r.x, r.y + radius, r.width, (height - radius * 2) as u32),
            color,
        );
        for row in 0..radius {
            let dy = f64::from(radius - row) - 0.5;
            let inset = radius - (f64::from(radius).powi(2) - dy * dy).sqrt().round() as i32;
            let width = r.width - 2 * inset as u32;
            self.canvas
                .rect(Rect::new(r.x + inset, r.y + row, width, 1), color);
            self.canvas.rect(
                Rect::new(r.x + inset, r.y + height - 1 - row, width, 1),
                color,
            );
        }
    }

    fn text(&mut self, x: i32, baseline: i32, size: f32, color: Color, value: &str) {
        let mut cursor = self.layout.pixel(x) as f32;
        let baseline = self.layout.pixel(baseline);
        let px_size = size * self.layout.scale as f32;
        for glyph in value.chars() {
            let (metrics, mask) = self.font.rasterize(glyph, px_size);
            let r = Rect::new(
                cursor.round() as i32 + metrics.xmin,
                baseline - metrics.ymin - metrics.height as i32,
                metrics.width as u32,
                metrics.height as u32,
            );
            self.canvas
                .mask(r, color, &mask, metrics.width)
                .expect("font coverage dimensions");
            cursor += metrics.advance_width;
        }
    }

    fn text_centered(
        &mut self,
        center_x: i32,
        baseline: i32,
        size: f32,
        color: Color,
        value: &str,
    ) {
        let px_size = size * self.layout.scale as f32;
        let width_px: f32 = value
            .chars()
            .map(|ch| self.font.metrics(ch, px_size).advance_width)
            .sum();
        let start_logical =
            center_x - (f64::from(width_px) / (2.0 * self.layout.scale)).round() as i32;
        self.text(start_logical, baseline, size, color, value);
    }

    fn text_clipped(
        &mut self,
        x: i32,
        baseline: i32,
        max_logical_width: i32,
        size: f32,
        color: Color,
        value: &str,
    ) {
        if max_logical_width <= 0 {
            return;
        }
        let max_px = self.layout.pixel(max_logical_width) as f32;
        let px_size = size * self.layout.scale as f32;
        let ellipsis_w = self.font.metrics('…', px_size).advance_width;

        let mut total_w = 0.0f32;
        for ch in value.chars() {
            total_w += self.font.metrics(ch, px_size).advance_width;
        }
        if total_w <= max_px {
            self.text(x, baseline, size, color, value);
            return;
        }

        let mut clipped = String::new();
        let mut acc = 0.0f32;
        let limit = (max_px - ellipsis_w).max(0.0);
        for ch in value.chars() {
            let adv = self.font.metrics(ch, px_size).advance_width;
            if acc + adv > limit {
                break;
            }
            acc += adv;
            clipped.push(ch);
        }
        clipped.push('…');
        self.text(x, baseline, size, color, &clipped);
    }
}

fn load_font() -> Result<Vec<u8>, Box<dyn Error>> {
    if let Some(path) = std::env::var_os("AMEDE_FONT") {
        return Ok(std::fs::read(PathBuf::from(path))?);
    }
    for path in [
        "C:/Windows/Fonts/segoeui.ttf",
        "/usr/local/share/fonts/dejavu/DejaVuSans.ttf",
        "/usr/local/share/fonts/noto/NotoSans-Regular.ttf",
        "/usr/local/share/fonts/Liberation/LiberationSans-Regular.ttf",
        "/usr/share/fonts/truetype/dejavu/DejaVuSans.ttf",
        "/System/Library/Fonts/Supplemental/Arial.ttf",
    ] {
        if let Ok(bytes) = std::fs::read(path) {
            return Ok(bytes);
        }
    }
    Err("no UI font found; set AMEDE_FONT to a TrueType font with Cyrillic glyphs".into())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::lock::IdlePolicy;

    fn test_scene(theme: Theme, now: Instant) -> Option<Scene> {
        let lock = LockScreen::with_config(now, IdlePolicy::default(), None, "test".to_owned(), 0);
        Scene::with_lock(theme, lock, now).ok()
    }

    #[test]
    fn hit_blocks_desktop_surfaces_when_locked() {
        let now = Instant::now();
        let Some(mut scene) = test_scene(Theme::Oled, now) else {
            return;
        };
        let layout = Layout::new(1100, 700);

        // Unlocked: hitting Lock button and DND button works
        let lock_btn = layout.lock_button();
        assert_eq!(
            layout.hit(
                f64::from(lock_btn.x + 10),
                f64::from(lock_btn.y + 10),
                &scene,
                now
            ),
            Some(Action::Lock)
        );
        let dnd_btn = layout.dnd_button();
        assert_eq!(
            layout.hit(
                f64::from(dnd_btn.x + 10),
                f64::from(dnd_btn.y + 10),
                &scene,
                now
            ),
            Some(Action::ToggleDnd)
        );

        // Push a notification and verify clicking it yields DismissNotification
        let id = scene.notify("Test", "Body", Urgency::Normal, now);
        let toast = toast_rect(layout.width, 0);
        assert_eq!(
            layout.hit(
                f64::from(toast.x + 20),
                f64::from(toast.y + 20),
                &scene,
                now
            ),
            Some(Action::DismissNotification(id))
        );

        // Engage lock: top bar, dock, and notification hits must all return None
        scene.lock.lock(now);
        assert_eq!(
            layout.hit(
                f64::from(lock_btn.x + 10),
                f64::from(lock_btn.y + 10),
                &scene,
                now
            ),
            None
        );
        assert_eq!(
            layout.hit(
                f64::from(toast.x + 20),
                f64::from(toast.y + 20),
                &scene,
                now
            ),
            None
        );
        let dock0 = layout.dock_button(0);
        assert_eq!(
            layout.hit(
                f64::from(dock0.x + 10),
                f64::from(dock0.y + 10),
                &scene,
                now
            ),
            None
        );

        // Unlock button is hittable while locked (visible)
        let unlock = layout.unlock_button((0, 0));
        assert_eq!(
            layout.hit(
                f64::from(unlock.x + 20),
                f64::from(unlock.y + 20),
                &scene,
                now
            ),
            Some(Action::UnlockButton)
        );

        // Power menu items are blocked when locked and hittable when unlocked
        scene.power_menu = true;
        let logout_item = layout.power_menu_item(1);
        assert_eq!(
            layout.hit(
                f64::from(logout_item.x + 15),
                f64::from(logout_item.y + 15),
                &scene,
                now
            ),
            None
        );

        // Once OLED-blanked, even the Unlock button area is not hittable
        let t_blank = now + Duration::from_secs(crate::lock::DEFAULT_OLED_BLANK_SECS + 5);
        let shift = scene.lock.oled_shift(Theme::Oled, t_blank);
        let blank_unlock = layout.unlock_button(shift);
        assert_eq!(
            layout.hit(
                f64::from(blank_unlock.x + 20),
                f64::from(blank_unlock.y + 20),
                &scene,
                t_blank
            ),
            None
        );

        // Unlocked with power menu open -> clicking logout item yields SessionLogout,
        // and clicking the power menu header/padding consumes the click instead of
        // dismissing a notification toast underneath.
        assert_eq!(scene.lock.submit(now), crate::lock::UnlockResult::Unlocked);
        assert_eq!(
            layout.hit(
                f64::from(logout_item.x + 15),
                f64::from(logout_item.y + 15),
                &scene,
                now
            ),
            Some(Action::SessionLogout)
        );
        let menu_rect = layout.power_menu();
        assert_eq!(
            layout.hit(
                f64::from(menu_rect.x + 12),
                f64::from(menu_rect.y + 12),
                &scene,
                now
            ),
            Some(Action::PopupSurface)
        );

        // Control Center hit-testing and popup surface consumption
        scene.power_menu = false;
        let status_btn = layout.status_button();
        assert_eq!(
            layout.hit(
                f64::from(status_btn.x + 12),
                f64::from(status_btn.y + 12),
                &scene,
                now
            ),
            Some(Action::ControlCenter)
        );
        scene.control_center = true;
        let vol_up = layout.cc_vol_up();
        assert_eq!(
            layout.hit(
                f64::from(vol_up.x + 10),
                f64::from(vol_up.y + 10),
                &scene,
                now
            ),
            Some(Action::VolumeUp)
        );
        let cc_rect = layout.control_center();
        assert_eq!(
            layout.hit(
                f64::from(cc_rect.x + 12),
                f64::from(cc_rect.y + 12),
                &scene,
                now
            ),
            Some(Action::PopupSurface)
        );

        // Even if both popups were somehow open at once, Control Center (painted on top)
        // takes precedence over the underlying power menu so VolumeUp never triggers logout.
        scene.power_menu = true;
        assert_eq!(
            layout.hit(
                f64::from(vol_up.x + 10),
                f64::from(vol_up.y + 10),
                &scene,
                now
            ),
            Some(Action::VolumeUp)
        );
        let bright_up = layout.cc_bright_up();
        assert_eq!(
            layout.hit(
                f64::from(bright_up.x + 10),
                f64::from(bright_up.y + 10),
                &scene,
                now
            ),
            Some(Action::BrightnessUp)
        );

        // Launcher with discovered XDG desktop apps
        scene.close_popups();
        scene.apps = DesktopApp::sample_list();
        scene.launcher = true;
        let app0 = layout.launcher_app_item(scene.apps.len(), 0);
        assert_eq!(
            layout.hit(f64::from(app0.x + 12), f64::from(app0.y + 12), &scene, now),
            Some(Action::LaunchApp(0))
        );
    }

    #[test]
    fn oled_blanked_renders_nearly_all_black_pixels() {
        let t0 = Instant::now();
        let Some(mut scene) = test_scene(Theme::Oled, t0) else {
            return;
        };
        scene.lock.lock(t0);
        let t_blank = t0 + Duration::from_secs(crate::lock::DEFAULT_OLED_BLANK_SECS + 5);
        let mut pixels = vec![0x112233u32; 640 * 420];
        scene.draw(640, 420, &mut pixels, None, t_blank).unwrap();
        let black_count = pixels.iter().filter(|&&p| p == 0).count();
        // >98% of pixels should be pure black #000000 for OLED burn-in protection.
        assert!(black_count * 100 / pixels.len() >= 98);
    }

    #[test]
    fn tick_picks_up_external_theme_file_changes() {
        let t0 = Instant::now();
        let Some(mut scene) = test_scene(Theme::Amaterasu, t0) else {
            return;
        };
        let path = std::env::temp_dir().join(format!(
            "amede-live-theme-{}-{}.txt",
            std::process::id(),
            SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        std::fs::write(&path, "Amaterasu\n").unwrap();
        scene.theme_file = Some(path.clone());
        scene.last_theme_file_value = Some(Theme::Amaterasu);

        // No change on disk yet -> theme stays Amaterasu.
        let t1 = t0 + SPOOL_POLL_INTERVAL + Duration::from_millis(50);
        let _ = scene.tick(t1);
        assert_eq!(scene.theme, Theme::Amaterasu);

        // Simulate `ame-theme sakura` writing the persisted theme file.
        std::fs::write(&path, "Sakura\n").unwrap();
        let t2 = t1 + SPOOL_POLL_INTERVAL + Duration::from_millis(50);
        assert!(scene.tick(t2));
        assert_eq!(scene.theme, Theme::Sakura);

        let _ = std::fs::remove_file(&path);
    }
}
