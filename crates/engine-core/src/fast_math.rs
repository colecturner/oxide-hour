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

    /// The x87 keeps IEEE zero signs: `Matrix3D::Rotate_Y(0)` of a row
    /// whose Z is `-0` gives `sin(0) * x + cos(0) * -0 = -0 + -0 = -0`
    /// (crafted e5-toxin-ffa4's quad cannon 644 at frame 16914).
    #[test]
    fn double_double_arithmetic_keeps_zero_signs() {
        let d = X87Dd::from_f64;
        let neg = |v: X87Dd| v.hi.is_sign_negative();
        assert!(neg(d(0.0).mul(d(-0.999))));
        assert!(neg(d(-0.0).mul(d(1.0))));
        assert!(!neg(d(-0.0).mul(d(-1.0))));
        assert!(neg(d(-0.0).add(d(-0.0))));
        assert!(!neg(d(-0.0).add(d(0.0))));
        assert!(!neg(d(0.25).sub(d(0.25))));
        assert!(neg(d(-0.0).sub(d(0.0))));
        assert_eq!(d(-0.0).add(d(-0.0)).lo, 0.0);
    }
}

// ---------------------------------------------------------------------------
// Deterministic x87 transcendental helpers.
//
// The retail engine runs with the x87 unit's precision control at 24 bits,
// but FPUATAN/FSIN/FCOS/FPTAN still produce 64-bit-significand results.
// These helpers evaluate the real functions with double-double arithmetic
// (about 106 bits), round the result to an x87 extended 64-bit significand,
// and finally round to `f32` exactly once.  They use only basic IEEE f64
// operations, so their results do not depend on the host libm.

/// A double-double value: `hi + lo`, with `|lo|` below half an ulp of `hi`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct X87Dd {
    pub hi: f64,
    pub lo: f64,
}

// The arithmetic is deliberately explicit in the double-double algorithms;
// the operator traits would hide where an intermediate is rounded.
#[allow(clippy::should_implement_trait)]
impl X87Dd {
    pub const ZERO: Self = Self { hi: 0.0, lo: 0.0 };
    pub const ONE: Self = Self { hi: 1.0, lo: 0.0 };

    pub fn new(hi: f64, lo: f64) -> Self {
        Self { hi, lo }
    }

    pub fn from_f64(value: f64) -> Self {
        Self { hi: value, lo: 0.0 }
    }

    pub fn neg(self) -> Self {
        Self {
            hi: -self.hi,
            lo: -self.lo,
        }
    }

    /// Whether this is a negative zero, `-0.0` with no low part.
    fn is_negative_zero(self) -> bool {
        self.hi == 0.0 && self.hi.is_sign_negative() && self.lo == 0.0
    }

    pub fn add(self, other: Self) -> Self {
        let (s1, mut s2) = two_sum(self.hi, other.hi);
        let (t1, t2) = two_sum(self.lo, other.lo);
        s2 += t1;
        let (s1, s2) = quick_two_sum(s1, s2);
        let (hi, lo) = quick_two_sum(s1, s2 + t2);
        if hi == 0.0 {
            // An exact zero sum is negative only for two negative zeros, as
            // an x87 (or any IEEE) add rounding to nearest gives; the error
            // terms above would add a positive zero to it.
            let hi = if self.is_negative_zero() && other.is_negative_zero() {
                -0.0
            } else {
                0.0
            };
            return Self { hi, lo: 0.0 };
        }
        Self { hi, lo }
    }

    pub fn sub(self, other: Self) -> Self {
        self.add(other.neg())
    }

    pub fn mul(self, other: Self) -> Self {
        if self.hi == 0.0 || other.hi == 0.0 {
            // A zero factor: the signed zero of the IEEE product, which the
            // error term's positive zero would otherwise clear.
            return Self::from_f64(self.hi * other.hi);
        }
        let (p, e) = two_prod(self.hi, other.hi);
        let e = e + self.hi * other.lo + self.lo * other.hi;
        let (hi, lo) = quick_two_sum(p, e);
        Self { hi, lo }
    }

    pub fn div(self, other: Self) -> Self {
        let q1 = self.hi / other.hi;
        let mut r = self.sub(other.mul(Self::from_f64(q1)));
        let q2 = r.hi / other.hi;
        r = r.sub(other.mul(Self::from_f64(q2)));
        let q3 = r.hi / other.hi;
        Self::from_f64(q1)
            .add(Self::from_f64(q2))
            .add(Self::from_f64(q3))
    }

    pub fn abs(self) -> Self {
        if self.hi < 0.0 || (self.hi == 0.0 && self.lo < 0.0) {
            self.neg()
        } else {
            self
        }
    }

    /// Round to an x87 extended 64-bit significand.  The result keeps its
    /// leading 64 bits in the double-double pair; the low part holds the
    /// residue below the f64 mantissa (at most 11 significant bits).
    pub fn round_to_x87(self) -> Self {
        if !self.hi.is_finite() || self.hi == 0.0 {
            return self;
        }
        let bits = self.hi.to_bits();
        let exponent = ((bits >> 52) & 0x7ff) as i32;
        if exponent == 0 || exponent == 0x7ff {
            return self;
        }
        // Number of f64 mantissa bits below the leading 1: 52.  The x87
        // extended significand has 64 bits, so the next 11 bits matter.
        let low = self.lo;
        if low == 0.0 {
            return self;
        }
        let ulp = if exponent > 52 {
            f64::from_bits(((exponent - 52) as u64) << 52)
        } else {
            // A normal f64 with exponent field `e` has ulp `2^(-1074+e-1)`,
            // whose bit pattern is the subnormal integer `1 << (e - 1)`.
            f64::from_bits(1u64 << (exponent - 1))
        };
        let scaled = low / ulp * 2048.0;
        let rounded = scaled.round_ties_even();
        if rounded == 0.0 {
            return Self::new(self.hi, 0.0);
        }
        let residue = (rounded - scaled) * ulp / 2048.0;
        let (hi, lo) = quick_two_sum(self.hi, low + residue);
        Self { hi, lo }
    }
}

fn two_sum(a: f64, b: f64) -> (f64, f64) {
    let s = a + b;
    let bb = s - a;
    let e = (a - (s - bb)) + (b - bb);
    (s, e)
}

fn quick_two_sum(a: f64, b: f64) -> (f64, f64) {
    let s = a + b;
    let e = b - (s - a);
    (s, e)
}

fn split(a: f64) -> (f64, f64) {
    let c = 134_217_729.0 * a;
    let hi = c - (c - a);
    (hi, a - hi)
}

fn two_prod(a: f64, b: f64) -> (f64, f64) {
    let p = a * b;
    let (ah, al) = split(a);
    let (bh, bl) = split(b);
    let e = ((ah * bh - p) + ah * bl + al * bh) + al * bl;
    (p, e)
}

/// Round `hi + lo` once to `f32`, ties to even.
pub fn x87_round_to_f32(hi: f64, lo: f64) -> f32 {
    if !hi.is_finite() || hi == 0.0 {
        return hi as f32;
    }
    let candidate = hi as f32;
    if !candidate.is_finite() || candidate == 0.0 {
        return candidate;
    }
    let candidate64 = f64::from(candidate);
    let low = (hi - candidate64) + lo;
    if low == 0.0 {
        return candidate;
    }
    let next = if low > 0.0 {
        if candidate > 0.0 {
            f32::from_bits(candidate.to_bits() + 1)
        } else {
            f32::from_bits(candidate.to_bits() - 1)
        }
    } else if candidate > 0.0 {
        f32::from_bits(candidate.to_bits() - 1)
    } else {
        f32::from_bits(candidate.to_bits() + 1)
    };
    let distance = (f64::from(next) - candidate64).abs();
    if low.abs() >= distance * 0.5 {
        if low.abs() == distance * 0.5 && candidate.to_bits() & 1 == 0 {
            candidate
        } else {
            next
        }
    } else {
        candidate
    }
}

/// x87 `FPATAN` for `f32` operands: the correctly rounded extended
/// 64-bit result, then one round to `f32`.
pub fn x87_atan2(y: f32, x: f32) -> f32 {
    if let Some(value) = atan2_approx(y, x).and_then(decided_f32) {
        return value;
    }
    let value = x87_atan2_dd(y, x).round_to_x87();
    x87_round_to_f32(value.hi, value.lo)
}

/// `atan2(y, x) - angle` as the x87 `FSUB` sees it: the extended atan2
/// minus the `f32` angle, rounded once to `f32`.
pub fn x87_atan2_diff(y: f32, x: f32, angle: f32) -> f32 {
    // Decided without the series where the `f64` difference is far from a
    // rounding boundary: the arctangent is within 2^-48 of the series (its
    // 64-bit rounding adds 2^-64) and the subtraction rounds by 2^-53 of
    // the difference, so the margin is taken of both, absolutely, which a
    // difference that cancels needs.
    if let Some(atan) = atan2_approx(y, x) {
        let diff = atan - f64::from(angle);
        if let Some(value) = decided_within(diff, (atan.abs() + diff.abs()) * APPROX_MARGIN) {
            return value;
        }
    }
    // `FPATAN` rounds to its 64-bit significand first; precision control
    // then makes the following `FSUB` round the exact difference directly
    // to `Real` (24 bits).
    let atan = x87_atan2_dd(y, x).round_to_x87();
    let diff = atan.sub(X87Dd::from_f64(f64::from(angle)));
    x87_round_to_f32(diff.hi, diff.lo)
}

/// A direct-mapped memo of a pure function of a 64-bit key. A hit returns
/// the value the function gave for that key before, which is what it would
/// give again, so callers see no difference but the time.
struct Memo<V> {
    slots: Vec<Option<(u64, V)>>,
}

const MEMO_BITS: u32 = 16;

impl<V: Copy> Memo<V> {
    fn new() -> Self {
        Self {
            slots: vec![None; 1 << MEMO_BITS],
        }
    }

    fn get_or(&mut self, key: u64, compute: impl FnOnce() -> V) -> V {
        let slot = (key.wrapping_mul(0x9e37_79b9_7f4a_7c15) >> (64 - MEMO_BITS)) as usize;
        if let Some((held, value)) = self.slots[slot] {
            if held == key {
                return value;
            }
        }
        let value = compute();
        self.slots[slot] = Some((key, value));
        value
    }
}

thread_local! {
    static SIN_COS_MEMO: std::cell::RefCell<Memo<(X87Dd, X87Dd)>> =
        std::cell::RefCell::new(Memo::new());
    static ATAN2_MEMO: std::cell::RefCell<Memo<X87Dd>> = std::cell::RefCell::new(Memo::new());
}

/// The extended atan2 value, `X87Dd`: a pure function of the two operands'
/// bits, remembered for the angles a game asks for again and again.
pub fn x87_atan2_dd(y: f32, x: f32) -> X87Dd {
    let key = (u64::from(y.to_bits()) << 32) | u64::from(x.to_bits());
    ATAN2_MEMO.with(|memo| memo.borrow_mut().get_or(key, || atan2_dd(y, x)))
}

fn atan2_dd(y: f32, x: f32) -> X87Dd {
    let y = f64::from(y);
    let x = f64::from(x);
    if y.is_nan() || x.is_nan() {
        return X87Dd::new(f64::NAN, 0.0);
    }
    // IEEE-754 signed-zero cases: the sign of the zero angle is observable
    // (a negative zero multiplied by a positive scalar gives -0), and
    // `atan2(+/-0, -0)` is `+/-pi`.
    if y == 0.0 {
        if x >= 0.0 && !x.is_sign_negative() {
            return X87Dd::from_f64(y);
        }
        return if y.is_sign_negative() {
            X87_PI.neg()
        } else {
            X87_PI
        };
    }
    if x == 0.0 {
        return if y > 0.0 { X87_PI_2 } else { X87_PI_2.neg() };
    }
    let ay = X87Dd::from_f64(y.abs());
    let ax = X87Dd::from_f64(x.abs());
    let value = atan_positive_ratio(ay, ax);
    if x > 0.0 {
        if y < 0.0 {
            value.neg()
        } else {
            value
        }
    } else if y > 0.0 {
        X87_PI.sub(value)
    } else {
        value.sub(X87_PI)
    }
}

fn atan_positive_ratio(y: X87Dd, x: X87Dd) -> X87Dd {
    if x.hi == 0.0 {
        return X87_PI_2;
    }
    let t = y.div(x);
    atan_positive(t)
}

fn atan_positive(t: X87Dd) -> X87Dd {
    if t.hi > 1.0 {
        return X87_PI_2.sub(atan_positive(X87Dd::ONE.div(t)));
    }
    if t.hi > 0.414_213_562_373_095_03 {
        let z = t.sub(X87Dd::ONE).div(t.add(X87Dd::ONE));
        return X87_PI_4.add(atan_series(z));
    }
    atan_series(t)
}

fn atan_series(z: X87Dd) -> X87Dd {
    let z2 = z.mul(z);
    let mut term = z;
    let mut sum = z;
    for k in 1..=72 {
        term = term.mul(z2);
        let denominator = X87Dd::from_f64((2 * k + 1) as f64);
        let add = term.div(denominator);
        // Below an eighth of an ulp of the sum's low word, adding or
        // subtracting the term gives the (normalized) sum back unchanged
        // in every rounding of `add`, and so does every later term, which
        // is smaller (`|z| <= tan(pi/8)`): stopping leaves the 72-term
        // result bit for bit. `2^-56 |lo|` is under an eighth of its ulp.
        if sum.lo != 0.0 && add.hi.abs() < sum.lo.abs() * TERM_NEGLIGIBLE {
            break;
        }
        sum = if k & 1 == 1 {
            sum.sub(add)
        } else {
            sum.add(add)
        };
    }
    sum
}

/// `2^-56`: see [`atan_series`].
const TERM_NEGLIGIBLE: f64 = 1.0 / 72_057_594_037_927_936.0;

/// x87 `FSIN`/`FCOS`: correctly rounded extended 64-bit results, then one
/// round to `f32` each.
pub fn x87_sin(angle: f32) -> f32 {
    sin_cos_rounded(
        angle,
        |(sin, _)| x87_round_to_f32(sin.hi, sin.lo),
        |(sin, _)| decided_f32(sin),
    )
}

pub fn x87_cos(angle: f32) -> f32 {
    sin_cos_rounded(
        angle,
        |(_, cos)| x87_round_to_f32(cos.hi, cos.lo),
        |(_, cos)| decided_f32(cos),
    )
}

pub fn x87_sin_cos(angle: f32) -> (f32, f32) {
    sin_cos_rounded(
        angle,
        |(sin, cos)| {
            (
                x87_round_to_f32(sin.hi, sin.lo),
                x87_round_to_f32(cos.hi, cos.lo),
            )
        },
        |(sin, cos)| Some((decided_f32(sin)?, decided_f32(cos)?)),
    )
}

/// An `f32` result of [`sin_cos_dd`]: `decide` on the [`sin_cos_approx`]
/// values, which answers only where the rounding is certain, else `exact`
/// on the series (remembered or not). Both give the series' rounding. The
/// memo is not asked first: a miss in its 3 MB costs about what the `f64`
/// evaluation does.
fn sin_cos_rounded<T>(
    angle: f32,
    exact: impl Fn((X87Dd, X87Dd)) -> T,
    decide: impl FnOnce((f64, f64)) -> Option<T>,
) -> T {
    if let Some(value) = sin_cos_approx(angle).and_then(decide) {
        return value;
    }
    exact(sin_cos_dd(angle))
}

pub fn x87_sin_cos_dd(angle: f32) -> (X87Dd, X87Dd) {
    sin_cos_dd(angle)
}

/// `FSIN`/`FCOS` as the x87 stack holds them: the 64-bit significand,
/// which precision control does not round. The retail `Sin` and `Cos`
/// (`0x8cc040`, `0x8cc050`) are `flds; fsin; ret`, so a caller that
/// multiplies the result before storing it uses this value.
pub fn x87_sin_cos_ext(angle: f32) -> (X87Dd, X87Dd) {
    let (sin, cos) = sin_cos_dd(angle);
    (sin.round_to_x87(), cos.round_to_x87())
}

/// [`x87_sin_cos_ext`] for a caller that only multiplies the values by
/// `Real`s with [`x87_mul_ext`]: each product without the series wherever
/// its rounding is decided (see [`decided_f32`]). The extended value is
/// within 2^-64 of the series', the `f64` product adds 2^-53, so the
/// approximation's error stays far inside the margin.
pub struct X87SinCosExt {
    angle: f32,
    approx: Option<(f64, f64)>,
    exact: std::cell::Cell<Option<(X87Dd, X87Dd)>>,
}

impl X87SinCosExt {
    pub fn new(angle: f32) -> Self {
        Self {
            angle,
            approx: sin_cos_approx(angle),
            exact: std::cell::Cell::new(None),
        }
    }

    fn exact(&self) -> (X87Dd, X87Dd) {
        if let Some(values) = self.exact.get() {
            return values;
        }
        let values = x87_sin_cos_ext(self.angle);
        self.exact.set(Some(values));
        values
    }

    /// The extended sine and cosine, [`x87_sin_cos_ext`] of the angle.
    pub fn extended(&self) -> (X87Dd, X87Dd) {
        self.exact()
    }

    /// `x87_mul_ext(value, x87_sin_cos_ext(angle).0)` where its rounding
    /// is decided without the series, a normal `f32`; else `None`.
    pub fn decided_mul_sin(&self, value: f32) -> Option<f32> {
        decided_f32(f64::from(value) * self.approx?.0)
    }

    /// As [`Self::decided_mul_sin`], for the cosine.
    pub fn decided_mul_cos(&self, value: f32) -> Option<f32> {
        decided_f32(f64::from(value) * self.approx?.1)
    }

    /// `x87_mul_ext(value, x87_sin_cos_ext(angle).0)`.
    pub fn mul_sin(&self, value: f32) -> f32 {
        if let Some(product) = self.decided_mul_sin(value) {
            return product;
        }
        x87_mul_ext(value, self.exact().0)
    }

    /// `x87_mul_ext(value, x87_sin_cos_ext(angle).1)`.
    pub fn mul_cos(&self, value: f32) -> f32 {
        if let Some(product) = self.decided_mul_cos(value) {
            return product;
        }
        x87_mul_ext(value, self.exact().1)
    }
}

/// `FMUL` of an extended stack value by a `Real`, with precision control
/// rounding the product to `Real`.
pub fn x87_mul_ext(value: f32, extended: X87Dd) -> f32 {
    let product = X87Dd::from_f64(f64::from(value)).mul(extended);
    x87_round_to_f32(product.hi, product.lo)
}

/// `FSIN`/`FCOS` of a value already on the x87 stack at its 64-bit
/// significand (an `FPATAN` result, say, that was never stored), as the
/// stack holds the results. A caller that keeps an angle in a register
/// between `acos` and `Rotate_Z` takes its sine and cosine like this, not
/// of the angle rounded to `Real`.
pub fn x87_sin_cos_ext_of(angle: X87Dd) -> (X87Dd, X87Dd) {
    let (sin, cos) = sin_cos_of(angle);
    (sin.round_to_x87(), cos.round_to_x87())
}

/// [`sin_cos_of`] an `f32` angle: a pure function of its bits, remembered
/// for the orientations a game asks for again and again.
fn sin_cos_dd(angle: f32) -> (X87Dd, X87Dd) {
    SIN_COS_MEMO.with(|memo| {
        memo.borrow_mut().get_or(u64::from(angle.to_bits()), || {
            sin_cos_of(X87Dd::from_f64(f64::from(angle)))
        })
    })
}

fn sin_cos_of(angle: X87Dd) -> (X87Dd, X87Dd) {
    let x = angle.hi;
    // `FSIN`/`FCOS` at a signed zero keep the sign of the argument; the
    // quadrant reduction below would add `-0` to `+0` and lose it.
    if x == 0.0 {
        return (X87Dd::new(x, 0.0), X87Dd::ONE);
    }
    let n = (x / std::f64::consts::FRAC_PI_2).round_ties_even() as i64;
    let r = angle.sub(X87Dd::from_f64(n as f64).mul(X87_PI_2));
    let (sin, cos) = sin_cos_small(r);
    match n.rem_euclid(4) {
        0 => (sin, cos),
        1 => (cos, sin.neg()),
        2 => (sin.neg(), cos.neg()),
        _ => (cos.neg(), sin),
    }
}

fn sin_cos_small(r: X87Dd) -> (X87Dd, X87Dd) {
    // Preserve the sign of a zero reduced argument: `FSIN(-0)` is `-0`,
    // while the series below would add it to a positive term and lose it.
    if r.hi == 0.0 && r.lo == 0.0 {
        return (r, X87Dd::ONE);
    }
    let r2 = r.mul(r);
    let mut term = r;
    let mut sin = r;
    // As in `atan_series`, a term below an eighth of an ulp of the sum's low
    // word leaves the sum unchanged, and so does every later, smaller one
    // (`|r| <= pi/4`), so the loops stop there with the 30-term result.
    for k in 1..=30 {
        let denom = X87Dd::from_f64(((2 * k) * (2 * k + 1)) as f64);
        term = term.mul(r2).div(denom).neg();
        if sin.lo != 0.0 && term.hi.abs() < sin.lo.abs() * TERM_NEGLIGIBLE {
            break;
        }
        sin = sin.add(term);
    }
    let mut term = X87Dd::ONE;
    let mut cos = X87Dd::ONE;
    for k in 1..=30 {
        let denom = X87Dd::from_f64(((2 * k - 1) * (2 * k)) as f64);
        term = term.mul(r2).div(denom).neg();
        if cos.lo != 0.0 && term.hi.abs() < cos.lo.abs() * TERM_NEGLIGIBLE {
            break;
        }
        cos = cos.add(term);
    }
    (sin, cos)
}

pub fn x87_tan(angle: f32) -> f32 {
    let (sin, cos) = sin_cos_dd(angle);
    x87_round_to_f32(sin.div(cos).hi, sin.div(cos).lo)
}

pub fn x87_acos(value: f32) -> f32 {
    let c = value.clamp(-1.0, 1.0);
    let root = ((1.0 + c) * (1.0 - c)).sqrt();
    x87_atan2(root, c)
}

/// The CRT's `acos` as it leaves the x87 stack (retail `0x8eb23d`): the
/// routine keeps the caller's precision control, so `(1 + x) * (1 - x)` and
/// its root round to `Real`, and `FPATAN` then gives its 64-bit
/// significand, which nothing rounds before the routine returns.
pub fn x87_acos_ext(value: f32) -> X87Dd {
    let c = value.clamp(-1.0, 1.0);
    let root = ((1.0 + c) * (1.0 - c)).sqrt();
    x87_atan2_dd(root, c).round_to_x87()
}

pub fn x87_asin(value: f32) -> f32 {
    let c = value.clamp(-1.0, 1.0);
    let root = ((1.0 + c) * (1.0 - c)).sqrt();
    x87_atan2(c, root)
}

pub fn x87_hypot(x: f32, y: f32) -> f32 {
    (x * x + y * y).sqrt()
}

// Rounding without the series.
//
// Most callers want the `f32` the x87 stores, and the double-double
// series give a value within about 2^-100 of the true result. A plain
// `f64` evaluation lands within 2^-48 of it (the bounds below), so
// wherever every value within `APPROX_MARGIN` of that evaluation rounds to
// the same `f32`, so does the series' value, and the series need not run.
// Near a rounding boundary (about one call in two thousand) the callers
// fall back to the series. Only `+ - * /` are used, which IEEE rounds the
// same on every host.

/// The relative distance, far above the 2^-48 error of the `f64`
/// evaluations, that a value must keep from every `f32` rounding boundary
/// for its rounding to be decided without the series.
const APPROX_MARGIN: f64 = 1.0 / 68_719_476_736.0; // 2^-36

/// The `f32` that every value within [`APPROX_MARGIN`] of `approx` rounds
/// to, or `None` if they do not all round alike (or round to zero or
/// infinity). Rounding is monotonic, so the two ends decide.
fn decided_f32(approx: f64) -> Option<f32> {
    let low = (approx * (1.0 - APPROX_MARGIN)) as f32;
    let high = (approx * (1.0 + APPROX_MARGIN)) as f32;
    (low.to_bits() == high.to_bits() && low.is_normal()).then_some(low)
}

/// The `f32` that every value within `error` of `approx` rounds to, or
/// `None` if they do not all round alike (or round to zero or infinity).
fn decided_within(approx: f64, error: f64) -> Option<f32> {
    let low = (approx - error) as f32;
    let high = (approx + error) as f32;
    (low.to_bits() == high.to_bits() && low.is_normal()).then_some(low)
}

/// `sin` and `cos` of `angle` in `f64`, within 2^-48 (relative) of the
/// series: the same double-double reduction as [`sin_cos_of`], then
/// Taylor polynomials on `|r| <= pi/4` whose truncation is below 2^-62.
/// The reduced argument's low word, dropped here, is below 2^-53 of it.
/// `None` for angles outside `2^-60 ..= 2^20` in magnitude (and NaN).
fn sin_cos_approx(angle: f32) -> Option<(f64, f64)> {
    let x = f64::from(angle);
    if !(x.abs() >= 1.0 / 1_152_921_504_606_846_976.0 && x.abs() <= 1_048_576.0) {
        return None;
    }
    let n = (x / std::f64::consts::FRAC_PI_2).round_ties_even() as i64;
    let r = X87Dd::from_f64(x).sub(X87Dd::from_f64(n as f64).mul(X87_PI_2));
    let r = r.hi;
    if r == 0.0 {
        return None;
    }
    let r2 = r * r;
    // sin r = r (1 - r^2/3! + r^4/5! - ... + r^16/17!).
    let mut p = SIN_TAYLOR[SIN_TAYLOR.len() - 1];
    for &c in SIN_TAYLOR.iter().rev().skip(1) {
        p = p * r2 + c;
    }
    let sin = r * p;
    // cos r = 1 - r^2/2! + r^4/4! - ... + r^18/18!.
    let mut cos = COS_TAYLOR[COS_TAYLOR.len() - 1];
    for &c in COS_TAYLOR.iter().rev().skip(1) {
        cos = cos * r2 + c;
    }
    Some(match n.rem_euclid(4) {
        0 => (sin, cos),
        1 => (cos, -sin),
        2 => (-sin, -cos),
        _ => (-cos, sin),
    })
}

/// `(-1)^k / (2k+1)!`, `k = 0..=8`.
const SIN_TAYLOR: [f64; 9] = [
    1.0,
    -1.0 / 6.0,
    1.0 / 120.0,
    -1.0 / 5_040.0,
    1.0 / 362_880.0,
    -1.0 / 39_916_800.0,
    1.0 / 6_227_020_800.0,
    -1.0 / 1_307_674_368_000.0,
    1.0 / 355_687_428_096_000.0,
];

/// `(-1)^k / (2k)!`, `k = 0..=9`.
const COS_TAYLOR: [f64; 10] = [
    1.0,
    -1.0 / 2.0,
    1.0 / 24.0,
    -1.0 / 720.0,
    1.0 / 40_320.0,
    -1.0 / 3_628_800.0,
    1.0 / 479_001_600.0,
    -1.0 / 87_178_291_200.0,
    1.0 / 20_922_789_888_000.0,
    -1.0 / 6_402_373_705_728_000.0,
];

/// `atan2(y, x)` in `f64`, within 2^-48 (relative) of [`atan2_dd`]: the
/// same octant reductions in `f64`, then the arctangent series on
/// `|z| <= tan(pi/8)` (plus rounding) to `z^45`, whose truncation is below
/// 2^-60. No result is near zero but by a small ratio, whose error stays
/// relative. `None` for a zero, infinite or NaN operand.
fn atan2_approx(y: f32, x: f32) -> Option<f64> {
    let (y, x) = (f64::from(y), f64::from(x));
    if !(y.is_finite() && x.is_finite()) || y == 0.0 || x == 0.0 {
        return None;
    }
    let t = y.abs() / x.abs();
    let (t, flip) = if t > 1.0 { (1.0 / t, true) } else { (t, false) };
    let mut value = if t > 0.414_213_562_373_095_03 {
        std::f64::consts::FRAC_PI_4 + atan_approx_series((t - 1.0) / (t + 1.0))
    } else {
        atan_approx_series(t)
    };
    if flip {
        value = std::f64::consts::FRAC_PI_2 - value;
    }
    Some(if x > 0.0 {
        if y < 0.0 {
            -value
        } else {
            value
        }
    } else if y > 0.0 {
        std::f64::consts::PI - value
    } else {
        value - std::f64::consts::PI
    })
}

/// `atan z = z (1 - z^2/3 + z^4/5 - ... - z^44/45)` for `|z| <= 0.415`.
fn atan_approx_series(z: f64) -> f64 {
    let z2 = z * z;
    let mut p = ATAN_TAYLOR[ATAN_TAYLOR.len() - 1];
    for &c in ATAN_TAYLOR.iter().rev().skip(1) {
        p = p * z2 + c;
    }
    z * p
}

/// `(-1)^k / (2k+1)`, `k = 0..=22`.
const ATAN_TAYLOR: [f64; 23] = {
    let mut c = [0.0; 23];
    let mut k = 0;
    while k < 23 {
        let v = 1.0 / (2 * k + 1) as f64;
        c[k] = if k & 1 == 1 { -v } else { v };
        k += 1;
    }
    c
};

const X87_PI: X87Dd = X87Dd {
    hi: std::f64::consts::PI,
    lo: 1.224_646_799_147_353_2e-16,
};
const X87_PI_2: X87Dd = X87Dd {
    hi: std::f64::consts::FRAC_PI_2,
    lo: 6.123_233_995_736_766e-17,
};
const X87_PI_4: X87Dd = X87Dd {
    hi: std::f64::consts::FRAC_PI_4,
    lo: 3.061_616_997_868_383e-17,
};

#[cfg(test)]
mod series_tests {
    use super::*;

    /// The 72- and 30-term series as they were before the negligible-term
    /// stop, for the bit-for-bit comparison below.
    fn atan_series_full(z: X87Dd) -> X87Dd {
        let z2 = z.mul(z);
        let mut term = z;
        let mut sum = z;
        for k in 1..=72 {
            term = term.mul(z2);
            let add = term.div(X87Dd::from_f64((2 * k + 1) as f64));
            sum = if k & 1 == 1 {
                sum.sub(add)
            } else {
                sum.add(add)
            };
        }
        sum
    }

    fn sin_cos_full(r: X87Dd) -> (X87Dd, X87Dd) {
        if r.hi == 0.0 && r.lo == 0.0 {
            return (r, X87Dd::ONE);
        }
        let r2 = r.mul(r);
        let (mut term, mut sin) = (r, r);
        for k in 1..=30 {
            let denom = X87Dd::from_f64(((2 * k) * (2 * k + 1)) as f64);
            term = term.mul(r2).div(denom).neg();
            sin = sin.add(term);
        }
        let (mut term, mut cos) = (X87Dd::ONE, X87Dd::ONE);
        for k in 1..=30 {
            let denom = X87Dd::from_f64(((2 * k - 1) * (2 * k)) as f64);
            term = term.mul(r2).div(denom).neg();
            cos = cos.add(term);
        }
        (sin, cos)
    }

    fn bits(v: X87Dd) -> (u64, u64) {
        (v.hi.to_bits(), v.lo.to_bits())
    }

    /// A deterministic spread of finite `f32` bit patterns: every exponent,
    /// both signs.
    fn spread(n: usize) -> Vec<f32> {
        let mut state = 0x2545_f491_4f6c_dd1du64;
        (0..n)
            .map(|_| {
                state ^= state << 13;
                state ^= state >> 7;
                state ^= state << 17;
                f32::from_bits(state as u32)
            })
            .filter(|v| v.is_finite())
            .collect()
    }

    /// Stopping at the first negligible term gives the full series' bits,
    /// for the arguments `atan2` and `sin`/`cos` reduce theirs to.
    /// `OXIDE_HOUR_SERIES_SAMPLES` raises the random sample count.
    #[test]
    fn the_series_stop_keeps_every_bit() {
        let n = crate::env::var("OXIDE_HOUR_SERIES_SAMPLES")
            .ok()
            .and_then(|v| v.parse().ok())
            .unwrap_or(200_000);
        let mut values = spread(n);
        values.extend((-20_000..20_000).map(|i| i as f32 * 0.000_04));
        values.extend((0..20_000).map(|i| (i as f32 * 0.37).sin() * 0.414));
        values.extend([0.0, -0.0, 1.0, -1.0, 0.414_213_57, f32::MIN_POSITIVE]);
        for (i, &y) in values.iter().enumerate() {
            let x = values[(i * 7919 + 3) % values.len()];
            let ay = X87Dd::from_f64(f64::from(y.abs()));
            let ax = X87Dd::from_f64(f64::from(x.abs()));
            if ax.hi != 0.0 {
                let t = ay.div(ax);
                let t = if t.hi > 1.0 { X87Dd::ONE.div(t) } else { t };
                let z = if t.hi > 0.414_213_562_373_095_03 {
                    t.sub(X87Dd::ONE).div(t.add(X87Dd::ONE))
                } else {
                    t
                };
                assert_eq!(
                    bits(atan_series(z)),
                    bits(atan_series_full(z)),
                    "atan {y} {x}"
                );
            }
            let angle = X87Dd::from_f64(f64::from(y));
            if angle.hi.abs() < 1e6 {
                let n = (angle.hi / std::f64::consts::FRAC_PI_2).round_ties_even() as i64;
                let r = angle.sub(X87Dd::from_f64(n as f64).mul(X87_PI_2));
                let (s1, c1) = sin_cos_small(r);
                let (s2, c2) = sin_cos_full(r);
                assert_eq!((bits(s1), bits(c1)), (bits(s2), bits(c2)), "sin/cos {y}");
            }
        }
    }
}

#[cfg(test)]
mod memo_tests {
    use super::*;

    fn same(a: X87Dd, b: X87Dd) -> bool {
        a.hi.to_bits() == b.hi.to_bits() && a.lo.to_bits() == b.lo.to_bits()
    }

    /// Remembered sines, cosines and arctangents are bit for bit those
    /// computed afresh, on first sight, on a hit and after a slot was
    /// taken by another key.
    #[test]
    fn remembered_trig_matches_computing_it_again() {
        let mut angles: Vec<f32> = (-4000..4000).map(|i| i as f32 * 0.001_7).collect();
        angles.extend([
            0.0,
            -0.0,
            1e-30,
            -1e-30,
            std::f32::consts::PI,
            -std::f32::consts::PI,
            100.0,
            f32::NAN,
        ]);
        for pass in 0..3 {
            for &a in &angles {
                let fresh = sin_cos_of(X87Dd::from_f64(f64::from(a)));
                let kept = sin_cos_dd(a);
                assert!(
                    same(fresh.0, kept.0) && same(fresh.1, kept.1),
                    "sin/cos {a} pass {pass}"
                );
            }
            for (i, &y) in angles.iter().enumerate().step_by(7) {
                let x = angles[(i * 13 + 5) % angles.len()];
                assert!(same(atan2_dd(y, x), x87_atan2_dd(y, x)), "atan2 {y} {x}");
            }
        }
    }
}

#[cfg(test)]
mod approx_tests {
    use super::*;

    /// A deterministic spread of `f32` bit patterns over every exponent.
    fn spread(n: usize, seed: u64) -> Vec<f32> {
        let mut state = seed;
        (0..n)
            .map(|_| {
                state ^= state << 13;
                state ^= state >> 7;
                state ^= state << 17;
                f32::from_bits(state as u32)
            })
            .collect()
    }

    fn angles() -> Vec<f32> {
        let n = crate::env::var("OXIDE_HOUR_SERIES_SAMPLES")
            .ok()
            .and_then(|v| v.parse().ok())
            .unwrap_or(300_000);
        let mut values = spread(n, 0x9e37_79b9_7f4a_7c15);
        // Game angles: orientations within a few turns, densely, and every
        // bit pattern around pi/4.
        values.extend((-400_000..400_000).map(|i| i as f32 * 0.000_031_4));
        values.extend((0..200_000).map(|i| f32::from_bits(0x3f49_0fdb - 100_000 + i)));
        values.extend([
            0.0,
            -0.0,
            f32::MIN_POSITIVE,
            1e-30,
            std::f32::consts::FRAC_PI_2,
            -std::f32::consts::FRAC_PI_2,
            std::f32::consts::PI,
            1_048_576.0,
            1_048_577.0,
            f32::INFINITY,
            f32::NAN,
        ]);
        values
    }

    /// 2^-48, the error bound the margin is built on.
    const BOUND: f64 = 1.0 / 281_474_976_710_656.0;

    fn rel(approx: f64, exact: X87Dd) -> f64 {
        ((approx - exact.hi) - exact.lo).abs() / exact.hi.abs()
    }

    /// Wherever the `f64` evaluation decides the rounding, it is the
    /// series' rounding, and its error stays inside the bound.
    #[test]
    fn decided_sines_and_cosines_round_as_the_series_does() {
        let (mut decided, mut total) = (0usize, 0usize);
        for a in angles() {
            let exact = sin_cos_of(X87Dd::from_f64(f64::from(a)));
            let want = (
                x87_round_to_f32(exact.0.hi, exact.0.lo).to_bits(),
                x87_round_to_f32(exact.1.hi, exact.1.lo).to_bits(),
            );
            let got = x87_sin_cos(a);
            assert_eq!((got.0.to_bits(), got.1.to_bits()), want, "sin/cos {a}");
            assert_eq!(x87_sin(a).to_bits(), want.0, "sin {a}");
            assert_eq!(x87_cos(a).to_bits(), want.1, "cos {a}");
            if let Some((s, c)) = sin_cos_approx(a) {
                total += 1;
                assert!(rel(s, exact.0) < BOUND, "sin error {a}");
                assert!(rel(c, exact.1) < BOUND, "cos error {a}");
                if let (Some(ds), Some(dc)) = (decided_f32(s), decided_f32(c)) {
                    decided += 1;
                    assert_eq!((ds.to_bits(), dc.to_bits()), want, "decided {a}");
                }
            }
        }
        assert!(decided * 100 > total * 99, "{decided} of {total} decided");
    }

    #[test]
    fn decided_arctangents_round_as_the_series_does() {
        let values = angles();
        let (mut decided, mut total) = (0usize, 0usize);
        for (i, &y) in values.iter().enumerate() {
            for x in [
                values[(i * 7919 + 3) % values.len()],
                values[(i * 104_729 + 11) % values.len()],
            ] {
                let exact = atan2_dd(y, x);
                let rounded = exact.round_to_x87();
                let want = x87_round_to_f32(rounded.hi, rounded.lo).to_bits();
                assert_eq!(x87_atan2(y, x).to_bits(), want, "atan2 {y} {x}");
                if let Some(v) = atan2_approx(y, x) {
                    total += 1;
                    assert!(rel(v, exact) < BOUND, "error {y} {x}");
                    if let Some(d) = decided_f32(v) {
                        decided += 1;
                        assert_eq!(d.to_bits(), want, "decided {y} {x}");
                    }
                }
            }
        }
        // Random bit patterns give many ratios whose arctangent is below
        // the normal `f32` range, which the series rounds.
        assert!(decided * 10 > total * 9, "{decided} of {total} decided");
    }

    /// `x87_atan2_diff`, decided or not, is the series' arctangent at its
    /// 64-bit rounding minus the angle, rounded once: for angles that
    /// cancel it to a few bits, random ones and zeros.
    #[test]
    fn decided_arctangent_differences_round_as_the_series_does() {
        let values = angles();
        let same = |x: f32, y: f32| x.to_bits() == y.to_bits() || (x.is_nan() && y.is_nan());
        let (mut decided, mut total) = (0usize, 0usize);
        for (i, &y) in values.iter().enumerate().step_by(2) {
            let x = values[(i * 7919 + 3) % values.len()];
            let atan = atan2_dd(y, x).round_to_x87();
            let near = atan.hi as f32;
            for angle in [
                near,
                f32::from_bits(near.to_bits() ^ 1),
                f32::from_bits(near.to_bits().wrapping_add(37)),
                f32::from_bits(near.to_bits().wrapping_sub(4096)),
                values[(i * 104_729 + 11) % values.len()],
                0.0,
                -0.0,
            ] {
                let diff = atan.sub(X87Dd::from_f64(f64::from(angle)));
                let want = x87_round_to_f32(diff.hi, diff.lo);
                let got = x87_atan2_diff(y, x, angle);
                assert!(same(got, want), "atan2 {y} {x} - {angle}: {got} {want}");
                if let Some(a) = atan2_approx(y, x) {
                    total += 1;
                    let d = a - f64::from(angle);
                    if decided_within(d, (a.abs() + d.abs()) * APPROX_MARGIN).is_some() {
                        decided += 1;
                    }
                }
            }
        }
        // Four of the seven angles cancel to a few bits, which the series
        // rounds; the others are nearly all decided.
        assert!(decided * 5 > total * 2, "{decided} of {total} decided");
    }

    /// The lazy extended products are [`x87_mul_ext`] of the extended
    /// sine and cosine, decided or not, on a memo hit or not.
    #[test]
    fn extended_products_match_the_series() {
        let values = angles();
        for (i, &a) in values.iter().enumerate().step_by(3) {
            let (sin, cos) = sin_cos_of(X87Dd::from_f64(f64::from(a)));
            let (sin, cos) = (sin.round_to_x87(), cos.round_to_x87());
            let lazy = X87SinCosExt::new(a);
            // NaN payloads are the compiler's to choose (it may swap the
            // operands of a product), so a NaN need only stay a NaN.
            let same = |x: f32, y: f32| x.to_bits() == y.to_bits() || (x.is_nan() && y.is_nan());
            for v in [values[(i * 31 + 7) % values.len()], 1.0, -37.5, 0.0, 1e-30] {
                let (ls, es) = (lazy.mul_sin(v), x87_mul_ext(v, sin));
                assert!(same(ls, es), "sin {a} * {v}: {ls} {es}");
                let (lc, ec) = (lazy.mul_cos(v), x87_mul_ext(v, cos));
                assert!(same(lc, ec), "cos {a} * {v}: {lc} {ec}");
            }
            if i % 2 == 0 {
                // Remember it, so the next look at this angle is a hit.
                let _ = sin_cos_dd(a);
                let held = X87SinCosExt::new(a);
                assert_eq!(held.mul_sin(3.0).to_bits(), x87_mul_ext(3.0, sin).to_bits());
            }
        }
    }

    /// A value a hair from a rounding boundary is left to the series.
    #[test]
    fn a_value_near_a_rounding_boundary_is_not_decided() {
        let one = 1.0f64;
        let half_ulp = f64::from(f32::EPSILON) / 2.0;
        assert_eq!(decided_f32(one), Some(1.0));
        assert_eq!(decided_f32(one + half_ulp), None);
        assert_eq!(decided_f32(one + half_ulp * (1.0 + 1e-9)), None);
        assert_eq!(decided_f32(one + half_ulp * 1.5), Some(1.0 + f32::EPSILON));
        assert_eq!(decided_f32(0.0), None);
        assert_eq!(decided_f32(f64::NAN), None);
    }
}
