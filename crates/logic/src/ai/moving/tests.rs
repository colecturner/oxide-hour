use super::missile_lead;

#[test]
fn a_missile_lead_rounds_each_step_to_single_precision() {
    // Replay 12-11-35, missile 602 at frame 5730: retail leads
    // 41B303A9; the double expression would give 41B303AA.
    let lead = missile_lead(
        f32::from_bits(0x4345_4409),
        f32::from_bits(0x3FB5_04C9),
        f32::from_bits(0x40C7_7979),
    );
    assert_eq!(lead.to_bits(), 0x41B3_03A9);
}
