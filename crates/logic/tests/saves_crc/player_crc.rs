//! `PlayerList::crc` and `Player::crc`: the player part of retail 1.04's
//! light CRC (`reference/ea-PlayerList.cpp:443-449`,
//! `reference/ea-Player.cpp:3971-3992`). The digest covers the player count,
//! each in-use player's battle-plan presence byte and, when allocated, the
//! plan bonuses' scalars, weapon flags and kind masks, then skill points and
//! science purchase points, and nothing else.
use oxide_hour_core::dict::{Dict, DictValue};
use oxide_hour_core::name_key::NameKeyGenerator;
use oxide_hour_data::GameData;
use oxide_hour_formats::ini::{LoadType, XferCrc};
use oxide_hour_logic::player::{NewGameContext, PlayerList};
use oxide_hour_logic::team::player_crc::crc_player_list;
use oxide_hour_logic::team::TeamFactory;
use oxide_hour_logic::upgrade::{PlayerUpgrade, UpgradeStatus};
use oxide_hour_map::sides::{SidesInfo, SidesList};

fn crc(players: &PlayerList) -> u32 {
    let mut crc = XferCrc::new();
    crc_player_list(players, &mut crc);
    crc.crc()
}

#[test]
fn a_fresh_player_list_hashes_the_neutral_player() {
    let mut keys = NameKeyGenerator::new();
    let players = PlayerList::new(&mut keys);
    assert_eq!(players.player_count, 1);
    assert_eq!(
        (
            players.players[0].skill_points,
            players.players[0].science_purchase_points
        ),
        (0, 0)
    );

    // count 1, the presence Bool 0, skill 0 and purchase points 0.
    assert_eq!(crc(&players), 0x0000_0008);
}

#[test]
fn players_are_hashed_in_order_up_to_the_count() {
    let mut keys = NameKeyGenerator::new();
    let mut players = PlayerList::new(&mut keys);
    players.player_count = 2;
    players.players[1].skill_points = 250;
    players.players[1].science_purchase_points = 2;
    assert_eq!(crc(&players), 0x0000_0076);

    players.player_count = 3;
    players.players[2].skill_points = 0;
    players.players[2].science_purchase_points = 7;
    assert_eq!(crc(&players), 0x0500_00B7);

    // The purchase points are the last Int of the third player.
    players.players[2].science_purchase_points = 8;
    assert_eq!(crc(&players), 0x0500_00B8);
}

#[test]
fn slots_beyond_the_count_are_not_hashed_but_the_count_is() {
    let mut keys = NameKeyGenerator::new();
    let mut players = PlayerList::new(&mut keys);
    players.player_count = 2;
    players.players[1].skill_points = 250;
    players.players[1].science_purchase_points = 2;
    let two_players = crc(&players);

    // Player 5 is one of the unused fixed slots, as in the original's
    // m_players[MAX_PLAYER_COUNT]; PlayerList::crc stops at m_playerCount.
    players.players[5].skill_points = 999;
    players.players[5].science_purchase_points = 999;
    assert_eq!(crc(&players), two_players);

    // The count itself is the first Int, so adding a player changes it.
    players.player_count = 3;
    assert_ne!(crc(&players), two_players);
}

#[test]
fn fields_outside_player_crc_do_not_change_the_digest() {
    let mut keys = NameKeyGenerator::new();
    let mut players = PlayerList::new(&mut keys);
    players.player_count = 2;
    players.players[1].skill_points = 250;
    players.players[1].science_purchase_points = 2;
    let before = crc(&players);

    let player = &mut players.players[1];
    player.skill_points_modifier = 7.0;
    player.money = 0xDEAD_BEEF;
    player.money_earned = 1234;
    player.level_up = 99;
    player.sciences.push(0x1234);
    player.upgrades.push(PlayerUpgrade {
        template: 0,
        status: UpgradeStatus::Complete,
    });
    player.upgrades_completed = 1;
    player
        .relations
        .insert(0, oxide_hour_logic::player::Relationship::Enemies);

    // Player::crc adds only the presence Bool, skill points and purchase
    // points; Player::xfer's other fields are not part of it.
    assert_eq!(crc(&players), before);
}

#[test]
fn a_new_game_from_ini_hashes_the_rank_purchase_points() {
    // PlayerList::newGame gives the neutral player rank 1's grant and the
    // templated player its intrinsic points plus rank 1's grant.
    const GAME: &str = "\
Rank 1
  SkillPointsNeeded = 0
  SciencePurchasePointsGranted = 2
End
PlayerTemplate FactionAmerica
  Side = America
  IntrinsicSciencePurchasePoints = 3
End
";
    let mut data = GameData::default();
    data.load_ini(GAME.as_bytes(), LoadType::Overwrite, None)
        .unwrap();
    let mut keys = std::mem::take(&mut data.name_keys);
    let mut sides = SidesList::default();
    for (name, human) in [("", false), ("Player_1", true)] {
        let mut dict = Dict::default();
        let mut set = |key: &[u8], value| dict.set(keys.name_to_key(key), value);
        set(b"playerName", DictValue::AsciiString(name.into()));
        set(b"playerIsHuman", DictValue::Bool(human));
        set(
            b"playerFaction",
            DictValue::AsciiString("FactionAmerica".into()),
        );
        sides.sides.push(SidesInfo {
            dict,
            ..SidesInfo::default()
        });
    }
    for (name, owner) in [("team", ""), ("teamPlayer_1", "Player_1")] {
        let mut dict = Dict::default();
        let mut set = |key: &[u8], value| dict.set(keys.name_to_key(key), value);
        set(b"teamName", DictValue::AsciiString(name.into()));
        set(b"teamOwner", DictValue::AsciiString(owner.into()));
        set(b"teamIsSingleton", DictValue::Bool(true));
        sides.teams.push(dict);
    }

    let mut players = PlayerList::new(&mut keys);
    let mut teams = TeamFactory::default();
    let mut ctx = NewGameContext {
        name_keys: &mut keys,
        player_templates: &mut data.player_templates,
        default_starting_cash: 10000,
        game_info_starting_cash: None,
        force_skirmish_ai: false,
        ranks: &data.ranks,
        network: false,
        waypoints: &[],
    };
    players.new_game(&mut teams, &mut sides, &mut ctx).unwrap();

    assert_eq!(players.player_count, 2);
    assert_eq!(players.players[0].science_purchase_points, 2);
    assert_eq!(players.players[1].science_purchase_points, 5);
    // count 2, neutral (0, 2), then Player_1 (0, 5).
    assert_eq!(crc(&players), 0x0000_0095);
}
