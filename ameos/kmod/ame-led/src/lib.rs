// SPDX-License-Identifier: BSD-2-Clause

//! Fixed-storage led(4) interpreter. The caller serializes access to each LED.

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

pub const MAX_PATTERN_LEN: usize = 512;
pub const MAX_INPUT_LEN: usize = 512;
pub const EINVAL: i32 = 22;

#[repr(C)]
struct Pattern {
    bytes: [u8; MAX_PATTERN_LEN],
    len: u16,
}

impl Pattern {
    const fn new() -> Self {
        Self {
            bytes: [0; MAX_PATTERN_LEN],
            len: 0,
        }
    }

    fn push(&mut self, byte: u8) -> Result<(), i32> {
        *self.bytes.get_mut(usize::from(self.len)).ok_or(EINVAL)? = byte;
        self.len += 1;
        Ok(())
    }

    fn parse(command: u8, body: &[u8]) -> Result<Self, i32> {
        let mut pattern = Self::new();
        // led_write passes a NUL-terminated string to led_parse.
        let mut chars = body.iter().copied().take_while(|&ch| ch != 0);
        match command {
            b'f' => {
                let i = match chars.next() {
                    Some(ch @ b'1'..=b'9') => ch - b'1',
                    _ => 0,
                };
                pattern.push(b'A' + i)?;
                pattern.push(b'a' + i)?;
            }
            b'd' => {
                for ch in chars.filter(u8::is_ascii_digit) {
                    let flashes = if ch == b'0' { 10 } else { ch - b'0' };
                    for _ in 1..flashes {
                        pattern.push(b'A')?;
                        pattern.push(b'a')?;
                    }
                    pattern.push(b'A')?;
                    pattern.push(b'j')?;
                }
                pattern.push(b'j')?;
                pattern.push(b'j')?;
            }
            b's' => {
                for ch in chars {
                    // Strict equality for 'u' fixes led.c's accidental <= 'u'.
                    if matches!(ch, b'a'..=b'j' | b'A'..=b'J' | b'U' | b'u' | b'.') {
                        pattern.push(ch)?;
                    }
                }
            }
            b'm' => {
                for ch in chars {
                    match ch {
                        b'.' | b'-' => {
                            pattern.push(b'a')?;
                            pattern.push(if ch == b'.' { b'A' } else { b'C' })?;
                        }
                        b' ' => pattern.push(b'b')?,
                        b'\n' => pattern.push(b'd')?,
                        _ => (),
                    }
                }
                pattern.push(b'j')?;
            }
            _ => return Err(EINVAL),
        }
        Ok(pattern)
    }
}

#[repr(C)]
pub struct AmeLedState {
    last_second: i64,
    pattern: Pattern,
    cursor: u16,
    count: u8,
    level: u8,
}

impl Default for AmeLedState {
    fn default() -> Self {
        Self::new()
    }
}

impl AmeLedState {
    pub const fn new() -> Self {
        Self {
            last_second: 0,
            pattern: Pattern::new(),
            cursor: 0,
            count: 0,
            level: 0,
        }
    }

    fn blinking(&self) -> bool {
        self.pattern.len != 0
    }

    // Return a hardware level only when led(4) would call the LED callback.
    fn apply(&mut self, input: &[u8]) -> Result<Option<u8>, i32> {
        let (&command, body) = input.split_first().ok_or(EINVAL)?;
        if matches!(command, b'0' | b'1') {
            self.pattern.len = 0;
        } else {
            // Commit only after every expansion and its trailer fit.
            self.pattern = Pattern::parse(command, body)?;
        }
        self.cursor = 0;
        self.count = 0;
        if self.blinking() {
            Ok(None)
        } else {
            // An empty filtered 's' sequence also means steady off.
            self.level = u8::from(command == b'1');
            Ok(Some(self.level))
        }
    }

    fn tick(&mut self, time_second: i64) -> Option<u8> {
        if !self.blinking() {
            return None;
        }
        if self.count != 0 {
            self.count -= 1;
            return None;
        }
        let &ch = self.pattern.bytes.get(usize::from(self.cursor))?;
        match ch {
            b'.' => {
                self.pattern.len = 0;
                return None;
            }
            b'U' | b'u' => {
                if self.last_second == time_second {
                    return None;
                }
                self.last_second = time_second;
            }
            b'a'..=b'j' | b'A'..=b'J' => self.count = (ch & 0xf) - 1,
            _ => return None,
        }
        self.level = u8::from(ch.is_ascii_uppercase());
        self.cursor += 1;
        if self.cursor == self.pattern.len {
            self.cursor = 0;
        }
        Some(self.level)
    }
}

/// # Safety
/// A non-null pointer must designate aligned, writable state storage.
#[no_mangle]
pub unsafe extern "C" fn ame_led_init(state: *mut AmeLedState) {
    if !state.is_null() {
        // SAFETY: Initialization does not read the previous contents.
        unsafe { state.write(AmeLedState::new()) };
    }
}

/// # Safety
/// Non-null state must be initialized and exclusively accessible. Input must
/// be readable for `len` bytes. Outputs must be writable and disjoint from
/// each other, state and input. State and input must not overlap.
#[no_mangle]
pub unsafe extern "C" fn ame_led_apply_cmd(
    state: *mut AmeLedState,
    input: *const u8,
    len: usize,
    out_hw_set: *mut u8,
    out_hw_on: *mut u8,
) -> i32 {
    if out_hw_set.is_null() || out_hw_on.is_null() {
        return EINVAL;
    }
    // SAFETY: Both output bytes are writable by contract.
    unsafe {
        out_hw_set.write(0);
        out_hw_on.write(0);
    }
    if state.is_null() || input.is_null() || !(1..=MAX_INPUT_LEN).contains(&len) {
        return EINVAL;
    }
    // SAFETY: The caller provides disjoint state and input. Length is bounded.
    let result = unsafe { (*state).apply(core::slice::from_raw_parts(input, len)) };
    match result {
        Ok(Some(level)) => {
            // SAFETY: Same output contract as above.
            unsafe {
                out_hw_set.write(1);
                out_hw_on.write(level);
            }
            0
        }
        Ok(None) => 0,
        Err(error) => error,
    }
}

/// # Safety
/// Non-null state must be initialized and exclusive. The two output bytes
/// must be writable and disjoint from each other and state.
#[no_mangle]
pub unsafe extern "C" fn ame_led_tick(
    state: *mut AmeLedState,
    time_second: i64,
    out_hw_set: *mut u8,
    out_hw_on: *mut u8,
) -> u8 {
    if out_hw_set.is_null() || out_hw_on.is_null() {
        return 0;
    }
    // SAFETY: The caller serializes ticks and provides separate outputs.
    unsafe {
        let level = state.as_mut().and_then(|led| led.tick(time_second));
        out_hw_set.write(u8::from(level.is_some()));
        out_hw_on.write(level.unwrap_or(0));
        ame_led_is_blinking(state)
    }
}

/// # Safety
/// Non-null state must be initialized and readable without concurrent writes.
#[no_mangle]
pub unsafe extern "C" fn ame_led_is_blinking(state: *const AmeLedState) -> u8 {
    // SAFETY: The caller ensures shared access to any non-null state.
    u8::from(unsafe { state.as_ref() }.is_some_and(AmeLedState::blinking))
}

/// # Safety
/// Non-null state must be initialized and readable without concurrent writes.
#[no_mangle]
pub unsafe extern "C" fn ame_led_current_level(state: *const AmeLedState) -> u8 {
    // SAFETY: The caller ensures shared access to any non-null state.
    unsafe { state.as_ref() }.map_or(0, |led| led.level)
}

#[cfg(test)]
mod tests {
    use super::*;
    use core::ptr::{null, null_mut};

    fn apply(led: &mut AmeLedState, input: &[u8]) -> (i32, u8, u8) {
        let (mut set, mut on) = (9, 9);
        let error =
            unsafe { ame_led_apply_cmd(led, input.as_ptr(), input.len(), &mut set, &mut on) };
        (error, set, on)
    }

    fn tick(led: &mut AmeLedState, second: i64) -> (u8, u8, u8) {
        let (mut set, mut on) = (9, 9);
        let active = unsafe { ame_led_tick(led, second, &mut set, &mut on) };
        assert_eq!(active, unsafe { ame_led_is_blinking(led) });
        (active, set, on)
    }

    fn levels(led: &mut AmeLedState, expected: &str) {
        for ch in expected.bytes() {
            assert_eq!(tick(led, 10).0, 1);
            assert_eq!(unsafe { ame_led_current_level(led) }, u8::from(ch == b'-'));
        }
    }

    #[test]
    fn c_shim_layout() {
        use core::mem::{offset_of, size_of};

        assert_eq!(size_of::<AmeLedState>(), 528);
        assert_eq!(offset_of!(AmeLedState, last_second), 0);
        assert_eq!(offset_of!(AmeLedState, pattern), 8);
        assert_eq!(offset_of!(Pattern, len), 512);
        assert_eq!(offset_of!(AmeLedState, cursor), 522);
        assert_eq!(offset_of!(AmeLedState, count), 524);
        assert_eq!(offset_of!(AmeLedState, level), 525);
    }

    #[test]
    fn init_and_immediate_commands_cancel_pending_delays() {
        let mut led = AmeLedState::new();
        assert_eq!(tick(&mut led, 1), (0, 0, 0));
        assert_eq!(apply(&mut led, b"1\n"), (0, 1, 1));
        assert_eq!(apply(&mut led, b"sj"), (0, 0, 0));
        assert_eq!(unsafe { ame_led_current_level(&led) }, 1);
        assert_eq!(tick(&mut led, 1), (1, 1, 0));
        assert_eq!(apply(&mut led, b"1"), (0, 1, 1));
        assert_eq!(tick(&mut led, 1), (0, 0, 0));
        assert_eq!(apply(&mut led, b"0"), (0, 1, 0));
        apply(&mut led, b"1");
        unsafe { ame_led_init(&mut led) };
        assert_eq!(unsafe { ame_led_current_level(&led) }, 0);
    }

    #[test]
    fn flash_durations_and_wrap() {
        let mut led = AmeLedState::new();
        for digit in b'1'..=b'9' {
            assert_eq!(apply(&mut led, &[b'f', digit]), (0, 0, 0));
            for level in [1, 0, 1] {
                assert_eq!(tick(&mut led, 1), (1, 1, level));
                for _ in b'1'..digit {
                    assert_eq!(tick(&mut led, 1), (1, 0, 0));
                }
            }
        }
        for cmd in [b"f".as_slice(), b"f0", b"fx"] {
            apply(&mut led, cmd);
            levels(&mut led, "-_-_");
        }
    }

    #[test]
    fn digits_skip_noise_and_zero_flashes_ten_times() {
        let mut led = AmeLedState::new();
        apply(&mut led, b"d1,2\n");
        levels(
            &mut led,
            concat!(
                "-__________",
                "-_-",
                "__________",
                "__________",
                "__________",
                "-"
            ),
        );
        apply(&mut led, b"d0");
        for _ in 0..9 {
            levels(&mut led, "-_");
        }
        levels(&mut led, "-______________________________-");
        apply(&mut led, b"d");
        assert_eq!(led.pattern.len, 2);
    }

    #[test]
    fn custom_sequence_filters_spurious_less_than_or_equal_to_u() {
        let mut led = AmeLedState::new();
        apply(&mut led, b"s!0A\nKktr?\xffa.\0B");
        assert_eq!(led.pattern.len, 3);
        assert_eq!(tick(&mut led, 1), (1, 1, 1));
        assert_eq!(tick(&mut led, 1), (1, 1, 0));
        assert_eq!(tick(&mut led, 1), (0, 0, 0));
        apply(&mut led, b"1");
        assert_eq!(apply(&mut led, b"s# kT\n"), (0, 1, 0));
        assert_eq!(apply(&mut led, b"s"), (0, 1, 0));
    }

    #[test]
    fn one_shot_holds_final_level() {
        let mut led = AmeLedState::new();
        apply(&mut led, b"sJ.a");
        levels(&mut led, "----------");
        assert_eq!(tick(&mut led, 1), (0, 0, 0));
        assert_eq!(tick(&mut led, 2), (0, 0, 0));
        assert_eq!(unsafe { ame_led_current_level(&led) }, 1);
    }

    #[test]
    fn second_gate_survives_wrap_and_command_replacement() {
        let mut led = AmeLedState::new();
        apply(&mut led, b"sUu");
        assert_eq!(tick(&mut led, 0), (1, 0, 0));
        assert_eq!(tick(&mut led, 11), (1, 1, 1));
        assert_eq!(tick(&mut led, 11), (1, 0, 0));
        assert_eq!(tick(&mut led, 12), (1, 1, 0));
        assert_eq!(tick(&mut led, 12), (1, 0, 0));
        apply(&mut led, b"sU.");
        assert_eq!(tick(&mut led, 12), (1, 0, 0));
        assert_eq!(tick(&mut led, 13), (1, 1, 1));
        assert_eq!(tick(&mut led, 13), (0, 0, 0));
    }

    #[test]
    fn morse_sos_and_word_break() {
        let mut led = AmeLedState::new();
        apply(&mut led, b"m... --- ...");
        levels(
            &mut led,
            concat!(
                "_-_-_-",
                "__",
                "_---_---_---",
                "__",
                "_-_-_-",
                "__________",
                "_-"
            ),
        );
        apply(&mut led, b"m.x\n-");
        levels(&mut led, "_-_____---__________");
    }

    #[test]
    fn exact_capacity_and_transactional_rejection() {
        let mut led = AmeLedState::new();
        let mut full = [b' '; MAX_INPUT_LEN];
        full[0] = b'm';
        assert_eq!(apply(&mut led, &full), (0, 0, 0));
        assert_eq!(usize::from(led.pattern.len), MAX_PATTERN_LEN);
        for _ in 0..MAX_INPUT_LEN - 1 {
            levels(&mut led, "__");
        }
        levels(&mut led, "__________");
        assert_eq!(led.cursor, 0);

        apply(&mut led, b"sUJau");
        tick(&mut led, 42);
        tick(&mut led, 42);
        let mut digits = [b'0'; 27];
        digits[0] = b'd';
        full[1] = b'.'; // Only the trailing 'j' overflows.
        for bad in [
            b"".as_slice(),
            b"?",
            b"\0",
            &[b'1'; MAX_INPUT_LEN + 1],
            &full,
            &digits,
        ] {
            assert_eq!(apply(&mut led, bad), (EINVAL, 0, 0));
            assert_eq!(
                (led.cursor, led.count, led.last_second, led.level),
                (2, 9, 42, 1)
            );
            assert_eq!(led.pattern.len, 4);
            assert!(led.pattern.bytes.starts_with(b"UJau"));
        }
        levels(&mut led, "---------_");
        assert_eq!(tick(&mut led, 42), (1, 0, 0));
    }

    #[test]
    fn ffi_null_arguments() {
        let mut led = AmeLedState::new();
        let (mut set, mut on) = (1, 1);
        let input = b"1".as_ptr();
        unsafe {
            ame_led_init(null_mut());
            assert_eq!(ame_led_current_level(null()), 0);
            assert_eq!(ame_led_is_blinking(null()), 0);
            assert_eq!(
                ame_led_apply_cmd(null_mut(), input, 1, &mut set, &mut on),
                EINVAL
            );
            assert_eq!(
                ame_led_apply_cmd(&mut led, null(), 1, &mut set, &mut on),
                EINVAL
            );
            assert_eq!(
                ame_led_apply_cmd(&mut led, input, 1, null_mut(), &mut on),
                EINVAL
            );
            assert_eq!(
                ame_led_apply_cmd(&mut led, input, 1, &mut set, null_mut()),
                EINVAL
            );
            assert_eq!(ame_led_tick(null_mut(), 1, &mut set, &mut on), 0);
            assert_eq!((set, on), (0, 0));
            assert_eq!(ame_led_tick(&mut led, 1, null_mut(), &mut on), 0);
            assert_eq!(ame_led_tick(&mut led, 1, &mut set, null_mut()), 0);
            assert_eq!(ame_led_current_level(&led), 0);
        }
    }
}
