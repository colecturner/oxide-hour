use iron_dunes_data::campaign::{GameDifficulty, INVALID_MISSION_NUMBER};
use iron_dunes_data::GameData;

mod common;

use common::load;

const CAMPAIGNS: &str = "\
Campaign USA
  FirstMission = Mission01
  Mission Mission01
    Map = Maps\\USA01.map
    NextMission = MISSION02
  End
  Mission MISSION02
    Map = Maps\\USA02.map
  End
End
Campaign China
  FirstMission = first
  Mission first
    Map = Maps\\China01.map
    NextMission = second
  End
  Mission second
    Map = Maps\\China02.map
  End
End
";

#[test]
fn manager_starts_empty() {
    let data = GameData::default();
    let manager = &data.campaigns;
    assert_eq!(manager.current_campaign, None);
    assert_eq!(manager.current_mission, None);
    assert!(!manager.is_victorious());
    assert_eq!(manager.current_rank_points, 0);
    assert_eq!(manager.current_difficulty, GameDifficulty::Normal);
    assert_eq!(manager.rank_points(), 0);
    assert_eq!(manager.current_map(), b"");
    assert_eq!(manager.current_mission_number(), INVALID_MISSION_NUMBER);
}

#[test]
fn selection_follows_the_current_campaign_and_mission() {
    let mut data = GameData::default();
    load(&mut data, CAMPAIGNS).unwrap();
    let manager = &mut data.campaigns;

    // `setCampaign` lowercases the campaign name and starts at the first
    // mission.
    manager.set_campaign(b"uSa");
    assert_eq!(manager.current_campaign().unwrap().name, b"usa");
    assert_eq!(manager.current_mission().unwrap().name, b"mission01");
    assert_eq!(manager.current_mission, Some(0));
    assert_eq!(manager.current_mission_number(), 0);
    assert_eq!(manager.current_map(), b"Maps\\USA01.map");

    // `getNextMission` lowercases `NextMission`; mission numbers are
    // 0-based.
    assert_eq!(manager.goto_next_mission().unwrap().name, b"mission02");
    assert_eq!(manager.current_mission, Some(1));
    assert_eq!(manager.current_mission_number(), 1);
    assert_eq!(manager.current_map(), b"Maps\\USA02.map");

    // At the end of the chain the current mission becomes null.
    assert!(manager.goto_next_mission().is_none());
    assert_eq!(manager.current_mission, None);
    assert_eq!(manager.current_map(), b"");
    // The original walks the current campaign's list when the mission is
    // null, so the number is its last index, not INVALID_MISSION_NUMBER.
    assert_eq!(manager.current_mission_number(), 1);

    // A new campaign starts its own chain; the previous state does not leak.
    manager.set_campaign(b"CHINA");
    assert_eq!(manager.current_campaign().unwrap().name, b"china");
    assert_eq!(manager.current_mission().unwrap().name, b"first");
    assert_eq!(manager.current_mission_number(), 0);
    assert_eq!(manager.current_map(), b"Maps\\China01.map");
}

#[test]
fn explicit_mission_selection_compares_the_name_as_given() {
    let mut data = GameData::default();
    load(&mut data, CAMPAIGNS).unwrap();
    let manager = &mut data.campaigns;

    manager.set_campaign_and_mission(b"USA", b"mission02");
    assert_eq!(manager.current_campaign().unwrap().name, b"usa");
    assert_eq!(manager.current_mission().unwrap().name, b"mission02");
    assert_eq!(manager.current_mission_number(), 1);

    // `getMission` compares as given, so the uppercased name finds none
    // while the campaign still becomes current.
    manager.set_campaign_and_mission(b"USA", b"MISSION02");
    assert_eq!(manager.current_campaign().unwrap().name, b"usa");
    assert_eq!(manager.current_mission, None);
    assert_eq!(manager.current_mission_number(), 1);

    // An empty mission is `setCampaign`.
    manager.set_campaign_and_mission(b"USA", b"");
    assert_eq!(manager.current_mission().unwrap().name, b"mission01");
}

#[test]
fn unknown_set_campaign_clears_and_resets() {
    let mut data = GameData::default();
    load(&mut data, CAMPAIGNS).unwrap();
    let manager = &mut data.campaigns;

    manager.set_campaign(b"usa");
    manager.set_rank_points(37);
    manager.current_difficulty = GameDifficulty::Hard;
    manager.set_victorious(true);

    manager.set_campaign(b"missing");
    assert_eq!(manager.current_campaign, None);
    assert_eq!(manager.current_mission, None);
    assert_eq!(manager.current_rank_points, 0);
    assert_eq!(manager.current_difficulty, GameDifficulty::Normal);
    assert_eq!(manager.current_map(), b"");
    assert_eq!(manager.current_mission_number(), INVALID_MISSION_NUMBER);
    assert_eq!(manager.rank_points(), 0);
    // `setCampaign` does not touch victory.
    assert!(manager.is_victorious());
}

#[test]
fn set_campaign_and_mission_does_not_clear_an_unknown_campaign() {
    let mut data = GameData::default();
    load(&mut data, CAMPAIGNS).unwrap();
    let manager = &mut data.campaigns;

    manager.set_campaign(b"usa");
    manager.set_rank_points(12);
    manager.current_difficulty = GameDifficulty::Hard;
    manager.set_campaign_and_mission(b"missing", b"mission02");
    assert_eq!(manager.current_campaign().unwrap().name, b"usa");
    assert_eq!(manager.current_mission().unwrap().name, b"mission01");
    assert_eq!(manager.current_rank_points, 12);
    assert_eq!(manager.current_difficulty, GameDifficulty::Hard);

    // A missing mission under a known campaign still selects the campaign,
    // without resetting the rank points or difficulty.
    manager.set_campaign_and_mission(b"USA", b"no such mission");
    assert_eq!(manager.current_campaign().unwrap().name, b"usa");
    assert_eq!(manager.current_mission, None);
    assert_eq!(manager.current_rank_points, 12);
    assert_eq!(manager.current_difficulty, GameDifficulty::Hard);
}

#[test]
fn victory_and_rank_points() {
    let mut data = GameData::default();
    load(&mut data, CAMPAIGNS).unwrap();
    let manager = &mut data.campaigns;

    assert!(!manager.is_victorious());
    manager.set_victorious(true);
    assert!(manager.is_victorious());
    manager.set_victorious(false);
    assert!(!manager.is_victorious());

    manager.set_rank_points(42);
    assert_eq!(manager.current_rank_points, 42);
    // EA's inline `getRankPoints` always starts a map at rank 0.
    assert_eq!(manager.rank_points(), 0);
}

#[test]
fn selection_after_a_replacement_sees_the_later_definition() {
    let mut data = GameData::default();
    load(
        &mut data,
        "\
Campaign A
  FirstMission = Old
  Mission Old
    Map = old.map
  End
End
Campaign a
  FirstMission = New
  Mission New
    Map = new.map
  End
End
",
    )
    .unwrap();

    let manager = &mut data.campaigns;
    assert_eq!(manager.campaigns.len(), 1);
    manager.set_campaign(b"A");
    assert_eq!(manager.current_campaign().unwrap().name, b"a");
    assert_eq!(manager.current_mission().unwrap().name, b"new");
    assert_eq!(manager.current_map(), b"new.map");
    assert_eq!(manager.current_mission_number(), 0);
}
