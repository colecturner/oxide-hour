//! Wave 066: the wheeled pivot's `amount` subtracts the `Real` orientation
//! from the CRT `atan2` return before rounding once, matching the retail
//! oracle's frame-90 value `3C508469`.

#[test]
fn the_frame_90_pivot_amount_rounds_the_atan2_difference_once() {
    use iron_dunes_logic::ai::locomotion::atan2_raw;

    let dx = f32::from_bits(0xC229_2F80); // goal.x - turnPos.x
    let dy = f32::from_bits(0x4234_A120); // goal.y - turnPos.y
    let angle = f32::from_bits(0x4013_E394);

    let raw = atan2_raw(dy, dx);
    let amount = (raw - f64::from(angle)) as f32;
    assert_eq!(amount.to_bits(), 0x3C50_8469);

    // Rounding the atan2 to `Real` first is the old two-step behaviour and
    // moves the amount by 105 ULP.
    let rounded = raw as f32;
    let two_step = (f64::from(rounded) - f64::from(angle)) as f32;
    assert_eq!(two_step.to_bits(), 0x3C50_8400);
}
