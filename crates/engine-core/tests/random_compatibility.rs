use iron_dunes_core::random::{Random, RandomStreams};

#[test]
fn matches_both_upstream_cpp_oracles() {
    for (line, row) in include_str!("fixtures/rng.txt").lines().enumerate() {
        let fields: Vec<i64> = row.split_whitespace().map(|x| x.parse().unwrap()).collect();
        assert_eq!(fields.len(), 16);
        let before = std::array::from_fn(|i| fields[3 + i] as u32);
        let after = std::array::from_fn(|i| fields[10 + i] as u32);
        let mut rng = Random::from_state(before);
        let actual = match fields[0] {
            0 => rng.next_u32(),
            1 => rng.inclusive_i32(fields[1] as i32, fields[2] as i32) as u32,
            mode => panic!("Unknown oracle operation {mode}"),
        };
        assert_eq!(actual, fields[9] as u32, "output at row {}", line + 1);
        assert_eq!(rng.state(), after, "state at row {}", line + 1);
    }
}

#[test]
fn float_mapping_matches_the_upstream_cpp_oracles() {
    for (line, row) in include_str!("fixtures/rng_real.txt").lines().enumerate() {
        let fields: Vec<u32> = row.split_whitespace().map(|x| x.parse().unwrap()).collect();
        assert_eq!(fields.len(), 15);
        let before = std::array::from_fn(|i| fields[2 + i]);
        let after = std::array::from_fn(|i| fields[9 + i]);
        let mut rng = Random::from_state(before);
        let actual = rng.real_f32(f32::from_bits(fields[0]), f32::from_bits(fields[1]));
        assert_eq!(actual.to_bits(), fields[8], "output at row {}", line + 1);
        assert_eq!(rng.state(), after, "state at row {}", line + 1);
    }
}

#[test]
fn float_widths_of_zero_or_less_do_not_consume_but_nan_does() {
    let mut rng = Random::new(0);
    let before = rng.state();
    assert_eq!(rng.real_f32(5.0, 5.0), 5.0);
    assert_eq!(rng.real_f32(10.0, -10.0), -10.0);
    assert_eq!(rng.state(), before);
    assert!(rng.real_f32(0.0, f32::NAN).is_nan());
    assert_ne!(rng.state(), before);
}

#[test]
fn seeded_streams_match_oracle_initial_states() {
    let rows: Vec<_> = include_str!("fixtures/rng.txt").lines().collect();
    for (index, seed) in [0, 1, 42, 0x7fff_ffff, 0x8000_0000, u32::MAX]
        .into_iter()
        .enumerate()
    {
        let fields: Vec<_> = rows[index * 416].split_whitespace().collect();
        let expected = std::array::from_fn(|i| fields[3 + i].parse::<u32>().unwrap());
        assert_eq!(Random::new(seed).state(), expected);
    }
}

#[test]
fn audiovisual_calls_do_not_advance_logic() {
    let mut streams = RandomStreams::new(42);
    let logic = streams.logic.clone();
    for _ in 0..1000 {
        streams.client.next_u32();
        streams.audio.inclusive_i32(0, 10);
    }
    assert_eq!(streams.logic, logic);
}

#[test]
fn equal_integer_bounds_consume_randomness_but_full_range_does_not() {
    let mut rng = Random::new(0);
    let before = rng.state();
    assert_eq!(rng.inclusive_i32(7, 7), 7);
    assert_ne!(rng.state(), before);
    let before = rng.state();
    assert_eq!(rng.inclusive_i32(i32::MIN, i32::MAX), i32::MAX);
    assert_eq!(rng.state(), before);
}
