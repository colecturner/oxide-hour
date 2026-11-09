use iron_dunes_core::random::Random;
use iron_dunes_data::challenge::GeneralPersona;
use iron_dunes_data::multiplayer::MultiplayerColor;
use iron_dunes_data::player_template::PlayerTemplate;
use iron_dunes_data::GameData;
use iron_dunes_formats::game_info::{GameInfo, SlotState, PLAYERTEMPLATE_OBSERVER};
use iron_dunes_logic::replay_slots::{
    check_for_duplicate_colors, populate_random_side_and_color, populate_random_start_position,
    StartSpotLayout,
};

fn data_with_templates() -> GameData {
    let mut data = GameData::default();
    let names: &[&[u8]] = &[
        b"FactionOne",
        b"FactionTwo",
        b"FactionThree",
        b"FactionFour",
        b"FactionFive",
    ];
    for (index, name) in names.iter().enumerate() {
        let name_key = data.name_keys.name_to_key(name);
        data.player_templates.templates.push(PlayerTemplate {
            name_key,
            starting_building: b"FactionBuilding".to_vec(),
            old_faction: index == 0,
            ..Default::default()
        });
    }
    // FactionThree is a locked general in this fixture; it must be skipped by
    // the random-faction candidate list.
    data.challenge_generals.position[0] = GeneralPersona {
        starts_enabled: false,
        player_template_name: b"FactionThree".to_vec(),
        ..Default::default()
    };
    data.multiplayer.colors = vec![MultiplayerColor::default(); 8];
    data
}

fn slot(
    state: SlotState,
    template: i32,
    color: i32,
    start: i32,
    team: i32,
) -> iron_dunes_formats::game_info::GameSlot {
    iron_dunes_formats::game_info::GameSlot {
        state,
        player_template: template,
        color,
        start_pos: start,
        team_number: team,
        ..Default::default()
    }
}

#[test]
fn duplicate_colors_keep_the_last_slot_in_retail_order() {
    let mut game = GameInfo::default();
    game.slots[0] = slot(SlotState::Player, 0, 2, 0, 0);
    game.slots[1] = slot(SlotState::Player, 0, 2, 1, 0);
    game.slots[2] = slot(SlotState::Player, 0, 3, 2, 0);
    game.slots[3] = slot(SlotState::Player, 0, 2, 3, 0);
    let data = data_with_templates();
    check_for_duplicate_colors(&mut game, &data);
    // The loop runs from MAX_SLOTS-1 down to 0 and each slot is reset before
    // the lookup, so the lowest-numbered slot keeps the shared color.
    assert_eq!(game.slots[0].color, 2);
    assert_eq!(game.slots[1].color, -1);
    assert_eq!(game.slots[2].color, 3);
    assert_eq!(game.slots[3].color, -1);
}

#[test]
fn random_side_and_color_draw_order_matches_the_original_for_a_known_seed() {
    let data = data_with_templates();
    let mut game = GameInfo::default();
    game.slots[0] = slot(SlotState::Player, -1, 0, 0, 0);
    game.slots[1] = slot(SlotState::Player, -1, -1, -1, 0);
    game.slots[2] = slot(SlotState::BrutalAi, -1, -1, -1, 0);
    game.slots[3] = slot(SlotState::Player, -1, 3, 3, 0);

    // 5498875 % 7 == 4 wasted draws per random faction. Candidate templates
    // are indices 0, 1, 3, 4 because index 2 is a locked general. The
    // expected picks, colors and final six generator words were derived from
    // the original randomValue/GetGameLogicRandomValue mapping
    // (reference/ea-RandomValue.cpp:74-126,203-216).
    let mut rng = Random::new(5_498_875);
    populate_random_side_and_color(&mut game, &data, 5_498_875, &mut rng);

    assert_eq!(game.slots[0].player_template, 1);
    assert_eq!(game.slots[1].player_template, 4);
    assert_eq!(game.slots[2].player_template, 0);
    assert_eq!(game.slots[3].player_template, 3);
    assert_eq!(game.slots[0].color, 0);
    assert_eq!(game.slots[1].color, 7);
    assert_eq!(game.slots[2].color, 6);
    assert_eq!(game.slots[3].color, 3);
    assert_eq!(
        rng.state(),
        [
            0xD208_467B,
            0x82E1_4670,
            0x29C7_6CD2,
            0x89AA_0CBF,
            0x42EE_3289,
            0x7033_2375
        ]
    );
}

#[test]
fn random_start_positions_use_the_first_draw_then_the_farthest_spot() {
    let mut game = GameInfo::default();
    game.slots[0] = slot(SlotState::Player, 0, 0, -1, -1);
    game.slots[1] = slot(SlotState::Player, 0, 1, -1, 1);
    let layout = StartSpotLayout::new(
        4,
        vec![
            Some([0.0, 0.0]),
            Some([100.0, 0.0]),
            Some([0.0, 100.0]),
            Some([100.0, 100.0]),
        ],
    );
    let mut rng = Random::new(5_498_875);
    // random(0, 3) on this seed is 3 (same first draw as the faction test's
    // wasted and choice draws; see reference/ea-RandomValue.cpp:203-216).
    populate_random_start_position(&mut game, &layout, &mut rng);
    assert_eq!(game.slots[0].start_pos, 3);
    // Team 1 has no position yet, so it takes the free spot farthest from 3.
    assert_eq!(game.slots[1].start_pos, 0);
    assert_eq!(
        rng.state(),
        [
            0x5791_C1CF,
            0x6510_CB7D,
            0xDC8B_BC99,
            0x1612_F76F,
            0x0EBC_4AD7,
            0x7033_2360
        ]
    );
}

#[test]
fn observer_start_position_repeats_while_the_drawn_spot_is_free() {
    let mut game = GameInfo::default();
    game.slots[0] = slot(SlotState::Player, 0, 0, 0, 0);
    game.slots[1] = slot(SlotState::Player, PLAYERTEMPLATE_OBSERVER, -1, -1, -1);
    let layout = StartSpotLayout::new(
        4,
        vec![
            Some([0.0, 0.0]),
            Some([100.0, 0.0]),
            Some([0.0, 100.0]),
            Some([100.0, 100.0]),
        ],
    );
    let mut rng = Random::new(5_498_875);
    // The inverted test draws 3 (free, so retry) and then 0 (taken).
    populate_random_start_position(&mut game, &layout, &mut rng);
    assert_eq!(game.slots[1].start_pos, 0);
    assert_eq!(
        rng.state(),
        [
            0x2E30_AF8C,
            0xD69E_EDBD,
            0x718E_223F,
            0x9502_65A6,
            0x7EEF_6E37,
            0x7033_2361
        ]
    );
}
