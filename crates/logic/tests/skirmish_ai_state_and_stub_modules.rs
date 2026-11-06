//! The skirmish AI's constructor state and the skirmish build modules:
//! `AISkirmishPlayer::AISkirmishPlayer` (reference/ea-AISkirmishPlayer.cpp:73-88)
//! starts with no defense progress and no warehouse, and both AI kinds still
//! construct through `Player::setPlayerType`.
use iron_dunes_core::name_key::NameKeyGenerator;
#[allow(unused_imports)]
use iron_dunes_logic::ai::{base_defense, skirmish_build, supply_placement};
use iron_dunes_logic::ai_player::AiPlayer;
use iron_dunes_logic::object::INVALID_ID;
use iron_dunes_logic::player::{AiKind, PlayerList, PlayerType};

fn assert_skirmish_starts_empty(ai: &AiPlayer) {
    assert_eq!(ai.kind, AiKind::Skirmish);
    // AISkirmishPlayer::AISkirmishPlayer: every counter and angle is 0,
    // and m_curWarehouseID (AIPlayer's constructor) is INVALID_ID.
    assert_eq!(ai.cur_flank_base_defense, 0);
    assert_eq!(ai.cur_front_base_defense, 0);
    assert_eq!(ai.cur_front_left_defense_angle, 0.0);
    assert_eq!(ai.cur_front_right_defense_angle, 0.0);
    assert_eq!(ai.cur_left_flank_left_defense_angle, 0.0);
    assert_eq!(ai.cur_left_flank_right_defense_angle, 0.0);
    assert_eq!(ai.cur_right_flank_left_defense_angle, 0.0);
    assert_eq!(ai.cur_right_flank_right_defense_angle, 0.0);
    assert_eq!(ai.cur_warehouse_id, INVALID_ID);
}

#[test]
fn skirmish_ai_constructor_starts_at_zero() {
    let ai = AiPlayer::new(AiKind::Skirmish);
    assert_skirmish_starts_empty(&ai);
}

#[test]
fn both_ai_kinds_construct() {
    // The generic `AIPlayer` is `AiKind::Campaign` in this port.
    let campaign = AiPlayer::new(AiKind::Campaign);
    assert_eq!(campaign.kind, AiKind::Campaign);
    assert_eq!(campaign.cur_flank_base_defense, 0);
    assert_eq!(campaign.cur_front_base_defense, 0);
    assert_eq!(campaign.cur_warehouse_id, INVALID_ID);

    let skirmish = AiPlayer::new(AiKind::Skirmish);
    assert_skirmish_starts_empty(&skirmish);
}

#[test]
fn player_set_player_type_still_constructs_both_kinds() {
    let mut keys = NameKeyGenerator::new();
    let mut players = PlayerList::new(&mut keys);

    // `setPlayerType`: skirmish or ForceSkirmishAI gives AISkirmishPlayer.
    players.players[1].set_player_type(PlayerType::Computer, true, false);
    assert_skirmish_starts_empty(players.players[1].ai.as_ref().expect("a skirmish AI"));

    players.players[1].set_player_type(PlayerType::Computer, false, false);
    let campaign = players.players[1].ai.as_ref().expect("a campaign AI");
    assert_eq!(campaign.kind, AiKind::Campaign);

    players.players[1].set_player_type(PlayerType::Human, true, true);
    assert!(players.players[1].ai.is_none());
}
