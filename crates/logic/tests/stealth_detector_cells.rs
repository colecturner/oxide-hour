//! `StealthDetectorUpdate::update` finds stealthed objects with
//! `iterateObjectsInRange(self, range, FROM_CENTER_2D)`
//! (`reference/community-StealthDetectorUpdate.cpp:184-206`), which walks
//! the partition's cells. `registerObject` only makes the new data dirty
//! (`reference/ea-PartitionManager.cpp:2838-2865, 2236-2269`); the cells are
//! found by `PartitionManager::update`, after the objects update. So an
//! object registered during a frame, such as a new one or a hijacker whose
//! vehicle has just died (`HijackerUpdate.cpp:110-111`), is not seen by a
//! detector due that frame, and the enemies it would wake stay asleep.
use iron_dunes_core::dict::{Dict, DictValue};
use iron_dunes_core::random::Random;
use iron_dunes_data::GameData;
use iron_dunes_formats::ini::LoadType;
use iron_dunes_logic::body::BodyGlobals;
use iron_dunes_logic::death::status_bit;
use iron_dunes_logic::frame::update_objects;
use iron_dunes_logic::minefield::MinefieldGlobals;
use iron_dunes_logic::module::ModuleState;
use iron_dunes_logic::object::{new_object, NewObjectContext, ObjectList};
use iron_dunes_logic::player::{NewGameContext, PlayerList};
use iron_dunes_logic::team::TeamFactory;
use iron_dunes_logic::terrain::Terrain;
use iron_dunes_map::height_map::WorldHeightMap;
use iron_dunes_map::sides::{SidesInfo, SidesList};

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
Object Sneak
  KindOf = INFANTRY
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100
    InitialHealth = 100
  End
  Behavior = StealthUpdate ModuleTag_Stealth
    InnateStealth = Yes
    StealthDelay = 0
  End
  Geometry = CYLINDER
  GeometryMajorRadius = 4
  GeometryHeight = 8
End
";

#[test]
fn a_stealthed_object_registered_this_frame_is_not_detected_until_the_next_look() {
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
    let sneak_template = ctx.things.find_index(b"Sneak").unwrap();
    let mine = ctx.players.players[1].default_team;
    let neutral = ctx.players.players[0].default_team;
    let detector = new_object(&mut list, &mut ctx, detector_template, mine, 0).unwrap();
    list.objects[detector].position = [200.0, 200.0, 0.0];
    let module = list.objects[detector]
        .modules
        .iter()
        .position(|m| matches!(m.state, ModuleState::StealthDetector { .. }))
        .unwrap();
    let due = |list: &ObjectList| {
        list.objects[detector].modules[module]
            .update
            .unwrap()
            .next_call_frame()
    };
    // Up to the frame of the detector's first look.
    while ctx.frame < due(&list) {
        update_objects(&mut list, &mut ctx).unwrap();
    }
    let look = ctx.frame;
    let expires = |list: &ObjectList, sneak: usize| {
        list.objects[sneak]
            .modules
            .iter()
            .find_map(|m| match m.state {
                ModuleState::Stealth {
                    detection_expires_frame,
                    ..
                } => Some(detection_expires_frame),
                _ => None,
            })
            .unwrap()
    };
    // Made, stealthed and in range just before that frame's update.
    let sneak = new_object(&mut list, &mut ctx, sneak_template, neutral, 0).unwrap();
    list.objects[sneak].position = [230.0, 200.0, 0.0];
    list.objects[sneak].status |= status_bit("STEALTHED");
    update_objects(&mut list, &mut ctx).unwrap();
    assert_eq!(due(&list), look + 15, "the detector looked on frame {look}");
    assert_eq!(
        expires(&list, sneak),
        0,
        "not in the cells yet on frame {look}"
    );
    // Its next look, 15 frames on, finds it until just after the one
    // after.
    while ctx.frame <= look + 15 {
        update_objects(&mut list, &mut ctx).unwrap();
    }
    assert_eq!(expires(&list, sneak), look + 15 + 16);
}
