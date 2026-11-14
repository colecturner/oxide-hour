//! The packet-level checksum, retail `Common/crc.h` class `CRC` (release
//! build).
//!
//! Retail ships the release variant: an inline-asm loop that, per byte,
//! shifts the running value left by one, then adds the byte and the bit that
//! was shifted out (`shl ebx,1; adc ebx,eax`). `get` returns the value as is;
//! only the debug build's `CRC::get` byte-swaps, and retail 1.04 is not a
//! debug build. `Transport::queueSend` and `Transport::isGeneralsPacket`
//! use it over the magic number and payload.

/// `CRC`: a rotating additive checksum over bytes.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Crc {
    crc: u32,
}

impl Crc {
    /// `CRC::CRC`: starts at zero.
    pub fn new() -> Self {
        Self { crc: 0 }
    }

    /// `CRC::computeCRC`: folds `buf` into the running value. Retail returns
    /// early for an empty buffer, which the loop below does naturally.
    pub fn compute(&mut self, buf: &[u8]) {
        let mut crc = self.crc;
        for &byte in buf {
            let hibit = crc >> 31;
            crc = (crc << 1).wrapping_add(u32::from(byte)).wrapping_add(hibit);
        }
        self.crc = crc;
    }

    /// `CRC::clear`.
    pub fn clear(&mut self) {
        self.crc = 0;
    }

    /// `CRC::get`.
    pub fn get(&self) -> u32 {
        self.crc
    }
}

/// Convenience: the `CRC` of one buffer from zero.
pub fn crc_of(buf: &[u8]) -> u32 {
    let mut crc = Crc::new();
    crc.compute(buf);
    crc.get()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn matches_hand_computed_values() {
        assert_eq!(crc_of(&[]), 0);
        // 0 -> 1 -> 2*1+2 = 4 -> 2*4+3 = 11.
        assert_eq!(crc_of(&[1, 2, 3]), 11);
        // The bit shifted out of the top comes back in at the bottom.
        let mut crc = Crc { crc: 0x8000_0000 };
        crc.compute(&[0x10]);
        assert_eq!(crc.get(), 0x11);
    }
}
