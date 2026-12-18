// SPDX-License-Identifier: BSD-2-Clause

//! Intel DTS/PECI policy for FreeBSD. Only the shim accesses hardware.

#![no_std]

#[cfg(test)]
extern crate std;

#[cfg(kmod)]
#[panic_handler]
fn kmod_panic(_info: &core::panic::PanicInfo) -> ! {
    extern "C" {
        fn ame_kmod_panic() -> !;
    }
    // SAFETY: Provided by the C KLD shim, which calls FreeBSD `panic(9)`.
    unsafe { ame_kmod_panic() }
}

pub const TZ_ZEROC: i32 = 2731;
pub const ENXIO: i32 = 6;
pub const EINVAL: i32 = 22;
pub const THERM_STATUS: u64 = 0x01;
pub const THERM_STATUS_LOG: u64 = 0x02;
pub const THERM_CRITICAL_STATUS: u64 = 0x10;
pub const THERM_CRITICAL_STATUS_LOG: u64 = 0x20;
pub const THERM_STATUS_TEMP_SHIFT: u32 = 16;
pub const THERM_STATUS_TEMP_MASK: u64 = 0x7f;
pub const THERM_STATUS_RES_SHIFT: u32 = 27;
pub const THERM_STATUS_RES_MASK: u64 = 0x0f;
pub const THERM_STATUS_VALID_SHIFT: u32 = 31;
pub const THERM_STATUS_VALID_MASK: u64 = 0x01;
const EXT_CONFIG_LOW_TJMAX: u64 = 1 << 30;
const TARGET_SHIFT: u32 = 16;
const TARGET_MASK: u64 = 0xff;
const DEFAULT_TJMAX_C: i32 = 100;

pub const WARN_NONE: u8 = 0;
pub const WARN_SUSPECT_TARGET: u8 = 1;
pub const WARN_MISSING_MSR: u8 = 2;

#[repr(C)]
#[cfg_attr(test, derive(Debug, PartialEq, Eq))]
pub struct AmeCoretempReading {
    pub valid: u8,
    pub temp_dk: i32,
    pub delta: i32,
    pub resolution: i32,
    pub tjmax_dk: i32,
    pub clear_msr: u8,
    pub critical_event: u8,
}

/// Older processors can advertise DTS even though the MSR access faults.
#[no_mangle]
pub extern "C" fn ame_coretemp_model_supported(cpu_model: u32) -> u8 {
    u8::from(cpu_model >= 0xe)
}

/// Resolve the TCC activation temperature in Celsius. A missing register or
/// implausible target leaves the default at 100 C and sets a warning code.
///
/// # Safety
/// Non-null output pointers must be aligned, writable, and disjoint.
#[no_mangle]
pub unsafe extern "C" fn ame_coretemp_resolve_tjmax(
    cpu_model: u32,
    cpu_stepping: u32,
    has_ext_msr: u8,
    ext_msr: u64,
    has_target_msr: u8,
    target_msr: u64,
    out_tjmax_c: *mut i32,
    out_warning: *mut u8,
) -> i32 {
    if out_tjmax_c.is_null() || out_warning.is_null() {
        return EINVAL;
    }
    if ame_coretemp_model_supported(cpu_model) == 0 {
        return ENXIO;
    }

    let (tjmax, warning) = match (cpu_model, cpu_stepping) {
        (0xe, _) | (0xf, 2..) => {
            if has_ext_msr == 0 {
                (DEFAULT_TJMAX_C, WARN_MISSING_MSR)
            } else if ext_msr & EXT_CONFIG_LOW_TJMAX != 0 {
                (85, WARN_NONE)
            } else {
                (DEFAULT_TJMAX_C, WARN_NONE)
            }
        }
        (0x17, 0x6) => (105, WARN_NONE),
        (0x17, _) | (0x1c, 0xa) => (DEFAULT_TJMAX_C, WARN_NONE),
        (0x1c, _) => (90, WARN_NONE),
        _ if has_target_msr == 0 => (DEFAULT_TJMAX_C, WARN_MISSING_MSR),
        _ => {
            let target = ((target_msr >> TARGET_SHIFT) & TARGET_MASK) as i32;
            if (70..=110).contains(&target) {
                (target, WARN_NONE)
            } else {
                (DEFAULT_TJMAX_C, WARN_SUSPECT_TARGET)
            }
        }
    };
    // SAFETY: Both outputs were checked for null and are writable by contract.
    unsafe {
        out_tjmax_c.write(tjmax);
        out_warning.write(warning);
    }
    0
}

/// Decode IA32_THERM_STATUS. An invalid sample reports -1 for all four
/// sysctl values. Latched events are independent of sample validity.
///
/// # Safety
/// A non-null output must point to aligned, writable reading storage.
#[no_mangle]
pub unsafe extern "C" fn ame_coretemp_decode_msr(
    msr: u64,
    tjmax_c: i32,
    out: *mut AmeCoretempReading,
) -> i32 {
    if out.is_null() {
        return EINVAL;
    }
    let valid = (msr >> THERM_STATUS_VALID_SHIFT) & THERM_STATUS_VALID_MASK != 0;
    let logged = msr & THERM_STATUS_LOG != 0;
    let mut reading = AmeCoretempReading {
        valid: u8::from(valid),
        temp_dk: -1,
        delta: -1,
        resolution: -1,
        tjmax_dk: -1,
        clear_msr: u8::from(logged),
        // FreeBSD tests current critical status, not the critical log bit.
        critical_event: u8::from(logged && msr & THERM_CRITICAL_STATUS != 0),
    };
    if valid {
        reading.delta = ((msr >> THERM_STATUS_TEMP_SHIFT) & THERM_STATUS_TEMP_MASK) as i32;
        reading.resolution = ((msr >> THERM_STATUS_RES_SHIFT) & THERM_STATUS_RES_MASK) as i32;
        // Widen first so even an arbitrary FFI argument cannot overflow.
        let tjmax = i64::from(tjmax_c) * 10 + i64::from(TZ_ZEROC);
        let temp = tjmax - i64::from(reading.delta) * 10;
        let (Ok(tjmax_dk), Ok(temp_dk)) = (i32::try_from(tjmax), i32::try_from(temp)) else {
            return EINVAL;
        };
        reading.tjmax_dk = tjmax_dk;
        reading.temp_dk = temp_dk;
    }
    // SAFETY: The output is non-null and writable. No prior value is read.
    unsafe { out.write(reading) };
    0
}

#[no_mangle]
pub extern "C" fn ame_coretemp_validate_throttle_write(new_val: i32) -> i32 {
    if new_val == 0 {
        0
    } else {
        EINVAL
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use core::mem::MaybeUninit;
    use core::ptr::null_mut;

    const VALID: u64 = 1 << 31;

    fn resolve(model: u32, stepping: u32, ext: Option<u64>, target: Option<u64>) -> (i32, u8) {
        let (mut tjmax, mut warning) = (-1, 255);
        let error = unsafe {
            ame_coretemp_resolve_tjmax(
                model,
                stepping,
                u8::from(ext.is_some()),
                ext.unwrap_or(u64::MAX),
                u8::from(target.is_some()),
                target.unwrap_or(95 << 16),
                &mut tjmax,
                &mut warning,
            )
        };
        assert_eq!(error, 0);
        (tjmax, warning)
    }

    fn decode(msr: u64, tjmax: i32) -> AmeCoretempReading {
        let mut out = MaybeUninit::uninit();
        unsafe {
            assert_eq!(ame_coretemp_decode_msr(msr, tjmax, out.as_mut_ptr()), 0);
            out.assume_init()
        }
    }

    #[test]
    fn reject_pre_core_models_before_msr_access() {
        for model in 0..0xe {
            assert_eq!(ame_coretemp_model_supported(model), 0);
            let (mut t, mut w) = (7, 8);
            let error = unsafe { ame_coretemp_resolve_tjmax(model, 0, 0, 0, 0, 0, &mut t, &mut w) };
            assert_eq!((error, t, w), (ENXIO, 7, 8));
        }
        assert_eq!(ame_coretemp_model_supported(0xe), 1);
        assert_eq!(ame_coretemp_model_supported(u32::MAX), 1);
    }

    #[test]
    fn core_two_ext_config_and_stepping_boundary() {
        for (model, step) in [(0xe, 0), (0xe, 15), (0xf, 2), (0xf, 3)] {
            assert_eq!(resolve(model, step, Some(1 << 30), Some(97 << 16)), (85, 0));
            assert_eq!(resolve(model, step, Some(!(1 << 30)), None), (100, 0));
            assert_eq!(resolve(model, step, None, None), (100, WARN_MISSING_MSR));
        }
        assert_eq!(resolve(0xf, 1, Some(1 << 30), Some(97 << 16)), (97, 0));
    }

    #[test]
    fn fixed_mobile_and_atom_temperatures_ignore_target() {
        for (model, step, expected) in [
            (0x17, 6, 105),
            (0x17, 7, 100),
            (0x1c, 10, 100),
            (0x1c, 9, 90),
        ] {
            assert_eq!(resolve(model, step, None, Some(77 << 16)), (expected, 0));
            assert_eq!(resolve(model, step, None, None), (expected, 0));
        }
    }

    #[test]
    fn target_field_and_warning_codes() {
        for target in 0..=255_u64 {
            let msr = (target << 16) | 0xffff_ffff_ff00_ffff;
            let expected = if (70..=110).contains(&target) {
                (target as i32, WARN_NONE)
            } else {
                (100, WARN_SUSPECT_TARGET)
            };
            assert_eq!(resolve(0x9e, 3, None, Some(msr)), expected);
        }
        assert_eq!(resolve(0x9e, 3, None, None), (100, WARN_MISSING_MSR));
    }

    #[test]
    fn c_shim_layout() {
        use core::mem::{offset_of, size_of};

        assert_eq!(size_of::<AmeCoretempReading>(), 24);
        assert_eq!(offset_of!(AmeCoretempReading, valid), 0);
        assert_eq!(offset_of!(AmeCoretempReading, temp_dk), 4);
        assert_eq!(offset_of!(AmeCoretempReading, delta), 8);
        assert_eq!(offset_of!(AmeCoretempReading, resolution), 12);
        assert_eq!(offset_of!(AmeCoretempReading, tjmax_dk), 16);
        assert_eq!(offset_of!(AmeCoretempReading, clear_msr), 20);
        assert_eq!(offset_of!(AmeCoretempReading, critical_event), 21);
    }

    #[test]
    fn dts_fields_decikelvin_and_negative_celsius() {
        let sample = decode(VALID | (3 << 27) | (25 << 16), 105);
        assert_eq!(
            sample,
            AmeCoretempReading {
                valid: 1,
                temp_dk: 3531,
                delta: 25,
                resolution: 3,
                tjmax_dk: 3781,
                clear_msr: 0,
                critical_event: 0,
            }
        );
        let max = decode(u64::MAX, 85);
        assert_eq!((max.delta, max.resolution, max.temp_dk), (127, 15, 2311));
        assert_eq!(decode(VALID, 100).temp_dk, 3731);
    }

    #[test]
    fn invalid_sample_retains_event_flags() {
        let sample = decode(!VALID, 100);
        assert_eq!(
            sample,
            AmeCoretempReading {
                valid: 0,
                temp_dk: -1,
                delta: -1,
                resolution: -1,
                tjmax_dk: -1,
                clear_msr: 1,
                critical_event: 1,
            }
        );
    }

    #[test]
    fn throttle_and_critical_truth_table() {
        for valid in [0, VALID] {
            for flags in 0..=0x3f {
                let sample = decode(valid | flags, 100);
                assert_eq!(sample.clear_msr, u8::from(flags & 2 != 0));
                assert_eq!(sample.critical_event, u8::from(flags & 0x12 == 0x12));
            }
        }
        assert_eq!(ame_coretemp_validate_throttle_write(0), 0);
        for value in [i32::MIN, -1, 1, 2, i32::MAX] {
            assert_eq!(ame_coretemp_validate_throttle_write(value), EINVAL);
        }
    }

    #[test]
    fn null_outputs_and_out_of_range_ffi_temperatures() {
        let (mut t, mut w) = (0, 0);
        unsafe {
            assert_eq!(
                ame_coretemp_resolve_tjmax(0xe, 0, 0, 0, 0, 0, null_mut(), &mut w),
                EINVAL
            );
            assert_eq!(
                ame_coretemp_resolve_tjmax(0xe, 0, 0, 0, 0, 0, &mut t, null_mut()),
                EINVAL
            );
            assert_eq!(ame_coretemp_decode_msr(0, 100, null_mut()), EINVAL);
            let mut out = MaybeUninit::uninit();
            for bad in [i32::MIN, i32::MAX] {
                assert_eq!(
                    ame_coretemp_decode_msr(u64::MAX, bad, out.as_mut_ptr()),
                    EINVAL
                );
            }
        }
    }
}
