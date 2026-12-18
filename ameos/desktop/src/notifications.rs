// SPDX-License-Identifier: BSD-2-Clause
//! AmeDE toast history, expiry, and file-based notification delivery.

use ame_gfx::Rect;
use std::{
    fs,
    io::{self, Read},
    path::{Path, PathBuf},
    sync::{
        atomic::{AtomicUsize, Ordering},
        Mutex,
    },
    time::{Duration, Instant},
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Urgency {
    Low,
    Normal,
    Critical,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Notification {
    pub id: u64,
    pub title: String,
    pub body: String,
    pub urgency: Urgency,
    pub created_at: Instant,
    pub expires_at: Option<Instant>,
}

/// Entries are kept in insertion order. The caller advances expiry with
/// `prune_expired`, including while do-not-disturb is enabled.
#[derive(Default)]
pub struct NotificationCenter {
    active: Vec<Notification>,
    last_id: u64,
    do_not_disturb: bool,
}

impl NotificationCenter {
    pub const MAX_VISIBLE: usize = 4;
    pub const MAX_HISTORY: usize = 64;
    pub const DEFAULT_TTL_LOW: Duration = Duration::from_secs(4);
    pub const DEFAULT_TTL_NORMAL: Duration = Duration::from_secs(6);

    pub fn new() -> Self {
        Self::default()
    }

    pub fn push(
        &mut self,
        title: impl Into<String>,
        body: impl Into<String>,
        urgency: Urgency,
        now: Instant,
    ) -> u64 {
        let ttl = match urgency {
            Urgency::Low => Some(Self::DEFAULT_TTL_LOW),
            Urgency::Normal => Some(Self::DEFAULT_TTL_NORMAL),
            Urgency::Critical => None,
        };
        self.push_with_ttl(title, body, urgency, ttl, now)
    }

    pub fn push_with_ttl(
        &mut self,
        title: impl Into<String>,
        body: impl Into<String>,
        urgency: Urgency,
        ttl: Option<Duration>,
        now: Instant,
    ) -> u64 {
        let id = self
            .last_id
            .checked_add(1)
            .expect("notification ID exhausted");
        let notification = Notification {
            id,
            title: sanitize(&title.into(), 120),
            body: sanitize(&body.into(), 240),
            urgency,
            created_at: now,
            expires_at: ttl.and_then(|duration| now.checked_add(duration)),
        };

        if self.active.len() == Self::MAX_HISTORY {
            let oldest = self
                .active
                .iter()
                .position(|n| n.urgency != Urgency::Critical)
                .unwrap_or(0);
            self.active.remove(oldest);
        }
        self.active.push(notification);
        self.last_id = id;
        id
    }

    #[cfg_attr(not(feature = "window"), allow(dead_code))]
    pub fn dismiss(&mut self, id: u64) -> bool {
        let Some(index) = self.active.iter().position(|n| n.id == id) else {
            return false;
        };
        self.active.remove(index);
        true
    }

    #[cfg_attr(not(feature = "window"), allow(dead_code))]
    pub fn dismiss_latest(&mut self) -> bool {
        let Some(index) = self.active.iter().rposition(|n| !self.suppressed(n)) else {
            return false;
        };
        self.active.remove(index);
        true
    }

    #[allow(dead_code)]
    pub fn clear(&mut self) {
        self.active.clear();
    }

    pub fn prune_expired(&mut self, now: Instant) -> bool {
        let before = self.active.len();
        self.active
            .retain(|n| n.expires_at.is_none_or(|end| end > now));
        self.active.len() != before
    }

    pub fn next_expiry(&self) -> Option<Instant> {
        self.active.iter().filter_map(|n| n.expires_at).min()
    }

    pub fn visible(&self) -> Vec<&Notification> {
        self.active
            .iter()
            .rev()
            .filter(|n| !self.suppressed(n))
            .take(Self::MAX_VISIBLE)
            .collect()
    }

    pub fn active_count(&self) -> usize {
        self.active.len()
    }

    fn suppressed(&self, n: &Notification) -> bool {
        self.do_not_disturb && n.urgency != Urgency::Critical
    }

    pub fn suppressed_count(&self) -> usize {
        self.active.iter().filter(|n| self.suppressed(n)).count()
    }

    pub fn is_empty(&self) -> bool {
        self.active.is_empty()
    }

    pub fn do_not_disturb(&self) -> bool {
        self.do_not_disturb
    }

    #[allow(dead_code)]
    pub fn set_do_not_disturb(&mut self, enabled: bool) {
        self.do_not_disturb = enabled;
    }

    #[cfg_attr(not(feature = "window"), allow(dead_code))]
    pub fn toggle_do_not_disturb(&mut self) -> bool {
        self.do_not_disturb = !self.do_not_disturb;
        self.do_not_disturb
    }

    pub fn default_spool_path() -> Option<PathBuf> {
        spool_path_from(|key| std::env::var_os(key).map(PathBuf::from))
    }

    pub fn default_spool_dir() -> Option<PathBuf> {
        spool_dir_from(|key| std::env::var_os(key).map(PathBuf::from))
    }

    /// Consume completed notification batch files from a drop-in directory.
    ///
    /// Producers should write a complete batch to a hidden dotfile inside
    /// `dir` (for example `.tmp-<pid>`) and atomically rename it to a visible
    /// filename so AmeDE never observes a partially written file.
    pub fn poll_spool_dir(&mut self, dir: &Path, now: Instant) -> usize {
        if !is_regular_dir(dir) {
            return 0;
        }
        let Ok(entries) = fs::read_dir(dir) else {
            return 0;
        };
        let mut files: Vec<PathBuf> = entries
            .filter_map(Result::ok)
            .filter_map(|entry| {
                let name = entry.file_name();
                let name_str = name.to_str()?;
                if name_str.starts_with('.') {
                    return None;
                }
                let path = entry.path();
                is_regular_file(&path).then_some(path)
            })
            .collect();
        files.sort();

        let mut added = 0;
        for path in files.into_iter().take(32) {
            added += self.poll_spool_file(&path, now);
        }
        added
    }

    /// Atomically claim and consume a single spool file.
    ///
    /// Coordinates with external producers via non-blocking cooperative file
    /// locking (`flock` on Unix / `LockFileEx` on Windows) and atomic sibling
    /// rename. Unreadable files are left untouched, and any read failure after
    /// claiming preserves the batch instead of deleting unread notifications.
    pub fn poll_spool_file(&mut self, path: &Path, now: Instant) -> usize {
        // Serialize in-process claims: on Windows, concurrent `fs::rename` calls
        // can both open handles to the same file before the first rename completes
        // and move the same inode twice.
        static SPOOL_LOCK: Mutex<()> = Mutex::new(());
        let _guard = SPOOL_LOCK.lock().unwrap_or_else(|e| e.into_inner());

        let Some(bytes) = claim_and_read_spool(path) else {
            return 0;
        };

        let mut added = 0;
        for (urgency, title, body) in String::from_utf8_lossy(&bytes)
            .lines()
            .filter_map(parse_spool_line)
        {
            self.push(title, body, urgency, now);
            added += 1;
        }
        added
    }
}

const MAX_SPOOL_BYTES: u64 = 65_536;

fn next_spool_seq() -> usize {
    static NEXT: AtomicUsize = AtomicUsize::new(0);
    NEXT.fetch_add(1, Ordering::Relaxed)
}

fn is_regular_file(path: &Path) -> bool {
    fs::symlink_metadata(path).is_ok_and(|metadata| metadata.is_file())
}

fn is_regular_dir(path: &Path) -> bool {
    fs::symlink_metadata(path).is_ok_and(|metadata| metadata.is_dir())
}

#[cfg(unix)]
fn same_regular_file(path: &Path, file: &fs::File) -> bool {
    use std::os::unix::fs::MetadataExt;
    let (Ok(link_meta), Ok(file_meta)) = (fs::symlink_metadata(path), file.metadata()) else {
        return false;
    };
    link_meta.is_file()
        && file_meta.is_file()
        && link_meta.dev() == file_meta.dev()
        && link_meta.ino() == file_meta.ino()
}

/// Preserve a claimed spool file when reading fails without ever overwriting a
/// newly published spool at `original`.
fn preserve_failed_claim(claimed: &Path, original: &Path) {
    // `hard_link` fails atomically if a fresh spool already exists at `original`.
    if fs::hard_link(claimed, original).is_ok() {
        let _ = fs::remove_file(claimed);
        return;
    }
    let failed = original.with_file_name(format!(
        ".amede-spool-failed-{}-{}",
        std::process::id(),
        next_spool_seq()
    ));
    if fs::hard_link(claimed, &failed).is_ok() {
        let _ = fs::remove_file(claimed);
    }
}

fn claim_and_read_spool(path: &Path) -> Option<Vec<u8>> {
    if !is_regular_file(path) {
        return None;
    }

    // Open and cooperatively lock BEFORE renaming so an unreadable file or an
    // actively writing producer is left completely untouched.
    let probe = fs::File::open(path).ok()?;
    #[cfg(unix)]
    {
        if !same_regular_file(path, &probe) || probe.try_lock().is_err() {
            return None;
        }
    }
    #[cfg(not(unix))]
    {
        if probe.try_lock_shared().is_err() {
            return None;
        }
        // Release the handle before renaming on Windows to avoid sharing/delete-pending issues.
        drop(probe);
    }

    // Reserve a unique sibling so rename cannot overwrite a stale claim.
    let temp = path.with_file_name(format!(
        ".amede-spool-reading-{}-{}",
        std::process::id(),
        next_spool_seq()
    ));
    if fs::File::create_new(&temp).is_err() {
        return None;
    }

    if fs::rename(path, &temp).is_err() {
        let _ = fs::remove_file(&temp);
        return None;
    }

    let mut bytes = Vec::new();
    #[cfg(unix)]
    let read_result = {
        if !same_regular_file(&temp, &probe) {
            Err(io::Error::other("spool replaced before claim"))
        } else {
            (&probe).take(MAX_SPOOL_BYTES).read_to_end(&mut bytes)
        }
    };
    #[cfg(not(unix))]
    let read_result = if !is_regular_file(&temp) {
        Err(io::Error::other("expected a regular notification spool"))
    } else {
        fs::File::open(&temp).and_then(|file| file.take(MAX_SPOOL_BYTES).read_to_end(&mut bytes))
    };

    match read_result {
        Ok(_) => {
            let _ = fs::remove_file(&temp);
            Some(bytes)
        }
        Err(_) => {
            #[cfg(unix)]
            drop(probe);
            preserve_failed_claim(&temp, path);
            None
        }
    }
}

fn spool_path_from(get: impl Fn(&str) -> Option<PathBuf>) -> Option<PathBuf> {
    let dir = |key| get(key).filter(|path| !path.as_os_str().is_empty());
    if let Some(runtime) = dir("XDG_RUNTIME_DIR") {
        return Some(runtime.join("amede-notify.spool"));
    }
    let config = match dir("XDG_CONFIG_HOME") {
        Some(config) => config,
        None => dir("HOME").or_else(|| dir("USERPROFILE"))?.join(".config"),
    };
    Some(config.join("amede").join("notify.spool"))
}

fn spool_dir_from(get: impl Fn(&str) -> Option<PathBuf>) -> Option<PathBuf> {
    let dir = |key| get(key).filter(|path| !path.as_os_str().is_empty());
    if let Some(runtime) = dir("XDG_RUNTIME_DIR") {
        return Some(runtime.join("amede-notify.d"));
    }
    let config = match dir("XDG_CONFIG_HOME") {
        Some(config) => config,
        None => dir("HOME").or_else(|| dir("USERPROFILE"))?.join(".config"),
    };
    Some(config.join("amede").join("notify.d"))
}

fn sanitize(text: &str, limit: usize) -> String {
    let mut space = true;
    let mut clean: String = text
        .chars()
        .filter_map(|ch| {
            let was_space = space;
            space = ch.is_control() || ch.is_whitespace();
            match (was_space, space) {
                (true, true) => None,
                (false, true) => Some(' '),
                (_, false) => Some(ch),
            }
        })
        .take(limit)
        .collect();
    if clean.ends_with(' ') {
        clean.pop();
    }
    clean
}

/// A recognized urgency consumes the first field only in the three-field form.
/// Further separators belong to the body.
pub fn parse_spool_line(line: &str) -> Option<(Urgency, String, String)> {
    let line = line.trim();
    if line.is_empty() || line.starts_with('#') {
        return None;
    }

    let (first, rest) = line.split_once('|').unwrap_or((line, ""));
    let prefix = first.trim();
    let urgency = if prefix.eq_ignore_ascii_case("low") {
        Some(Urgency::Low)
    } else if prefix.eq_ignore_ascii_case("normal") {
        Some(Urgency::Normal)
    } else if prefix.eq_ignore_ascii_case("critical") {
        Some(Urgency::Critical)
    } else {
        None
    };
    let (urgency, title, body) = match (urgency, rest.split_once('|')) {
        (Some(urgency), Some((title, body))) => (urgency, title.trim(), body),
        _ => (Urgency::Normal, prefix, rest),
    };
    if title
        .chars()
        .all(|ch| ch.is_control() || ch.is_whitespace())
    {
        return None;
    }
    Some((urgency, title.to_owned(), body.trim().to_owned()))
}

pub fn toast_rect(layout_width: i32, index: usize) -> Rect {
    Rect::new(
        (layout_width - 354).max(16),
        82 + (index as i32) * 78,
        332,
        68,
    )
}

pub fn close_button_rect(toast: Rect) -> Rect {
    Rect::new(toast.x + toast.width as i32 - 30, toast.y + 8, 22, 22)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn visible_ids(center: &NotificationCenter) -> Vec<u64> {
        center.visible().iter().map(|n| n.id).collect()
    }

    #[test]
    fn empty_center_and_clear_preserve_id_sequence_and_dnd_setting() {
        let mut center = NotificationCenter::default();
        let now = Instant::now();
        assert!(center.is_empty());
        assert_eq!(center.active_count(), 0);
        assert_eq!(center.suppressed_count(), 0);
        assert!(!center.do_not_disturb());
        assert!(center.visible().is_empty());
        assert_eq!(center.next_expiry(), None);
        assert!(!center.prune_expired(now));
        assert!(!center.dismiss(0));
        assert!(!center.dismiss_latest());

        let first = center.push("First", "", Urgency::Normal, now);
        let second = center.push("Second", "", Urgency::Critical, now);
        assert!(first > 0 && second > first);
        center.set_do_not_disturb(true);
        center.clear();
        assert!(center.is_empty());
        assert!(center.do_not_disturb());
        assert_eq!(center.next_expiry(), None);
        assert_eq!(center.suppressed_count(), 0);
        assert!(center.push("Third", "", Urgency::Low, now) > second);
    }

    #[test]
    fn newest_four_are_visible_and_dismissal_reveals_older_entries() {
        let mut center = NotificationCenter::new();
        let now = Instant::now();
        let ids: Vec<_> = (0..6)
            .map(|i| center.push(i.to_string(), "", Urgency::Normal, now))
            .collect();
        assert_eq!(center.active_count(), 6);
        assert_eq!(visible_ids(&center), [ids[5], ids[4], ids[3], ids[2]]);
        assert!(center.dismiss(ids[0]));
        assert!(!center.dismiss(ids[0]));
        assert!(center.dismiss_latest());
        assert_eq!(visible_ids(&center), [ids[4], ids[3], ids[2], ids[1]]);
        assert_eq!(center.active_count(), 4);
    }

    #[test]
    fn dnd_filters_before_limiting_and_dismisses_only_visible_entries() {
        let mut center = NotificationCenter::new();
        let now = Instant::now();
        let first = center.push("First", "", Urgency::Critical, now);
        let second = center.push("Second", "", Urgency::Critical, now);
        for _ in 0..4 {
            center.push("News", "", Urgency::Normal, now);
        }
        assert_eq!(center.suppressed_count(), 0);
        assert!(center.toggle_do_not_disturb());
        let latest = center.push("Update", "", Urgency::Low, now);
        assert_eq!(center.active_count(), 7);
        assert_eq!(center.suppressed_count(), 5);
        assert_eq!(visible_ids(&center), [second, first]);
        assert!(center.dismiss_latest());
        assert_eq!(visible_ids(&center), [first]);
        assert!(center.dismiss_latest());
        assert!(!center.dismiss_latest());
        assert!(!center.is_empty());
        assert!(!center.toggle_do_not_disturb());
        assert_eq!(center.suppressed_count(), 0);
        assert_eq!(center.visible()[0].id, latest);
    }

    #[test]
    fn expiry_includes_suppressed_entries_and_leaves_critical_until_dismissed() {
        let mut center = NotificationCenter::new();
        let now = Instant::now();
        let normal_end = now + Duration::from_secs(6);
        let low_end = now + Duration::from_secs(4);
        center.push("Normal", "", Urgency::Normal, now);
        center.push("Low", "", Urgency::Low, now);
        center.push("Also low", "", Urgency::Low, now);
        let critical = center.push("Alarm", "Check disk", Urgency::Critical, now);
        assert_eq!(
            center.visible()[0],
            &Notification {
                id: critical,
                title: "Alarm".into(),
                body: "Check disk".into(),
                urgency: Urgency::Critical,
                created_at: now,
                expires_at: None,
            }
        );
        center.set_do_not_disturb(true);
        assert_eq!(center.next_expiry(), Some(low_end));
        assert!(!center.prune_expired(low_end - Duration::from_millis(1)));
        assert!(center.prune_expired(low_end));
        assert_eq!(center.suppressed_count(), 1);
        assert!(!center.prune_expired(low_end));
        assert_eq!(center.next_expiry(), Some(normal_end));
        assert!(center.prune_expired(normal_end));
        assert_eq!(center.next_expiry(), None);
        assert!(!center.prune_expired(now + Duration::from_secs(86_400)));
        assert_eq!(visible_ids(&center), [critical]);
        assert!(center.dismiss(critical));
        assert!(center.is_empty());
    }

    #[test]
    fn explicit_ttl_overrides_defaults_and_handles_overflow() {
        let mut center = NotificationCenter::new();
        let now = Instant::now();
        let ttl = Duration::from_secs(13);
        let sticky = center.push_with_ttl("Keep", "", Urgency::Low, None, now);
        center.push_with_ttl("Brief", "", Urgency::Critical, Some(ttl), now);
        center.push_with_ttl("Gone", "", Urgency::Normal, Some(Duration::ZERO), now);
        assert_eq!(center.next_expiry(), Some(now));
        assert!(center.prune_expired(now));
        assert_eq!(center.next_expiry(), Some(now + ttl));
        assert!(center.prune_expired(now + ttl));
        assert_eq!(visible_ids(&center), [sticky]);
        assert_eq!(center.next_expiry(), None);
        center.push_with_ttl("Long", "", Urgency::Normal, Some(Duration::MAX), now);
        assert_eq!(
            center.visible()[0].expires_at,
            now.checked_add(Duration::MAX)
        );
    }

    #[test]
    fn history_evicts_oldest_noncritical_even_when_suppressed() {
        let mut center = NotificationCenter::new();
        let now = Instant::now();
        let critical = center.push("Alarm", "", Urgency::Critical, now);
        let oldest = center.push("Old", "", Urgency::Normal, now);
        let next = center.push("Next", "", Urgency::Low, now);
        center.set_do_not_disturb(true);
        for _ in 3..64 {
            center.push("Update", "", Urgency::Low, now);
        }
        assert_eq!(center.active_count(), 64);
        center.push("Newest", "", Urgency::Normal, now);
        assert_eq!(center.active_count(), 64);
        assert_eq!(visible_ids(&center), [critical]);
        assert!(!center.dismiss(oldest));
        assert!(center.dismiss(next));
    }

    #[test]
    fn all_critical_history_evicts_the_oldest() {
        let mut center = NotificationCenter::new();
        let now = Instant::now();
        let first = center.push("First", "", Urgency::Critical, now);
        let second = center.push("Second", "", Urgency::Critical, now);
        for _ in 2..=NotificationCenter::MAX_HISTORY {
            center.push("Alarm", "", Urgency::Critical, now);
        }
        assert_eq!(center.active_count(), 64);
        assert!(!center.dismiss(first));
        assert!(center.dismiss(second));
    }

    #[test]
    fn sanitization_collapses_controls_and_clamps_by_unicode_character() {
        let mut center = NotificationCenter::new();
        let now = Instant::now();
        center.push(
            " \0 A\r\n\tB\x7f C \t",
            "\u{85}D\x01\x02E\n",
            Urgency::Low,
            now,
        );
        let n = center.visible()[0];
        assert_eq!(n.title, "A B C");
        assert_eq!(n.body, "D E");

        center.push_with_ttl(
            "🌸".repeat(121),
            "界".repeat(241),
            Urgency::Normal,
            None,
            now,
        );
        let n = center.visible()[0];
        assert_eq!(n.title, "🌸".repeat(120));
        assert_eq!(n.body, "界".repeat(240));
        center.push(
            format!("{} \tZ", "a".repeat(119)),
            "\r\n",
            Urgency::Low,
            now,
        );
        let n = center.visible()[0];
        assert_eq!(n.title, "a".repeat(119));
        assert!(n.body.is_empty());
    }

    #[test]
    fn spool_lines_accept_all_formats_and_reject_missing_titles() {
        for (line, urgency, title, body) in [
            (
                " low | Download | Ready ",
                Urgency::Low,
                "Download",
                "Ready",
            ),
            ("NORMAL|Mail|", Urgency::Normal, "Mail", ""),
            ("CrItIcAl|Disk|a|b", Urgency::Critical, "Disk", "a|b"),
            (" News | Today ", Urgency::Normal, "News", "Today"),
            ("Title only\r", Urgency::Normal, "Title only", ""),
            ("low|Body", Urgency::Normal, "low", "Body"),
        ] {
            assert_eq!(
                parse_spool_line(line),
                Some((urgency, title.into(), body.into()))
            );
        }
        for line in [
            "",
            " \t",
            "  # ignored|body",
            "|body",
            "low| |body",
            "critical||",
            "\0",
        ] {
            assert_eq!(parse_spool_line(line), None, "{line:?}");
        }
    }

    #[test]
    fn spool_path_uses_first_nonempty_directory_without_changing_the_environment() {
        let vars = [
            ("XDG_RUNTIME_DIR", "runtime"),
            ("XDG_CONFIG_HOME", "config"),
            ("HOME", "home"),
            ("USERPROFILE", "profile"),
        ];
        for (skip, expected) in [
            (0, "runtime/amede-notify.spool"),
            (1, "config/amede/notify.spool"),
            (2, "home/.config/amede/notify.spool"),
            (3, "profile/.config/amede/notify.spool"),
        ] {
            let path = spool_path_from(|key| {
                vars[skip..]
                    .iter()
                    .find(|(k, _)| *k == key)
                    .map(|(_, v)| PathBuf::from(v))
            });
            assert_eq!(path, Some(PathBuf::from(expected)));
        }
        assert_eq!(spool_path_from(|_| None), None);
        assert_eq!(spool_path_from(|_| Some(PathBuf::new())), None);
        assert_eq!(
            NotificationCenter::default_spool_path(),
            spool_path_from(|key| std::env::var_os(key).map(PathBuf::from))
        );
        assert_eq!(
            NotificationCenter::default_spool_dir(),
            spool_dir_from(|key| std::env::var_os(key).map(PathBuf::from))
        );
        assert_eq!(
            spool_dir_from(|key| (key == "XDG_RUNTIME_DIR").then(|| PathBuf::from("rt"))),
            Some(PathBuf::from("rt/amede-notify.d"))
        );
    }

    struct TestDir(PathBuf);

    impl TestDir {
        fn new() -> Self {
            static NEXT: AtomicUsize = AtomicUsize::new(0);
            let path = std::env::temp_dir().join(format!(
                "amede-notify-test-{}-{}",
                std::process::id(),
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
    fn consumes_spool_once_and_accepts_a_new_batch_at_the_same_path() {
        let dir = TestDir::new();
        let path = dir.0.join("notify.spool");
        let now = Instant::now();
        let mut center = NotificationCenter::new();
        assert_eq!(center.poll_spool_file(&path, now), 0);
        assert_eq!(center.poll_spool_file(&dir.0, now), 0);
        assert!(dir.0.is_dir());
        fs::write(
            &path,
            " # ignore\r\nlow|First|A\tB\r\n\n|skip\ncritical|Last|C",
        )
        .unwrap();
        assert_eq!(center.poll_spool_file(&path, now), 2);
        assert_eq!(fs::read_dir(&dir.0).unwrap().count(), 0);
        assert_eq!(center.poll_spool_file(&path, now), 0);
        let visible = center.visible();
        assert_eq!(visible[0].title, "Last");
        assert_eq!(visible[0].urgency, Urgency::Critical);
        assert_eq!(visible[0].expires_at, None);
        assert_eq!(visible[1].title, "First");
        assert_eq!(visible[1].body, "A B");
        assert_eq!(visible[1].expires_at, Some(now + Duration::from_secs(4)));
        fs::write(&path, "Next batch\n").unwrap();
        assert_eq!(center.poll_spool_file(&path, now), 1);
        assert_eq!(center.active_count(), 3);
        assert_eq!(center.visible()[0].title, "Next batch");
        assert!(!path.exists());
    }

    #[test]
    fn concurrent_pollers_claim_a_batch_only_once() {
        let dir = TestDir::new();
        let path = dir.0.join("notify.spool");
        fs::write(&path, "First\nSecond\n").unwrap();
        let barrier = std::sync::Barrier::new(2);
        std::thread::scope(|scope| {
            let poll = || {
                let mut center = NotificationCenter::new();
                barrier.wait();
                center.poll_spool_file(&path, Instant::now())
            };
            let other = scope.spawn(poll);
            let mut counts = [poll(), other.join().unwrap()];
            counts.sort();
            assert_eq!(counts, [0, 2]);
        });
        assert_eq!(fs::read_dir(&dir.0).unwrap().count(), 0);
    }

    #[test]
    fn spool_reads_at_most_64_kib_and_counts_even_evicted_entries() {
        let dir = TestDir::new();
        let path = dir.0.join("notify.spool");
        let mut data = "Title\n".repeat(70);
        data.push('#');
        data.push_str(&"x".repeat(65_536 - data.len() - "\nLast\n".len()));
        data.push_str("\nLast\n");
        assert_eq!(data.len(), 65_536);
        data.push_str("critical|Beyond cap|Must be ignored\n");
        fs::write(&path, data).unwrap();
        let mut center = NotificationCenter::new();
        assert_eq!(center.poll_spool_file(&path, Instant::now()), 71);
        assert_eq!(center.active_count(), 64);
        assert_eq!(center.visible()[0].title, "Last");
        assert_eq!(fs::read_dir(&dir.0).unwrap().count(), 0);
    }

    #[cfg(any(unix, windows))]
    #[test]
    fn spool_refuses_symlinks_without_touching_the_target() {
        let dir = TestDir::new();
        let target = dir.0.join("target");
        let link = dir.0.join("notify.spool");
        fs::write(&target, "Private").unwrap();
        #[cfg(unix)]
        std::os::unix::fs::symlink(&target, &link).unwrap();
        #[cfg(windows)]
        if let Err(error) = std::os::windows::fs::symlink_file(&target, &link) {
            // Windows may require Developer Mode or the symlink privilege.
            if error.raw_os_error() == Some(1314) {
                return;
            }
            panic!("{error}");
        }
        let mut center = NotificationCenter::new();
        assert_eq!(center.poll_spool_file(&link, Instant::now()), 0);
        assert!(center.is_empty());
        assert!(link.is_symlink());
        assert_eq!(fs::read_to_string(&target).unwrap(), "Private");
    }

    #[test]
    fn toast_stack_and_close_button_use_logical_coordinates() {
        let first = toast_rect(1280, 0);
        assert_eq!(first, Rect::new(926, 82, 332, 68));
        assert_eq!(toast_rect(1280, 3), Rect::new(926, 316, 332, 68));
        assert_eq!(toast_rect(320, 1), Rect::new(16, 160, 332, 68));
        assert_eq!(close_button_rect(first), Rect::new(1228, 90, 22, 22));
        assert_eq!(
            close_button_rect(Rect::new(-8, 4, 150, 40)),
            Rect::new(112, 12, 22, 22)
        );
    }

    #[test]
    fn locked_spool_file_is_deferred_until_producer_unlocks() {
        let dir = TestDir::new();
        let path = dir.0.join("notify.spool");
        let producer = fs::OpenOptions::new()
            .create(true)
            .read(true)
            .write(true)
            .truncate(true)
            .open(&path)
            .unwrap();
        producer.try_lock().unwrap();
        std::io::Write::write_all(&mut &producer, b"normal|Locked|In progress\n").unwrap();

        let mut center = NotificationCenter::new();
        assert_eq!(center.poll_spool_file(&path, Instant::now()), 0);
        assert!(path.exists());
        assert!(center.is_empty());

        drop(producer);
        assert_eq!(center.poll_spool_file(&path, Instant::now()), 1);
        assert_eq!(center.visible()[0].title, "Locked");
        assert!(!path.exists());
    }

    #[test]
    fn spool_dir_consumes_visible_batches_in_order_and_ignores_dotfiles() {
        let dir = TestDir::new();
        fs::write(dir.0.join(".tmp-writing"), "normal|Hidden|Not ready\n").unwrap();
        fs::write(dir.0.join("001.msg"), "low|First|Batch 1\n").unwrap();
        fs::write(dir.0.join("002.msg"), "critical|Second|Batch 2\n").unwrap();

        let mut center = NotificationCenter::new();
        assert_eq!(center.poll_spool_dir(&dir.0, Instant::now()), 2);
        let visible = center.visible();
        assert_eq!(visible.len(), 2);
        assert_eq!(visible[0].title, "Second");
        assert_eq!(visible[1].title, "First");
        // Dotfile remains untouched until renamed to a visible filename.
        assert!(dir.0.join(".tmp-writing").exists());
        assert!(!dir.0.join("001.msg").exists());
        assert!(!dir.0.join("002.msg").exists());
    }

    #[test]
    fn preserve_failed_claim_restores_or_quarantines_without_clobbering() {
        let dir = TestDir::new();
        let original = dir.0.join("notify.spool");
        let claimed = dir.0.join(".amede-spool-reading-test-1");
        fs::write(&claimed, "Keep me\n").unwrap();

        // When original does not exist, restore it atomically.
        preserve_failed_claim(&claimed, &original);
        assert!(!claimed.exists());
        assert_eq!(fs::read_to_string(&original).unwrap(), "Keep me\n");

        // When a fresh original already exists, quarantine without clobbering it.
        let claimed2 = dir.0.join(".amede-spool-reading-test-2");
        fs::write(&claimed2, "Older failed batch\n").unwrap();
        fs::write(&original, "Fresh batch\n").unwrap();
        preserve_failed_claim(&claimed2, &original);
        assert_eq!(fs::read_to_string(&original).unwrap(), "Fresh batch\n");
        let quarantined: Vec<_> = fs::read_dir(&dir.0)
            .unwrap()
            .filter_map(Result::ok)
            .filter(|e| {
                e.file_name()
                    .to_string_lossy()
                    .starts_with(".amede-spool-failed-")
            })
            .collect();
        assert_eq!(quarantined.len(), 1);
        assert_eq!(
            fs::read_to_string(quarantined[0].path()).unwrap(),
            "Older failed batch\n"
        );
    }
}
