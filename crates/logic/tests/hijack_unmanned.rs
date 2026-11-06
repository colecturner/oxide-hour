// `PhysicsBehavior::onCollide`'s ignored-obstacle branch: an infantry that
// ignores an unmanned vehicle becomes its new pilot. The vehicle loses
// `DISABLED_UNMANNED`, is marked captured, defects to the infantry's team
// with no detection time, takes the infantry's name and the infantry is
// destroyed. Non-infantry and already-manned (not `DISABLED_UNMANNED`)
// vehicles keep the original ignore return; a vehicle already on the
// infantry's team is still hijacked because `defect`'s same-team early
// return does not stop the surrounding effects (PhysicsUpdate.cpp,
// Object.cpp, ScriptEngine.cpp).
use iron_dunes_core::dict::{Dict, DictValue};
use iron_dunes_core::random::Random;
use iron_dunes_data::GameData;
use iron_dunes_formats::ini::LoadType;
use iron_dunes_logic::ai_player::new_map;
use iron_dunes_logic::body::BodyGlobals;
use iron_dunes_logic::minefield::MinefieldGlobals;
use iron_dunes_logic::module::ModuleState;
use iron_dunes_logic::object::{
    new_object, set_position, NewObjectContext, ObjectList, INVALID_ID, OBJECT_STATUS_DESTROYED,
};
use iron_dunes_logic::partition;
use iron_dunes_logic::pathfind;
use iron_dunes_logic::physics::Physics;
use iron_dunes_logic::player::{NewGameContext, PlayerList};
use iron_dunes_logic::script_engine::ScriptEngine;
use iron_dunes_logic::team::TeamFactory;
use iron_dunes_logic::terrain::Terrain;
use iron_dunes_map::height_map::WorldHeightMap;
use iron_dunes_map::sides::{SidesInfo, SidesList};

/// `DISABLED_UNMANNED` (bit 5), which `PhysicsBehavior` holds privately.
const DISABLED_UNMANNED: u32 = 1 << 5;
/// `Object.cpp`'s `FOREVER`, the frame `setDisabled` disables until.
const FOREVER: u32 = 0x3fff_ffff;

const OBJECTS: &str = "\
PlayerTemplate FactionAmerica
  Side = America
  PlayableSide = Yes
End
Locomotor Legs
  MinSpeed = 1
  Surfaces = GROUND
  Speed = 30
  MinTurnSpeed = 0
  TurnRate = 360
  Acceleration = 100
  Braking = 100
  Appearance = TWO_LEGS
End
Locomotor Treads
  MinSpeed = 1
  Surfaces = GROUND
  Speed = 30
  MinTurnSpeed = 0
  TurnRate = 360
  Acceleration = 100
  Braking = 100
  Appearance = TREADS
End
Object GLAVehicleTechnical
  KindOf = VEHICLE
  VisionRange = 0
  Geometry = BOX
  GeometryMajorRadius = 8
  GeometryMinorRadius = 5
  GeometryHeight = 7
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 200
    InitialHealth = 200
  End
  Behavior = PhysicsBehavior ModuleTag_Physics
    Mass = 10
    AllowCollideForce = Yes
  End
End
Object GLAInfantryHijacker
  KindOf = INFANTRY
  VisionRange = 0
  Geometry = CYLINDER
  GeometryMajorRadius = 3
  GeometryMinorRadius = 3
  GeometryHeight = 8
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100
    InitialHealth = 100
  End
  Behavior = AIUpdateInterface ModuleTag_AI
  End
  Behavior = PhysicsBehavior ModuleTag_Physics
    Mass = 1
    AllowCollideForce = Yes
  End
  Locomotor = SET_NORMAL Legs
End
Object GLAVehicleTank
  KindOf = VEHICLE
  VisionRange = 0
  Geometry = BOX
  GeometryMajorRadius = 8
  GeometryMinorRadius = 5
  GeometryHeight = 7
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 400
    InitialHealth = 400
  End
  Behavior = AIUpdateInterface ModuleTag_AI
  End
  Behavior = PhysicsBehavior ModuleTag_Physics
    Mass = 20
    AllowCollideForce = Yes
  End
  Locomotor = SET_NORMAL Treads
End
";

fn with_game<F>(f: F)
where
    F: for<'a> FnOnce(&mut ObjectList, &mut NewObjectContext<'a>, usize, usize),
{
    let mut data = GameData::default();
    data.load_ini(OBJECTS.as_bytes(), LoadType::Overwrite, None)
        .unwrap();
    let mut keys = std::mem::take(&mut data.name_keys);
    let mut sides = SidesList::default();
    for (name, human) in [("", false), ("Human", true), ("Computer", false)] {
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
    let human = players
        .players
        .iter()
        .position(|p| p.player_type == iron_dunes_logic::player::PlayerType::Human)
        .expect("a human player");
    let computer = players
        .players
        .iter()
        .position(|p| p.ai.is_some())
        .expect("a computer player");
    let height_map = WorldHeightMap {
        width: 21,
        height: 21,
        data: vec![0; 21 * 21],
        boundaries: vec![(20, 20)],
        ..WorldHeightMap::default()
    };
    let terrain = Terrain::new(&height_map, &[], false);
    data.global_data.partition_cell_size = 40.0;
    let mut list = ObjectList::default();
    list.partition.init(&data.global_data, Some(&terrain));
    list.scripts = Some(Box::new(ScriptEngine::default()));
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
        force_idle_frames: 1000,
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
    new_map(&mut list, &mut ctx).unwrap();
    f(&mut list, &mut ctx, human, computer);
}

fn template(ctx: &NewObjectContext<'_>, name: &[u8]) -> usize {
    ctx.things.find_index(name).expect("a template")
}

fn spawn(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    name: &[u8],
    team: usize,
    pos: [f32; 3],
) -> usize {
    let object = new_object(list, ctx, template(ctx, name), Some(team), 0).unwrap();
    set_position(list, ctx, object, pos).unwrap();
    object
}

/// `AIUpdateInterface::setIgnoredObstacle`: the AI paths and collides
/// through this object, which is what puts the collision in the branch
/// under test.
fn ignore(list: &mut ObjectList, object: usize, obstacle: usize) {
    let module = pathfind::ai_module(list, object).expect("an AI module");
    let id = list.objects[obstacle].id;
    let ModuleState::Ai(ai) = &mut list.objects[object].modules[module].state else {
        unreachable!("an AI module");
    };
    ai.ignore_obstacle = id;
}

fn physics_state(list: &ObjectList, object: usize) -> &Physics {
    let module = list.objects[object]
        .modules
        .iter()
        .position(|m| matches!(m.state, ModuleState::Physics(_)))
        .expect("a physics module");
    let ModuleState::Physics(p) = &list.objects[object].modules[module].state else {
        unreachable!("a physics module")
    };
    p
}

/// Whether the partition manager would find these two geometries touching.
fn overlaps(list: &ObjectList, a: usize, b: usize) -> bool {
    let info = |i: usize| {
        let object = &list.objects[i];
        iron_dunes_logic::collide::CollideInfo {
            position: object.position,
            geom: object.geometry,
            angle: object.orientation,
        }
    };
    iron_dunes_logic::collide::collide_test(
        &info(a),
        &info(b),
        &mut iron_dunes_logic::collide::CollideLocAndNormal::default(),
    )
}

fn setup(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    vehicle: &[u8],
    pilot: &[u8],
    vehicle_team: usize,
    pilot_team: usize,
) -> (usize, usize) {
    let vehicle = spawn(list, ctx, vehicle, vehicle_team, [100.0, 100.0, 0.0]);
    let pilot = spawn(list, ctx, pilot, pilot_team, [100.0, 100.0, 0.0]);
    // A real script name for the pilot, so the transfer has one to move.
    list.objects[pilot].name = b"Pilot".to_vec();
    // `setDisabled( DISABLED_UNMANNED )`, as the KILL_PILOT/snipe path
    // leaves it: disabled until forever, then the infantry ignores it.
    list.objects[vehicle].disabled_till_frame[5] = FOREVER;
    list.objects[vehicle].disabled_mask |= DISABLED_UNMANNED;
    ignore(list, pilot, vehicle);
    (vehicle, pilot)
}

#[test]
fn an_infantry_ignoring_an_unmanned_vehicle_becomes_its_pilot() {
    with_game(|list, ctx, human, computer| {
        let human_team = ctx.players.players[human].default_team.unwrap();
        let computer_team = ctx.players.players[computer].default_team.unwrap();
        let (technical, hijacker) = setup(
            list,
            ctx,
            b"GLAVehicleTechnical",
            b"GLAInfantryHijacker",
            human_team,
            computer_team,
        );

        assert!(overlaps(list, technical, hijacker));
        partition::update(list, ctx).unwrap();

        // `other->defect( obj->getTeam(), 0 )`.
        assert_eq!(list.objects[technical].team, computer_team);
        // `other->clearDisabled( DISABLED_UNMANNED )`.
        assert_eq!(list.objects[technical].disabled_mask & DISABLED_UNMANNED, 0);
        assert_eq!(list.objects[technical].disabled_till_frame[5], 0);
        // `other->setCaptured( true )`.
        assert!(list.objects[technical].captured);
        // `transferObjectName( obj->getName(), other )`.
        assert_eq!(list.objects[technical].name, b"Pilot");
        // `destroyObject( obj )`.
        assert_ne!(list.objects[hijacker].status & OBJECT_STATUS_DESTROYED, 0);
        assert!(list.objects_to_destroy.contains(&hijacker));
    });
}

#[test]
fn a_non_infantry_ignoring_an_unmanned_vehicle_does_not_hijack_it() {
    with_game(|list, ctx, human, computer| {
        let human_team = ctx.players.players[human].default_team.unwrap();
        let computer_team = ctx.players.players[computer].default_team.unwrap();
        let (technical, tank) = setup(
            list,
            ctx,
            b"GLAVehicleTechnical",
            b"GLAVehicleTank",
            human_team,
            computer_team,
        );
        let before = physics_state(list, technical).clone();

        assert!(overlaps(list, technical, tank));
        partition::update(list, ctx).unwrap();

        assert!(!list.objects[technical].captured);
        assert_eq!(list.objects[technical].team, human_team);
        assert_ne!(list.objects[technical].disabled_mask & DISABLED_UNMANNED, 0);
        assert_eq!(list.objects[technical].disabled_till_frame[5], FOREVER);
        assert!(list.objects[technical].name.is_empty());
        assert_eq!(list.objects[tank].status & OBJECT_STATUS_DESTROYED, 0);
        // EA returns at an ignored obstacle before the force: the tank
        // ignores the technical (`PhysicsUpdate.cpp:1234-1238`) and the
        // technical returns on the tank's ignore in the other direction,
        // so neither physics module is pushed.
        let after = physics_state(list, technical);
        assert_eq!(after.accel, before.accel);
        assert_eq!(after.vel, before.vel);
        assert_eq!(after.last_collidee, INVALID_ID);
        assert_eq!(physics_state(list, tank).last_collidee, INVALID_ID);
    });
}

#[test]
fn an_infantry_ignoring_a_manned_vehicle_only_ignores_it() {
    with_game(|list, ctx, human, computer| {
        let human_team = ctx.players.players[human].default_team.unwrap();
        let computer_team = ctx.players.players[computer].default_team.unwrap();
        let (technical, hijacker) = setup(
            list,
            ctx,
            b"GLAVehicleTechnical",
            b"GLAInfantryHijacker",
            human_team,
            computer_team,
        );
        // Not `DISABLED_UNMANNED`: the ordinary ignore return applies.
        list.objects[technical].disabled_mask &= !DISABLED_UNMANNED;
        list.objects[technical].disabled_till_frame[5] = 0;
        let before = physics_state(list, technical).clone();

        assert!(overlaps(list, technical, hijacker));
        partition::update(list, ctx).unwrap();

        assert!(!list.objects[technical].captured);
        assert_eq!(list.objects[technical].team, human_team);
        assert!(list.objects[technical].name.is_empty());
        assert_eq!(list.objects[hijacker].status & OBJECT_STATUS_DESTROYED, 0);
        let after = physics_state(list, technical);
        assert_eq!(after.accel, before.accel);
        assert_eq!(after.vel, before.vel);
        assert_eq!(after.last_collidee, INVALID_ID);
    });
}

#[test]
fn a_vehicle_on_the_infantry_team_is_still_hijacked() {
    with_game(|list, ctx, human, _computer| {
        let human_team = ctx.players.players[human].default_team.unwrap();
        let (technical, hijacker) = setup(
            list,
            ctx,
            b"GLAVehicleTechnical",
            b"GLAInfantryHijacker",
            human_team,
            human_team,
        );

        partition::update(list, ctx).unwrap();

        // `defect`'s same-team early return does not stop the other effects.
        assert_eq!(list.objects[technical].team, human_team);
        assert_eq!(list.objects[technical].disabled_mask & DISABLED_UNMANNED, 0);
        assert_eq!(list.objects[technical].disabled_till_frame[5], 0);
        assert!(list.objects[technical].captured);
        assert_eq!(list.objects[technical].name, b"Pilot");
        assert_ne!(list.objects[hijacker].status & OBJECT_STATUS_DESTROYED, 0);
        assert!(list.objects_to_destroy.contains(&hijacker));
    });
}
