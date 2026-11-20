//! Wave 063: the C runtime `Sin`/`Cos` values that the reference trace uses
//! for an object's facing, including the Kana dozer's `0x4005D788`.
use iron_dunes_logic::art::sin_cos_x87;

#[test]
fn sin_cos_x87_matches_the_dozer_facing() {
    // The x87 `fsin`/`fcos` of orientation 0x4005D788, the angle object 323
    // holds after frame 82 in the Kana replay (also the `(float)sin/cos`
    // result).
    let (sin, cos) = sin_cos_x87(f32::from_bits(0x4005_D788));
    assert_eq!(sin.to_bits(), 0x3F5E_19A4);
    assert_eq!(cos.to_bits(), 0xBEFE_9E15);
}

#[test]
fn sin_cos_x87_matches_the_static_transform_angles() {
    let cases = [
        (0x0000_0000, 0x0000_0000, 0x3F80_0000),
        (0x3EC4_9809, 0x3EBF_CC6F, 0x3F6D_5BEC),
        (0x3F4B_E31E, 0x3F37_018B, 0x3F33_02B7),
        (0xBF49_0FDB, 0xBF35_04F3, 0x3F35_04F3),
        (0xBFFA_3EB0, 0xBF6D_554F, 0xBEBF_ED29),
        (0xC016_CBE4, 0xBF35_04F3, 0xBF35_04F3),
    ];
    for (angle, sin, cos) in cases {
        let (got_sin, got_cos) = sin_cos_x87(f32::from_bits(angle));
        assert_eq!(got_sin.to_bits(), sin, "Sin of {angle:08X}");
        assert_eq!(got_cos.to_bits(), cos, "Cos of {angle:08X}");
    }
}
