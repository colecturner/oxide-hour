// Wave 061: the transforms `Object::crc` hashes for the Kana replay's map
// objects at frame 100. The expected values are the retail-identical
// community trace's `getTransformMatrix()` field CRCs in
// `target/retail-traces/kana/frames/DebugFrame_000100.txt`.
use iron_dunes_formats::ini::XferCrc;
use iron_dunes_logic::art::{orientation_rotation, sin_cos_x87};
use iron_dunes_logic::terrain::to_angle;

fn transform_crc(angle_bits: u32, position_bits: [u32; 3]) -> u32 {
    let rotation = orientation_rotation(f32::from_bits(angle_bits));
    let position = position_bits.map(f32::from_bits);
    let mut crc = XferCrc::new();
    for (row, translation) in rotation.iter().zip(position) {
        for value in row {
            crc.xfer_f32(*value);
        }
        crc.xfer_f32(translation);
    }
    crc.crc()
}

#[test]
fn kana_static_transforms_match_the_retail_trace() {
    // (object id, template, angle bits, position bits, retail transform CRC)
    let objects = [
        (
            11,
            "Amb_UrbanCityAmbientLoop",
            0x0000_0000,
            [1_158_863_044, 1_158_902_486, 1_098_514_432],
            0x91FC_5843,
        ),
        (
            45,
            "RockClusterSmallSnow01",
            0x3EC4_9809,
            [1_162_602_053, 1_131_939_973, 1_092_330_541],
            0xC2C8_1B70,
        ),
        (
            127,
            "SupplyPileSmall",
            0xBFFA_3EB0,
            [1_157_454_114, 1_155_362_433, 1_098_514_432],
            0xE850_C65A,
        ),
        (
            178,
            "SupplyPileSmall",
            0xBFFA_3EB0,
            [1_155_056_668, 1_153_060_161, 1_098_514_432],
            0xDE20_8FC3,
        ),
        (
            300,
            "StanApartment02",
            0xBF45_B2EF,
            [1_159_578_816, 1_152_872_632, 1_098_514_432],
            0xBC5D_143E,
        ),
        (
            328,
            "Nuke_ChinaPowerPlant",
            0xBF49_0FDB,
            [1_142_330_069, 1_151_632_224, 1_098_514_432],
            0x752D_F90F,
        ),
    ];
    for (id, template, angle, position, expected) in objects {
        assert_eq!(
            transform_crc(angle, position),
            expected,
            "object {id} ({template})"
        );
    }
}

#[test]
fn the_bridge_angle_matches_the_retail_bridge() {
    // The third terrain bridge's left edge, `toLeft - fromLeft`, and the
    // angle `Coord2D::toAngle` gives it.
    let angle = to_angle([f32::from_bits(0x4327_D648), f32::from_bits(0x432B_9544)]);
    assert_eq!(angle.to_bits(), 0x3F4B_E31D);
    assert_eq!(
        transform_crc(0x3F4B_E31D, [1_144_687_408, 1_135_865_494, 1_103_609_499]),
        0x74AA_86AD,
        "GenericBridge object 3"
    );
}

#[test]
fn orientation_keeps_the_x87_signed_zeros() {
    // Angle zero: y.x is the unary negation of Sin, so -0.
    let zero = orientation_rotation(0.0);
    assert_eq!(zero[0], [1.0, -0.0, 0.0]);
    assert_eq!(zero[1], [0.0, 1.0, 0.0]);
    assert_eq!(zero[2], [0.0, 0.0, 1.0]);
    assert_eq!(zero[0][1].to_bits(), 0x8000_0000);
    assert_eq!(zero[2][0].to_bits(), 0);
    assert_eq!(zero[2][1].to_bits(), 0);

    // A negative angle: y.z is +0 even though the generic cross product
    // would subtract two zeros into -0.
    let negative = orientation_rotation(-std::f32::consts::FRAC_PI_4);
    assert_eq!(negative[2], [0.0, 0.0, 1.0]);
    assert_eq!(negative[2][0].to_bits(), 0);
    assert_eq!(negative[2][1].to_bits(), 0);
}

/// `x.y` is `+0 - y.x`, so a negative zero angle leaves both off-diagonal
/// terms `+0`. In `18-13-02` player 2's dozer builds war factory 14530 at
/// frame 26802 from a `MSG_DOZER_CONSTRUCT` whose angle is `-0.0`
/// (`DozerAIUpdate::construct` calls `setOrientation(angle)`); retail's
/// transform CRC for it at frame 26803 is `9879F246`, where `-0` at m10
/// gives `98B9F246`.
#[test]
fn a_negative_zero_angle_keeps_both_off_diagonal_zeros_positive() {
    let rotation = orientation_rotation(-0.0);
    assert_eq!(rotation[0][1].to_bits(), 0);
    assert_eq!(rotation[1][0].to_bits(), 0);
    assert_eq!(
        transform_crc(0x8000_0000, [0x44AD_FBD7, 0x441E_7204, 0x4248_0000]),
        0x9879_F246
    );
}

#[test]
fn x87_sin_cos_matches_the_reference_angles() {
    // (angle bits, Sin bits, Cos bits) from the x87 `fsin`/`fcos` values
    // that the Kana trace's build used.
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
