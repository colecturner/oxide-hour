//! Deterministic x87 transcendental bits, shared by every host.
//!
//! The retail engine uses x87 `FSIN`/`FCOS`/`FPATAN` (64-bit significand)
//! and rounds their results to `Real`; these cases come from the oracle's
//! raw-bit logs and the bridge angle in `w61_transform_crc`.

use iron_dunes_core::fast_math::{x87_acos, x87_atan2, x87_atan2_diff, x87_sin, x87_sin_cos};

#[test]
fn towards_angle_sin_cos_matches_the_golden_oracle() {
    let cases = [
        // Golden frame 480, object 209.
        (0x3FF5_56E2, 0x3F70_D5F5, 0xBEAD_9949),
        // Golden frame 480, object 210.
        (0x3E0E_EE95, 0x3E0E_77E2, 0x3F7D_829D),
    ];
    for (angle, sin, cos) in cases {
        let (got_sin, got_cos) = x87_sin_cos(f32::from_bits(angle));
        assert_eq!(got_sin.to_bits(), sin, "sin of {angle:08X}");
        assert_eq!(got_cos.to_bits(), cos, "cos of {angle:08X}");
    }
}

#[test]
fn atan2_differences_match_the_oracle_amounts() {
    // Kana pivot oracle, frame 90 object 323.
    assert_eq!(
        x87_atan2_diff(
            f32::from_bits(0x4234_A120),
            f32::from_bits(0xC229_2F80),
            f32::from_bits(0x4013_E394),
        )
        .to_bits(),
        0x3C50_8469
    );
    // Golden frame 100 object 198.
    assert_eq!(
        x87_atan2_diff(
            f32::from_bits(0xC470_BE5E),
            f32::from_bits(0x4386_CBD8),
            f32::from_bits(0xBFA6_1DEC),
        )
        .to_bits(),
        0xB820_B380
    );
    // Golden frame 480 object 210's exact-midpoint amount.  The x87
    // `fpatan` residual puts it one below the tie-to-even `30268B24`; a
    // host `f64` atan2 cannot see the difference.
    let dx = f32::from_bits(0x4596_95EB) - f32::from_bits(0x456F_4772);
    let dy = f32::from_bits(0x4536_AFAD) - f32::from_bits(0x452D_FD9C);
    assert_eq!(
        x87_atan2_diff(dy, dx, f32::from_bits(0x3E0E_EE91)).to_bits(),
        0x3026_8B23
    );
}

#[test]
fn atan2_quadrants_match_the_x87_instruction() {
    // All four quadrants, and exactly on the axes.
    assert_eq!(x87_atan2(1.0, 1.0).to_bits(), 0x3F49_0FDB);
    assert_eq!(x87_atan2(1.0, -1.0).to_bits(), 0x4016_CBE4);
    assert_eq!(x87_atan2(-1.0, -1.0).to_bits(), 0xC016_CBE4);
    assert_eq!(x87_atan2(-1.0, 1.0).to_bits(), 0xBF49_0FDB);
    assert_eq!(x87_atan2(1.0, 0.0).to_bits(), 0x3FC9_0FDB);
    assert_eq!(x87_atan2(-1.0, 0.0).to_bits(), 0xBFC9_0FDB);
    assert_eq!(x87_atan2(0.0, 1.0).to_bits(), 0x0000_0000);
}

#[test]
fn sine_and_atan2_keep_the_signed_zero() {
    let (sin, cos) = x87_sin_cos(-0.0);
    assert_eq!(sin.to_bits(), 0x8000_0000);
    assert_eq!(cos.to_bits(), 0x3F80_0000);
    assert_eq!(x87_sin(-0.0).to_bits(), 0x8000_0000);
    // IEEE `atan2`: the sign of a zero y is observable.
    assert_eq!(x87_atan2(-0.0, 1.0).to_bits(), 0x8000_0000);
    assert_eq!(x87_atan2(-0.0, -1.0).to_bits(), 0xC049_0FDB);
    assert_eq!(x87_atan2(0.0, -1.0).to_bits(), 0x4049_0FDB);
    assert_eq!(x87_atan2(-0.0, -0.0).to_bits(), 0xC049_0FDB);
}

#[test]
fn fast_acos_cases_are_host_independent() {
    // Each value's deterministic result differs from this host's `f64
    // acos` rounded to `f32`, so a return to the host libm fails here.
    let cases = [
        (0xBEAA_F286, 0x3FF4_A2AF),
        (0xBF1C_67B0, 0x400E_989F),
        (0xBF30_E29F, 0x4015_59DC),
        (0xBE9F_5458, 0x3FF1_9122),
        (0xBEDF_DC06, 0x4001_7DDF),
        (0xBF42_5FDC, 0x401B_B631),
        (0xBE9E_AE3C, 0x3FF1_6572),
        (0xBF4A_DDA0, 0x401F_141C),
    ];
    for (value, expected) in cases {
        assert_eq!(
            x87_acos(f32::from_bits(value)).to_bits(),
            expected,
            "acos of {value:08X}"
        );
    }
}

#[test]
fn the_bridge_angle_is_host_independent() {
    let angle = iron_dunes_logic::terrain::to_angle([
        f32::from_bits(0x4327_D648),
        f32::from_bits(0x432B_9544),
    ]);
    assert_eq!(angle.to_bits(), 0x3F4B_E31D);
}

#[test]
fn treads_angle_coefficient_matches_the_1160_oracle() {
    // 00-31-22 object 862 frame 1160: `rel / (pi/4)` gives 3F79AA2B, while
    // the retail build's reciprocal multiply gives 3F79AA2A.
    let rel = f32::from_bits(0x3F44_1612).abs();
    let quarter_pi = std::f32::consts::PI / 4.0;
    assert_eq!((rel * (1.0 / quarter_pi)).to_bits(), 0x3F79_AA2A);
}
