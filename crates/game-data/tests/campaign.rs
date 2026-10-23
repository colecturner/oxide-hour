use iron_dunes_data::GameData;
use iron_dunes_formats::ini::{IniErrorKind, LoadType};
use iron_dunes_formats::vfs::FileSystem;
use std::path::Path;

mod common;

use common::load;

const CAMPAIGNS: &str = "\
Campaign Training
  FirstMission = Mission01
  CampaignNameLabel = LABEL:Training
  Mission Mission01
    Map = Maps\\Training01\\Training01.map
    NextMission = MISSION02
    BriefingVoice = Brief01
    ObjectiveLine4 = OBJ:Four
    UnitNames2 = UNIT:Three
    VoiceLength = 12
  End
  Mission Mission02
    Map = Maps\\Training02\\Training02.map
  End
  Mission MISSION01
    BriefingVoice = NoSound
  End
End
Campaign USA
  IsChallengeCampaign = Yes
  PlayerFaction = FactionAmerica
End
Campaign usa
  FinalVictoryMovie = Ending
End
";

#[test]
fn campaigns_follow_the_original() {
    let mut data = GameData::default();
    load(&mut data, CAMPAIGNS).unwrap();
    let campaigns = &data.campaigns.campaigns;
    // A campaign or mission defined again (without case) is replaced and
    // moved last.
    assert_eq!(campaigns.len(), 2);
    assert_eq!(campaigns[0].name, b"training");
    assert_eq!(campaigns[1].name, b"usa");
    assert_eq!(campaigns[1].final_movie_name, b"Ending");
    assert!(!campaigns[1].is_challenge_campaign);
    assert!(campaigns[1].player_faction_name.is_empty());
    let training = data.campaigns.find(b"TRAINING").unwrap();
    let names: Vec<_> = training.missions.iter().map(|m| &m.name[..]).collect();
    assert_eq!(names, [&b"mission02"[..], b"mission01"]);
    let first = training.next_mission(None).unwrap();
    assert_eq!(first.map_name, b"");
    // `NoSound` leaves a new mission's voice empty.
    assert!(first.briefing_voice.is_empty());
    assert_eq!(first.voice_length, 0);
    // `getMission` compares as given.
    assert!(training.mission(b"Mission02").is_none());
    let second = training.mission(b"mission02").unwrap();
    assert_eq!(second.map_name, b"Maps\\Training02\\Training02.map");
    assert!(training.next_mission(Some(second)).is_none());

    // Fields of a mission and of its campaign are separate.
    let mut data = GameData::default();
    let mission = "Campaign A\n  Mission B\n    FirstMission = B\n  End\nEnd\n";
    assert_eq!(
        load(&mut data, mission),
        Err((IniErrorKind::UnknownToken, 3))
    );
    // `getNextMission` lowercases the name it looks for.
    let mut data = GameData::default();
    load(&mut data, "Campaign A\n  Mission B\n    NextMission = C\n    VoiceLength = 3\n  End\n  Mission C\n  End\n  FirstMission = b\nEnd\n").unwrap();
    let a = &data.campaigns.campaigns[0];
    let b = a.next_mission(None).unwrap();
    assert_eq!((b.voice_length, &b.next_mission[..]), (3, &b"C"[..]));
    assert_eq!(a.next_mission(Some(b)).unwrap().name, b"c");
}

/// Opt-in: IRON_DUNES_INSTALL=<Zero Hour dir> [IRON_DUNES_BASE_INSTALL=<Generals dir>].
/// Loads `Data\INI\Campaign.ini` as `CampaignManager::init` does. Reads only.
#[test]
fn parses_the_stock_campaigns() {
    let Some(game) = std::env::var_os("IRON_DUNES_INSTALL") else {
        eprintln!("skipped: set IRON_DUNES_INSTALL to a Zero Hour 1.04 directory");
        return;
    };
    let base = std::env::var_os("IRON_DUNES_BASE_INSTALL");
    let mut fs = FileSystem::open(Path::new(&game), base.as_deref().map(Path::new)).unwrap();
    let mut bytes = Vec::new();
    fs.copy(b"Data\\INI\\Campaign.ini", &mut bytes)
        .unwrap()
        .unwrap();
    let mut data = GameData::default();
    data.load_ini(&bytes, LoadType::Overwrite, None).unwrap();
    let campaigns = &data.campaigns.campaigns;
    for campaign in campaigns {
        // Every mission is reached from the first.
        let mut chain = 0;
        let mut mission = campaign.next_mission(None);
        while let Some(m) = mission {
            chain += 1;
            assert!(chain <= campaign.missions.len(), "{:?}", campaign.name);
            mission = campaign.next_mission(Some(m));
        }
        assert_eq!(chain, campaign.missions.len(), "{:?}", campaign.name);
    }
    let counts: Vec<_> = campaigns.iter().map(|c| c.missions.len()).collect();
    assert_eq!(counts, [1, 7, 7, 7, 7, 7, 7, 7, 8, 8, 1, 1, 1, 1, 5, 5, 5]);
    let challenges = campaigns.iter().filter(|c| c.is_challenge_campaign).count();
    assert_eq!(challenges, 9);
}
