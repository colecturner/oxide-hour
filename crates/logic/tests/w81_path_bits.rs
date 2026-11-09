//! Wave 081: the trig on the 00-03-45 and 05-01-50 last-mile paths.
//!
//! 00-03-45 creates its third Stinger Site from the base-defense ring
//! angle `BE8FB95E`; 05-01-50's worker 433 turns toward a point 1000
//! units off the angle `4015AC23`.  The x87 instruction values are the
//! hardware's: they pin the extended-result product rather than a
//! stored-`Real` one.

use iron_dunes_core::fast_math::{x87_cos, x87_sin};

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
    let desired = iron_dunes_logic::ai::locomotion::towards_angle_desired(
        f32::from_bits(0x4015_AC23),
        [f32::from_bits(0x446D_29EA), f32::from_bits(0x445E_A7E2)],
    );
    assert_eq!(desired[0].to_bits(), 0x437E_1354);
    assert_eq!(desired[1].to_bits(), 0x44C9_4142);
}
