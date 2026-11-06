use iron_dunes_core::random::Random;

const INITIAL: [u32; 6] = [
    0xf22d0e56, 0x883126e9, 0xc624dd2f, 0x0702c49c, 0x9e353f7d, 0x6fdf3b64,
];

/// The retail `CRC::addCRC` byte loop, written out independently.
fn byte_loop_crc(state: &[u32; 6]) -> u32 {
    let mut crc = 0u32;
    for word in state {
        for byte in word.to_le_bytes() {
            let hibit = crc >> 31;
            crc = (crc << 1).wrapping_add(u32::from(byte)).wrapping_add(hibit);
        }
    }
    crc
}

/// `XferCrc::xfer` over the same 24 bytes: whole words add big-endian and
/// `getCRC` swaps the result.
fn xfer_crc(state: &[u32; 6]) -> u32 {
    let mut crc = 0u32;
    for word in state {
        let swapped = word.swap_bytes();
        crc = (crc << 1).wrapping_add(swapped).wrapping_add(crc >> 31);
    }
    crc.swap_bytes()
}

#[test]
fn initial_states_match_retail_seed_crcs() {
    let zero = Random::new(0);
    assert_eq!(zero.state(), INITIAL);
    assert_eq!(zero.seed_crc(), 0x4c71_fff9);

    assert_eq!(Random::new(1).seed_crc(), 0x4cfa_8881);
}

#[test]
fn draws_change_the_digest_and_the_zero_state_is_zero() {
    let mut rng = Random::new(1);
    let before = rng.seed_crc();
    rng.next_u32();
    assert_ne!(rng.seed_crc(), before);

    assert_eq!(Random::from_state([0; 6]).seed_crc(), 0);
}

#[test]
fn the_digest_is_the_unswapped_byte_loop() {
    for state in [
        INITIAL,
        Random::new(0x1234_5678).state(),
        Random::new(0).state().map(|word| word.rotate_left(13)),
    ] {
        let rng = Random::from_state(state);
        let expected = byte_loop_crc(&state);
        assert_eq!(rng.seed_crc(), expected);
        assert_ne!(rng.seed_crc(), xfer_crc(&state));
    }
}

#[test]
fn seed_crc_does_not_consume_state() {
    let rng = Random::new(42);
    let state = rng.state();
    let first = rng.seed_crc();
    let second = rng.seed_crc();
    assert_eq!(first, second);
    assert_eq!(rng.state(), state);
}
