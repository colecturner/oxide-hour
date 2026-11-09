// Derived from EA's RandomValue.cpp. Copyright 2025 Electronic Arts Inc.
// Original copyright (c) 2001-2003 Electronic Arts Inc.
// Modified Rust version, 2026. GPL v3 or later, with upstream additional terms.
// See LICENSE.md and reference/sources.json for terms and exact provenance.

use std::cell::{Cell, RefCell};
use std::io::Write;
use std::panic::Location;

const INITIAL: [u32; 6] = [
    0xf22d0e56, 0x883126e9, 0xc624dd2f, 0x0702c49c, 0x9e353f7d, 0x6fdf3b64,
];

thread_local! {
    /// Opt-in per-draw log of the game-logic stream, the equivalent of the
    /// community build's `DEBUG_RANDOM_LOGIC`. `None` is the normal case;
    /// logging never changes the generator state or a returned value.
    static LOGIC_RNG_LOG: RefCell<Option<Box<dyn Write>>> = const { RefCell::new(None) };
    /// `TheGameLogic->getFrame()` while the sink is installed.
    static LOGIC_RNG_FRAME: Cell<u32> = const { Cell::new(0) };
}

/// Install the opt-in logic-draw log for the current thread. Draws made
/// before the sink is removed are appended in order.
pub fn install_logic_rng_log<W: Write + 'static>(writer: W) {
    LOGIC_RNG_LOG.with(|slot| *slot.borrow_mut() = Some(Box::new(writer)));
}

/// Remove the log sink, flushing it. Returns whether a sink was installed.
pub fn take_logic_rng_log() -> bool {
    let writer = LOGIC_RNG_LOG.with(|slot| slot.borrow_mut().take());
    match writer {
        Some(mut writer) => {
            let _ = writer.flush();
            true
        }
        None => false,
    }
}

/// Set the frame number written on subsequent lines. Retail's `getFrame()`
/// is zero during `startNewGame` and the frame being updated during play.
pub fn set_logic_rng_frame(frame: u32) {
    LOGIC_RNG_FRAME.with(|value| value.set(frame));
}

fn log_logic_draw(frame: u32, location: &Location<'_>, line: std::fmt::Arguments<'_>) {
    LOGIC_RNG_LOG.with(|slot| {
        let mut slot = slot.borrow_mut();
        if let Some(writer) = slot.as_mut() {
            let _ = writeln!(
                writer,
                "{frame}: {line}, {} line {}",
                location.file(),
                location.line()
            );
        }
    });
}

/// Original six-word generator. Not suitable for cryptography.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Random {
    state: [u32; 6],
}

impl Random {
    pub fn new(seed: u32) -> Self {
        Self {
            state: INITIAL.map(|word| word.wrapping_add(seed)),
        }
    }

    /// Restore exact state for diagnostics and future snapshot integration.
    pub fn from_state(state: [u32; 6]) -> Self {
        Self { state }
    }

    pub fn state(&self) -> [u32; 6] {
        self.state
    }

    /// `GetGameLogicRandomSeedCRC`: CRC the six current generator words as 24
    /// little-endian bytes. This is the plain `CRC::computeCRC` byte loop
    /// (`crc = (crc << 1) + byte + (old_crc >> 31)`), not `XferCRC`, so the
    /// result is not byte-swapped.
    pub fn seed_crc(&self) -> u32 {
        let mut crc = 0u32;
        for word in self.state {
            for byte in word.to_le_bytes() {
                let hibit = crc >> 31;
                crc = (crc << 1).wrapping_add(u32::from(byte)).wrapping_add(hibit);
            }
        }
        crc
    }

    #[track_caller]
    pub fn next_u32(&mut self) -> u32 {
        let mut ax = self.state[5].wrapping_add(self.state[4]);
        let mut carry = u32::from(ax < self.state[5] || ax < self.state[4]);
        self.state[4] = ax;
        for index in (0..4).rev() {
            let rhs = self.state[index];
            ax = ax.wrapping_add(rhs).wrapping_add(carry);
            // Preserve the C macro's aliasing: A is ax, already overwritten
            // by SUM, so the SUM < A comparison is always false here.
            carry = u32::from(ax < rhs);
            self.state[index] = ax;
        }
        for index in (0..6).rev() {
            self.state[index] = self.state[index].wrapping_add(1);
            if index == 0 {
                ax = ax.wrapping_add(1);
            }
            if self.state[index] != 0 {
                break;
            }
        }
        ax
    }

    /// Retail integer mapping, including state consumption for equal bounds.
    /// Explicit wrapping models the intended 32-bit Windows arithmetic.
    /// Reversed bounds are preserved for compatibility, not validated.
    #[track_caller]
    pub fn inclusive_i32(&mut self, lo: i32, hi: i32) -> i32 {
        let delta = hi.wrapping_sub(lo).wrapping_add(1) as u32;
        if delta == 0 {
            return hi;
        }
        let rval = (self.next_u32() % delta).wrapping_add(lo as u32) as i32;
        if LOGIC_RNG_LOG.with(|slot| slot.borrow().is_some()) {
            let location = Location::caller();
            let frame = LOGIC_RNG_FRAME.with(Cell::get);
            log_logic_draw(
                frame,
                location,
                format_args!("GetGameLogicRandomValue = {rval} ({lo} - {hi})"),
            );
        }
        rval
    }

    /// Retail float mapping: `lo` plus the raw value scaled by 2^-32 (the
    /// original's `1 / (2^32 - 1)`, rounded to a float) times the width.
    /// A width of zero or less returns `hi` without consuming state (a NaN
    /// width consumes it and gives NaN). The game runs the x87 FPU at 24-bit precision with round to
    /// nearest (`setFPMode`), so every operation rounds to a float as
    /// IEEE single precision does here; widths small enough to give
    /// subnormal results are where the two could still differ.
    #[track_caller]
    pub fn real_f32(&mut self, lo: f32, hi: f32) -> f32 {
        const MULT_FACTOR: f32 = 1.0 / 4_294_967_296.0;
        let delta = hi - lo;
        if delta <= 0.0 {
            return hi;
        }
        let rval = (self.next_u32() as f32 * MULT_FACTOR) * delta + lo;
        if LOGIC_RNG_LOG.with(|slot| slot.borrow().is_some()) {
            let location = Location::caller();
            let frame = LOGIC_RNG_FRAME.with(Cell::get);
            log_logic_draw(
                frame,
                location,
                format_args!("GetGameLogicRandomValueReal = {rval:.6}"),
            );
        }
        rval
    }
}

/// Keep rendering and audio randomness independent of simulation randomness.
#[derive(Clone, Debug)]
pub struct RandomStreams {
    pub logic: Random,
    pub client: Random,
    pub audio: Random,
}

impl RandomStreams {
    pub fn new(seed: u32) -> Self {
        Self {
            logic: Random::new(seed),
            client: Random::new(seed),
            audio: Random::new(seed),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::rc::Rc;

    #[derive(Clone)]
    struct SharedBuffer(Rc<RefCell<Vec<u8>>>);

    impl Write for SharedBuffer {
        fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
            self.0.borrow_mut().extend_from_slice(bytes);
            Ok(bytes.len())
        }

        fn flush(&mut self) -> std::io::Result<()> {
            Ok(())
        }
    }

    #[test]
    fn logic_draw_log_does_not_change_values_and_formats_retail_lines() {
        let buffer = SharedBuffer(Rc::new(RefCell::new(Vec::new())));
        let before = Random::new(0x1234_5678);
        let mut reference = before.clone();
        let mut logged = before;
        set_logic_rng_frame(42);
        install_logic_rng_log(buffer.clone());

        let int_line = line!() + 1;
        let int_value = logged.inclusive_i32(1, 6);
        let real_line = line!() + 1;
        let real_value = logged.real_f32(-1.0, 1.0);
        // A full-range integer and an empty real range return without
        // consuming state in retail, so they are not drawn and not logged.
        let equal_value = logged.inclusive_i32(i32::MIN, i32::MAX);
        let real_equal_value = logged.real_f32(3.0, 3.0);

        assert!(take_logic_rng_log());

        assert_eq!(int_value, reference.inclusive_i32(1, 6));
        assert_eq!(real_value, reference.real_f32(-1.0, 1.0));
        assert_eq!(equal_value, i32::MAX);
        assert_eq!(real_equal_value, 3.0);
        assert_eq!(logged.state(), reference.state());

        let text = String::from_utf8(buffer.0.borrow().clone()).expect("UTF-8 log");
        assert_eq!(
            text,
            format!(
                "42: GetGameLogicRandomValue = {int_value} (1 - 6), {} line {int_line}\n\
                 42: GetGameLogicRandomValueReal = {real_value:.6}, {} line {real_line}\n",
                file!(),
                file!()
            )
        );
    }
}
