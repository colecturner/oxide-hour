//! Frame-100 static-map regressions found against the Kana/Arctic Arena
//! retail traces: the height-map interpolation's accumulation order and
//! the signed zero of a map object's rotation at angle `-0.0`.

use oxide_hour_logic::art::orientation_rotation;
use oxide_hour_logic::game_logic::map_object_rotation;
use oxide_hour_logic::terrain::to_angle;
use oxide_hour_map::height_map::WorldHeightMap;
use oxide_hour_map::terrain_logic::ground_height_sampled;

/// The tree at retail object 755 (`floodedplains.map`, frame 100): the
/// sample's four heights and fractions make the two f32 accumulation
/// orders differ by one ULP.  Retail's CRC is 55CF6743, which needs z
/// `0x4240BB79`; adding the triangle's base first (the C++ source order)
/// gives `0x4240BB78`.
#[test]
fn ground_height_accumulates_the_triangle_corrections_before_the_base() {
    const WIDTH: usize = 200;
    const HEIGHT: usize = 100;
    let mut data = vec![0u8; WIDTH * HEIGHT];
    // With the floodedplains border stripped, ground_height_sampled
    // samples (123, 34) as p0, (124, 34) as p1, (124, 35) as p2 and
    // (123, 35) as p3 for these trace coordinates.
    data[34 * WIDTH + 123] = 78; // p0
    data[34 * WIDTH + 124] = 77; // p1
    data[35 * WIDTH + 124] = 76; // p2
    data[35 * WIDTH + 123] = 76; // p3
    let map = WorldHeightMap {
        width: WIDTH as i32,
        height: HEIGHT as i32,
        data,
        ..WorldHeightMap::default()
    };
    let x = f32::from_bits(0x449A_AEEF);
    let y = f32::from_bits(0x43AA_CD53);
    let height = ground_height_sampled(&map, x, y, |x, y| map.get_height(x, y));
    assert_eq!(
        height.to_bits(),
        0x4240_BB79,
        "retail's frame-100 z for TreePalm1 object 755"
    );
}

/// The Kana trace's third bridge and the 00-31-22 trace's second
/// floodedplains bridge pin `Coord2D::toAngle` to the single-precision
/// `atan2(sqrt(1 - c*c), c)` form (both are one ULP below the
/// double-rounded arc cosine).  Kana's bridge is the one the earlier
/// CRC pass used to choose this form; the second floodedplains bridge
/// keeps it from regressing.
#[test]
fn bridge_to_angle_uses_the_retail_single_precision_acos() {
    let f = |bits| f32::from_bits(bits);
    let kana_third = [f(0x4327_D648), f(0x432B_9544)];
    assert_eq!(to_angle(kana_third).to_bits(), 0x3F4B_E31D);

    let floodedplains_second = [
        f(0x44BD_C06C) - f(0x44A0_17E7),
        f(0x4520_2027) - f(0x452B_A535),
    ];
    assert_eq!(to_angle(floodedplains_second).to_bits(), 0xBF29_1379);
}

/// `Thing::setOrientation`'s folded cross products keep `y.x = -Sin`
/// and compute `x.y = +0 - y.x`.  For the map angle `-0.0`, the two
/// `Amb_WinterNatureWindCold` objects in the Dogs of War trace need
/// `[[1, +0], [+0, 1]]`; the shared drawable formula gives `-0` in
/// `x.y`, one ULP of CRC away from retail.
#[test]
fn map_object_rotation_keeps_the_positive_zero_for_a_negative_zero_angle() {
    let negative_zero = map_object_rotation(-0.0);
    assert_eq!(negative_zero[0][1].to_bits(), 0x0000_0000);
    assert_eq!(negative_zero[1][0].to_bits(), 0x0000_0000);

    let positive_zero = map_object_rotation(0.0);
    assert_eq!(positive_zero[0][1].to_bits(), 0x8000_0000);
    assert_eq!(positive_zero[1][0].to_bits(), 0x0000_0000);

    for angle in [0.0, 1.0, -1.779_510_5, 3.0] {
        assert_eq!(map_object_rotation(angle), orientation_rotation(angle));
    }
}
