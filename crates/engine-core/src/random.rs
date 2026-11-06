// Derived from EA's RandomValue.cpp. Copyright 2025 Electronic Arts Inc.
// Original copyright (c) 2001-2003 Electronic Arts Inc.
// Modified Rust version, 2026. GPL v3 or later, with upstream additional terms.
// See LICENSE.md and reference/sources.json for terms and exact provenance.

const INITIAL: [u32; 6] = [
    0xf22d0e56, 0x883126e9, 0xc624dd2f, 0x0702c49c, 0x9e353f7d, 0x6fdf3b64,
];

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
    pub fn inclusive_i32(&mut self, lo: i32, hi: i32) -> i32 {
        let delta = hi.wrapping_sub(lo).wrapping_add(1) as u32;
        if delta == 0 {
            return hi;
        }
        (self.next_u32() % delta).wrapping_add(lo as u32) as i32
    }

    /// Retail float mapping: `lo` plus the raw value scaled by 2^-32 (the
    /// original's `1 / (2^32 - 1)`, rounded to a float) times the width.
    /// A width of zero or less returns `hi` without consuming state (a NaN
    /// width consumes it and gives NaN). The game runs the x87 FPU at 24-bit precision with round to
    /// nearest (`setFPMode`), so every operation rounds to a float as
    /// IEEE single precision does here; widths small enough to give
    /// subnormal results are where the two could still differ.
    pub fn real_f32(&mut self, lo: f32, hi: f32) -> f32 {
        const MULT_FACTOR: f32 = 1.0 / 4_294_967_296.0;
        let delta = hi - lo;
        if delta <= 0.0 {
            return hi;
        }
        (self.next_u32() as f32 * MULT_FACTOR) * delta + lo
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
