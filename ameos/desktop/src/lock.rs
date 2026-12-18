// SPDX-License-Identifier: BSD-2-Clause
//! Screen lock, idle auto-lock, and OLED burn-in protection for AmeDE.
//!
//! Authentication supports two modes without requiring root privileges:
//! - Passcode mode: configured via `AMEDE_LOCK_PASSCODE` (hashed in memory on
//!   startup) or a salted SHA-256 hash stored at
//!   `$XDG_CONFIG_HOME/amede/lock.hash` (`v1$<hex-salt>$<hex-sha256>`).
//! - Prototype quick-lock mode: when no passcode is configured, locking still
//!   shields the desktop and blocks all desktop shortcuts/clicks until the user
//!   explicitly unlocks (Enter or Unlock button).
//!
//! Note: Full OS-level PAM authentication and Wayland `ext-session-lock-v1`
//! compositor grabs belong to the next security hardening milestone.

use crate::scene::Theme;
use std::{
    fs, io,
    path::{Path, PathBuf},
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};

pub const DEFAULT_IDLE_DIM_SECS: u64 = 180;
pub const DEFAULT_IDLE_LOCK_SECS: u64 = 300;
pub const DEFAULT_OLED_BLANK_SECS: u64 = 60;
pub const OLED_PIXEL_SHIFT_SECS: u64 = 30;
pub const MAX_PASSCODE_LEN: usize = 64;
const HASH_ITERATIONS: u32 = 4096;
#[cfg_attr(not(feature = "window"), allow(dead_code))]
const BACKOFF_THRESHOLD: u32 = 3;
#[cfg_attr(not(feature = "window"), allow(dead_code))]
const MAX_BACKOFF_SECS: u64 = 15;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum IdleState {
    Active,
    /// Dim static desktop elements (stronger on OLED to reduce burn-in).
    Dimmed {
        opacity: u8,
    },
    /// Lock screen engaged.
    Locked,
    /// OLED deep blackout while locked: pure `#000000` with pixel-shifted dim clock.
    OledBlanked,
}

#[cfg_attr(not(feature = "window"), allow(dead_code))]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum UnlockResult {
    Unlocked,
    WrongPasscode,
    RateLimited { retry_after: Duration },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct IdlePolicy {
    pub dim_after: Option<Duration>,
    pub lock_after: Option<Duration>,
    pub oled_blank_after: Duration,
}

impl Default for IdlePolicy {
    fn default() -> Self {
        Self {
            dim_after: Some(Duration::from_secs(DEFAULT_IDLE_DIM_SECS)),
            lock_after: Some(Duration::from_secs(DEFAULT_IDLE_LOCK_SECS)),
            oled_blank_after: Duration::from_secs(DEFAULT_OLED_BLANK_SECS),
        }
    }
}

impl IdlePolicy {
    pub fn from_env() -> Self {
        let mut policy = Self::default();
        if let Some(secs) = parse_env_secs("AMEDE_IDLE_DIM_SECS") {
            policy.dim_after = (secs > 0).then_some(Duration::from_secs(secs));
        }
        if let Some(secs) = parse_env_secs("AMEDE_IDLE_LOCK_SECS") {
            policy.lock_after = (secs > 0).then_some(Duration::from_secs(secs));
        }
        if let Some(secs) = parse_env_secs("AMEDE_OLED_BLANK_SECS") {
            policy.oled_blank_after = Duration::from_secs(secs.max(5));
        }
        policy
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SaltedHash {
    salt: [u8; 16],
    digest: [u8; 32],
}

impl SaltedHash {
    pub fn from_passcode(passcode: &str, salt: [u8; 16]) -> Self {
        let digest = derive_key(passcode.as_bytes(), &salt);
        Self { salt, digest }
    }

    #[cfg_attr(not(feature = "window"), allow(dead_code))]
    pub fn verify(&self, candidate: &str) -> bool {
        let actual = derive_key(candidate.as_bytes(), &self.salt);
        ct_eq(&self.digest, &actual)
    }

    pub fn format(&self) -> String {
        format!("v1${}${}", encode_hex(&self.salt), encode_hex(&self.digest))
    }

    pub fn parse(line: &str) -> Option<Self> {
        let mut parts = line.trim().split('$');
        if parts.next()? != "v1" {
            return None;
        }
        let salt_hex = parts.next()?;
        let digest_hex = parts.next()?;
        if parts.next().is_some() {
            return None;
        }
        let salt_bytes = decode_hex(salt_hex)?;
        let digest_bytes = decode_hex(digest_hex)?;
        let salt: [u8; 16] = salt_bytes.try_into().ok()?;
        let digest: [u8; 32] = digest_bytes.try_into().ok()?;
        Some(Self { salt, digest })
    }
}

pub struct LockScreen {
    locked: bool,
    locked_at: Option<Instant>,
    last_activity: Instant,
    last_observed_idle: IdleState,
    policy: IdlePolicy,
    passcode_hash: Option<SaltedHash>,
    env_passcode: bool,
    hash_path: Option<PathBuf>,
    input: String,
    #[cfg_attr(not(feature = "window"), allow(dead_code))]
    failed_attempts: u32,
    backoff_until: Option<Instant>,
    status_message: Option<String>,
    user_label: String,
    explicit_tz_offset_secs: Option<i64>,
}

impl LockScreen {
    pub fn new(now: Instant) -> Result<Self, String> {
        let (passcode_hash, env_passcode, hash_path) = load_passcode_hash_with_source()?;
        let policy = IdlePolicy::from_env();
        let user_label = detect_user_label();
        let explicit_tz_offset_secs = detect_explicit_tz_offset_secs();
        let mut screen = Self::with_config(
            now,
            policy,
            passcode_hash,
            user_label,
            explicit_tz_offset_secs.unwrap_or(0),
        );
        screen.env_passcode = env_passcode;
        screen.hash_path = hash_path;
        screen.explicit_tz_offset_secs = explicit_tz_offset_secs;
        Ok(screen)
    }

    pub fn with_config(
        now: Instant,
        policy: IdlePolicy,
        passcode_hash: Option<SaltedHash>,
        user_label: String,
        tz_offset_secs: i64,
    ) -> Self {
        Self {
            locked: false,
            locked_at: None,
            last_activity: now,
            last_observed_idle: IdleState::Active,
            policy,
            passcode_hash,
            env_passcode: true,
            hash_path: None,
            input: String::new(),
            failed_attempts: 0,
            backoff_until: None,
            status_message: None,
            user_label,
            explicit_tz_offset_secs: Some(tz_offset_secs),
        }
    }

    pub fn is_locked(&self) -> bool {
        self.locked
    }

    pub fn requires_passcode(&self) -> bool {
        self.passcode_hash.is_some()
    }

    pub fn input_len(&self) -> usize {
        self.input.chars().count()
    }

    pub fn user_label(&self) -> &str {
        &self.user_label
    }

    pub fn status_message(&self) -> Option<&str> {
        self.status_message.as_deref()
    }

    #[cfg_attr(not(feature = "window"), allow(dead_code))]
    pub fn set_status_message(&mut self, msg: impl Into<String>) {
        self.status_message = Some(msg.into());
    }

    /// Reload the persisted `lock.hash` before locking so changes made via
    /// `amede --set-passcode` / `--clear-passcode` during a running session
    /// take effect on the next lock. Fails closed if the file is unreadable or
    /// malformed (preserving any previous passcode rather than downgrading).
    fn reload_passcode_from_disk(&mut self) {
        if self.env_passcode {
            return;
        }
        let Some(path) = self.hash_path.as_deref() else {
            return;
        };
        match load_passcode_hash_from(path) {
            Ok(updated) => {
                self.passcode_hash = updated;
            }
            Err(err) => {
                eprintln!("AmeDE: {err}");
                if self.passcode_hash.is_none() {
                    // Fail closed: prevent silent Enter-to-unlock when lock.hash is broken.
                    self.passcode_hash = Some(SaltedHash {
                        salt: generate_ephemeral_salt(),
                        digest: sha256(&generate_ephemeral_salt()),
                    });
                }
                self.status_message = Some("Ошибка чтения lock.hash".to_owned());
            }
        }
    }

    pub fn lock(&mut self, now: Instant) {
        self.status_message = None;
        self.reload_passcode_from_disk();
        self.locked = true;
        self.locked_at = Some(now);
        self.last_activity = now;
        self.last_observed_idle = IdleState::Locked;
        self.clear_input();
    }

    /// Engage auto-lock immediately if the inactivity deadline has already
    /// elapsed. Call this before resetting activity on queued input so delayed
    /// events cannot cancel an overdue lock.
    pub fn check_overdue_lock(&mut self, now: Instant) -> bool {
        if !self.locked {
            if let Some(lock_after) = self.policy.lock_after {
                if now.saturating_duration_since(self.last_activity) >= lock_after {
                    self.lock(now);
                    return true;
                }
            }
        }
        false
    }

    /// Record user activity and return `true` when the visual idle state
    /// changed (for example, waking from `Dimmed` or `OledBlanked`).
    #[cfg_attr(not(feature = "window"), allow(dead_code))]
    pub fn record_activity(&mut self, theme: Theme, now: Instant) -> bool {
        let before = self.idle_state(theme, now);
        self.last_activity = now;
        let after = self.idle_state(theme, now);
        let changed = before != after || self.last_observed_idle != after;
        self.last_observed_idle = after;
        changed
    }

    #[cfg_attr(not(feature = "window"), allow(dead_code))]
    pub fn push_char(&mut self, ch: char, now: Instant) -> bool {
        if !self.locked || ch.is_control() {
            return false;
        }
        self.last_activity = now;
        self.last_observed_idle = IdleState::Locked;
        if !self.requires_passcode() || self.input.chars().count() >= MAX_PASSCODE_LEN {
            return false;
        }
        self.input.push(ch);
        self.status_message = None;
        true
    }

    #[cfg_attr(not(feature = "window"), allow(dead_code))]
    pub fn backspace(&mut self, now: Instant) -> bool {
        if !self.locked {
            return false;
        }
        self.last_activity = now;
        self.last_observed_idle = IdleState::Locked;
        if self.input.pop().is_some() {
            self.status_message = None;
            true
        } else {
            false
        }
    }

    pub fn clear_input(&mut self) {
        self.input.clear();
    }

    #[cfg_attr(not(feature = "window"), allow(dead_code))]
    pub fn submit(&mut self, now: Instant) -> UnlockResult {
        self.last_activity = now;
        if let Some(until) = self.backoff_until {
            if now < until {
                let retry_after = until - now;
                let secs = retry_after.as_secs().max(1);
                self.last_observed_idle = IdleState::Locked;
                self.status_message = Some(format!("Повторите через {secs} с"));
                return UnlockResult::RateLimited { retry_after };
            }
            self.backoff_until = None;
        }

        let ok = match &self.passcode_hash {
            None => true,
            Some(hash) => hash.verify(&self.input),
        };
        self.clear_input();

        if ok {
            self.locked = false;
            self.locked_at = None;
            self.last_observed_idle = IdleState::Active;
            self.failed_attempts = 0;
            self.backoff_until = None;
            self.status_message = None;
            UnlockResult::Unlocked
        } else {
            self.last_observed_idle = IdleState::Locked;
            self.failed_attempts = self.failed_attempts.saturating_add(1);
            if self.failed_attempts >= BACKOFF_THRESHOLD {
                let shift = (self.failed_attempts - BACKOFF_THRESHOLD).min(4);
                let delay_secs = (2u64 << shift).min(MAX_BACKOFF_SECS);
                self.backoff_until = now.checked_add(Duration::from_secs(delay_secs));
                self.status_message = Some(format!("Неверный код — пауза {delay_secs} с"));
            } else {
                self.status_message = Some("Неверный код доступа".to_owned());
            }
            UnlockResult::WrongPasscode
        }
    }

    /// Evaluate current idle state for `theme` at `now`.
    pub fn idle_state(&self, theme: Theme, now: Instant) -> IdleState {
        let idle = now.saturating_duration_since(self.last_activity);
        if self.locked {
            if theme == Theme::Oled && idle >= self.policy.oled_blank_after {
                return IdleState::OledBlanked;
            }
            return IdleState::Locked;
        }
        if let Some(dim_after) = self.policy.dim_after {
            if idle >= dim_after {
                let opacity = match theme {
                    Theme::Oled => 176,
                    Theme::Amaterasu | Theme::Sakura => 112,
                };
                return IdleState::Dimmed { opacity };
            }
        }
        IdleState::Active
    }

    /// Advance idle timers (auto-lock, dimming, OLED blanking, backoff expiry).
    /// Returns `true` when the visible lock/idle state changed since the last
    /// observation and a redraw is warranted.
    pub fn tick(&mut self, theme: Theme, now: Instant) -> bool {
        let mut changed = self.check_overdue_lock(now);

        if self.locked {
            if let Some(until) = self.backoff_until {
                if now >= until {
                    self.backoff_until = None;
                    self.status_message = None;
                    changed = true;
                }
            }
        }

        let current = self.idle_state(theme, now);
        if current != self.last_observed_idle {
            self.last_observed_idle = current;
            changed = true;
        }

        changed
    }

    /// Earliest instant at which lock/idle visual state can change, allowing
    /// the window event loop to sleep via `ControlFlow::WaitUntil` with zero
    /// busy polling.
    pub fn next_deadline(&self, theme: Theme, now: Instant) -> Option<Instant> {
        let mut earliest: Option<Instant> = None;
        let mut consider = |candidate: Option<Instant>| {
            if let Some(t) = candidate {
                if t > now {
                    earliest = Some(match earliest {
                        Some(cur) => cur.min(t),
                        None => t,
                    });
                }
            }
        };

        if self.locked {
            consider(self.backoff_until);
            if theme == Theme::Oled {
                let blank_at = self.last_activity.checked_add(self.policy.oled_blank_after);
                consider(blank_at);
                if let Some(locked_at) = self.locked_at {
                    let elapsed = now.saturating_duration_since(locked_at).as_secs();
                    let next_step = (elapsed / OLED_PIXEL_SHIFT_SECS + 1) * OLED_PIXEL_SHIFT_SECS;
                    consider(locked_at.checked_add(Duration::from_secs(next_step)));
                }
            }
            // Refresh lock-screen clock on the next minute boundary.
            let secs_now = SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap_or_default()
                .as_secs();
            let to_next_min = 60 - (secs_now % 60);
            consider(now.checked_add(Duration::from_secs(to_next_min)));
        } else {
            if let Some(dim) = self.policy.dim_after {
                consider(self.last_activity.checked_add(dim));
            }
            if let Some(lock) = self.policy.lock_after {
                consider(self.last_activity.checked_add(lock));
            }
        }

        earliest
    }

    /// Bounded pixel-shift `(dx, dy)` in logical pixels for OLED burn-in
    /// protection while locked. Always `(0, 0)` for non-OLED themes.
    pub fn oled_shift(&self, theme: Theme, now: Instant) -> (i32, i32) {
        if theme != Theme::Oled {
            return (0, 0);
        }
        let Some(locked_at) = self.locked_at else {
            return (0, 0);
        };
        pixel_shift_offset(now.saturating_duration_since(locked_at))
    }

    /// Current `(HH:MM, YYYY-MM-DD)` formatted using the explicit TZ offset
    /// when configured or live system local timezone (including DST via TZif).
    pub fn format_now(&self) -> (String, String) {
        let secs = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_secs();
        let offset = self
            .explicit_tz_offset_secs
            .unwrap_or_else(|| resolve_system_tz_offset_secs(secs));
        format_clock(secs, offset)
    }
}

/// Deterministic bounded drift `dx in [-28, 28]`, `dy in [-18, 18]` stepping
/// every `OLED_PIXEL_SHIFT_SECS` seconds so static OLED pixels do not burn in.
pub fn pixel_shift_offset(elapsed: Duration) -> (i32, i32) {
    const PATTERN: [(i32, i32); 12] = [
        (0, 0),
        (14, -8),
        (28, 0),
        (18, 12),
        (0, 18),
        (-18, 12),
        (-28, 0),
        (-14, -8),
        (0, -18),
        (10, 6),
        (-10, 6),
        (0, -10),
    ];
    let step = (elapsed.as_secs() / OLED_PIXEL_SHIFT_SECS) as usize;
    PATTERN[step % PATTERN.len()]
}

/// Pure O(1) Gregorian date/time formatter: `(HH:MM, YYYY-MM-DD)`.
pub fn format_clock(utc_secs: u64, tz_offset_secs: i64) -> (String, String) {
    let shifted = (utc_secs as i128 + i128::from(tz_offset_secs)).max(0) as u64;
    // Civil date from days since Unix epoch (Howard Hinnant's algorithm).
    let z = (shifted / 86_400) as i128 + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let y = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = doy - (153 * mp + 2) / 5 + 1;
    let month = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = y + i128::from(month <= 2);

    let sod = shifted % 86_400;
    let hour = sod / 3600;
    let minute = (sod % 3600) / 60;
    (
        format!("{hour:02}:{minute:02}"),
        format!("{year:04}-{month:02}-{day:02}"),
    )
}

pub fn validate_passcode(passcode: &str) -> Result<(), &'static str> {
    if passcode.is_empty() {
        return Err("passcode must not be empty");
    }
    if passcode.chars().count() > MAX_PASSCODE_LEN {
        return Err("passcode exceeds maximum length of 64 characters");
    }
    if passcode.chars().any(char::is_control) {
        return Err("passcode must not contain control characters");
    }
    Ok(())
}

pub fn default_hash_path() -> Option<PathBuf> {
    if let Some(dir) = std::env::var_os("XDG_CONFIG_HOME") {
        if !dir.is_empty() {
            return Some(PathBuf::from(dir).join("amede").join("lock.hash"));
        }
    }
    let home = std::env::var_os("HOME").or_else(|| std::env::var_os("USERPROFILE"))?;
    Some(
        PathBuf::from(home)
            .join(".config")
            .join("amede")
            .join("lock.hash"),
    )
}

/// Load a persisted passcode hash from `path`.
///
/// Returns `Ok(None)` only when the file does not exist. Any I/O error or
/// malformed contents fail closed with `Err(...)` so a broken configuration
/// never silently downgrades to quick-unlock mode.
pub fn load_passcode_hash_from(path: &Path) -> Result<Option<SaltedHash>, String> {
    match fs::read_to_string(path) {
        Ok(raw) => SaltedHash::parse(&raw)
            .map(Some)
            .ok_or_else(|| format!("invalid lock passcode hash in {}", path.display())),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(error) => Err(format!(
            "cannot read lock passcode hash {}: {error}",
            path.display()
        )),
    }
}

pub fn save_passcode_hash_to(path: &Path, hash: &SaltedHash) -> io::Result<()> {
    use std::io::Write;
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)?;
    }
    let base_name = path
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("lock.hash");
    // Exclusively create an unpredictable sibling file so we never follow a
    // pre-existing symlink or inherit broader permissions.
    let mut created: Option<(PathBuf, fs::File)> = None;
    for _ in 0..8 {
        let nonce = encode_hex(&generate_ephemeral_salt()[..8]);
        let tmp_path = path.with_file_name(format!(".{base_name}.tmp.{nonce}"));
        let mut opts = fs::OpenOptions::new();
        opts.write(true).create_new(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            opts.mode(0o600);
        }
        match opts.open(&tmp_path) {
            Ok(file) => {
                created = Some((tmp_path, file));
                break;
            }
            Err(err) if err.kind() == io::ErrorKind::AlreadyExists => continue,
            Err(err) => return Err(err),
        }
    }
    let (tmp_path, mut file) = created.ok_or_else(|| {
        io::Error::new(io::ErrorKind::AlreadyExists, "could not allocate temp file")
    })?;
    let write_res = writeln!(file, "{}", hash.format()).and_then(|()| file.sync_all());
    drop(file);
    if let Err(err) = write_res {
        let _ = fs::remove_file(&tmp_path);
        return Err(err);
    }
    if let Err(err) = fs::rename(&tmp_path, path) {
        let _ = fs::remove_file(&tmp_path);
        return Err(err);
    }
    Ok(())
}

/// Validate `passcode`, hash it with a fresh cryptographic salt, and write it
/// atomically (0600 on Unix) to `path`.
pub fn set_passcode_to(path: &Path, passcode: &str) -> Result<(), String> {
    validate_passcode(passcode)?;
    let salt = generate_ephemeral_salt();
    let hash = SaltedHash::from_passcode(passcode, salt);
    save_passcode_hash_to(path, &hash)
        .map_err(|err| format!("failed to write {}: {err}", path.display()))
}

/// Remove a stored passcode hash file at `path`. Returns `Ok(true)` if a file
/// was removed, `Ok(false)` if no file existed.
pub fn clear_passcode_at(path: &Path) -> Result<bool, String> {
    match fs::remove_file(path) {
        Ok(()) => Ok(true),
        Err(err) if err.kind() == io::ErrorKind::NotFound => Ok(false),
        Err(err) => Err(format!("failed to remove {}: {err}", path.display())),
    }
}

fn generate_ephemeral_salt() -> [u8; 16] {
    let mut entropy = Vec::with_capacity(64);
    #[cfg(unix)]
    {
        use std::io::Read;
        if let Ok(mut urandom) = fs::File::open("/dev/urandom") {
            let mut buf = [0u8; 32];
            if urandom.read_exact(&mut buf).is_ok() {
                entropy.extend_from_slice(&buf);
            }
        }
    }
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_nanos();
    entropy.extend_from_slice(&nanos.to_le_bytes());
    entropy.extend_from_slice(&std::process::id().to_le_bytes());
    let stack_marker = 0u8;
    entropy.extend_from_slice(&(&stack_marker as *const u8 as usize).to_le_bytes());
    let digest = sha256(&entropy);
    let mut salt = [0u8; 16];
    salt.copy_from_slice(&digest[..16]);
    salt
}

fn load_passcode_hash_with_source() -> Result<(Option<SaltedHash>, bool, Option<PathBuf>), String> {
    if let Some(raw) = std::env::var_os("AMEDE_LOCK_PASSCODE") {
        let pass = raw
            .into_string()
            .map_err(|_| "AMEDE_LOCK_PASSCODE must be valid UTF-8".to_owned())?;
        if !pass.is_empty() {
            validate_passcode(&pass)
                .map_err(|reason| format!("invalid AMEDE_LOCK_PASSCODE: {reason}"))?;
            let salt = generate_ephemeral_salt();
            return Ok((Some(SaltedHash::from_passcode(&pass, salt)), true, None));
        }
    }
    let Some(path) = default_hash_path() else {
        return Ok((None, false, None));
    };
    let hash = load_passcode_hash_from(&path)?;
    Ok((hash, false, Some(path)))
}

fn parse_env_secs(var: &str) -> Option<u64> {
    std::env::var(var).ok()?.trim().parse::<u64>().ok()
}

fn detect_user_label() -> String {
    std::env::var("USER")
        .or_else(|_| std::env::var("USERNAME"))
        .ok()
        .filter(|s| !s.trim().is_empty())
        .unwrap_or_else(|| "AmeOS".to_owned())
}

fn detect_explicit_tz_offset_secs() -> Option<i64> {
    if let Ok(mins) = std::env::var("AMEDE_TZ_OFFSET_MINS") {
        if let Ok(m) = mins.trim().parse::<i64>() {
            return Some(m.clamp(-12 * 60, 14 * 60) * 60);
        }
    }
    None
}

/// Resolve the live local UTC offset in seconds from system TZif files
/// (`$TZ` zoneinfo or `/etc/localtime` on Unix), honoring DST transitions.
fn resolve_system_tz_offset_secs(utc_secs: u64) -> i64 {
    if let Ok(tz) = std::env::var("TZ") {
        let trimmed = tz.trim().trim_start_matches(':');
        if !trimmed.is_empty() {
            let candidate = if trimmed.starts_with('/') {
                PathBuf::from(trimmed)
            } else {
                PathBuf::from("/usr/share/zoneinfo").join(trimmed)
            };
            if let Ok(bytes) = fs::read(&candidate) {
                if let Some(off) = parse_tzif_offset_secs(&bytes, utc_secs as i64) {
                    return off;
                }
            }
            if trimmed.contains("Moscow") || trimmed.contains("MSK") {
                return 3 * 3600;
            }
        }
    }
    #[cfg(unix)]
    if let Ok(bytes) = fs::read("/etc/localtime") {
        if let Some(off) = parse_tzif_offset_secs(&bytes, utc_secs as i64) {
            return off;
        }
    }
    0
}

/// Pure-Rust RFC 8536 TZif v1/v2/v3 UTC offset lookup for `utc_secs`.
pub fn parse_tzif_offset_secs(data: &[u8], utc_secs: i64) -> Option<i64> {
    if data.len() < 44 || &data[0..4] != b"TZif" {
        return None;
    }
    let read_be_u32 = |buf: &[u8], off: usize| -> Option<usize> {
        let slice: [u8; 4] = buf.get(off..off + 4)?.try_into().ok()?;
        usize::try_from(u32::from_be_bytes(slice)).ok()
    };

    let version = data[4];
    let (block_off, is_64bit) = if matches!(version, b'2' | b'3') {
        let isutcnt = read_be_u32(data, 20)?;
        let isstdcnt = read_be_u32(data, 24)?;
        let leapcnt = read_be_u32(data, 28)?;
        let timecnt = read_be_u32(data, 32)?;
        let typecnt = read_be_u32(data, 36)?;
        let charcnt = read_be_u32(data, 40)?;
        let v1_body = timecnt
            .checked_mul(5)?
            .checked_add(typecnt.checked_mul(6)?)?
            .checked_add(charcnt)?
            .checked_add(leapcnt.checked_mul(8)?)?
            .checked_add(isstdcnt)?
            .checked_add(isutcnt)?;
        let v2_off = 44usize.checked_add(v1_body)?;
        if data.get(v2_off..v2_off + 4) == Some(b"TZif") {
            (v2_off, true)
        } else {
            (0, false)
        }
    } else {
        (0, false)
    };

    let hdr = data.get(block_off..block_off + 44)?;
    let timecnt = read_be_u32(hdr, 32)?;
    let typecnt = read_be_u32(hdr, 36)?;
    if typecnt == 0 {
        return None;
    }
    let time_size = if is_64bit { 8 } else { 4 };
    let times_start = block_off.checked_add(44)?;
    let types_start = times_start.checked_add(timecnt.checked_mul(time_size)?)?;
    let ttinfo_start = types_start.checked_add(timecnt)?;
    let ttinfo_end = ttinfo_start.checked_add(typecnt.checked_mul(6)?)?;
    if ttinfo_end > data.len() {
        return None;
    }

    let mut chosen_type = 0usize;
    if timecnt > 0 {
        let mut lo = 0usize;
        let mut hi = timecnt;
        while lo < hi {
            let mid = lo + (hi - lo) / 2;
            let pos = times_start + mid * time_size;
            let ts = if is_64bit {
                i64::from_be_bytes(data[pos..pos + 8].try_into().ok()?)
            } else {
                i64::from(i32::from_be_bytes(data[pos..pos + 4].try_into().ok()?))
            };
            if ts <= utc_secs {
                lo = mid + 1;
            } else {
                hi = mid;
            }
        }
        if lo > 0 {
            chosen_type = usize::from(data[types_start + (lo - 1)]);
        }
    }
    if chosen_type >= typecnt {
        return None;
    }
    let off_pos = ttinfo_start + chosen_type * 6;
    let utoff = i32::from_be_bytes(data[off_pos..off_pos + 4].try_into().ok()?);
    Some(i64::from(utoff))
}

// ── Pure-Rust FIPS 180-4 SHA-256 & constant-time compare ─────────────────────

fn derive_key(passcode: &[u8], salt: &[u8; 16]) -> [u8; 32] {
    let mut initial = Vec::with_capacity(salt.len() + passcode.len());
    initial.extend_from_slice(salt);
    initial.extend_from_slice(passcode);
    let mut state = sha256(&initial);
    for round in 0..HASH_ITERATIONS {
        let mut buf = [0u8; 32 + 16 + 4];
        buf[..32].copy_from_slice(&state);
        buf[32..48].copy_from_slice(salt);
        buf[48..52].copy_from_slice(&round.to_be_bytes());
        state = sha256(&buf);
    }
    state
}

#[cfg_attr(not(feature = "window"), allow(dead_code))]
fn ct_eq(a: &[u8; 32], b: &[u8; 32]) -> bool {
    let mut diff = 0u8;
    for (x, y) in a.iter().zip(b.iter()) {
        diff |= x ^ y;
    }
    diff == 0
}

fn encode_hex(bytes: &[u8]) -> String {
    const HEX: &[u8; 16] = b"0123456789abcdef";
    let mut out = String::with_capacity(bytes.len() * 2);
    for &b in bytes {
        out.push(HEX[(b >> 4) as usize] as char);
        out.push(HEX[(b & 0x0f) as usize] as char);
    }
    out
}

fn decode_hex(s: &str) -> Option<Vec<u8>> {
    if !s.len().is_multiple_of(2) {
        return None;
    }
    let bytes = s.as_bytes();
    let mut out = Vec::with_capacity(bytes.len() / 2);
    let (chunks, _) = bytes.as_chunks::<2>();
    for &[hi_b, lo_b] in chunks {
        let hi = hex_nibble(hi_b)?;
        let lo = hex_nibble(lo_b)?;
        out.push((hi << 4) | lo);
    }
    Some(out)
}

fn hex_nibble(b: u8) -> Option<u8> {
    match b {
        b'0'..=b'9' => Some(b - b'0'),
        b'a'..=b'f' => Some(b - b'a' + 10),
        b'A'..=b'F' => Some(b - b'A' + 10),
        _ => None,
    }
}

pub fn sha256(data: &[u8]) -> [u8; 32] {
    const K: [u32; 64] = [
        0x428a2f98, 0x71374491, 0xb5c0fbcf, 0xe9b5dba5, 0x3956c25b, 0x59f111f1, 0x923f82a4,
        0xab1c5ed5, 0xd807aa98, 0x12835b01, 0x243185be, 0x550c7dc3, 0x72be5d74, 0x80deb1fe,
        0x9bdc06a7, 0xc19bf174, 0xe49b69c1, 0xefbe4786, 0x0fc19dc6, 0x240ca1cc, 0x2de92c6f,
        0x4a7484aa, 0x5cb0a9dc, 0x76f988da, 0x983e5152, 0xa831c66d, 0xb00327c8, 0xbf597fc7,
        0xc6e00bf3, 0xd5a79147, 0x06ca6351, 0x14292967, 0x27b70a85, 0x2e1b2138, 0x4d2c6dfc,
        0x53380d13, 0x650a7354, 0x766a0abb, 0x81c2c92e, 0x92722c85, 0xa2bfe8a1, 0xa81a664b,
        0xc24b8b70, 0xc76c51a3, 0xd192e819, 0xd6990624, 0xf40e3585, 0x106aa070, 0x19a4c116,
        0x1e376c08, 0x2748774c, 0x34b0bcb5, 0x391c0cb3, 0x4ed8aa4a, 0x5b9cca4f, 0x682e6ff3,
        0x748f82ee, 0x78a5636f, 0x84c87814, 0x8cc70208, 0x90befffa, 0xa4506ceb, 0xbef9a3f7,
        0xc67178f2,
    ];
    let mut h: [u32; 8] = [
        0x6a09e667, 0xbb67ae85, 0x3c6ef372, 0xa54ff53a, 0x510e527f, 0x9b05688c, 0x1f83d9ab,
        0x5be0cd19,
    ];

    let bit_len = (data.len() as u64).wrapping_mul(8);
    let mut padded = Vec::with_capacity((data.len() + 9).div_ceil(64) * 64);
    padded.extend_from_slice(data);
    padded.push(0x80);
    while (padded.len() % 64) != 56 {
        padded.push(0);
    }
    padded.extend_from_slice(&bit_len.to_be_bytes());

    let (blocks, _) = padded.as_chunks::<64>();
    for block in blocks {
        let mut w = [0u32; 64];
        let (words, _) = block.as_chunks::<4>();
        for (i, &chunk) in words.iter().enumerate() {
            w[i] = u32::from_be_bytes(chunk);
        }
        for i in 16..64 {
            let s0 = w[i - 15].rotate_right(7) ^ w[i - 15].rotate_right(18) ^ (w[i - 15] >> 3);
            let s1 = w[i - 2].rotate_right(17) ^ w[i - 2].rotate_right(19) ^ (w[i - 2] >> 10);
            w[i] = w[i - 16]
                .wrapping_add(s0)
                .wrapping_add(w[i - 7])
                .wrapping_add(s1);
        }

        let [mut a, mut b, mut c, mut d, mut e, mut f, mut g, mut hh] = h;
        for i in 0..64 {
            let s1 = e.rotate_right(6) ^ e.rotate_right(11) ^ e.rotate_right(25);
            let ch = (e & f) ^ ((!e) & g);
            let temp1 = hh
                .wrapping_add(s1)
                .wrapping_add(ch)
                .wrapping_add(K[i])
                .wrapping_add(w[i]);
            let s0 = a.rotate_right(2) ^ a.rotate_right(13) ^ a.rotate_right(22);
            let maj = (a & b) ^ (a & c) ^ (b & c);
            let temp2 = s0.wrapping_add(maj);

            hh = g;
            g = f;
            f = e;
            e = d.wrapping_add(temp1);
            d = c;
            c = b;
            b = a;
            a = temp1.wrapping_add(temp2);
        }

        let delta = [a, b, c, d, e, f, g, hh];
        for (slot, add) in h.iter_mut().zip(delta) {
            *slot = slot.wrapping_add(add);
        }
    }

    let mut out = [0u8; 32];
    for (i, word) in h.iter().enumerate() {
        out[i * 4..i * 4 + 4].copy_from_slice(&word.to_be_bytes());
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sha256_matches_nist_vectors() {
        assert_eq!(
            encode_hex(&sha256(b"")),
            "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855"
        );
        assert_eq!(
            encode_hex(&sha256(b"abc")),
            "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
        );
        assert_eq!(
            encode_hex(&sha256(
                b"abcdbcdecdefdefgefghfghighijhijkijkljklmklmnlmnomnopnopq"
            )),
            "248d6a61d20638b8e5c026930c3e6039a33ce45964ff2167f6ecedd419db06c1"
        );
    }

    #[test]
    fn salted_hash_round_trip_and_verification() {
        let salt = [0x11u8; 16];
        let hash = SaltedHash::from_passcode("s3cr3t", salt);
        let text = hash.format();
        let parsed = SaltedHash::parse(&text).expect("valid v1 hash");
        assert_eq!(parsed, hash);
        assert!(parsed.verify("s3cr3t"));
        assert!(!parsed.verify("wrong"));
        assert!(!parsed.verify(""));
        assert!(SaltedHash::parse("v2$00$00").is_none());
        assert!(SaltedHash::parse("v1$zz$00").is_none());
    }

    #[test]
    fn quick_lock_unlocks_without_passcode() {
        let t0 = Instant::now();
        let mut screen =
            LockScreen::with_config(t0, IdlePolicy::default(), None, "umi".to_owned(), 0);
        assert!(!screen.is_locked());
        screen.lock(t0);
        assert!(screen.is_locked());
        assert!(!screen.requires_passcode());
        assert_eq!(screen.submit(t0), UnlockResult::Unlocked);
        assert!(!screen.is_locked());
    }

    #[test]
    fn passcode_lock_verifies_and_rate_limits_failures() {
        let t0 = Instant::now();
        let hash = SaltedHash::from_passcode("4242", [7u8; 16]);
        let mut screen =
            LockScreen::with_config(t0, IdlePolicy::default(), Some(hash), "umi".to_owned(), 0);
        screen.lock(t0);
        assert!(screen.requires_passcode());

        // 3 wrong attempts trigger backoff
        for _ in 0..3 {
            assert!(screen.push_char('0', t0));
            assert_eq!(screen.submit(t0), UnlockResult::WrongPasscode);
            assert_eq!(screen.input_len(), 0);
        }
        assert!(matches!(
            screen.submit(t0),
            UnlockResult::RateLimited { .. }
        ));

        // After backoff elapses, the right passcode unlocks
        let t1 = t0 + Duration::from_secs(5);
        for ch in "4242".chars() {
            assert!(screen.push_char(ch, t1));
        }
        assert!(screen.push_char('9', t1));
        assert!(screen.backspace(t1));
        assert_eq!(screen.input_len(), 4);
        assert_eq!(screen.submit(t1), UnlockResult::Unlocked);
        assert!(!screen.is_locked());
    }

    #[test]
    fn idle_transitions_dim_lock_and_oled_blank() {
        let t0 = Instant::now();
        let policy = IdlePolicy {
            dim_after: Some(Duration::from_secs(60)),
            lock_after: Some(Duration::from_secs(120)),
            oled_blank_after: Duration::from_secs(30),
        };
        let mut screen = LockScreen::with_config(t0, policy, None, "umi".to_owned(), 0);
        assert_eq!(screen.idle_state(Theme::Oled, t0), IdleState::Active);

        // At 60s -> dimmed (stronger on OLED than Sakura); tick MUST report change once
        let t_dim = t0 + Duration::from_secs(60);
        let oled_dim = screen.idle_state(Theme::Oled, t_dim);
        let sakura_dim = screen.idle_state(Theme::Sakura, t_dim);
        assert!(matches!(oled_dim, IdleState::Dimmed { opacity: 176 }));
        assert!(matches!(sakura_dim, IdleState::Dimmed { opacity: 112 }));
        assert!(screen.tick(Theme::Oled, t_dim));
        assert!(!screen.tick(Theme::Oled, t_dim + Duration::from_secs(1)));

        // Activity wakes from Dimmed and reports a visual change
        assert!(screen.record_activity(Theme::Oled, t_dim + Duration::from_secs(2)));
        assert_eq!(
            screen.idle_state(Theme::Oled, t_dim + Duration::from_secs(2)),
            IdleState::Active
        );
        // Active -> Active activity does not force redundant redraw
        assert!(!screen.record_activity(Theme::Oled, t_dim + Duration::from_secs(3)));

        // At +120s from last activity -> tick locks the screen automatically
        let t_lock = t_dim + Duration::from_secs(3 + 120);
        assert!(screen.tick(Theme::Oled, t_lock));
        assert!(screen.is_locked());
        assert_eq!(screen.idle_state(Theme::Oled, t_lock), IdleState::Locked);

        // After 30s more idle while locked on OLED -> tick reports transition to OledBlanked once
        let t_blank = t_lock + Duration::from_secs(30);
        assert_eq!(
            screen.idle_state(Theme::Oled, t_blank),
            IdleState::OledBlanked
        );
        assert_eq!(screen.idle_state(Theme::Sakura, t_blank), IdleState::Locked);
        assert!(screen.tick(Theme::Oled, t_blank));
        assert!(!screen.tick(Theme::Oled, t_blank + Duration::from_secs(1)));

        // Activity wakes from OledBlanked back to Locked and reports change
        assert!(screen.record_activity(Theme::Oled, t_blank + Duration::from_secs(2)));
        assert_eq!(
            screen.idle_state(Theme::Oled, t_blank + Duration::from_secs(2)),
            IdleState::Locked
        );
    }

    #[test]
    fn overdue_auto_lock_triggers_before_activity() {
        let t0 = Instant::now();
        let policy = IdlePolicy {
            dim_after: Some(Duration::from_secs(10)),
            lock_after: Some(Duration::from_secs(20)),
            oled_blank_after: Duration::from_secs(30),
        };
        let mut screen = LockScreen::with_config(t0, policy, None, "umi".to_owned(), 0);
        assert!(!screen.check_overdue_lock(t0 + Duration::from_secs(19)));
        assert!(screen.check_overdue_lock(t0 + Duration::from_secs(20)));
        assert!(screen.is_locked());
        // Already locked -> subsequent overdue checks return false
        assert!(!screen.check_overdue_lock(t0 + Duration::from_secs(100)));
    }

    #[test]
    fn passcode_validation_and_fail_closed_hash_loading() {
        assert!(validate_passcode("ok 1234").is_ok());
        assert!(validate_passcode(&"a".repeat(MAX_PASSCODE_LEN)).is_ok());
        assert!(validate_passcode("").is_err());
        assert!(validate_passcode(&"a".repeat(MAX_PASSCODE_LEN + 1)).is_err());
        assert!(validate_passcode("bad\nline").is_err());
        assert!(validate_passcode("bad\0nul").is_err());

        let base = std::env::temp_dir().join(format!("amede-lock-test-{}", std::process::id()));
        let _ = fs::remove_dir_all(&base);
        fs::create_dir_all(&base).unwrap();

        // Missing file -> Ok(None) (quick-lock mode)
        let missing = base.join("missing.hash");
        assert_eq!(load_passcode_hash_from(&missing), Ok(None));

        // Corrupt / malformed file -> Err (fail closed)
        let corrupt = base.join("corrupt.hash");
        fs::write(&corrupt, "v1$truncated\n").unwrap();
        assert!(load_passcode_hash_from(&corrupt).is_err());

        // Directory instead of file -> Err (fail closed)
        assert!(load_passcode_hash_from(&base).is_err());

        // Valid saved hash -> Ok(Some(hash))
        let valid = base.join("valid.hash");
        let expected = SaltedHash::from_passcode("hello", [0x42; 16]);
        save_passcode_hash_to(&valid, &expected).unwrap();
        assert_eq!(load_passcode_hash_from(&valid), Ok(Some(expected)));

        // High-level set_passcode_to / clear_passcode_at round-trip
        let managed = base.join("managed.hash");
        assert!(set_passcode_to(&managed, "bad\npass").is_err());
        assert!(!managed.exists());
        assert_eq!(clear_passcode_at(&managed), Ok(false));
        set_passcode_to(&managed, "sakura-2026").unwrap();
        let loaded = load_passcode_hash_from(&managed)
            .unwrap()
            .expect("managed hash exists");
        assert!(loaded.verify("sakura-2026"));
        assert!(!loaded.verify("wrong"));
        assert_eq!(clear_passcode_at(&managed), Ok(true));
        assert_eq!(load_passcode_hash_from(&managed), Ok(None));

        let _ = fs::remove_dir_all(&base);
    }

    #[test]
    fn oled_pixel_shift_stays_bounded_and_moves_over_time() {
        let mut seen = std::collections::HashSet::new();
        for step in 0..12 {
            let (dx, dy) = pixel_shift_offset(Duration::from_secs(step * OLED_PIXEL_SHIFT_SECS));
            assert!((-28..=28).contains(&dx));
            assert!((-18..=18).contains(&dy));
            seen.insert((dx, dy));
        }
        assert!(seen.len() >= 8);
    }

    #[test]
    fn clock_formats_utc_and_offset_correctly() {
        assert_eq!(
            format_clock(0, 0),
            ("00:00".to_owned(), "1970-01-01".to_owned())
        );
        // 2024-02-29 23:59:00 UTC (leap day)
        let leap = 19_782 * 86_400 + 23 * 3600 + 59 * 60;
        assert_eq!(
            format_clock(leap, 0),
            ("23:59".to_owned(), "2024-02-29".to_owned())
        );
        // 2026-11-15 12:34:00 UTC -> 15:34 MSK (+10800s)
        let utc = 20_772 * 86_400 + 12 * 3600 + 34 * 60;
        assert_eq!(
            format_clock(utc, 0),
            ("12:34".to_owned(), "2026-11-15".to_owned())
        );
        assert_eq!(
            format_clock(utc, 3 * 3600),
            ("15:34".to_owned(), "2026-11-15".to_owned())
        );
    }

    #[test]
    fn tzif_v2_parses_dst_transitions_and_rejects_corrupt_data() {
        // Minimal valid TZif v2 file: empty v1 body + v2 with 2 transitions
        // (t=1000 -> UTC+1, t=2000 -> UTC+2 DST) and 2 ttinfo records.
        let mut buf = Vec::new();
        // v1 header (44 bytes): version='2', all counts=0
        buf.extend_from_slice(b"TZif2");
        buf.resize(44, 0);
        // v2 header (44 bytes): timecnt=2, typecnt=2, charcnt=1
        buf.extend_from_slice(b"TZif2");
        buf.extend_from_slice(&[0u8; 15]);
        buf.extend_from_slice(&0u32.to_be_bytes()); // isutcnt
        buf.extend_from_slice(&0u32.to_be_bytes()); // isstdcnt
        buf.extend_from_slice(&0u32.to_be_bytes()); // leapcnt
        buf.extend_from_slice(&2u32.to_be_bytes()); // timecnt
        buf.extend_from_slice(&2u32.to_be_bytes()); // typecnt
        buf.extend_from_slice(&1u32.to_be_bytes()); // charcnt
                                                    // 2x i64 transitions
        buf.extend_from_slice(&1000i64.to_be_bytes());
        buf.extend_from_slice(&2000i64.to_be_bytes());
        // 2x type indices
        buf.extend_from_slice(&[0u8, 1u8]);
        // ttinfo[0]: +3600s, std; ttinfo[1]: +7200s, dst
        buf.extend_from_slice(&3600i32.to_be_bytes());
        buf.extend_from_slice(&[0, 0]);
        buf.extend_from_slice(&7200i32.to_be_bytes());
        buf.extend_from_slice(&[1, 0]);
        buf.push(0); // charcnt=1

        assert_eq!(parse_tzif_offset_secs(&buf, 500), Some(3600));
        assert_eq!(parse_tzif_offset_secs(&buf, 1000), Some(3600));
        assert_eq!(parse_tzif_offset_secs(&buf, 1999), Some(3600));
        assert_eq!(parse_tzif_offset_secs(&buf, 2000), Some(7200));
        assert_eq!(parse_tzif_offset_secs(&buf, 999_999), Some(7200));
        assert_eq!(parse_tzif_offset_secs(b"not-tzif", 1000), None);
    }

    #[test]
    fn lock_reloads_disk_passcode_changes_and_fails_closed_on_corrupt_file() {
        let base = std::env::temp_dir().join(format!("amede-reload-test-{}", std::process::id()));
        let _ = fs::remove_dir_all(&base);
        fs::create_dir_all(&base).unwrap();
        let hash_path = base.join("lock.hash");

        let t0 = Instant::now();
        let mut screen = LockScreen::with_config(t0, IdlePolicy::default(), None, "umi".into(), 0);
        screen.env_passcode = false;
        screen.hash_path = Some(hash_path.clone());

        // Initially no hash file -> quick-lock
        screen.lock(t0);
        assert!(!screen.requires_passcode());
        assert_eq!(screen.submit(t0), UnlockResult::Unlocked);

        // User runs `amede --set-passcode` while desktop is running
        set_passcode_to(&hash_path, "9876").unwrap();
        screen.lock(t0);
        assert!(screen.requires_passcode());
        assert_eq!(screen.submit(t0), UnlockResult::WrongPasscode);
        for ch in "9876".chars() {
            assert!(screen.push_char(ch, t0));
        }
        assert_eq!(screen.submit(t0), UnlockResult::Unlocked);

        // Corrupting lock.hash while unlocked must NOT silently downgrade to quick-lock
        fs::write(&hash_path, "corrupt\n").unwrap();
        screen.lock(t0);
        assert!(screen.requires_passcode());
        assert_eq!(screen.submit(t0), UnlockResult::WrongPasscode);

        // Clearing lock.hash restores quick-lock on next lock
        clear_passcode_at(&hash_path).unwrap();
        screen.lock(t0);
        assert!(!screen.requires_passcode());
        assert_eq!(screen.submit(t0), UnlockResult::Unlocked);

        let _ = fs::remove_dir_all(&base);
    }
}
