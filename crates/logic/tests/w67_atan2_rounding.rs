//! Wave 067: the x87 `fsub` behind `stdAngleDiff` rounds the exact
//! `atan2 - angle` difference once, not the f64 subtraction and then f32.

#[test]
fn the_oracle_amounts_are_single_rounded() {
    use iron_dunes_logic::ai::locomotion::atan2_diff;

    // Kana pivot oracle, frame 90 object 323.
    let dy = f32::from_bits(0x4234_A120);
    let dx = f32::from_bits(0xC229_2F80);
    let angle = f32::from_bits(0x4013_E394);
    assert_eq!(atan2_diff(dy, dx, angle).to_bits(), 0x3C50_8469);

    // Golden angle oracle, frame 100 object 198 (non-pivot branch).
    let dy = f32::from_bits(0xC470_BE5E);
    let dx = f32::from_bits(0x4386_CBD8);
    let angle = f32::from_bits(0xBFA6_1DEC);
    assert_eq!(atan2_diff(dy, dx, angle).to_bits(), 0xB820_B380);
}
