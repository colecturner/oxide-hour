// Based on EA's BaseType.h and wwmath.h and the community's
// BaseFunctions.h; see reference/game_data.json, reference/map.json and
// reference/w3d.json.
// Copyright 2025 Electronic Arts Inc.; original (c) 2001-2003 Electronic Arts Inc.
// Modified Rust implementation, 2026. GPL v3 or later with additional terms.
// See LICENSE.md.
//! The original's bit-twiddling float helpers, whose results differ from
//! the standard functions for some inputs.

/// `fast_float_trunc`: clears the bits below the binary point. Magnitudes
/// below 1 become +0 (the sign is cleared too). The shift is taken mod 32,
/// so magnitudes of 2^32 and more lose low bits wrongly, and infinities and
/// NaNs keep only their sign and exponent.
pub fn fast_float_trunc(f: f32) -> f32 {
    let bits = f.to_bits();
    let exponent = (bits >> 23) as u8;
    if exponent < 127 {
        return f32::from_bits(0);
    }
    let shift = u32::from(exponent - 127) & 31;
    f32::from_bits(bits & ((0xff80_0000u32 as i32) >> shift) as u32)
}

/// `almost1`: the largest float below 1.
const ALMOST_ONE: f32 = f32::from_bits((126 << 23) | 0x7f_ffff);

/// `fast_float_floor`: negative values (and -0) first subtract just under
/// 1 in single precision, then truncate. The subtraction rounds, so a
/// negative whole number of magnitude 1 or more floors one lower (-2 gives
/// -3), and a negative value within about 6e-8 of a whole number floors
/// up (-1e-10 gives +0).
pub fn fast_float_floor(mut f: f32) -> f32 {
    if f.to_bits() & 0x8000_0000 != 0 {
        f -= ALMOST_ONE;
    }
    fast_float_trunc(f)
}

/// `fast_float_ceil`: the mirror of [`fast_float_floor`] for non-negative
/// values (2 gives 3).
pub fn fast_float_ceil(mut f: f32) -> f32 {
    if f.to_bits() & 0x8000_0000 == 0 {
        f += ALMOST_ONE;
    }
    fast_float_trunc(f)
}

/// `fast_float2long_round`: the x87 `fistp` of the retail build, which
/// rounds by the FPU's rounding mode (here to nearest, ties to even; the
/// callers ported so far pass whole numbers, for which every mode agrees)
/// and gives `i32::MIN` for NaN and values outside the 32-bit range. The
/// community's non-MSVC builds use `lroundf` instead.
pub fn fast_float2long_round(f: f32) -> i32 {
    let rounded = f.round_ties_even();
    if rounded.is_nan() || rounded < -2_147_483_648.0 || rounded >= 2_147_483_648.0 {
        i32::MIN
    } else {
        rounded as i32
    }
}

/// `WWMath::Inv_Sqrt` of the retail build (`Vector3::Normalize` uses
/// it): a first guess from the bits (`0xbe6eb508` less the value's bits,
/// halved), then three Newton steps on the x87 unit, with `y` the value
/// halved by its exponent: `x *= r`, `y *= r * r` for `r = 1.5 - y`,
/// starting from `y = x * x * y`. At the 24-bit precision the game sets
/// each operation rounds to single precision, as here. The community's
/// other builds use `1 / sqrt(a)`.
pub fn inv_sqrt(a: f32) -> f32 {
    let r0 = f32::from_bits(0xbe6e_b508u32.wrapping_sub(a.to_bits()) >> 1);
    let y0 = f32::from_bits(a.to_bits().wrapping_sub(0x80_0000));
    let (mut x, mut y) = (r0, r0 * r0 * y0);
    let r = 1.5 - y;
    y = y * r * r;
    x *= r;
    let r = 1.5 - y;
    y = y * r * r;
    x *= r;
    x * (1.5 - y)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn helpers_keep_the_original_quirks() {
        assert_eq!(fast_float_trunc(2.75), 2.0);
        assert_eq!(fast_float_trunc(-2.75), -2.0);
        assert_eq!(fast_float_trunc(-0.5).to_bits(), 0);
        assert_eq!(fast_float_trunc(f32::INFINITY), f32::INFINITY);
        assert_eq!(fast_float_trunc(f32::NAN), f32::INFINITY);
        // 2^32 + 512 shifts by 0 and keeps only the exponent.
        assert_eq!(fast_float_trunc(4_294_967_296.0 + 512.0), 4_294_967_296.0);
        assert_eq!(fast_float_floor(2.5), 2.0);
        assert_eq!(fast_float_floor(-2.5), -3.0);
        assert_eq!(fast_float_floor(-2.0), -3.0);
        assert_eq!(fast_float_floor(-1.0), -2.0);
        assert_eq!(fast_float_floor(-1e-10).to_bits(), 0);
        assert_eq!(fast_float_floor(-0.0).to_bits(), 0);
        assert_eq!(fast_float_ceil(2.5), 3.0);
        assert_eq!(fast_float_ceil(2.0), 3.0);
        assert_eq!(fast_float_ceil(0.0), 0.0);
        assert_eq!(fast_float2long_round(2.5), 2);
        assert_eq!(fast_float2long_round(-7.0), -7);
        assert_eq!(fast_float2long_round(3e9), i32::MIN);
        assert_eq!(fast_float2long_round(f32::NAN), i32::MIN);
        for a in [1.0f32, 2.0, 4.0, 0.3, 12_345.0, 1e-3] {
            let exact = 1.0 / (a as f64).sqrt();
            assert!(((inv_sqrt(a) as f64 - exact) / exact).abs() < 1e-6, "{a}");
        }
    }
}
