// `Bridge::getBridgeHeight` (`reference/ea-TerrainLogic.cpp:941-958`) and
// `W3DBridge::getBridgeInfo` (`reference/ea-W3DBridgeBuffer.cpp:363-397`).
//
// A vertical line from z 0 to 1000 meets the bridge's plane through the from
// left, from right and to left corners. `PlaneClass::Compute_Intersection`
// (`WWMath/plane.h:156-181` in the upstream checkout) sets `t` only when the
// line is not parallel to the plane; `getBridgeHeight` ignores its false
// answer, so a vertical bridge reads an uninitialized `t` in the original.
// The port keeps an explicit `Unsupported` stop naming that uninitialized
// fraction; it does not invent a height.
//
// Stock bridge corners offset each end along the horizontal left normal of
// the bridge's direction, so their plane is never vertical; these tests call
// the public `Bridge` API directly to cover the branch.
use oxide_hour_logic::terrain::{Bridge, BridgeInfo};

/// The corner order `getBridgeHeight` uses, with the given corners.
fn bridge(from_left: [f32; 3], from_right: [f32; 3], to_left: [f32; 3]) -> Bridge {
    Bridge::new(
        b"TestBridge".to_vec(),
        BridgeInfo {
            from: [
                from_left[0],
                from_left[1],
                (from_left[2] + from_right[2]) / 2.0,
            ],
            to: [to_left[0], to_left[1], to_left[2]],
            bridge_width: 10.0,
            from_left,
            from_right,
            to_left,
            to_right: to_left,
        },
    )
}

/// A flat bridge's plane is its deck height, and its normal points up.
#[test]
fn a_flat_bridge_returns_its_deck_height_and_up_normal() {
    let bridge = bridge([0.0, 0.0, 10.0], [10.0, 0.0, 10.0], [0.0, 10.0, 10.0]);
    let (height, normal) = bridge.bridge_height_and_normal(5.0, 5.0).unwrap();

    assert_eq!(height, 10.0);
    assert!(normal[0].abs() < 1e-6, "normal {normal:?}");
    assert!(normal[1].abs() < 1e-6, "normal {normal:?}");
    assert!((normal[2] - 1.0).abs() < 1e-6, "normal {normal:?}");
    assert_eq!(bridge.bridge_height(5.0, 5.0).unwrap(), 10.0);
}

/// A bridge sloping from z 10 at the from end to z 20 at the to end meets the
/// line halfway at z 15, with the normalized plane normal.
#[test]
fn a_sloped_bridge_interpolates_along_its_plane() {
    let bridge = bridge([0.0, 0.0, 10.0], [10.0, 0.0, 10.0], [0.0, 10.0, 20.0]);
    let (height, normal) = bridge.bridge_height_and_normal(5.0, 5.0).unwrap();

    assert!((height - 15.0).abs() < 1e-4, "height {height}");
    assert!(normal[0].abs() < 1e-6, "normal {normal:?}");
    assert!((normal[1] + std::f32::consts::FRAC_1_SQRT_2).abs() < 1e-6);
    assert!((normal[2] - std::f32::consts::FRAC_1_SQRT_2).abs() < 1e-6);
}

/// A vertical bridge's plane is parallel to the vertical line. The original's
/// `t` is uninitialized there, so both entry points stop by name instead of
/// inventing a height.
#[test]
fn a_vertical_bridge_stops_on_the_uninitialized_fraction() {
    let bridge = bridge([0.0, 0.0, 0.0], [10.0, 0.0, 0.0], [0.0, 0.0, 10.0]);

    let error = bridge.bridge_height_and_normal(5.0, 5.0).unwrap_err();
    assert_eq!(error.kind(), std::io::ErrorKind::Unsupported);
    assert!(error.to_string().contains("uninitialized"), "error {error}");

    let error = bridge.bridge_height(5.0, 5.0).unwrap_err();
    assert_eq!(error.kind(), std::io::ErrorKind::Unsupported);
    assert!(error.to_string().contains("uninitialized"), "error {error}");
}

/// Collinear corners take `PlaneClass`'s `(0, 0, 1)` fallback, so the line
/// still meets the plane even though the original geometry is degenerate.
#[test]
fn collinear_corners_take_the_up_normal_fallback() {
    let bridge = bridge([3.0, 4.0, 7.0], [3.0, 4.0, 7.0], [3.0, 4.0, 7.0]);
    let (height, normal) = bridge.bridge_height_and_normal(5.0, 5.0).unwrap();

    assert_eq!(height, 0.0);
    assert_eq!(normal, [0.0, 0.0, 1.0]);
}
