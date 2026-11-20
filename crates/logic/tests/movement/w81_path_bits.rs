//! Wave 081: the trig on the 00-03-45 and 05-01-50 last-mile paths.
//!
//! 00-03-45 creates its third Stinger Site from the base-defense ring
//! angle `BE8FB95E`; 05-01-50's worker 433 turns toward a point 1000
//! units off the angle `4015AC23`.  The x87 instruction values are the
//! hardware's: they pin the extended-result product rather than a
//! stored-`Real` one.

use oxide_hour_core::fast_math::{x87_cos, x87_sin};

#[test]
fn the_base_defense_ring_angle_uses_the_x87_instructions() {
    let angle = f32::from_bits(0xBE8F_B95E);
    assert_eq!(x87_sin(angle).to_bits(), 0xBE8D_D80E);
    assert_eq!(x87_cos(angle).to_bits(), 0x3F75_FAD6);
}

#[test]
fn towards_angle_keeps_the_extended_sin_cos_product() {
    // 05-01-50 object 433, frame 931: goal 4015AC23, position
    // 446D29EA 445EA7E2.  `Cos`/`Sin` are inlined with their 64-bit
    // result, so `Cos(angle) * 1000` rounds the extended product once.
    let desired = oxide_hour_logic::ai::locomotion::towards_angle_desired(
        f32::from_bits(0x4015_AC23),
        [f32::from_bits(0x446D_29EA), f32::from_bits(0x445E_A7E2)],
    );
    assert_eq!(desired[0].to_bits(), 0x437E_1354);
    assert_eq!(desired[1].to_bits(), 0x44C9_4142);
}

#[test]
fn legs_angle_coefficient_uses_the_reciprocal_multiply() {
    // 00-31-22 object 889, frame 1301: rel BEFF6C7A.  `rel / (pi/4)`
    // rounds to 3F229B99; the retail binary's reciprocal multiply gives
    // 3F229B98, which then changes the goal speed and the movement.
    let rel = f32::from_bits(0xBEFF_6C7A).abs();
    let quarter_pi = std::f32::consts::PI / 4.0;
    assert_eq!((rel * (1.0 / quarter_pi)).to_bits(), 0x3F22_9B98);
    assert_eq!((rel / quarter_pi).to_bits(), 0x3F22_9B99);
}
