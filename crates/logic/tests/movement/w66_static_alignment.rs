//! Frame-100 static-map regressions found against the raw transform oracle:
//! the CRT arc-cosine product form and the signed zeros of the flat-ground
//! normal.

use oxide_hour_logic::terrain::to_angle;
use oxide_hour_map::height_map::WorldHeightMap;
use oxide_hour_map::terrain_logic::ground_normal;

/// The trace build evaluates the CRT's single-precision `acos` as
/// `atan2(sqrt((1 + c) * (1 - c)), c)`. The product form is observable:
/// the floodedplains first bridge's `c = 0x3F5CBD0F` gives `0x3F07F4F6`
/// with it, while `1 - c*c` gives `0x3F07F4F7`; the Kana third bridge
/// keeps the single-precision `0x3F4BE31D` that the double-rounded
/// arc cosine does not produce.
#[test]
fn bridge_to_angle_uses_the_crt_acos_product_form() {
    let f = |bits| f32::from_bits(bits);
    assert_eq!(
        to_angle([f(0x4366_2B90), f(0x4307_31F8)]).to_bits(),
        0x3F07_F4F6,
        "floodedplains first bridge"
    );
    assert_eq!(
        to_angle([f(0x4327_D648), f(0x432B_9544)]).to_bits(),
        0x3F4B_E31D,
        "Kana third bridge"
    );
    assert_eq!(
        to_angle([
            f(0x44BD_C06C) - f(0x44A0_17E7),
            f(0x4520_2027) - f(0x452B_A535),
        ])
        .to_bits(),
        0xBF29_1379,
        "floodedplains second bridge"
    );
}

/// A flat height map's smoothed cross product is `(-run * 0, -run * 0,
/// run * run)`: the literal zero terms in the original's cross product
/// fold to negative zero on the x and y axes. The GLATraps' frame-100
/// matrices need `-0.0` for `m02`, `m12` and `m20`, and `+0.0` for `m21`.
#[test]
fn flat_ground_normal_keeps_the_retail_signed_zeros() {
    let map = WorldHeightMap {
        width: 200,
        height: 200,
        data: vec![50; 40_000],
        border_size: 1,
        ..WorldHeightMap::default()
    };
    let normal = ground_normal(Some(&map), 1000.0, 1500.0);
    assert_eq!(
        normal.map(f32::to_bits),
        [0x8000_0000, 0x8000_0000, 0x3F7F_FFFF]
    );
}
