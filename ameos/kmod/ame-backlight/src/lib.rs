// SPDX-License-Identifier: BSD-2-Clause
//! Pure `#![no_std]` Rust core for the `ame_backlight` FreeBSD kernel module
//! (`/dev/ame/backlight0`), implementing the exact `sys/sys/backlight.h` ioctl
//! ABI while fixing upstream FreeBSD `sys/dev/backlight/backlight.c`'s
//! uninitialized `error` return on unknown ioctl commands.

#![no_std]

#[cfg(kmod)]
#[panic_handler]
fn kmod_panic(_info: &core::panic::PanicInfo) -> ! {
    extern "C" {
        fn ame_kmod_panic() -> !;
    }
    // SAFETY: Provided by `ame_backlight_shim.c`, which calls FreeBSD `panic(9)`.
    unsafe { ame_kmod_panic() }
}

/// FreeBSD errno constants (matching `sys/sys/errno.h`).
pub const EINVAL: i32 = 22;
pub const ENOIOCTL: i32 = -3;

/// Exact constants from `sys/sys/backlight.h`.
pub const BACKLIGHT_MAX_LEVELS: usize = 100;
pub const BACKLIGHT_MAX_NAME_LEN: usize = 64;
pub const BACKLIGHT_TYPE_PANEL: u32 = 0;
pub const BACKLIGHT_TYPE_KEYBOARD: u32 = 1;

/// Normalized ioctl selector tags shared with `ame_backlight_shim.c`.
pub const AME_BL_IOCTL_UNKNOWN: u8 = 0;
pub const AME_BL_IOCTL_GET_STATUS: u8 = 1;
pub const AME_BL_IOCTL_UPDATE_STATUS: u8 = 2;
pub const AME_BL_IOCTL_GET_INFO: u8 = 3;

/// Binary-compatible mirror of `struct backlight_props` from `sys/sys/backlight.h`.
#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct BacklightProps {
    pub brightness: u32,
    pub nlevels: u32,
    pub levels: [u32; BACKLIGHT_MAX_LEVELS],
}

impl BacklightProps {
    pub const fn zeroed() -> Self {
        Self {
            brightness: 0,
            nlevels: 0,
            levels: [0; BACKLIGHT_MAX_LEVELS],
        }
    }
}

/// Binary-compatible mirror of `struct backlight_info` from `sys/sys/backlight.h`.
#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct BacklightInfo {
    pub name: [u8; BACKLIGHT_MAX_NAME_LEN],
    pub kind: u32,
}

impl BacklightInfo {
    pub const fn zeroed() -> Self {
        Self {
            name: [0; BACKLIGHT_MAX_NAME_LEN],
            kind: BACKLIGHT_TYPE_PANEL,
        }
    }
}

/// State held per registered backlight device.
#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct AmeBacklightState {
    pub brightness: u32,
    pub nlevels: u32,
    pub levels: [u32; BACKLIGHT_MAX_LEVELS],
    pub name: [u8; BACKLIGHT_MAX_NAME_LEN],
    pub kind: u32,
}

impl AmeBacklightState {
    pub const fn new(initial_brightness: u32, kind: u32) -> Self {
        let clamped = if initial_brightness > 100 {
            100
        } else {
            initial_brightness
        };
        let normalized_kind = if kind == BACKLIGHT_TYPE_KEYBOARD {
            BACKLIGHT_TYPE_KEYBOARD
        } else {
            BACKLIGHT_TYPE_PANEL
        };
        Self {
            brightness: clamped,
            nlevels: 0,
            levels: [0; BACKLIGHT_MAX_LEVELS],
            name: [0; BACKLIGHT_MAX_NAME_LEN],
            kind: normalized_kind,
        }
    }

    pub fn set_name(&mut self, bytes: &[u8]) {
        self.name = [0; BACKLIGHT_MAX_NAME_LEN];
        let limit = BACKLIGHT_MAX_NAME_LEN - 1;
        let mut idx = 0usize;
        while idx < limit {
            let Some(&b) = bytes.get(idx) else {
                break;
            };
            if b == 0 {
                break;
            }
            if let Some(dst) = self.name.get_mut(idx) {
                *dst = b;
            }
            idx += 1;
        }
    }

    /// Configure optional discrete hardware brightness levels (`0..=100`).
    /// Rejects tables with >100 entries or values >100.
    pub fn set_levels(&mut self, levels: &[u32]) -> Result<(), i32> {
        if levels.len() > BACKLIGHT_MAX_LEVELS {
            return Err(EINVAL);
        }
        for &lv in levels {
            if lv > 100 {
                return Err(EINVAL);
            }
        }
        self.levels = [0; BACKLIGHT_MAX_LEVELS];
        let mut idx = 0usize;
        for &lv in levels {
            if let Some(dst) = self.levels.get_mut(idx) {
                *dst = lv;
                idx += 1;
            }
        }
        self.nlevels = idx as u32;
        if self.nlevels > 0 {
            self.brightness = self.snap_level(self.brightness);
        }
        Ok(())
    }

    fn snap_level(&self, requested: u32) -> u32 {
        let count = (self.nlevels as usize).min(BACKLIGHT_MAX_LEVELS);
        let Some(&first) = self.levels.first() else {
            return requested;
        };
        if count == 0 {
            return requested;
        }
        let mut best = first;
        let mut best_dist = requested.abs_diff(first);
        let mut idx = 1usize;
        while idx < count {
            if let Some(&cand) = self.levels.get(idx) {
                let dist = requested.abs_diff(cand);
                if dist < best_dist {
                    best = cand;
                    best_dist = dist;
                }
            }
            idx += 1;
        }
        best
    }

    pub fn get_status(&self, out: &mut BacklightProps) {
        out.brightness = self.brightness;
        let count = (self.nlevels as usize).min(BACKLIGHT_MAX_LEVELS);
        out.nlevels = count as u32;
        copy_u32_array(&self.levels, &mut out.levels);
    }

    /// Validate and update brightness (`0..=100`). Returns `Ok(true)` if the
    /// hardware level actually changed, `Ok(false)` if unchanged (dedup), or
    /// `Err(EINVAL)` for out-of-range brightness (>100).
    pub fn update_status(&mut self, props: &mut BacklightProps) -> Result<bool, i32> {
        if props.brightness > 100 {
            return Err(EINVAL);
        }
        let target = self.snap_level(props.brightness);
        props.brightness = target;
        let count = (self.nlevels as usize).min(BACKLIGHT_MAX_LEVELS);
        props.nlevels = count as u32;
        copy_u32_array(&self.levels, &mut props.levels);
        if target == self.brightness {
            return Ok(false);
        }
        self.brightness = target;
        Ok(true)
    }

    pub fn get_info(&self, out: &mut BacklightInfo) {
        copy_u8_array(&self.name, &mut out.name);
        out.kind = self.kind;
    }
}

#[inline(never)]
fn copy_u32_array(src: &[u32; BACKLIGHT_MAX_LEVELS], dst: &mut [u32; BACKLIGHT_MAX_LEVELS]) {
    let mut i = 0usize;
    while i < BACKLIGHT_MAX_LEVELS {
        if let (Some(&v), Some(slot)) = (src.get(i), dst.get_mut(i)) {
            *slot = v;
        }
        i += 1;
    }
}

#[inline(never)]
fn copy_u8_array(src: &[u8; BACKLIGHT_MAX_NAME_LEN], dst: &mut [u8; BACKLIGHT_MAX_NAME_LEN]) {
    let mut i = 0usize;
    while i < BACKLIGHT_MAX_NAME_LEN {
        if let (Some(&v), Some(slot)) = (src.get(i), dst.get_mut(i)) {
            *slot = v;
        }
        i += 1;
    }
}

/// C ABI: initialize a backlight device state in place with a NUL-safe name.
///
/// # Safety
/// `state` must be valid for writes (or null to return `EINVAL`). If `name_ptr`
/// is non-null and `name_len > 0`, `name_ptr` must be valid for reads of at
/// least `min(name_len, BACKLIGHT_MAX_NAME_LEN)` bytes.
#[no_mangle]
pub unsafe extern "C" fn ame_backlight_init(
    state: *mut AmeBacklightState,
    initial_brightness: u32,
    kind: u32,
    name_ptr: *const u8,
    name_len: usize,
) -> i32 {
    let Some(st) = state.as_mut() else {
        return EINVAL;
    };
    st.brightness = if initial_brightness > 100 {
        100
    } else {
        initial_brightness
    };
    st.nlevels = 0;
    let mut i = 0usize;
    while i < BACKLIGHT_MAX_LEVELS {
        if let Some(slot) = st.levels.get_mut(i) {
            *slot = 0;
        }
        i += 1;
    }
    st.kind = if kind == BACKLIGHT_TYPE_KEYBOARD {
        BACKLIGHT_TYPE_KEYBOARD
    } else {
        BACKLIGHT_TYPE_PANEL
    };
    if !name_ptr.is_null() && name_len > 0 {
        let clamped = name_len.min(BACKLIGHT_MAX_NAME_LEN);
        let slice = core::slice::from_raw_parts(name_ptr, clamped);
        st.set_name(slice);
    } else {
        st.set_name(&[]);
    }
    0
}

/// C ABI: configure optional discrete hardware brightness levels (`0..=100`).
/// Passing `nlevels == 0` clears the discrete level table (continuous 0..=100).
///
/// # Safety
/// `state` must point to an initialized `AmeBacklightState`. When `nlevels > 0`,
/// `levels` must be non-null and valid for reads of `nlevels` `u32` values.
#[no_mangle]
pub unsafe extern "C" fn ame_backlight_set_levels(
    state: *mut AmeBacklightState,
    levels: *const u32,
    nlevels: usize,
) -> i32 {
    let Some(st) = state.as_mut() else {
        return EINVAL;
    };
    if nlevels == 0 {
        let _ = st.set_levels(&[]);
        return 0;
    }
    if levels.is_null() || nlevels > BACKLIGHT_MAX_LEVELS {
        return EINVAL;
    }
    let slice = core::slice::from_raw_parts(levels, nlevels);
    match st.set_levels(slice) {
        Ok(()) => 0,
        Err(err) => err,
    }
}

/// C ABI: dispatch `BACKLIGHTGETSTATUS`, `BACKLIGHTUPDATESTATUS`, or
/// `BACKLIGHTGETINFO`. Unknown ioctl commands always return `ENOIOCTL (-3)`.
///
/// # Safety
/// Any non-null pointer (`state`, `props`, `info`, `out_changed`) must be
/// properly aligned and valid for reads/writes of its respective C ABI struct.
#[no_mangle]
pub unsafe extern "C" fn ame_backlight_ioctl(
    state: *mut AmeBacklightState,
    cmd_tag: u8,
    props: *mut BacklightProps,
    info: *mut BacklightInfo,
    out_changed: *mut u8,
) -> i32 {
    let Some(st) = state.as_mut() else {
        return EINVAL;
    };
    if !out_changed.is_null() {
        *out_changed = 0;
    }
    match cmd_tag {
        AME_BL_IOCTL_GET_STATUS => {
            let Some(p) = props.as_mut() else {
                return EINVAL;
            };
            st.get_status(p);
            0
        }
        AME_BL_IOCTL_UPDATE_STATUS => {
            let Some(p) = props.as_mut() else {
                return EINVAL;
            };
            match st.update_status(p) {
                Ok(changed) => {
                    if !out_changed.is_null() {
                        *out_changed = u8::from(changed);
                    }
                    0
                }
                Err(err) => err,
            }
        }
        AME_BL_IOCTL_GET_INFO => {
            let Some(i) = info.as_mut() else {
                return EINVAL;
            };
            st.get_info(i);
            0
        }
        _ => ENOIOCTL,
    }
}

/// C ABI: read current brightness level (`0..=100`).
///
/// # Safety
/// If `state` is non-null, it must point to an initialized `AmeBacklightState`.
#[no_mangle]
pub unsafe extern "C" fn ame_backlight_current(state: *const AmeBacklightState) -> u32 {
    match state.as_ref() {
        Some(st) => st.brightness,
        None => 0,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn structs_match_freebsd_sys_backlight_h_abi_sizes() {
        assert_eq!(core::mem::size_of::<BacklightProps>(), 4 + 4 + 4 * 100);
        assert_eq!(core::mem::size_of::<BacklightInfo>(), 64 + 4);
    }

    #[test]
    fn ioctl_get_update_info_and_unknown_return_enoioctl() {
        let mut st = AmeBacklightState::new(80, BACKLIGHT_TYPE_PANEL);
        st.set_name(b"ameos-virtual-panel");

        let mut props = BacklightProps::zeroed();
        let mut info = BacklightInfo::zeroed();
        let mut changed = 99u8;

        unsafe {
            assert_eq!(
                ame_backlight_ioctl(
                    &mut st,
                    AME_BL_IOCTL_GET_STATUS,
                    &mut props,
                    core::ptr::null_mut(),
                    &mut changed,
                ),
                0
            );
            assert_eq!(props.brightness, 80);
            assert_eq!(changed, 0);

            // Deduplicated write at same level
            assert_eq!(
                ame_backlight_ioctl(
                    &mut st,
                    AME_BL_IOCTL_UPDATE_STATUS,
                    &mut props,
                    core::ptr::null_mut(),
                    &mut changed,
                ),
                0
            );
            assert_eq!(changed, 0);

            // Real update
            props.brightness = 45;
            assert_eq!(
                ame_backlight_ioctl(
                    &mut st,
                    AME_BL_IOCTL_UPDATE_STATUS,
                    &mut props,
                    core::ptr::null_mut(),
                    &mut changed,
                ),
                0
            );
            assert_eq!(changed, 1);
            assert_eq!(ame_backlight_current(&st), 45);

            // Out-of-range brightness rejected without mutating state
            props.brightness = 101;
            assert_eq!(
                ame_backlight_ioctl(
                    &mut st,
                    AME_BL_IOCTL_UPDATE_STATUS,
                    &mut props,
                    core::ptr::null_mut(),
                    &mut changed,
                ),
                EINVAL
            );
            assert_eq!(ame_backlight_current(&st), 45);

            // Info query
            assert_eq!(
                ame_backlight_ioctl(
                    &mut st,
                    AME_BL_IOCTL_GET_INFO,
                    core::ptr::null_mut(),
                    &mut info,
                    &mut changed,
                ),
                0
            );
            assert_eq!(info.kind, BACKLIGHT_TYPE_PANEL);
            assert!(info.name.starts_with(b"ameos-virtual-panel\0"));

            // Fixes upstream FreeBSD backlight.c uninitialized error on unknown ioctl
            assert_eq!(
                ame_backlight_ioctl(
                    &mut st,
                    AME_BL_IOCTL_UNKNOWN,
                    &mut props,
                    &mut info,
                    &mut changed,
                ),
                ENOIOCTL
            );
        }
    }

    #[test]
    fn discrete_levels_snap_to_nearest_valid_step_via_ffi() {
        let mut st = AmeBacklightState::new(50, BACKLIGHT_TYPE_KEYBOARD);
        let table = [0u32, 25, 50, 75, 100];
        let bad = [0u32, 120];
        unsafe {
            assert_eq!(
                ame_backlight_set_levels(&mut st, bad.as_ptr(), bad.len()),
                EINVAL
            );
            assert_eq!(
                ame_backlight_set_levels(&mut st, core::ptr::null(), 2),
                EINVAL
            );
            assert_eq!(
                ame_backlight_set_levels(&mut st, table.as_ptr(), table.len()),
                0
            );
        }

        let mut props = BacklightProps::zeroed();
        props.brightness = 68;
        assert_eq!(st.update_status(&mut props), Ok(true));
        assert_eq!(props.brightness, 75);
        assert_eq!(props.nlevels, 5);
        assert_eq!(st.brightness, 75);

        unsafe {
            assert_eq!(ame_backlight_set_levels(&mut st, core::ptr::null(), 0), 0);
        }
        assert_eq!(st.nlevels, 0);
    }

    #[test]
    fn init_truncates_long_names_with_nul_terminator() {
        let mut st = AmeBacklightState::new(0, 0);
        let long_name = [b'x'; 80];
        unsafe {
            assert_eq!(
                ame_backlight_init(
                    &mut st,
                    150,
                    BACKLIGHT_TYPE_KEYBOARD,
                    long_name.as_ptr(),
                    long_name.len(),
                ),
                0
            );
        }
        assert_eq!(st.brightness, 100);
        assert_eq!(st.kind, BACKLIGHT_TYPE_KEYBOARD);
        assert_eq!(st.name[BACKLIGHT_MAX_NAME_LEN - 1], 0);
        assert_eq!(st.name[BACKLIGHT_MAX_NAME_LEN - 2], b'x');
    }
}
