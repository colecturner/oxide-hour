//! `Object::getStealth` is the object's last `StealthUpdate` module: the
//! constructor sets `m_stealth` for every behavior module that has one, in
//! module order, and only a debug assertion objects to a second
//! (`reference/checkouts/community/GeneralsMD/Code/GameEngine/Source/GameLogic/Object/Object.cpp:430-435`).
//! The Stealth General's rebels have two (`GC_Slth_GLAInfantryRebel`'s
//! ModuleTag_07 and ModuleTag_20). Each module updates on its own and sets or
//! clears `DETECTED` from its own detection expiry (`StealthUpdate.cpp:776-805`),
//! so a detector that marked the first one would see the second clear the
//! status again in the same frame. Retail marks the last, which keeps it.
//! MD_CHI05_Intro at Hard and Easy diverged at 11103 and 10975 from this.
use oxide_hour_core::dict::{Dict, DictValue};
use oxide_hour_core::random::Random;
use oxide_hour_data::GameData;
use oxide_hour_formats::ini::LoadType;
use oxide_hour_logic::body::BodyGlobals;
use oxide_hour_logic::death::status_bit;
use oxide_hour_logic::frame::update_objects;
use oxide_hour_logic::minefield::MinefieldGlobals;
use oxide_hour_logic::module::ModuleState;
use oxide_hour_logic::object::{new_object, NewObjectContext, ObjectList};
use oxide_hour_logic::player::{NewGameContext, PlayerList};
use oxide_hour_logic::team::TeamFactory;
use oxide_hour_logic::terrain::Terrain;
use oxide_hour_map::height_map::WorldHeightMap;
use oxide_hour_map::sides::{SidesInfo, SidesList};

const OBJECTS: &str = "\
PlayerTemplate FactionAmerica
  Side = America
  PlayableSide = Yes
End
Object Detector
  VisionRange = 100
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100
    InitialHealth = 100
  End
  Behavior = StealthDetectorUpdate ModuleTag_Detect
    DetectionRate = 500
  End
  Geometry = CYLINDER
  GeometryMajorRadius = 4
  GeometryHeight = 8
End
Object Rebel
  KindOf = INFANTRY
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100
    InitialHealth = 100
  End
  Behavior = StealthUpdate ModuleTag_07
    StealthDelay = 2500
    StealthForbiddenConditions = ATTACKING USING_ABILITY
    InnateStealth = No
  End
  Behavior = StealthUpdate ModuleTag_20
    StealthDelay = 0
    StealthForbiddenConditions = FIRING_PRIMARY
    InnateStealth = Yes
  End
  Geometry = CYLINDER
  GeometryMajorRadius = 4
  GeometryHeight = 8
End
";

#[test]
fn a_detector_marks_the_last_of_two_stealth_modules_and_the_object_stays_detected() {
    let mut data = GameData::default();
    data.init_upgrade_center();
    data.load_ini(OBJECTS.as_bytes(), LoadType::Overwrite, None)
        .unwrap();
    let mut keys = std::mem::take(&mut data.name_keys);
    let mut sides = SidesList::default();
    for name in ["", "Player_1"] {
        let mut dict = Dict::default();
        let mut set = |key: &[u8], value| dict.set(keys.name_to_key(key), value);
        set(b"playerName", DictValue::AsciiString(name.into()));
        set(
            b"playerFaction",
            DictValue::AsciiString("FactionAmerica".into()),
        );
        sides.sides.push(SidesInfo {
            dict,
            ..SidesInfo::default()
        });
    }
    sides.validate_sides(&mut keys).unwrap();
    let mut players = PlayerList::new(&mut keys);
    let mut teams = TeamFactory::default();
    let mut game = NewGameContext {
        name_keys: &mut keys,
        player_templates: &mut data.player_templates,
        default_starting_cash: 0,
        game_info_starting_cash: None,
        force_skirmish_ai: false,
        ranks: &data.ranks,
        network: false,
        waypoints: &[],
    };
    players.new_game(&mut teams, &mut sides, &mut game).unwrap();
    let height_map = WorldHeightMap {
        width: 61,
        height: 41,
        data: vec![0; 61 * 41],
        boundaries: vec![(60, 40)],
        ..WorldHeightMap::default()
    };
    let terrain = Terrain::new(&height_map, &[], false);
    let mut list = ObjectList::default();
    list.partition.init(&data.global_data, Some(&terrain));
    let mut random = Random::new(1);
    let mut ctx = NewObjectContext {
        things: &data.things,
        locomotors: &data.locomotors,
        players: &mut players,
        teams: &mut teams,
        name_keys: &mut keys,
        random: &mut random,
        enable_repulsors: false,
        frame: 0,
        base_regen_health_percent_per_second: 0.0,
        force_idle_frames: 0,
        base_value_per_supply_box: 100,
        max_tunnel_capacity: 10,
        upgrades: &data.upgrades,
        commands: &data.commands,
        ai_data: &data.ai_data,
        weapons: &data.weapons,
        ocls: &data.ocls,
        fx_lists: &data.fx_lists,
        crates: &data.crates,
        ranks: &data.ranks,
        special_powers: &data.special_powers,
        sciences: &data.sciences,
        armors: &data.armor,
        player_templates: &data.player_templates,
        body: BodyGlobals::new(&data.global_data),
        minefield: MinefieldGlobals::new(&data.global_data),
        terrain: Some(&terrain),
        art: None,
    };
    let detector_template = ctx.things.find_index(b"Detector").unwrap();
    let rebel_template = ctx.things.find_index(b"Rebel").unwrap();
    let mine = ctx.players.players[1].default_team;
    let neutral = ctx.players.players[0].default_team;
    let detector = new_object(&mut list, &mut ctx, detector_template, mine, 0).unwrap();
    list.objects[detector].position = [200.0, 200.0, 0.0];
    let rebel = new_object(&mut list, &mut ctx, rebel_template, neutral, 0).unwrap();
    list.objects[rebel].position = [230.0, 200.0, 0.0];
    let stealth: Vec<usize> = list.objects[rebel]
        .modules
        .iter()
        .enumerate()
        .filter(|(_, m)| matches!(m.state, ModuleState::Stealth { .. }))
        .map(|(i, _)| i)
        .collect();
    assert_eq!(stealth.len(), 2);
    let expires = |list: &ObjectList, module: usize| match list.objects[rebel].modules[module].state
    {
        ModuleState::Stealth {
            detection_expires_frame,
            ..
        } => detection_expires_frame,
        _ => unreachable!(),
    };
    // The innate module stealths it; the partition puts it in the cells.
    while list.objects[rebel].status & status_bit("STEALTHED") == 0 || ctx.frame < 2 {
        update_objects(&mut list, &mut ctx).unwrap();
    }
    // Up to the detector's next look that finds it.
    while expires(&list, stealth[1]) == 0 {
        assert!(ctx.frame < 200, "never detected");
        update_objects(&mut list, &mut ctx).unwrap();
    }
    assert_eq!(
        expires(&list, stealth[0]),
        0,
        "the first module is not getStealth"
    );
    // A frame on, both modules have updated, and the last one's expiry
    // holds the status.
    update_objects(&mut list, &mut ctx).unwrap();
    update_objects(&mut list, &mut ctx).unwrap();
    assert_ne!(list.objects[rebel].status & status_bit("DETECTED"), 0);
}
