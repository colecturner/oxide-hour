// A flyer with no `DockStart` bone recenters on the dock for its move in;
// a ground docker stays where it is. `DockUpdate::getEnterPosition`.
use iron_dunes_core::dict::{Dict, DictValue};
use iron_dunes_core::random::Random;
use iron_dunes_data::GameData;
use iron_dunes_formats::ini::LoadType;
use iron_dunes_logic::body::BodyGlobals;
use iron_dunes_logic::frame::update_objects;
use iron_dunes_logic::minefield::MinefieldGlobals;
use iron_dunes_logic::module::{AiStateId, DockStage, ModuleState};
use iron_dunes_logic::object::{new_object, set_position, NewObjectContext, ObjectList};
use iron_dunes_logic::pathfind;
use iron_dunes_logic::player::{NewGameContext, PlayerList, PlayerType};
use iron_dunes_logic::team::TeamFactory;
use iron_dunes_map::height_map::WorldHeightMap;
use iron_dunes_map::sides::{SidesInfo, SidesList};

const OBJECTS: &str = "\
PlayerTemplate FactionAmerica
  Side = America
  PlayableSide = Yes
End
Locomotor Air
  Surfaces = AIR
  Appearance = HOVER
  ZAxisBehavior = ABSOLUTE_HEIGHT
  PreferredHeight = 0
  Lift = 3600
  Speed = 60
  MinSpeed = 30
  Acceleration = 300
  Braking = 300
  TurnRate = 360
End
Locomotor Wheels
  Surfaces = GROUND
  Speed = 30
  MinSpeed = 1
  Acceleration = 100
  Braking = 100
  TurnRate = 360
  MinTurnSpeed = 0
  Appearance = FOUR_WHEELS
End
Object Stash
  Behavior = SupplyWarehouseCreate ModuleTag_Create
  End
  Behavior = SupplyWarehouseDockUpdate ModuleTag_Dock
    NumberApproachPositions = 2
    StartingBoxes = 3
  End
  Geometry = CYLINDER
  GeometryMajorRadius = 15.0
End
Object Depot
  Behavior = SupplyCenterCreate ModuleTag_Create
  End
  Behavior = SupplyCenterDockUpdate ModuleTag_Dock
    NumberApproachPositions = 2
  End
  Geometry = CYLINDER
  GeometryMajorRadius = 20.0
End
Object AirTruck
  Behavior = PhysicsBehavior ModuleTag_Physics
    Mass = 10
  End
  Behavior = ChinookAIUpdate ModuleTag_AI
    MaxBoxes = 2
    SupplyWarehouseActionDelay = 3
    SupplyWarehouseScanDistance = 1000
  End
  Behavior = TransportContain ModuleTag_Contain
    ContainMax = 2
  End
  Locomotor = SET_NORMAL Air
  Geometry = CYLINDER
  GeometryMajorRadius = 5.0
End
Object GroundTruck
  Behavior = PhysicsBehavior ModuleTag_Physics
    Mass = 10
  End
  Behavior = SupplyTruckAIUpdate ModuleTag_AI
    MaxBoxes = 2
    SupplyWarehouseActionDelay = 3
    SupplyWarehouseScanDistance = 1000
  End
  Locomotor = SET_NORMAL Wheels
  Geometry = CYLINDER
  GeometryMajorRadius = 5.0
End
";

struct Game {
    data: GameData,
    players: PlayerList,
    teams: TeamFactory,
}

fn new_game() -> Game {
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
    let mut ctx = NewGameContext {
        name_keys: &mut keys,
        player_templates: &mut data.player_templates,
        default_starting_cash: 0,
        game_info_starting_cash: None,
        force_skirmish_ai: false,
        ranks: &data.ranks,
        network: false,
        waypoints: &[],
    };
    players.new_game(&mut teams, &mut sides, &mut ctx).unwrap();
    data.name_keys = keys;
    Game {
        data,
        players,
        teams,
    }
}

/// The dock machine's stage and the entry move's goal, if it is docking.
fn dock_entry(list: &ObjectList, dock: usize) -> Option<([f32; 3], DockStage)> {
    let module = list.objects[dock]
        .modules
        .iter()
        .position(|m| matches!(m.state, ModuleState::Ai(_)))?;
    let ModuleState::Ai(ai) = &list.objects[dock].modules[module].state else {
        unreachable!();
    };
    let AiStateId::Dock(state) = &ai.machine.as_ref()?.state else {
        return None;
    };
    Some((state.move_to.goal_position, state.stage))
}

/// Force `template` to want supplies, then run until it moves in to the
/// only stash: its approach goal, entry goal and the stash's position.
fn entry_position(template: &[u8]) -> ([f32; 3], [f32; 3], [f32; 3], [f32; 3]) {
    let Game {
        mut data,
        mut players,
        mut teams,
    } = new_game();
    let height_map = WorldHeightMap {
        width: 61,
        height: 41,
        data: vec![0; 61 * 41],
        boundaries: vec![(60, 40)],
        ..WorldHeightMap::default()
    };
    let terrain = iron_dunes_logic::terrain::Terrain::new(&height_map, &[], false);
    let mut list = ObjectList::default();
    list.partition.init(&data.global_data, Some(&terrain));
    players.players[1].player_type = PlayerType::Computer;
    let player = players.players[1].default_team;
    let mut random = Random::new(1);
    let mut keys = std::mem::take(&mut data.name_keys);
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
    pathfind::new_map(&mut list, &ctx);
    let mut make = |list: &mut ObjectList, name: &[u8], at: [f32; 3]| {
        let thing = data.things.find_index(name).unwrap();
        let made = new_object(list, &mut ctx, thing, player, 0).unwrap();
        set_position(list, &ctx, made, at).unwrap();
        made
    };
    let stash = make(&mut list, b"Stash", [150.0, 200.0, 0.0]);
    let stash_at = list.objects[stash].position;
    let depot = make(&mut list, b"Depot", [300.0, 200.0, 0.0]);
    let docker = make(&mut list, template, [220.0, 150.0, 0.0]);
    iron_dunes_logic::upgrade::on_build_complete(&mut list, depot, &mut ctx).unwrap();
    let module = list.objects[docker]
        .modules
        .iter()
        .position(|m| matches!(m.state, ModuleState::Ai(_)))
        .unwrap();
    let ModuleState::Ai(ai) = &mut list.objects[docker].modules[module].state else {
        unreachable!();
    };
    ai.force_wanting = true;
    let mut approach = None;
    let mut seen = None;
    for _ in 0..3000 {
        update_objects(&mut list, &mut ctx).unwrap();
        let Some((goal, stage)) = dock_entry(&list, docker) else {
            continue;
        };
        seen = Some((goal, stage));
        if stage == DockStage::MoveToEntry {
            return (
                approach.expect("an approach"),
                goal,
                stash_at,
                list.objects[docker].position,
            );
        }
        if stage == DockStage::Approach {
            approach.get_or_insert(goal);
        }
    }
    panic!("no move in to the stash: last {seen:?}");
}

fn distance_sqr(a: [f32; 3], b: [f32; 3]) -> f32 {
    (a[0] - b[0]) * (a[0] - b[0]) + (a[1] - b[1]) * (a[1] - b[1]) + (a[2] - b[2]) * (a[2] - b[2])
}

#[test]
fn a_flying_docker_without_an_entry_bone_recenters_on_the_dock() {
    let (approach, entry, stash, _) = entry_position(b"AirTruck");
    // The entry move is adjusted to the mover's footprint, but it is at the
    // dock object's own position: it lands within the stash's radius.
    assert!(
        distance_sqr(entry, stash) < 100.0,
        "entry {entry:?} stash {stash:?}"
    );
    // An airborne docker's approach search ignores the dock
    // (`reference/ea-DockUpdate.cpp:477-478`: "Flyers can ignore us, so they
    // can approach right over us"), so the clean spot is the boneless bias
    // point itself, over the stash and short of the flyer's start.
    assert!(
        distance_sqr(approach, stash) < 100.0,
        "entry {entry:?} approach {approach:?} stash {stash:?}"
    );
    assert_ne!(entry, approach, "entry {entry:?} approach {approach:?}");
}

#[test]
fn a_ground_docker_without_an_entry_bone_stays_where_it_is() {
    let (approach, entry, _, docker) = entry_position(b"GroundTruck");
    // The entry move is at the ground docker's current position (adjusted to
    // its footprint), which is the approach position it stopped at.
    assert!(
        distance_sqr(entry, docker) < 1.0,
        "entry {entry:?} docker {docker:?}"
    );
    assert_eq!(entry, approach);
}
