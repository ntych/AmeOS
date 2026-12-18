// SPDX-License-Identifier: BSD-2-Clause
//! Desktop status readings and FreeBSD mixer controls.

use std::{
    net::{Ipv4Addr, Ipv6Addr},
    time::{Duration, Instant},
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MixerDevice {
    Vol,
    Pcm,
}

impl MixerDevice {
    #[cfg(target_os = "freebsd")]
    fn as_str(self) -> &'static str {
        match self {
            Self::Vol => "vol",
            Self::Pcm => "pcm",
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AudioInfo {
    pub percent: u8,
    pub muted: bool,
    pub device: MixerDevice,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct NetworkInfo {
    pub connected: bool,
    pub iface: String,
    pub is_wifi: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct BatteryInfo {
    pub percent: u8,
    pub charging: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct MemoryInfo {
    pub used_mib: u64,
    pub total_mib: u64,
}

impl MemoryInfo {
    pub fn percent(self) -> u8 {
        if self.total_mib == 0 {
            return 0;
        }
        ((self.used_mib.saturating_mul(100)) / self.total_mib).min(100) as u8
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SystemStatus {
    pub audio: Option<AudioInfo>,
    pub brightness: Option<u8>,
    pub network: Option<NetworkInfo>,
    pub battery: Option<BatteryInfo>,
    pub ac_online: Option<bool>,
    pub memory: Option<MemoryInfo>,
    pub uptime_secs: Option<u64>,
    pub os_name: Option<String>,
    refreshed_at: Option<Instant>,
}

impl SystemStatus {
    pub fn empty() -> Self {
        Self {
            audio: None,
            brightness: None,
            network: None,
            battery: None,
            ac_online: None,
            memory: None,
            uptime_secs: None,
            os_name: None,
            refreshed_at: None,
        }
    }

    pub fn sample(now: Instant) -> Self {
        Self {
            audio: Some(AudioInfo {
                percent: 75,
                muted: false,
                device: MixerDevice::Vol,
            }),
            brightness: Some(80),
            network: Some(NetworkInfo {
                connected: true,
                iface: "wlan0".into(),
                is_wifi: true,
            }),
            battery: Some(BatteryInfo {
                percent: 86,
                charging: false,
            }),
            ac_online: Some(false),
            memory: Some(MemoryInfo {
                used_mib: 2458,
                total_mib: 16384,
            }),
            uptime_secs: Some(9300),
            os_name: Some("AmeOS 0.3-dev".into()),
            refreshed_at: Some(now),
        }
    }

    #[cfg_attr(
        not(any(all(target_os = "freebsd", feature = "window"), test)),
        allow(dead_code)
    )]
    pub fn probe(now: Instant) -> Self {
        let mut status = Self::empty();
        status.refreshed_at = Some(now);
        #[cfg(target_os = "freebsd")]
        {
            status.audio = freebsd::audio();
            status.brightness = freebsd::brightness();
            status.network = freebsd::network();
            status.battery = freebsd::battery();
            status.ac_online = freebsd::ac_online();
            status.memory = freebsd::memory();
            status.uptime_secs = freebsd::uptime_secs();
            status.os_name = freebsd::os_name();
        }
        status
    }

    /// Only changes to the readings require a redraw.
    #[allow(dead_code)]
    pub fn refresh_if_due(&mut self, now: Instant, interval: Duration) -> bool {
        if self
            .refreshed_at
            .is_some_and(|last| now.saturating_duration_since(last) < interval)
        {
            return false;
        }

        #[cfg(target_os = "freebsd")]
        {
            self.apply_probe(Self::probe(now))
        }
        #[cfg(not(target_os = "freebsd"))]
        {
            self.refreshed_at = Some(now);
            false
        }
    }

    #[cfg(any(target_os = "freebsd", test))]
    #[cfg_attr(not(feature = "window"), allow(dead_code))]
    fn readings_eq(&self, other: &Self) -> bool {
        self.audio == other.audio
            && self.brightness == other.brightness
            && self.network == other.network
            && self.battery == other.battery
            && self.ac_online == other.ac_online
            && self.memory == other.memory
            && self.uptime_secs == other.uptime_secs
            && self.os_name == other.os_name
    }

    #[cfg(any(target_os = "freebsd", test))]
    #[cfg_attr(not(feature = "window"), allow(dead_code))]
    fn apply_probe(&mut self, fresh: Self) -> bool {
        let changed = !self.readings_eq(&fresh);
        *self = fresh;
        changed
    }

    #[cfg_attr(not(feature = "window"), allow(dead_code))]
    pub fn next_refresh(&self, interval: Duration) -> Option<Instant> {
        self.refreshed_at.and_then(|t| t.checked_add(interval))
    }

    pub fn compact_label(&self) -> Option<String> {
        let mut parts = Vec::with_capacity(3);
        if let Some(network) = &self.network {
            parts.push(match (network.connected, network.is_wifi) {
                (false, _) => "Нет сети".into(),
                (true, true) => "Wi-Fi".into(),
                (true, false) => "Сеть".into(),
            });
        }
        if let Some(audio) = &self.audio {
            parts.push(if audio.muted {
                "Без зв.".into()
            } else {
                format!("Зв. {}%", audio.percent)
            });
        }
        if let Some(battery) = &self.battery {
            let suffix = if battery.charging { "+" } else { "" };
            parts.push(format!("{}%{suffix}", battery.percent));
        }
        (!parts.is_empty()).then(|| parts.join(" · "))
    }
}

/// Non-blocking status poller that executes FreeBSD probes on a background
/// thread with bounded per-command timeouts so the UI event loop never stalls.
pub struct StatusPoller {
    pub current: SystemStatus,
    #[cfg(target_os = "freebsd")]
    pending: Option<std::sync::mpsc::Receiver<SystemStatus>>,
}

impl StatusPoller {
    pub fn new(initial: SystemStatus) -> Self {
        Self {
            current: initial,
            #[cfg(target_os = "freebsd")]
            pending: None,
        }
    }

    /// Check for completed background readings or trigger a new background
    /// probe when `interval` has elapsed. Never blocks the caller.
    #[cfg_attr(not(feature = "window"), allow(dead_code))]
    pub fn tick(&mut self, now: Instant, interval: Duration) -> bool {
        #[cfg(target_os = "freebsd")]
        {
            use std::sync::mpsc::TryRecvError;
            if let Some(rx) = &self.pending {
                match rx.try_recv() {
                    Ok(fresh) => {
                        self.pending = None;
                        return self.current.apply_probe(fresh);
                    }
                    Err(TryRecvError::Empty) => return false,
                    Err(TryRecvError::Disconnected) => {
                        self.pending = None;
                    }
                }
            }
            let due = self
                .current
                .refreshed_at
                .is_none_or(|last| now.saturating_duration_since(last) >= interval);
            if due {
                self.current.refreshed_at = Some(now);
                let (tx, rx) = std::sync::mpsc::channel();
                self.pending = Some(rx);
                std::thread::spawn(move || {
                    let _ = tx.send(SystemStatus::probe(Instant::now()));
                });
            }
            false
        }
        #[cfg(not(target_os = "freebsd"))]
        {
            self.current.refresh_if_due(now, interval)
        }
    }

    #[cfg_attr(not(feature = "window"), allow(dead_code))]
    pub fn next_deadline(&self, now: Instant, interval: Duration) -> Option<Instant> {
        #[cfg(target_os = "freebsd")]
        if self.pending.is_some() {
            return now.checked_add(Duration::from_millis(100));
        }
        let _ = now;
        self.current.next_refresh(interval)
    }
}

/// Modern mixer levels are fractions, classic levels are percentages.
fn mixer_percent(value: &str, scale: f64) -> Option<u8> {
    let channel = |s: &str| s.parse::<f64>().ok().filter(|n| n.is_finite());
    let level = match value.split_once(':') {
        Some((left, right)) => channel(left)?.midpoint(channel(right)?),
        None => channel(value)?,
    };
    // Decimal channel pairs such as 0.56:0.57 can land one ULP below a half.
    Some((level * scale).next_up().round().clamp(0.0, 100.0) as u8)
}

#[cfg_attr(not(any(target_os = "freebsd", test)), allow(dead_code))]
pub fn parse_freebsd_mixer(output: &str) -> Option<AudioInfo> {
    let (mut vol, mut pcm) = (None, None);
    let (mut vol_muted, mut pcm_muted) = (false, false);
    for line in output.lines() {
        let mut words = line.split_ascii_whitespace();
        // Classic short output starts with "vol", verbose output with "Mixer vol".
        let classic = match words.next() {
            Some("vol") => words.next(),
            Some("Mixer") if words.next() == Some("vol") => words.last(),
            Some(pair) if pair.contains(':') && pair == output.trim() && !pair.contains('=') => {
                Some(pair)
            }
            _ => None,
        };
        if let Some(value) = classic {
            vol = mixer_percent(value, 1.0);
            continue;
        }
        for field in line.split_ascii_whitespace() {
            match field.split_once('=') {
                Some(("vol.volume", value)) => vol = mixer_percent(value, 100.0),
                Some(("pcm.volume", value)) => pcm = mixer_percent(value, 100.0),
                Some(("vol.mute", value)) => vol_muted = matches!(value, "1" | "on"),
                Some(("pcm.mute", value)) => pcm_muted = matches!(value, "1" | "on"),
                _ => {}
            }
        }
    }
    let (percent, muted, device) = match vol {
        Some(percent) => (percent, vol_muted, MixerDevice::Vol),
        None => (pcm?, pcm_muted, MixerDevice::Pcm),
    };
    Some(AudioInfo {
        percent,
        muted,
        device,
    })
}

fn usable_address(family: &str, address: &str) -> bool {
    // Drop a zone index or prefix length before parsing the address.
    let address = address.split(['%', '/']).next().unwrap_or_default();
    match family {
        "inet" => address
            .parse::<Ipv4Addr>()
            .is_ok_and(|ip| !ip.is_loopback() && !ip.is_unspecified() && !ip.is_link_local()),
        "inet6" => address.parse::<Ipv6Addr>().is_ok_and(|ip| {
            !ip.is_loopback() && !ip.is_unspecified() && !ip.is_unicast_link_local()
        }),
        _ => false,
    }
}

#[cfg_attr(not(any(target_os = "freebsd", test)), allow(dead_code))]
pub fn parse_freebsd_ifconfig(output: &str) -> Option<NetworkInfo> {
    const SKIP: &[&str] = &[
        "lo", "pflog", "pfsync", "enc", "faith", "tun", "tap", "bridge", "epair", "vm-",
    ];
    let mut fallback = None;
    let mut lines = output.lines().peekable();
    while let Some(header) = lines.next() {
        let Some((name, flags)) = header.split_once(':') else {
            continue;
        };
        if name.is_empty()
            || name.contains(char::is_whitespace)
            || !flags.trim_start().starts_with("flags=")
            || SKIP.iter().any(|prefix| name.starts_with(prefix))
        {
            continue;
        }

        let mut active = false;
        let mut addressed = false;
        let mut is_wifi = name.starts_with("wlan");
        while let Some(line) = lines.next_if(|s| s.is_empty() || s.starts_with(char::is_whitespace))
        {
            let mut fields = line.split_ascii_whitespace();
            match (fields.next(), fields.next()) {
                (Some("status:"), Some("active" | "associated")) => active = true,
                (Some("ssid"), _) => is_wifi = true,
                (Some(family @ ("inet" | "inet6")), Some(addr)) => {
                    addressed |= usable_address(family, addr);
                }
                _ => {}
            }
        }
        let info = NetworkInfo {
            connected: active && addressed,
            iface: name.into(),
            is_wifi,
        };
        if info.connected {
            return Some(info);
        }
        fallback.get_or_insert(info);
    }
    fallback
}

#[cfg_attr(not(any(target_os = "freebsd", test)), allow(dead_code))]
pub fn parse_freebsd_battery(life_out: &str, state_out: &str) -> Option<BatteryInfo> {
    let percent = life_out.trim().parse::<u8>().ok()?;
    let state = state_out.trim().parse::<u32>().ok()?;
    if percent > 100 || state & 0x07 == 0x07 {
        return None;
    }
    Some(BatteryInfo {
        percent,
        charging: state & 0x02 != 0,
    })
}

/// Parses FreeBSD `sysctl -n hw.acpi.acline` (`0` = battery/offline, `1` = AC online).
#[cfg_attr(not(any(target_os = "freebsd", test)), allow(dead_code))]
pub fn parse_freebsd_acline(acline_out: &str) -> Option<bool> {
    match acline_out.trim() {
        "0" => Some(false),
        "1" => Some(true),
        _ => None,
    }
}

/// Computes used and total RAM in MiB from FreeBSD `hw.physmem`, `hw.pagesize`,
/// and `vm.stats.vm.{v_free_count,v_inactive_count,v_cache_count}`.
#[cfg_attr(not(any(target_os = "freebsd", test)), allow(dead_code))]
pub fn parse_freebsd_memory(
    physmem_out: &str,
    pagesize_out: &str,
    free_out: &str,
    inactive_out: &str,
    cache_out: Option<&str>,
) -> Option<MemoryInfo> {
    let total_bytes = physmem_out.trim().parse::<u64>().ok()?;
    let page_size = pagesize_out.trim().parse::<u64>().ok()?;
    if total_bytes == 0 || page_size == 0 {
        return None;
    }
    let free_pages = free_out.trim().parse::<u64>().ok()?;
    let inactive_pages = inactive_out.trim().parse::<u64>().ok()?;
    let cache_pages = cache_out
        .and_then(|s| s.trim().parse::<u64>().ok())
        .unwrap_or(0);
    let avail_bytes = free_pages
        .saturating_add(inactive_pages)
        .saturating_add(cache_pages)
        .saturating_mul(page_size);
    let used_bytes = total_bytes.saturating_sub(avail_bytes);
    let total_mib = (total_bytes / (1024 * 1024)).max(1);
    let used_mib = (used_bytes / (1024 * 1024)).min(total_mib);
    Some(MemoryInfo {
        used_mib,
        total_mib,
    })
}

/// Parses FreeBSD `sysctl -n kern.boottime` (`{ sec = 1766000000, usec = ... }`)
/// and returns elapsed uptime in seconds.
#[cfg_attr(not(any(target_os = "freebsd", test)), allow(dead_code))]
pub fn parse_freebsd_boottime(boottime_out: &str, now_secs: u64) -> Option<u64> {
    let after_sec = boottime_out.split("sec =").nth(1)?;
    let num = after_sec.split([',', '}']).next()?.trim();
    let boot_secs = num.parse::<u64>().ok()?;
    if boot_secs == 0 || boot_secs > now_secs {
        return None;
    }
    Some(now_secs - boot_secs)
}

pub fn format_uptime(secs: u64) -> String {
    let total_mins = secs / 60;
    let days = total_mins / (24 * 60);
    let hours = (total_mins / 60) % 24;
    let mins = total_mins % 60;
    if days > 0 {
        format!("{days}д {hours}ч")
    } else if hours > 0 {
        format!("{hours}ч {mins}м")
    } else {
        format!("{mins}м")
    }
}

/// Parses `PRETTY_NAME=` from an `os-release` file without shell evaluation.
#[cfg_attr(not(any(target_os = "freebsd", test)), allow(dead_code))]
pub fn parse_os_pretty_name(content: &str) -> Option<String> {
    for raw in content.lines() {
        let line = raw.trim();
        let Some(val) = line.strip_prefix("PRETTY_NAME=") else {
            continue;
        };
        let cleaned = val
            .strip_prefix('"')
            .and_then(|s| s.strip_suffix('"'))
            .or_else(|| val.strip_prefix('\'').and_then(|s| s.strip_suffix('\'')))
            .unwrap_or(val)
            .trim();
        if !cleaned.is_empty() && !cleaned.chars().any(char::is_control) {
            return Some(cleaned.to_owned());
        }
    }
    None
}

/// Parses FreeBSD `backlight -q` (`80`) or `backlight` (`brightness: 80`).
#[cfg_attr(not(any(target_os = "freebsd", test)), allow(dead_code))]
pub fn parse_freebsd_backlight(output: &str) -> Option<u8> {
    for raw in output.lines() {
        let line = raw.trim();
        if line.is_empty() {
            continue;
        }
        let val_str = line
            .strip_prefix("brightness:")
            .map(str::trim)
            .unwrap_or(line)
            .trim_end_matches('%')
            .trim();
        if let Ok(pct) = val_str.parse::<u8>() {
            if pct <= 100 {
                return Some(pct);
            }
        }
    }
    None
}

/// Computes the next brightness target, keeping a 5% visibility floor on
/// decrease so a user never accidentally blanks a laptop screen to 0%.
#[cfg_attr(not(any(target_os = "freebsd", test)), allow(dead_code))]
pub fn next_brightness_target(current: u8, delta_percent: i8) -> u8 {
    if delta_percent >= 0 {
        current.saturating_add(delta_percent as u8).min(100)
    } else {
        current.saturating_sub(delta_percent.unsigned_abs()).max(5)
    }
}

#[cfg_attr(not(feature = "window"), allow(dead_code))]
pub fn adjust_brightness(delta_percent: i8) -> Option<u8> {
    #[cfg(target_os = "freebsd")]
    {
        freebsd::set_brightness(delta_percent)
    }
    #[cfg(not(target_os = "freebsd"))]
    {
        let _ = delta_percent;
        None
    }
}

#[cfg_attr(not(feature = "window"), allow(dead_code))]
pub fn adjust_volume(delta_percent: i8, device: MixerDevice) -> Option<AudioInfo> {
    #[cfg(target_os = "freebsd")]
    {
        let dev = device.as_str();
        freebsd::set_mixer(&format!("{dev}.volume={delta_percent:+}%"), device)
    }
    #[cfg(not(target_os = "freebsd"))]
    {
        let _ = (delta_percent, device);
        None
    }
}

#[cfg_attr(not(feature = "window"), allow(dead_code))]
pub fn toggle_mute(device: MixerDevice) -> Option<AudioInfo> {
    #[cfg(target_os = "freebsd")]
    {
        let dev = device.as_str();
        freebsd::set_mixer(&format!("{dev}.mute=^"), device)
    }
    #[cfg(not(target_os = "freebsd"))]
    {
        let _ = device;
        None
    }
}

#[cfg(target_os = "freebsd")]
#[cfg_attr(not(feature = "window"), allow(dead_code))]
mod freebsd {
    use super::*;
    use std::{
        io::Read,
        process::{Command, Stdio},
        thread,
    };

    const PROBE_TIMEOUT: Duration = Duration::from_secs(2);

    fn run_bounded(program: &str, args: &[&str]) -> Option<(bool, String, String)> {
        let mut child = Command::new(program)
            .args(args)
            .env_remove("AMEDE_LOCK_PASSCODE")
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .ok()?;

        // Drain stdout/stderr concurrently so large outputs never deadlock wait.
        let mut stdout_pipe = child.stdout.take()?;
        let mut stderr_pipe = child.stderr.take()?;
        let out_handle = thread::spawn(move || {
            let mut buf = Vec::new();
            let _ = (&mut stdout_pipe).take(262_144).read_to_end(&mut buf);
            buf
        });
        let err_handle = thread::spawn(move || {
            let mut buf = Vec::new();
            let _ = (&mut stderr_pipe).take(65_536).read_to_end(&mut buf);
            buf
        });

        let deadline = Instant::now() + PROBE_TIMEOUT;
        let status = loop {
            match child.try_wait() {
                Ok(Some(status)) => break status,
                Ok(None) => {
                    if Instant::now() >= deadline {
                        let _ = child.kill();
                        let _ = child.wait();
                        let _ = out_handle.join();
                        let _ = err_handle.join();
                        return None;
                    }
                    thread::sleep(Duration::from_millis(15));
                }
                Err(_) => {
                    let _ = child.kill();
                    let _ = child.wait();
                    let _ = out_handle.join();
                    let _ = err_handle.join();
                    return None;
                }
            }
        };

        let stdout = String::from_utf8_lossy(&out_handle.join().ok()?).into_owned();
        let stderr = String::from_utf8_lossy(&err_handle.join().ok()?).into_owned();
        Some((status.success(), stdout, stderr))
    }

    fn read(program: &str, args: &[&str]) -> Option<String> {
        let (ok, stdout, _) = run_bounded(program, args)?;
        ok.then_some(stdout)
    }

    pub(super) fn audio() -> Option<AudioInfo> {
        read("mixer", &["-o"])
            .and_then(|s| parse_freebsd_mixer(&s))
            .or_else(|| parse_freebsd_mixer(&read("mixer", &["-s", "vol"])?))
    }

    pub(super) fn brightness() -> Option<u8> {
        read("backlight", &["-q"])
            .and_then(|s| parse_freebsd_backlight(&s))
            .or_else(|| parse_freebsd_backlight(&read("backlight", &[])?))
    }

    pub(super) fn set_brightness(delta_percent: i8) -> Option<u8> {
        if let Some(cur) = brightness() {
            let target = next_brightness_target(cur, delta_percent);
            let target_str = target.to_string();
            let (ok, _, _) = run_bounded("backlight", &[&target_str])?;
            if !ok {
                return None;
            }
            return brightness().or(Some(target));
        }
        // Never issue an unbounded relative decrease when the current level is
        // unknown, because `backlight decr` clamps at 0% and can blank a laptop screen.
        if delta_percent <= 0 {
            return None;
        }
        let step = delta_percent.unsigned_abs().to_string();
        let (ok, _, _) = run_bounded("backlight", &["incr", &step])?;
        if !ok {
            return None;
        }
        brightness()
    }

    pub(super) fn network() -> Option<NetworkInfo> {
        parse_freebsd_ifconfig(&read("ifconfig", &["-a"])?)
    }

    pub(super) fn battery() -> Option<BatteryInfo> {
        let life = read("sysctl", &["-n", "hw.acpi.battery.life"])?;
        let state = read("sysctl", &["-n", "hw.acpi.battery.state"])?;
        parse_freebsd_battery(&life, &state)
    }

    pub(super) fn ac_online() -> Option<bool> {
        parse_freebsd_acline(&read("sysctl", &["-n", "hw.acpi.acline"])?)
    }

    pub(super) fn memory() -> Option<MemoryInfo> {
        let physmem = read("sysctl", &["-n", "hw.physmem"])?;
        let pagesize = read("sysctl", &["-n", "hw.pagesize"])?;
        let free = read("sysctl", &["-n", "vm.stats.vm.v_free_count"])?;
        let inactive = read("sysctl", &["-n", "vm.stats.vm.v_inactive_count"])?;
        let cache = read("sysctl", &["-n", "vm.stats.vm.v_cache_count"]);
        parse_freebsd_memory(&physmem, &pagesize, &free, &inactive, cache.as_deref())
    }

    pub(super) fn uptime_secs() -> Option<u64> {
        let boottime = read("sysctl", &["-n", "kern.boottime"])?;
        let now = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .ok()?
            .as_secs();
        parse_freebsd_boottime(&boottime, now)
    }

    pub(super) fn os_name() -> Option<String> {
        let content = std::fs::read_to_string("/etc/os-release").ok()?;
        parse_os_pretty_name(&content)
    }

    pub(super) fn set_mixer(control: &str, device: MixerDevice) -> Option<AudioInfo> {
        let (ok, _, stderr) = run_bounded("mixer", &[control])?;
        let dev = device.as_str();
        // FreeBSD mixer(8) can warn on stderr while exiting 0 for unknown devices/modifiers.
        if control == format!("{dev}.mute=^") && stderr.contains("^: no such modifier") {
            let (ok2, _, stderr2) = run_bounded("mixer", &[&format!("{dev}.mute=toggle")])?;
            if !ok2 || stderr2.contains("no such") || stderr2.contains("unknown") {
                return None;
            }
        } else if !ok || stderr.contains("no such") || stderr.contains("unknown") {
            return None;
        }
        audio()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mixer_reads_mute_independently_of_order_and_level() {
        for (output, percent, muted) in [
            ("vol.volume=0.75:0.75\nvol.mute=0\n", 75, false),
            ("vol.mute=1 vol.volume=0.90:0.40", 65, true),
            ("vol.volume=0.00:0.00\nvol.mute=off", 0, false),
            ("vol.mute=on\nvol.volume=1.00", 100, true),
            ("vol.volume=0.256", 26, false),
            ("vol.volume=0.50:0.51", 51, false),
            ("vol.volume=0.56:0.57", 57, false),
            ("vol.volume=-0.25", 0, false),
            ("vol.volume=1.25:1.75", 100, false),
        ] {
            assert_eq!(
                parse_freebsd_mixer(output),
                Some(AudioInfo {
                    percent,
                    muted,
                    device: MixerDevice::Vol,
                }),
                "{output}"
            );
        }
    }

    #[test]
    fn mixer_prefers_master_and_keeps_pcm_mute_separate() {
        let pcm = "pcm.volume=0.20:0.60\npcm.mute=1";
        let vol = "vol.volume=0.80:0.80\nvol.mute=0";
        for output in [format!("{pcm}\n{vol}"), format!("{vol}\n{pcm}")] {
            assert_eq!(
                parse_freebsd_mixer(&output),
                Some(AudioInfo {
                    percent: 80,
                    muted: false,
                    device: MixerDevice::Vol,
                })
            );
        }
        assert_eq!(
            parse_freebsd_mixer(&format!("vol.mute=0\nvol.volume=bad\n{pcm}")),
            Some(AudioInfo {
                percent: 40,
                muted: true,
                device: MixerDevice::Pcm,
            })
        );
        assert_eq!(
            parse_freebsd_mixer("vol.mute=1\npcm.volume=0.60"),
            Some(AudioInfo {
                percent: 60,
                muted: false,
                device: MixerDevice::Pcm,
            })
        );
    }

    #[test]
    fn mixer_classic_levels_are_already_percentages() {
        for (output, percent) in [
            ("Mixer vol      is currently set to  75:75\n", 75),
            ("  vol  30:81 pcm 100:100\n", 56),
            ("75:85\n", 80),
            ("vol 1:1", 1),
            ("vol 110:110", 100),
        ] {
            assert_eq!(
                parse_freebsd_mixer(output),
                Some(AudioInfo {
                    percent,
                    muted: false,
                    device: MixerDevice::Vol,
                }),
                "{output}"
            );
        }
    }

    #[test]
    fn mixer_rejects_missing_or_malformed_levels() {
        for output in [
            "",
            "mic.volume=0.50:0.50",
            "vol.mute=1",
            "vol.volume=NaN",
            "vol.volume=inf",
            "vol.volume=:0.6",
            "vol.volume=0.7:bad",
            "vol.volume=0.1:0.2:0.3",
            "Mixer mic is currently set to 50:50",
            "vol bad",
        ] {
            assert_eq!(parse_freebsd_mixer(output), None, "{output}");
        }
    }

    fn network(iface: &str, connected: bool, is_wifi: bool) -> Option<NetworkInfo> {
        Some(NetworkInfo {
            iface: iface.into(),
            connected,
            is_wifi,
        })
    }

    #[test]
    fn ifconfig_prefers_connected_wired_over_disconnected_wifi() {
        let output = "wlan0: flags=8802<BROADCAST,SIMPLEX>\n\tstatus: no carrier\n\
                      em0: flags=8843<UP,BROADCAST,RUNNING>\n\
                      \tinet 192.0.2.8 netmask 0xffffff00 broadcast 192.0.2.255\n\
                      \tstatus: active\n";
        assert_eq!(parse_freebsd_ifconfig(output), network("em0", true, false));
    }

    #[test]
    fn ifconfig_recognizes_wifi_by_name_or_ssid_and_accepts_ipv6() {
        let output = "wlan1: flags=1<UP>\n\tstatus: associated\n\tinet 10.1.2.3";
        assert_eq!(parse_freebsd_ifconfig(output), network("wlan1", true, true));
        let output = "ath0: flags=1<UP>\n  inet6 2001:db8::2 prefixlen 64\n  inet6 fe80::1%ath0\n  status: active\n  ssid Home channel 1\n";
        assert_eq!(parse_freebsd_ifconfig(output), network("ath0", true, true));
    }

    #[test]
    fn ifconfig_requires_usable_address_and_link_on_the_same_interface() {
        let output = "em0: flags=1<UP>\n\tinet 192.0.2.1\n\tstatus: no carrier\n\
                      wlan0: flags=1<UP>\n\tstatus: associated\n";
        assert_eq!(parse_freebsd_ifconfig(output), network("em0", false, false));
        for addr in [
            "",
            "inet 127.1.2.3",
            "inet 0.0.0.0",
            "inet 169.254.1.2",
            "inet invalid",
            "inet6 ::1",
            "inet6 ::",
            "inet6 fe80::3%wlan0",
            "inet6 FE80::1",
            "inet6 bad",
        ] {
            let output = format!("wlan0: flags=1<UP>\n\t{addr}\n\tstatus: active");
            assert_eq!(
                parse_freebsd_ifconfig(&output),
                network("wlan0", false, true),
                "{addr}"
            );
        }
    }

    #[test]
    fn ifconfig_ignores_pseudo_interfaces_and_invalid_headers() {
        for name in [
            "lo0",
            "pflog0",
            "pfsync0",
            "enc0",
            "faith0",
            "tun0",
            "tap1",
            "bridge0",
            "epair0a",
            "vm-private",
            "  em0",
        ] {
            let output = format!("{name}: flags=1<UP>\n\tinet 192.0.2.1\n\tstatus: active");
            assert_eq!(parse_freebsd_ifconfig(&output), None, "{name}");
        }
        assert_eq!(parse_freebsd_ifconfig(""), None);
        assert_eq!(parse_freebsd_ifconfig("em0: error\n\tstatus: active"), None);
    }

    #[test]
    fn battery_interprets_charging_and_critical_bits() {
        for (life, state, charging) in [
            (100, 0, false),
            (83, 1, false),
            (50, 2, true),
            (0, 4, false),
            (5, 5, false),
            (8, 6, true),
            (70, 10, true),
        ] {
            assert_eq!(
                parse_freebsd_battery(&format!(" {life}\n"), &format!("{state}\n")),
                Some(BatteryInfo {
                    percent: life,
                    charging
                })
            );
        }
    }

    #[test]
    fn battery_rejects_missing_hardware_and_invalid_readings() {
        for life in ["", "-1", "101", "256", "5.5", "bad"] {
            assert_eq!(parse_freebsd_battery(life, "2"), None, "{life}");
        }
        for state in ["", "-1", "7", "15", "263", "bad"] {
            assert_eq!(parse_freebsd_battery("100", state), None, "{state}");
        }
        assert_eq!(parse_freebsd_acline("1\n"), Some(true));
        assert_eq!(parse_freebsd_acline(" 0 "), Some(false));
        for bad in ["", "-1", "2", "yes", "bad"] {
            assert_eq!(parse_freebsd_acline(bad), None, "{bad}");
        }
    }

    #[test]
    fn compact_label_orders_available_readings_without_extra_separators() {
        let now = Instant::now();
        let status = SystemStatus::sample(now);
        assert_eq!(status.refreshed_at, Some(now));
        assert_eq!(status.network, network("wlan0", true, true));
        assert_eq!(status.memory.map(MemoryInfo::percent), Some(15));
        assert_eq!(
            status.uptime_secs.map(format_uptime).as_deref(),
            Some("2ч 35м")
        );
        assert_eq!(status.os_name.as_deref(), Some("AmeOS 0.3-dev"));
        assert_eq!(
            status.compact_label().as_deref(),
            Some("Wi-Fi · Зв. 75% · 86%")
        );
    }

    #[test]
    fn memory_boottime_and_os_release_parsers_handle_freebsd_formats() {
        // 16 GiB total, 4 KiB pages, 12 GiB free + 1 GiB inactive + 0.5 GiB cache -> 2.5 GiB used
        let total = 16u64 * 1024 * 1024 * 1024;
        let page = 4096u64;
        let free = (12u64 * 1024 * 1024 * 1024) / page;
        let inact = (1024u64 * 1024 * 1024) / page;
        let cache = (512u64 * 1024 * 1024) / page;
        let mem = parse_freebsd_memory(
            &total.to_string(),
            &page.to_string(),
            &free.to_string(),
            &inact.to_string(),
            Some(&cache.to_string()),
        )
        .unwrap();
        assert_eq!(mem.total_mib, 16384);
        assert_eq!(mem.used_mib, 2560);
        assert_eq!(mem.percent(), 15);
        assert_eq!(parse_freebsd_memory("0", "4096", "0", "0", None), None);

        let raw = "{ sec = 1766000000, usec = 123456 } Thu Dec 18 10:00:00 2026\n";
        assert_eq!(parse_freebsd_boottime(raw, 1766009300), Some(9300));
        assert_eq!(parse_freebsd_boottime(raw, 1765000000), None);
        assert_eq!(format_uptime(45), "0м");
        assert_eq!(format_uptime(3600 * 50 + 600), "2д 2ч");

        let osr = "NAME=\"AmeOS\"\nPRETTY_NAME=\"AmeOS 0.3-dev (Desktop)\"\n";
        assert_eq!(
            parse_os_pretty_name(osr).as_deref(),
            Some("AmeOS 0.3-dev (Desktop)")
        );

        assert_eq!(parse_freebsd_backlight("75\n"), Some(75));
        assert_eq!(
            parse_freebsd_backlight("brightness: 98\nlevels: 0 50 100\n"),
            Some(98)
        );
        assert_eq!(parse_freebsd_backlight("101\n"), None);
        assert_eq!(parse_freebsd_backlight("Cannot query"), None);
        assert_eq!(next_brightness_target(80, 10), 90);
        assert_eq!(next_brightness_target(95, 10), 100);
        assert_eq!(next_brightness_target(10, -10), 5);
        assert_eq!(next_brightness_target(5, -10), 5);
    }

    #[test]
    fn compact_label_formats_wired_muted_and_charging() {
        let now = Instant::now();
        let mut status = SystemStatus::sample(now);
        status.network = network("em0", true, false);
        status.audio.as_mut().unwrap().muted = true;
        status.battery.as_mut().unwrap().charging = true;
        assert_eq!(
            status.compact_label().as_deref(),
            Some("Сеть · Без зв. · 86%+")
        );
        status.audio = None;
        status.network = network("wlan0", false, true);
        assert_eq!(status.compact_label().as_deref(), Some("Нет сети · 86%+"));
        status.network = None;
        assert_eq!(status.compact_label().as_deref(), Some("86%+"));
        assert_eq!(SystemStatus::empty().compact_label(), None);
    }

    #[test]
    fn refresh_skips_early_and_backwards_times_and_checks_overflow() {
        let now = Instant::now();
        let interval = Duration::from_secs(5);
        let mut status = SystemStatus::sample(now + interval);
        let original = status.clone();
        assert!(!status.refresh_if_due(now, interval));
        assert!(!status.refresh_if_due(now + interval + Duration::from_secs(4), interval));
        assert_eq!(status, original);
        assert_eq!(status.next_refresh(interval), Some(now + interval * 2));
        assert_eq!(status.next_refresh(Duration::MAX), None);
    }

    #[test]
    fn refresh_tracks_first_probe_exact_deadline_and_zero_interval() {
        let now = Instant::now();
        let interval = Duration::from_secs(3);
        let mut status = SystemStatus::empty();
        assert_eq!(status.next_refresh(interval), None);
        for (time, delay) in [
            (now, interval),
            (now + interval, interval),
            (now, Duration::ZERO),
        ] {
            let old = status.clone();
            let changed = status.refresh_if_due(time, delay);
            assert_eq!(status.refreshed_at, Some(time));
            assert_eq!(changed, !old.readings_eq(&status));
        }
    }

    #[test]
    fn probe_comparison_ignores_time_but_detects_each_reading() {
        let now = Instant::now();
        let mut status = SystemStatus::sample(now);
        let later = now + Duration::from_secs(1);
        assert!(!status.apply_probe(SystemStatus::sample(later)));
        assert_eq!(status.refreshed_at, Some(later));
        let mut fresh = status.clone();
        fresh.audio.as_mut().unwrap().muted = true;
        assert!(status.apply_probe(fresh.clone()));
        fresh.network.as_mut().unwrap().iface = "wlan1".into();
        assert!(status.apply_probe(fresh.clone()));
        fresh.battery = None;
        assert!(status.apply_probe(fresh.clone()));
        fresh.ac_online = Some(true);
        assert!(status.apply_probe(fresh.clone()));
        fresh.brightness = Some(45);
        assert!(status.apply_probe(fresh.clone()));
        assert_eq!(status, fresh);
    }

    #[cfg(not(target_os = "freebsd"))]
    #[test]
    fn unsupported_platform_preserves_preview_and_disables_controls() {
        let now = Instant::now();
        let mut empty = SystemStatus::empty();
        empty.refreshed_at = Some(now);
        assert_eq!(SystemStatus::probe(now), empty);
        let mut status = SystemStatus::sample(now);
        let interval = Duration::from_secs(1);
        assert!(!status.refresh_if_due(now + interval, interval));
        assert_eq!(status, SystemStatus::sample(now + interval));
        assert_eq!(adjust_volume(5, MixerDevice::Vol), None);
        assert_eq!(adjust_volume(-5, MixerDevice::Pcm), None);
        assert_eq!(toggle_mute(MixerDevice::Vol), None);
        assert_eq!(toggle_mute(MixerDevice::Pcm), None);
        assert_eq!(adjust_brightness(10), None);
        assert_eq!(adjust_brightness(-10), None);
    }
}
