// Wave 064: `Locomotor::locoUpdate_moveTowardsAngle` builds its turn goal
// with the retail build's x87 arithmetic
// (`reference/ea-Locomotor.cpp:871-921`): `Cos`/`Sin` are the x87
// `fcos`/`fsin` (`reference/ea-wwmath.h:345-380`), and
// `desiredPos.x += Cos(goalAngle) * 1000.0f` evaluates the multiply-add in
// extended precision and rounds once on the store. The 1,000-unit desired
// point and the `atan2` back to an angle round the turn differently in the
// last bits, and the Golden replay depends on both details.
//
// Two vectors from the Golden replay, at frame 399 (the orientation the
// start-of-frame-400 transform CRC hashes):
//
// - object 200: `pos = (450DE5E1, 457D4CD1)`, `orientation = 3FDB9692`,
//   `goalAngle = 3FDB968B`. x87 `fcos` differs from `cosf` by one ULP
//   here; with the single-rounded multiply-add the round trip stores
//   `3FDB968A`, which is the retail orientation. `cosf` gives `3FDB968C`
//   and the frame-400 object CRC missed (`9F05CFB0` instead of
//   `3805CF70`).
// - object 209: `pos = (44EB1584, 43E46452)`, `orientation = 3FF556FF`,
//   `goalAngle = 3FF556FA`. The multiply-add store matters: rounded once
//   it stores `3FF556FA`, the retail orientation; the two-rounding f32
//   form stores `3FF556F9` and the frame-400 object CRC missed
//   (`CD288F2D` instead of `2E288F2D`).
use oxide_hour_logic::art::sin_cos_x87;
use oxide_hour_map::map_object::normalize_angle;

/// The `move_towards_angle` + `rotateObjAroundLocoPivot` round trip for a
/// given 1,000-unit desired point and object position.
fn round_trip(pos: [f32; 2], orientation: f32, desired: [f32; 2]) -> f32 {
    let desired_angle = f64::from(desired[1] - pos[1]).atan2(f64::from(desired[0] - pos[0])) as f32;
    let amount = normalize_angle(desired_angle - orientation).unwrap();
    normalize_angle(orientation + amount).unwrap()
}

/// `desiredPos.x += Cos(goalAngle) * 1000.0f` as x87 evaluates it (the
/// multiply-add rounds once on the store), and the same expression with
/// the two f32 roundings.
fn desired_points(pos: [f32; 2], sin: f32, cos: f32) -> ([f32; 2], [f32; 2]) {
    let once = [
        (f64::from(pos[0]) + f64::from(cos) * 1000.0) as f32,
        (f64::from(pos[1]) + f64::from(sin) * 1000.0) as f32,
    ];
    let twice = [pos[0] + cos * 1000.0, pos[1] + sin * 1000.0];
    (once, twice)
}

#[test]
fn object_200s_turn_uses_x87_fcos() {
    let pos = [f32::from_bits(0x450D_E5E1), f32::from_bits(0x457D_4CD1)];
    let orientation = f32::from_bits(0x3FDB_9692);
    let goal_angle = f32::from_bits(0x3FDB_968B);
    let (sin, cos) = sin_cos_x87(goal_angle);
    let (once, _) = desired_points(pos, sin, cos);
    assert_eq!(
        round_trip(pos, orientation, once).to_bits(),
        0x3FDB_968A,
        "the retail frame-400 orientation"
    );
    // The x87 `fcos` is the one that differs here; the `fsin` agrees.
    assert_eq!(cos.to_bits(), 0xBE13_B12E);
    // The library `cosf`/`sinf` at run time: a release build would
    // otherwise fold the literal at compile time with a different result.
    let runtime_angle = std::hint::black_box(goal_angle);
    assert_eq!(runtime_angle.cos().to_bits(), 0xBE13_B12F);
    assert_eq!(sin, runtime_angle.sin());
    // `cosf` instead of `fcos` rounds the turn two units higher.
    let f32_cos = runtime_angle.cos();
    let (_, twice) = desired_points(pos, runtime_angle.sin(), f32_cos);
    assert_eq!(
        round_trip(pos, orientation, twice).to_bits(),
        0x3FDB_968C,
        "the cosf/sinf pair and two roundings"
    );
}

#[test]
fn object_209s_turn_uses_the_single_rounded_multiply_add() {
    let pos = [f32::from_bits(0x44EB_1584), f32::from_bits(0x43E4_6452)];
    let orientation = f32::from_bits(0x3FF5_56FF);
    let goal_angle = f32::from_bits(0x3FF5_56FA);
    let (sin, cos) = sin_cos_x87(goal_angle);
    let (once, twice) = desired_points(pos, sin, cos);
    assert_eq!(
        round_trip(pos, orientation, once).to_bits(),
        0x3FF5_56FA,
        "the retail frame-400 orientation"
    );
    assert_eq!(
        round_trip(pos, orientation, twice).to_bits(),
        0x3FF5_56F9,
        "the two-rounding f32 form"
    );
}

#[test]
fn orientation_rotation_uses_the_same_x87_pair() {
    // `Thing::getUnitDirectionVector2D` and `Thing::setOrientation` use the
    // same `Cos`/`Sin` (`reference/ea-Thing.cpp:100-112,222-235`).
    let angle = f32::from_bits(0x3FDB_968B);
    let (sin, cos) = sin_cos_x87(angle);
    let rotation = oxide_hour_logic::art::orientation_rotation(angle);
    assert_eq!(rotation[0][0].to_bits(), cos.to_bits());
    assert_eq!(rotation[0][1].to_bits(), (-sin).to_bits());
    assert_eq!(rotation[1][0].to_bits(), sin.to_bits());
    assert_eq!(rotation[1][1].to_bits(), cos.to_bits());
}
