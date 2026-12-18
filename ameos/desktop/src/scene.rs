// SPDX-License-Identifier: BSD-2-Clause
use crate::{
    lock::{IdleState, LockScreen},
    notifications::{close_button_rect, toast_rect, NotificationCenter, Urgency},
    status::{StatusPoller, SystemStatus},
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
pub enum Theme {
    Amaterasu,
    Sakura,
    Oled,
}

impl Theme {
    pub const ALL: [Self; 3] = [Self::Amaterasu, Self::Sakura, Self::Oled];

    pub fn parse(name: &str) -> Option<Self> {
        Self::ALL
            .into_iter()
            .find(|theme| theme.name().eq_ignore_ascii_case(name))
    }

    pub fn name(self) -> &'static str {
        match self {
            Self::Amaterasu => "Amaterasu",
            Self::Sakura => "Sakura",
            Self::Oled => "OLED",
        }
    }

    pub fn accent(self) -> Color {
        hex(match self {
            Self::Amaterasu => 0xbea5ff,
            Self::Sakura => 0xffb1c8,
            Self::Oled => 0xc5cfdd,
        })
    }
}

pub const fn hex(value: u32) -> Color {
    Color::rgb((value >> 16) as u8, (value >> 8) as u8, value as u8)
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
    TestNotification,
    ToggleDnd,
    Lock,
    ToggleMute,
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

    fn dock_button(self, index: i32) -> Rect {
        Rect::new(
            self.width / 2 - 159 + index * 158,
            self.height - 82,
            152,
            52,
        )
    }

    fn launcher(self) -> Rect {
        Rect::new(self.width / 2 - 166, self.height - 305, 332, 200)
    }

    fn launcher_item(self, index: i32) -> Rect {
        let r = self.launcher();
        Rect::new(r.x + 12, r.y + 42 + index * 50, r.width - 24, 44)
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
        if scene.status.current.audio.is_some() && self.rect(self.status_button()).contains(px, py)
        {
            return Some(Action::ToggleMute);
        }
        for (index, theme) in Theme::ALL.into_iter().enumerate() {
            if self.rect(self.theme_button(index)).contains(px, py) {
                return Some(Action::Theme(theme));
            }
        }
        if scene.launcher && self.rect(self.launcher()).contains(px, py) {
            if self.rect(self.launcher_item(0)).contains(px, py) {
                return Some(Action::Terminal);
            }
            if self.rect(self.launcher_item(1)).contains(px, py) {
                return Some(Action::TestNotification);
            }
            if self.rect(self.launcher_item(2)).contains(px, py) {
                return Some(Action::Lock);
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
    pub pending_power: Option<PowerAction>,
    pub notifications: NotificationCenter,
    pub lock: LockScreen,
    pub status: StatusPoller,
    spool_path: Option<PathBuf>,
    spool_dir: Option<PathBuf>,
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
            pending_power: None,
            notifications: NotificationCenter::new(),
            lock,
            // Start empty and let background StatusPoller fill readings without
            // blocking startup or the window event loop.
            status: StatusPoller::new(SystemStatus::empty()),
            spool_path: NotificationCenter::default_spool_path(),
            spool_dir: NotificationCenter::default_spool_dir(),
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
            pending_power: None,
            notifications: NotificationCenter::new(),
            lock,
            status: StatusPoller::new(SystemStatus::empty()),
            spool_path: None,
            spool_dir: None,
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
        self.pending_power = None;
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
        }

        let mut changed = false;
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
        if self.spool_path.is_some() || self.spool_dir.is_some() {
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
        let fg = hex(0xf8f4ff);
        let muted = hex(0xc7bed5);
        let accent = self.theme.accent();
        let panel = Color::rgba(18, 14, 28, 224);

        // Top panel
        frame.rounded(Rect::new(22, 16, (layout.width - 44) as u32, 50), 14, panel);
        frame.rounded(Rect::new(36, 28, 26, 26), 8, accent);
        frame.rounded(Rect::new(42, 35, 14, 12), 4, hex(0x272036));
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

        // Top bar right: system status pill (network / volume / battery)
        if let Some(status_label) = self.status.current.compact_label() {
            let status_rect = layout.status_button();
            if hover == Some(Action::ToggleMute) {
                frame.rounded(status_rect, 8, Color { a: 32, ..accent });
            } else {
                frame.rounded(status_rect, 8, Color::rgba(255, 255, 255, 12));
            }
            frame.text_clipped(
                status_rect.x + 10,
                status_rect.y + 22,
                status_rect.width as i32 - 20,
                11.5,
                muted,
                &status_label,
            );
        }

        // Top bar: DND / Notifications toggle pill
        let dnd_rect = layout.dnd_button();
        let dnd = self.notifications.do_not_disturb();
        if dnd || hover == Some(Action::ToggleDnd) {
            frame.rounded(
                dnd_rect,
                8,
                Color {
                    a: if dnd { 60 } else { 28 },
                    ..if dnd { hex(0xff8fa3) } else { accent }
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
            if dnd { hex(0xffb1c8) } else { fg },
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
                    ..hex(0xff8fa3)
                },
            );
        }
        let pwr_cx = pwr_rect.x + pwr_rect.width as i32 / 2;
        let pwr_cy = pwr_rect.y + pwr_rect.height as i32 / 2;
        frame.rounded(Rect::new(pwr_cx - 8, pwr_cy - 8, 16, 16), 8, hex(0xff8fa3));
        frame.rounded(
            Rect::new(pwr_cx - 5, pwr_cy - 5, 10, 10),
            5,
            Color::rgba(18, 14, 28, 255),
        );
        frame.rect(
            Rect::new(pwr_cx - 3, pwr_cy - 9, 6, 5),
            Color::rgba(18, 14, 28, 255),
        );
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
            frame.rounded(Rect::new(r.x + 10, r.y + 10, 32, 32), 9, hex(0x382b4c));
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
            let r = layout.launcher();
            frame.rounded(r, 16, panel);
            frame.text(r.x + 19, r.y + 29, 16.0, fg, "Приложения");
            for (idx, action, label, shortcut) in [
                (0, Action::Terminal, "Открыть терминал", "T"),
                (1, Action::TestNotification, "Тестовое уведомление", "N"),
                (2, Action::Lock, "Заблокировать экран", "L"),
            ] {
                let item = layout.launcher_item(idx);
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
        }

        // Notification toasts (never reveal notification text on lock screen)
        if !self.lock.is_locked() {
            self.draw_notifications(&mut frame, layout, hover, fg, muted, accent);
        }

        // Power & session dropdown menu (rendered above toasts while unlocked)
        if self.power_menu && !self.lock.is_locked() {
            self.draw_power_menu(&mut frame, layout, hover, fg, muted, accent, panel);
        }

        // Idle dimming veil (especially important for OLED static chrome protection)
        if let IdleState::Dimmed { opacity } = idle_state {
            frame.fill_screen(Color::rgba(0, 0, 0, opacity));
        }

        // Lock screen overlay
        if self.lock.is_locked() {
            self.draw_lock_screen(&mut frame, layout, hover, now, fg, muted, accent);
        }

        Ok(())
    }

    #[allow(clippy::too_many_arguments)]
    fn draw_power_menu(
        &self,
        frame: &mut Frame<'_>,
        layout: Layout,
        hover: Option<Action>,
        fg: Color,
        muted: Color,
        accent: Color,
        panel: Color,
    ) {
        let r = layout.power_menu();
        frame.rounded(r, 14, panel);
        frame.text(r.x + 16, r.y + 25, 14.0, muted, "Сеанс и питание");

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
                let tint = if destructive { hex(0xff6b8b) } else { accent };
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
                hex(0xffb1c8)
            } else if destructive {
                hex(0xff9bb0)
            } else {
                fg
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
                    accent,
                    key,
                );
            }
        }
    }

    fn draw_notifications(
        &self,
        frame: &mut Frame<'_>,
        layout: Layout,
        hover: Option<Action>,
        fg: Color,
        muted: Color,
        accent: Color,
    ) {
        let card_bg = Color::rgba(22, 17, 34, 236);
        for (index, notif) in self.notifications.visible().into_iter().enumerate() {
            let r = toast_rect(layout.width, index);
            let strip_color = match notif.urgency {
                Urgency::Critical => hex(0xff6b8b),
                Urgency::Normal => accent,
                Urgency::Low => muted,
            };
            let is_hovered = hover == Some(Action::DismissNotification(notif.id));
            frame.rounded(
                r,
                12,
                if is_hovered {
                    Color::rgba(34, 27, 50, 244)
                } else {
                    card_bg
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
            frame.text(close.x + 6, close.y + 16, 14.0, muted, "×");

            let text_max = r.width as i32 - 54;
            frame.text_clipped(r.x + 18, r.y + 26, text_max, 14.0, fg, &notif.title);
            if !notif.body.is_empty() {
                frame.text_clipped(r.x + 18, r.y + 49, text_max, 12.5, muted, &notif.body);
            }
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn draw_lock_screen(
        &self,
        frame: &mut Frame<'_>,
        layout: Layout,
        hover: Option<Action>,
        now: Instant,
        fg: Color,
        muted: Color,
        accent: Color,
    ) {
        let veil = if self.theme == Theme::Oled {
            Color::rgba(0, 0, 0, 244)
        } else {
            Color::rgba(10, 8, 18, 218)
        };
        frame.fill_screen(veil);

        let shift = self.lock.oled_shift(self.theme, now);
        let card = layout.lock_card(shift);
        let card_bg = if self.theme == Theme::Oled {
            Color::rgba(10, 11, 16, 250)
        } else {
            Color::rgba(24, 19, 38, 242)
        };
        frame.rounded(card, 18, card_bg);

        let (time_str, date_str) = self.lock.format_now();
        let card_cx = card.x + card.width as i32 / 2;
        frame.text_centered(card_cx, card.y + 62, 42.0, fg, &time_str);
        frame.text_centered(card_cx, card.y + 88, 14.0, muted, &date_str);

        let user_line = format!("Экран заблокирован · {}", self.lock.user_label());
        frame.text_clipped(
            card.x + 28,
            card.y + 122,
            card.width as i32 - 56,
            14.0,
            accent,
            &user_line,
        );

        // Passcode input field or quick-unlock hint
        let input_box = Rect::new(card.x + 28, card.y + 138, card.width - 56, 36);
        frame.rounded(input_box, 9, Color::rgba(42, 34, 62, 220));
        if self.lock.requires_passcode() {
            let dots = if self.lock.input_len() == 0 {
                "Введите код доступа...".to_owned()
            } else {
                "•".repeat(self.lock.input_len().min(28))
            };
            let color = if self.lock.input_len() == 0 {
                muted
            } else {
                fg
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
                muted,
                "Нажмите Enter для разблокировки",
            );
        }

        if let Some(status) = self.lock.status_message() {
            frame.text_clipped(
                card.x + 28,
                card.y + 194,
                card.width as i32 - 56,
                12.5,
                hex(0xff7b9c),
                status,
            );
        } else if !self.notifications.is_empty() {
            let badge = format!("Скрытых уведомлений: {}", self.notifications.active_count());
            frame.text_clipped(
                card.x + 28,
                card.y + 194,
                card.width as i32 - 56,
                12.5,
                muted,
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
            ..accent
        };
        frame.rounded(btn, 10, btn_color);
        frame.text_centered(
            btn.x + btn.width as i32 / 2,
            btn.y + 27,
            15.0,
            fg,
            "Разблокировать",
        );
    }

    fn draw_oled_blank(&self, frame: &mut Frame<'_>, layout: Layout, now: Instant) {
        let shift = self.lock.oled_shift(Theme::Oled, now);
        let (time_str, date_str) = self.lock.format_now();
        let cx = layout.width / 2 + shift.0;
        let cy = layout.height / 2 + shift.1;
        // Very dim text to prevent OLED pixel wear while still showing lock state.
        let dim_fg = hex(0x525866);
        let dim_sub = hex(0x323742);
        frame.text_centered(cx, cy, 42.0, dim_fg, &time_str);
        frame.text_centered(cx, cy + 28, 14.0, dim_sub, &date_str);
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
}
