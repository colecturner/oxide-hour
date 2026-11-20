//! The climbing locomotor's turn arithmetic, pinned to 00-03-45's Colonel
//! Burton (object 6758), whose climb went one force ulp off retail on
//! frame 18713 and drifted until its position split on frame 19796.

use oxide_hour_logic::ai::locomotion::{climb_angle_coefficient, climb_turn};

#[test]
fn the_climb_turn_rounds_the_angle_difference_once() {
    // Frame 18713: orientation BFDC33AE, goal offset dy C30B1EE0 dx
    // C3090CF0. Subtracting from the stored `Real` atan2 rounds twice and
    // gives BF20DCFC; retail subtracts from the extended FPATAN value and
    // gets BF20DCFB, the angle its force (BD094027 BDB6E3C5) follows from.
    let (desired, rel) = climb_turn(
        f32::from_bits(0xC30B_1EE0),
        f32::from_bits(0xC309_0CF0),
        f32::from_bits(0xBFDC_33AE),
    )
    .unwrap();
    assert_eq!(rel.to_bits(), 0xBF20_DCFB);
    let double_rounded =
        oxide_hour_map::map_object::normalize_angle(desired - f32::from_bits(0xBFDC_33AE)).unwrap();
    assert_eq!(double_rounded.to_bits(), 0xBF20_DCFC);
}

#[test]
fn the_climb_angle_coefficient_uses_the_reciprocal_multiply() {
    // Frame 18714: rel BED66A7A. Dividing by pi/4 gives 3F08805D; retail
    // multiplies by the rounded reciprocal 1.2732395 and gets 3F08805C.
    let rel = f32::from_bits(0xBED6_6A7A);
    assert_eq!(climb_angle_coefficient(rel).to_bits(), 0x3F08_805C);
    assert_eq!(
        (rel.abs() / (std::f32::consts::PI / 4.0)).to_bits(),
        0x3F08_805D
    );
}
