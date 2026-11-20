//! Wave 067: the far point `locoUpdate_moveTowardsAngle` builds uses the
//! extended `Cos`/`Sin` results and two `Real` roundings.

#[test]
fn the_oracle_desired_points_match() {
    use iron_dunes_logic::ai::locomotion::towards_angle_desired;

    let cases = [
        // goal, pos x/y, desired x/y
        (
            0xBFA6_203F,
            [0x4502_58D8, 0x43DD_425B],
            [0x4513_31D2, 0xC402_1DC0],
        ),
        (
            0x402F_3823,
            [0x4566_71C0, 0x4531_1674],
            [0x452C_F881, 0x4549_A4FA],
        ),
        (
            0x3FF5_56FA,
            [0x44EB_1584, 0x43E4_6452],
            [0x44C0_B382, 0x44AE_B185],
        ),
        (
            0xBF4A_6D9A,
            [0x4501_7541, 0x43EA_E291],
            [0x452D_6A6C, 0xC371_19AA],
        ),
    ];
    for (goal, pos, desired) in cases {
        let point = towards_angle_desired(
            f32::from_bits(goal),
            [f32::from_bits(pos[0]), f32::from_bits(pos[1])],
        );
        assert_eq!(
            [point[0].to_bits(), point[1].to_bits()],
            desired,
            "goal {goal:08X}"
        );
    }
}
