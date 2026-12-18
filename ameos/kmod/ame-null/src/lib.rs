// SPDX-License-Identifier: BSD-2-Clause
//! Pure `#![no_std]` Rust core for the `ame_null` FreeBSD kernel module
//! (`/dev/ame/null`, `/dev/ame/zero`, `/dev/ame/full`), faithfully matching
//! `sys/dev/null/null.c` semantics with zero panics and zero heap allocations.

#![no_std]

#[cfg(kmod)]
#[panic_handler]
fn kmod_panic(_info: &core::panic::PanicInfo) -> ! {
    extern "C" {
        fn ame_kmod_panic() -> !;
    }
    // SAFETY: Provided by `ame_null_shim.c`, which calls FreeBSD `panic(9)`.
    unsafe { ame_kmod_panic() }
}

/// FreeBSD errno constants (matching `sys/sys/errno.h`).
pub const EINVAL: i32 = 22;
pub const ENOSPC: i32 = 28;
pub const EOPNOTSUPP: i32 = 45;
pub const ENOIOCTL: i32 = -3;

/// Device identity tags shared with `ame_null_shim.c`.
pub const AME_DEV_NULL: u8 = 0;
pub const AME_DEV_ZERO: u8 = 1;
pub const AME_DEV_FULL: u8 = 2;

/// Normalized ioctl command tags shared with `ame_null_shim.c`.
pub const AME_IOCTL_OTHER: u8 = 0;
pub const AME_IOCTL_FIONBIO: u8 = 1;
pub const AME_IOCTL_FIOASYNC: u8 = 2;
pub const AME_IOCTL_DIOCSKERNELDUMP: u8 = 3;

/// Normalized kqueue filter tags shared with `ame_null_shim.c`.
pub const AME_EVFILT_OTHER: u8 = 0;
pub const AME_EVFILT_READ: u8 = 1;
pub const AME_EVFILT_WRITE: u8 = 2;

/// kqueue filterops selection returned to `ame_null_shim.c`.
pub const AME_FOP_ZERO: u8 = 0;
pub const AME_FOP_ONE: u8 = 1;

/// Action requested from the C shim after `ame_null_ioctl`.
pub const AME_IOCTL_ACT_NONE: u8 = 0;
pub const AME_IOCTL_ACT_REMOVE_DUMPERS: u8 = 1;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DeviceKind {
    Null,
    Zero,
    Full,
}

impl DeviceKind {
    pub const fn from_tag(tag: u8) -> Option<Self> {
        match tag {
            AME_DEV_NULL => Some(Self::Null),
            AME_DEV_ZERO => Some(Self::Zero),
            AME_DEV_FULL => Some(Self::Full),
            _ => None,
        }
    }
}

/// Compute the byte chunk size for a single `zero_read` (`uiomove`) iteration,
/// clamping `resid` safely to `[0, zero_region_size]`.
pub const fn zero_chunk_len(resid: isize, zero_region_size: usize) -> usize {
    if resid <= 0 || zero_region_size == 0 {
        return 0;
    }
    let rem = resid as usize;
    if rem > zero_region_size {
        zero_region_size
    } else {
        rem
    }
}

/// Handle write semantics for `/dev/ame/{null,zero,full}`.
/// Returns `(errno, consume_all_resid)`.
pub const fn handle_write(kind: DeviceKind) -> (i32, bool) {
    match kind {
        DeviceKind::Null | DeviceKind::Zero => (0, true),
        DeviceKind::Full => (ENOSPC, false),
    }
}

/// Handle ioctl semantics matching `null_ioctl` and `zero_ioctl`.
/// Returns `(errno, action_tag)`.
pub const fn handle_ioctl(kind: DeviceKind, cmd_tag: u8, async_flag: i32) -> (i32, u8) {
    match cmd_tag {
        AME_IOCTL_DIOCSKERNELDUMP => match kind {
            DeviceKind::Null => (0, AME_IOCTL_ACT_REMOVE_DUMPERS),
            DeviceKind::Zero | DeviceKind::Full => (ENOIOCTL, AME_IOCTL_ACT_NONE),
        },
        AME_IOCTL_FIONBIO => (0, AME_IOCTL_ACT_NONE),
        AME_IOCTL_FIOASYNC => {
            if async_flag != 0 {
                (EINVAL, AME_IOCTL_ACT_NONE)
            } else {
                (0, AME_IOCTL_ACT_NONE)
            }
        }
        _ => (ENOIOCTL, AME_IOCTL_ACT_NONE),
    }
}

/// Select the kqueue filterops (`zero_fop` vs `one_fop`) matching `sys/dev/null/null.c`.
pub const fn handle_kqfilter(kind: DeviceKind, filter_tag: u8) -> Result<u8, i32> {
    match filter_tag {
        AME_EVFILT_READ => match kind {
            DeviceKind::Null => Ok(AME_FOP_ZERO),
            DeviceKind::Zero | DeviceKind::Full => Ok(AME_FOP_ONE),
        },
        AME_EVFILT_WRITE => match kind {
            DeviceKind::Full => Ok(AME_FOP_ZERO),
            DeviceKind::Null | DeviceKind::Zero => Ok(AME_FOP_ONE),
        },
        _ => Err(EOPNOTSUPP),
    }
}

/// C ABI: compute next `zero_read` chunk length.
#[no_mangle]
pub extern "C" fn ame_null_zero_chunk(resid: isize, zero_region_size: usize) -> usize {
    zero_chunk_len(resid, zero_region_size)
}

/// C ABI: handle `d_write` for null/zero/full. Sets `*out_consume_all` to 1 when
/// the shim should set `uio->uio_resid = 0`.
///
/// # Safety
/// If `out_consume_all` is non-null, it must be valid for a 1-byte aligned write.
#[no_mangle]
pub unsafe extern "C" fn ame_null_write(dev_tag: u8, out_consume_all: *mut u8) -> i32 {
    let Some(kind) = DeviceKind::from_tag(dev_tag) else {
        return EINVAL;
    };
    let (err, consume) = handle_write(kind);
    if !out_consume_all.is_null() {
        *out_consume_all = u8::from(consume);
    }
    err
}

/// C ABI: handle `d_ioctl` for null/zero/full.
///
/// # Safety
/// If `out_action` is non-null, it must be valid for a 1-byte aligned write.
#[no_mangle]
pub unsafe extern "C" fn ame_null_ioctl(
    dev_tag: u8,
    cmd_tag: u8,
    async_flag: i32,
    out_action: *mut u8,
) -> i32 {
    let Some(kind) = DeviceKind::from_tag(dev_tag) else {
        return EINVAL;
    };
    let (err, action) = handle_ioctl(kind, cmd_tag, async_flag);
    if !out_action.is_null() {
        *out_action = action;
    }
    err
}

/// C ABI: handle `d_kqfilter` for null/zero/full. Writes `AME_FOP_ZERO` or
/// `AME_FOP_ONE` to `*out_fop` on success.
///
/// # Safety
/// If `out_fop` is non-null, it must be valid for a 1-byte aligned write.
#[no_mangle]
pub unsafe extern "C" fn ame_null_kqfilter(dev_tag: u8, filter_tag: u8, out_fop: *mut u8) -> i32 {
    let Some(kind) = DeviceKind::from_tag(dev_tag) else {
        return EINVAL;
    };
    match handle_kqfilter(kind, filter_tag) {
        Ok(fop) => {
            if !out_fop.is_null() {
                *out_fop = fop;
            }
            0
        }
        Err(err) => err,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn write_semantics_match_freebsd_null_zero_full() {
        assert_eq!(handle_write(DeviceKind::Null), (0, true));
        assert_eq!(handle_write(DeviceKind::Zero), (0, true));
        assert_eq!(handle_write(DeviceKind::Full), (ENOSPC, false));
    }

    #[test]
    fn zero_chunk_clamps_bounds_safely() {
        assert_eq!(zero_chunk_len(0, 65536), 0);
        assert_eq!(zero_chunk_len(-16, 65536), 0);
        assert_eq!(zero_chunk_len(4096, 0), 0);
        assert_eq!(zero_chunk_len(128, 65536), 128);
        assert_eq!(zero_chunk_len(200_000, 65536), 65536);
    }

    #[test]
    fn ioctl_matches_null_and_zero_rules() {
        assert_eq!(
            handle_ioctl(DeviceKind::Null, AME_IOCTL_DIOCSKERNELDUMP, 0),
            (0, AME_IOCTL_ACT_REMOVE_DUMPERS)
        );
        assert_eq!(
            handle_ioctl(DeviceKind::Zero, AME_IOCTL_DIOCSKERNELDUMP, 0),
            (ENOIOCTL, AME_IOCTL_ACT_NONE)
        );
        assert_eq!(
            handle_ioctl(DeviceKind::Full, AME_IOCTL_DIOCSKERNELDUMP, 0),
            (ENOIOCTL, AME_IOCTL_ACT_NONE)
        );
        for dev in [DeviceKind::Null, DeviceKind::Zero, DeviceKind::Full] {
            assert_eq!(
                handle_ioctl(dev, AME_IOCTL_FIONBIO, 1),
                (0, AME_IOCTL_ACT_NONE)
            );
            assert_eq!(
                handle_ioctl(dev, AME_IOCTL_FIOASYNC, 0),
                (0, AME_IOCTL_ACT_NONE)
            );
            assert_eq!(
                handle_ioctl(dev, AME_IOCTL_FIOASYNC, 1),
                (EINVAL, AME_IOCTL_ACT_NONE)
            );
            assert_eq!(
                handle_ioctl(dev, AME_IOCTL_OTHER, 0),
                (ENOIOCTL, AME_IOCTL_ACT_NONE)
            );
        }
    }

    #[test]
    fn kqfilter_selects_expected_read_and_write_readiness() {
        assert_eq!(
            handle_kqfilter(DeviceKind::Null, AME_EVFILT_READ),
            Ok(AME_FOP_ZERO)
        );
        assert_eq!(
            handle_kqfilter(DeviceKind::Zero, AME_EVFILT_READ),
            Ok(AME_FOP_ONE)
        );
        assert_eq!(
            handle_kqfilter(DeviceKind::Full, AME_EVFILT_READ),
            Ok(AME_FOP_ONE)
        );
        assert_eq!(
            handle_kqfilter(DeviceKind::Null, AME_EVFILT_WRITE),
            Ok(AME_FOP_ONE)
        );
        assert_eq!(
            handle_kqfilter(DeviceKind::Zero, AME_EVFILT_WRITE),
            Ok(AME_FOP_ONE)
        );
        assert_eq!(
            handle_kqfilter(DeviceKind::Full, AME_EVFILT_WRITE),
            Ok(AME_FOP_ZERO)
        );
        assert_eq!(
            handle_kqfilter(DeviceKind::Null, AME_EVFILT_OTHER),
            Err(EOPNOTSUPP)
        );
    }

    #[test]
    fn ffi_handles_invalid_tags_and_null_out_ptrs() {
        unsafe {
            assert_eq!(ame_null_write(99, core::ptr::null_mut()), EINVAL);
            assert_eq!(
                ame_null_ioctl(99, AME_IOCTL_FIONBIO, 0, core::ptr::null_mut()),
                EINVAL
            );
            assert_eq!(
                ame_null_kqfilter(99, AME_EVFILT_READ, core::ptr::null_mut()),
                EINVAL
            );

            let mut consume = 0u8;
            assert_eq!(ame_null_write(AME_DEV_NULL, &mut consume), 0);
            assert_eq!(consume, 1);

            let mut fop = 255u8;
            assert_eq!(
                ame_null_kqfilter(AME_DEV_FULL, AME_EVFILT_WRITE, &mut fop),
                0
            );
            assert_eq!(fop, AME_FOP_ZERO);
        }
    }
}
