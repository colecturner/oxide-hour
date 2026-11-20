use super::*;

pub(crate) fn setup() -> Setup {
    let mut s = Setup::new(None, None, None, "FactionChina", "FactionGLA", 1, 7);
    s.maps = ["Alpha", "Bravo", "Tournament Desert"]
        .iter()
        .map(|n| MapEntry {
            file: format!("maps\\{0}\\{0}.map", n.to_lowercase()),
            label: (*n).into(),
            players: 2,
            extent: [0.0, 0.0, 1000.0, 500.0],
            starts: vec![Some([100.0, 250.0]), Some([900.0, 250.0])],
            official: true,
            multiplayer: true,
            supply: Vec::new(),
            tech: Vec::new(),
        })
        .collect();
    s.colour_names = vec![("Gold".into(), [255; 4]), ("Red".into(), [255; 4])];
    s
}

#[test]
fn the_map_list_orders_by_players_then_name_and_splits_user_maps() {
    let mut s = setup();
    let entry = |file: &str, label: &str, players, official, multiplayer| MapEntry {
        file: file.into(),
        label: label.into(),
        players,
        extent: [0.0, 0.0, 1000.0, 500.0],
        starts: Vec::new(),
        official,
        multiplayer,
        supply: Vec::new(),
        tech: Vec::new(),
    };
    s.maps = vec![
        entry(r"maps\zulu\zulu.map", "Zulu", 2, true, true),
        entry(r"maps\big\big.map", "Big", 4, true, true),
        entry(r"maps\alpha\alpha.map", "alpha", 2, true, true),
        entry(r"maps\solo\solo.map", "Solo", 1, true, false),
        entry(
            r"maps\scorched earth\scorched earth.map",
            "Scorched",
            2,
            true,
            true,
        ),
        entry(r"userdata\maps\b\b.map", "Mine", 2, false, true),
        entry(r"userdata\maps\a\a.map", "Mine", 2, false, true),
        entry(r"userdata\maps\one\one.map", "One", 1, false, false),
    ];
    let labels = |s: &Setup| -> Vec<String> {
        s.map_rows()
            .iter()
            .map(|&k| s.maps[k].file.clone())
            .collect()
    };
    s.user_maps = false;
    assert_eq!(
        labels(&s),
        [
            r"maps\alpha\alpha.map",
            r"maps\zulu\zulu.map",
            r"maps\big\big.map"
        ]
    );
    // The user list: its other maps, then its multiplayer ones, a
    // repeated name keeping the last file.
    s.user_maps = true;
    assert_eq!(
        labels(&s),
        [r"userdata\maps\one\one.map", r"userdata\maps\b\b.map"]
    );
}

#[test]
fn a_load_screen_ally_is_us_our_team_or_anyone_when_we_observe() {
    let mut game = GameInfo::default();
    for (i, team) in [(0, 1), (1, 1), (2, -1), (3, 2)] {
        if let Some(slot) = game.slot_mut(i) {
            slot.team_number = team;
        }
    }
    assert!(local_ally(&game, 0, 0));
    assert!(local_ally(&game, 1, 0));
    assert!(!local_ally(&game, 2, 0));
    assert!(!local_ally(&game, 3, 0));
    if let Some(us) = game.slot_mut(0) {
        us.orig_player_template = PLAYERTEMPLATE_MIN;
    }
    assert!(local_ally(&game, 3, 0));
}

#[test]
fn the_choice_is_the_slots_map_cash_and_restriction() {
    let mut s = setup();
    s.map = 1;
    s.combo_selected("ComboBoxPlayerTemplate0", 2, Some(4));
    s.combo_selected("ComboBoxPlayer1", 4, None);
    s.combo_selected("ComboBoxColor0", 2, Some(1));
    // Slot 0 has red: slot 1 cannot take it.
    s.combo_selected("ComboBoxColor1", 1, Some(1));
    s.combo_selected("ComboBoxTeam1", 1, Some(0));
    s.superweapons_limited = true;
    let Some(Action::Start(choice)) = s.start() else {
        panic!("a start");
    };
    let info = &choice.game.game_info;
    assert_eq!(info.map, b"maps\\bravo\\bravo.map");
    assert_eq!(info.seed, 7);
    assert_eq!(info.superweapon_restriction, 1);
    assert_eq!(info.starting_cash, 10000);
    assert_eq!(info.slots[0].player_template, 4);
    assert_eq!(info.slots[0].color, 1);
    assert_eq!(info.slots[1].state, SlotState::BrutalAi);
    assert_eq!(info.slots[1].color, -1);
    assert_eq!(info.slots[1].team_number, 0);
    assert_eq!(choice.fps, 30);
    assert!(s.starting);
}

#[test]
fn more_opponents_copy_slot_one_and_leave_the_rest_closed() {
    let s = setup().with_opponents(3);
    for i in 1..=3 {
        assert_eq!(s.slots[i], s.slots[1], "slot {i}");
    }
    assert_eq!(s.slots[1].state, SlotState::MedAi);
    assert_eq!(s.slots[4].state, SlotState::Closed);
    assert_eq!(setup().with_opponents(1).slots[2].state, SlotState::Closed);
}

#[test]
fn without_flags_the_slots_and_map_are_retails_defaults() {
    let mut s = setup();
    s.map = 2;
    let s = s.with_retail_defaults();
    assert_eq!(s.slots[0].state, SlotState::Player);
    assert_eq!(s.slots[0].player_template, PLAYERTEMPLATE_RANDOM);
    assert_eq!(s.slots[1].state, SlotState::EasyAi);
    assert_eq!(s.slots[1].player_template, PLAYERTEMPLATE_RANDOM);
    for slot in &s.slots[2..] {
        assert_eq!(slot.state, SlotState::Open);
    }
    // `getDefaultMap`: the first by path.
    assert_eq!(s.maps[s.map].label, "Alpha");
}

#[test]
fn a_computer_made_from_a_closed_slot_starts_random() {
    let mut s = setup();
    s.slots[2].team_number = 3;
    s.combo_selected("ComboBoxPlayer2", 2, None);
    assert_eq!(s.slots[2].state, SlotState::EasyAi);
    assert_eq!(s.slots[2].team_number, -1);
    assert_eq!(s.slots[2].player_template, PLAYERTEMPLATE_RANDOM);
    s.slots[2].team_number = 1;
    // Computer to computer keeps the slot's choices.
    s.combo_selected("ComboBoxPlayer2", 4, None);
    assert_eq!(s.slots[2].team_number, 1);
    // Three players do not fit a two-player map.
    assert_eq!(s.start(), None);
    assert!(s.message.is_some());
}

#[test]
fn start_spots_pass_between_the_players_without_one() {
    let mut s = setup();
    s.start_spot_clicked(1, false);
    assert_eq!((s.slots[0].start_pos, s.slots[1].start_pos), (1, -1));
    // Clicking the local player's spot hands it to the next player.
    s.start_spot_clicked(1, false);
    assert_eq!((s.slots[0].start_pos, s.slots[1].start_pos), (-1, 1));
    s.start_spot_clicked(0, false);
    assert_eq!(s.slots[0].start_pos, 0);
    s.start_spot_clicked(0, true);
    assert_eq!(s.slots[0].start_pos, -1);
    s.accept_map();
    assert!(s.slots.iter().all(|slot| slot.start_pos == -1));
}

#[test]
fn start_spots_sit_on_the_fitted_map() {
    let s = setup();
    // A 2:1 map in a square window is drawn across its middle.
    let at = Setup::start_spot_positions(&s.maps[0], [100, 100, 300, 300], [10, 10]);
    assert_eq!(at, vec![Some([115, 195]), Some([275, 195])]);
}

#[test]
fn the_general_select_announces_itself_once_after_twenty_updates() {
    let mut s = setup();
    s.screen = Screen::Challenge;
    s.intro_audio = Some(std::time::Instant::now());
    let mut frame = HudFrame::new(800.0, 600.0, false);
    s.draw(&mut frame, 800.0, 600.0, [-1.0, -1.0]);
    assert!(s.sounds.is_empty());
    // Eighteen updates: the fade has run, the count is not there.
    s.intro_audio = Some(std::time::Instant::now() - std::time::Duration::from_millis(600));
    s.draw(&mut frame, 800.0, 600.0, [-1.0, -1.0]);
    assert!(s.sounds.is_empty());
    s.intro_audio = Some(std::time::Instant::now() - std::time::Duration::from_millis(700));
    s.draw(&mut frame, 800.0, 600.0, [-1.0, -1.0]);
    s.draw(&mut frame, 800.0, 600.0, [-1.0, -1.0]);
    assert_eq!(
        s.sounds,
        [ShellSound::Play(b"Taunts_GCAnnouncer01".to_vec())]
    );
}

#[test]
fn escape_walks_back_to_the_main_menu_then_quits() {
    let mut s = setup();
    s.screen = Screen::MapSelect;
    s.map_before = 0;
    s.map = 2;
    assert_eq!(s.escape(), None);
    assert_eq!((s.screen, s.map), (Screen::Options, 0));
    assert_eq!(s.escape(), None);
    assert_eq!(s.screen, Screen::Main { single: false });
    assert_eq!(s.escape(), Some(Action::Quit));
}

#[test]
fn the_load_drop_down_and_the_credits_back_out_to_the_main_menu() {
    use iron_dunes_data::credits::{Credits, CreditsLine, CREDIT_STYLE_TITLE};
    let mut s = setup();
    s.screen = Screen::LoadReplay;
    assert_eq!(s.drop_down(), Some(DropDown::LoadReplay));
    assert_eq!(s.escape(), None);
    assert_eq!(s.screen, Screen::Main { single: false });
    // `CreditsMenuInit` with a line, then ESC pops it.
    let mut credits = Credits::default();
    credits.lines.push(CreditsLine {
        style: CREDIT_STYLE_TITLE,
        text: b"Title".to_vec(),
        second_text: Vec::new(),
        use_second: false,
        done: false,
    });
    s.credits_data = Some((credits, Default::default()));
    s.open_credits();
    assert_eq!(s.screen, Screen::Credits);
    assert_eq!(s.shot_name(), "setup-credits");
    assert_eq!(s.escape(), None);
    assert_eq!(s.screen, Screen::Main { single: false });
    assert!(s.credits.is_none());
}

fn with_campaigns(mut s: Setup) -> Setup {
    use iron_dunes_data::campaign::{Campaign, Mission};
    let campaign = |name: &str, map: &str| Campaign {
        name: name.into(),
        first_mission: b"mission01".to_vec(),
        missions: vec![Mission {
            name: b"mission01".to_vec(),
            map_name: map.into(),
            ..Mission::default()
        }],
        ..Campaign::default()
    };
    s.campaigns.manager.campaigns = vec![
        campaign("usa", "maps\\md_usa01\\md_usa01.map"),
        campaign("challenge_3", "maps\\gc_tankgeneral\\gc_tankgeneral.map"),
    ];
    s.campaigns.generals.position[3].campaign = b"CHALLENGE_3".to_vec();
    s.campaigns.generals.position[3].starts_enabled = true;
    s
}

#[test]
fn a_campaign_starts_its_first_mission_at_the_difficulty_chosen() {
    let mut s = with_campaigns(setup());
    s.select_campaign(b"USA", "WinFactionUSMedium");
    assert_eq!(s.screen, Screen::Difficulty);
    let Some(Action::Start(choice)) = s.campaign_difficulty(0) else {
        panic!("a start");
    };
    let game = choice.campaign.expect("a campaign");
    assert_eq!((game.campaign.as_slice(), game.mission), (&b"USA"[..], 0));
    assert_eq!((game.difficulty, game.general), (0, None));
    assert_eq!(choice.game.game_info.map, b"maps\\md_usa01\\md_usa01.map");
    assert!(s.starting);
}

#[test]
fn the_challenge_difficulty_opens_the_general_select() {
    let mut s = with_campaigns(setup());
    s.select_campaign(b"", "WinFactionTrainingMedium");
    assert_eq!(s.campaign_difficulty(2), None);
    assert_eq!(s.screen, Screen::Challenge);
    // Nothing to play until a general is chosen.
    assert_eq!(s.play_challenge(), None);
    s.general = Some(3);
    let Some(Action::Start(choice)) = s.enter() else {
        panic!("a start");
    };
    let game = choice.campaign.expect("a campaign");
    assert_eq!(game.campaign, b"CHALLENGE_3");
    assert_eq!((game.difficulty, game.general), (2, Some(3)));
}

#[test]
fn escape_backs_out_of_the_difficulty_and_the_general_select() {
    let mut s = with_campaigns(setup());
    s.select_campaign(b"USA", "WinFactionUSMedium");
    assert_eq!(s.escape(), None);
    assert_eq!(s.screen, Screen::Main { single: true });
    assert!(s.campaign.is_empty());
    s.select_campaign(b"", "WinFactionTrainingMedium");
    s.campaign_difficulty(1);
    assert_eq!(s.escape(), None);
    assert_eq!(s.screen, Screen::Main { single: false });
}

#[test]
fn the_money_format_takes_the_amount() {
    assert_eq!(money("$%d", 10000), "$10000");
    assert_eq!(money("MISSING", 5), "5");
}

#[test]
fn a_map_folder_names_it_without_a_cached_name() {
    assert_eq!(
        folder_name("maps\\tournament desert\\tournament desert.map"),
        "tournament desert"
    );
}
