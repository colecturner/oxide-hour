// The vertical interpolation in `ground_normal_sampled` is the original's
// left-associative `f32` expression.  The retired implementation evaluated
// its left factor in `f64`, which differs in the last bit for some heights;
// the public function must produce the exact f32 form.
use iron_dunes_core::fast_math::{fast_float2long_round, fast_float_floor, inv_sqrt};
use iron_dunes_map::height_map::{WorldHeightMap, MAP_HEIGHT_SCALE};
use iron_dunes_map::map_object::MAP_XY_FACTOR;
use iron_dunes_map::terrain_logic::ground_normal_sampled;

fn sampled(map: &WorldHeightMap, x: f32, y: f32, mixed_f64_up: bool) -> [f32; 3] {
    const UP: [f32; 3] = [0.0, 0.0, 1.0];
    let inv = 1.0 / MAP_XY_FACTOR;
    let (xdiv, ydiv) = (x * inv, y * inv);
    let (ixf, iyf) = (fast_float_floor(xdiv), fast_float_floor(ydiv));
    let (fx, fy) = (xdiv - ixf, ydiv - iyf);
    let ix = fast_float2long_round(ixf).wrapping_add(map.border_size);
    let iy = fast_float2long_round(iyf).wrapping_add(map.border_size);
    if ix > map.width - 3 || iy > map.height - 3 || iy < 1 || ix < 1 {
        return UP;
    }
    let d = |dx: i32, dy: i32| f32::from(map.get_height(ix + dx, iy + dy));
    let (d0, d1, d2, d3) = (d(0, 0), d(1, 0), d(1, 1), d(0, 1));
    let (d4, d5, d6, d7) = (d(0, -1), d(1, -1), d(2, 0), d(2, 1));
    let (d8, d9, d11) = (d(1, 2), d(0, 2), d(-1, 0));
    let (x0, x1, x2, x3) = (d1 - d11, d6 - d0, d7 - d3, d6 - d0);
    let (y0, y1, y2, y3) = (d3 - d4, d2 - d5, d8 - d1, d9 - d0);
    let across = |a: f32, b: f32| a * (1.0 - fx) + fx * b;
    let up = |left: f32, right: f32| {
        if mixed_f64_up {
            (f64::from(left) * (1.0 - f64::from(fy)) + f64::from(fy * right)) as f32
        } else {
            left * (1.0 - fy) + fy * right
        }
    };
    let delta_x = up(across(x0, x3), across(x1, x2));
    let delta_y = up(across(y0, y3), across(y1, y2));
    let run = 2.0 * MAP_XY_FACTOR / MAP_HEIGHT_SCALE;
    let cross = [-run * delta_x, -run * delta_y, run * run];
    let length2 = cross[0] * cross[0] + cross[1] * cross[1] + cross[2] * cross[2];
    let oolen = inv_sqrt(length2);
    cross.map(|c| c * oolen)
}

fn sloped_map() -> WorldHeightMap {
    let mut data = vec![0u8; 41 * 41];
    for y in 0..41 {
        for x in 0..41 {
            data[(y * 41 + x) as usize] = ((x * 97 + y * 53 + x * y * 3) % 251) as u8;
        }
    }
    WorldHeightMap {
        width: 41,
        height: 41,
        data,
        boundaries: vec![(40, 40)],
        ..WorldHeightMap::default()
    }
}

#[test]
fn the_vertical_interpolation_is_the_f32_expression() {
    let map = sloped_map();
    let mut differs_from_the_mixed_f64_form = false;
    for i in 0..200_000u32 {
        let x = ((i.wrapping_mul(37).wrapping_add(11)) % 4000) as f32 * 0.1 + 0.05;
        let y = ((i.wrapping_mul(91).wrapping_add(7)) % 4000) as f32 * 0.1 + 0.05;
        let actual = ground_normal_sampled(&map, x, y, |x, y| map.get_height(x, y));
        let f32_form = sampled(&map, x, y, false);
        let mixed_form = sampled(&map, x, y, true);
        assert_eq!(
            actual.map(f32::to_bits),
            f32_form.map(f32::to_bits),
            "the f32 expression at ({x}, {y})"
        );
        if f32_form.map(f32::to_bits) != mixed_form.map(f32::to_bits) {
            differs_from_the_mixed_f64_form = true;
            break;
        }
    }
    assert!(
        differs_from_the_mixed_f64_form,
        "this map does not distinguish the two interpolations"
    );
}
