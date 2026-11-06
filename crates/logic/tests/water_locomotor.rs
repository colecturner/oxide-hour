//! `AIUpdateInterface::isDoingGroundMovement` for the stock
//! `BasicBoatLocomotor`: a water-only locomotor is a non-air locomotor, so
//! when the pathfinder's cells (which pick the current locomotor) are
//! unknown, every possible choice still answers `!held && !falling`. Only
//! a set mixing air and non-air locomotors keeps `Unsupported`, because
//! there the pathfinder's choice decides. The tests create real INI
//! templates and objects, then take the pathfinder entry points that
//! dispatch through the predicate.
use iron_dunes_core::dict::{Dict, DictValue};
use iron_dunes_core::random::Random;
use iron_dunes_data::GameData;
use iron_dunes_formats::ini::LoadType;
use iron_dunes_logic::body::BodyGlobals;
use iron_dunes_logic::minefield::MinefieldGlobals;
use iron_dunes_logic::module::{AiState, ModuleState};
use iron_dunes_logic::object::{
    new_object, NewObjectContext, ObjectList, LAYER_GROUND,
};
use iron_dunes_logic::pathfind;
use iron_dunes_logic::physics::{is_doing_ground_movement, ALLOW_TO_FALL};
use iron_dunes_logic::player::{NewGameContext, PlayerList};
use iron_dunes_logic::properties::DISABLED_HELD;
use iron_dunes_logic::team::TeamFactory;
use iron_dunes_logic::terrain::Terrain;
use iron_dunes_map::height_map::WorldHeightMap;
use iron_dunes_map::sides::{SidesInfo, SidesList};

/// `BasicBoatLocomotor` and the engineering parts of
/// `CivilianVehiclePTBoat`, as defined in the stock INI; the two extra
/// locomotive templates are one non-air/air pair and an air-only one.
const OBJECTS: &str = "\
PlayerTemplate FactionAmerica
  Side = America
  PlayableSide = Yes
End
Locomotor BasicBoatLocomotor
  Surfaces             = WATER
  Speed                = 40
  SpeedDamaged         = 30
  TurnRate             = 30
  TurnRateDamaged      = 30
  Acceleration         = 30
  AccelerationDamaged  = 20
  Lift                 = 120
  LiftDamaged          = 80
  Braking              = 50
  MinTurnSpeed         = 0
  PreferredHeight      = 4
  AllowAirborneMotiveForce = Yes
  ZAxisBehavior        = SURFACE_RELATIVE_HEIGHT
  Appearance           = HOVER
  PitchStiffness       = 0.9
  RollStiffness        = 0.95
  PitchDamping         = 0.9
  RollDamping          = 0.9
  ForwardVelocityPitchFactor = -0.1
  LateralVelocityRollFactor = 0.1
  Apply2DFrictionWhenAirborne = Yes
  AirborneTargetingHeight = 30
  LocomotorWorksWhenDead = No
End
Locomotor GroundLegs
  Surfaces = GROUND
  Appearance = TWO_LEGS
  Speed = 30
  TurnRate = 360
  Acceleration = 100
  Braking = 100
End
Locomotor AirRotor
  Surfaces = AIR
  Appearance = HOVER
  ZAxisBehavior = SURFACE_RELATIVE_HEIGHT
  PreferredHeight = 10
  PreferredHeightDamping = 0.5
  Speed = 60
  TurnRate = 360
  Acceleration = 600
  Lift = 1800
  Braking = 600
  SpeedLimitZ = 60
  AllowAirborneMotiveForce = Yes
End
Object CivilianVehiclePTBoat
  KindOf = SELECTABLE VEHICLE BOAT
  Body = ActiveBody ModuleTag_03
    MaxHealth = 100.0
    InitialHealth = 100.0
  End
  Behavior = AIUpdateInterface ModuleTag_07
  End
  Behavior = PhysicsBehavior ModuleTag_08
    Mass = 30.0
  End
  Locomotor = SET_NORMAL BasicBoatLocomotor
  Geometry = BOX
  GeometryIsSmall = No
  GeometryMajorRadius = 48.0
  GeometryMinorRadius = 12.0
  GeometryHeight = 14.0
End
Object MixedSurfaceUnit
  KindOf = VEHICLE
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100.0
    InitialHealth = 100.0
  End
  Behavior = AIUpdateInterface ModuleTag_AI
  End
  Behavior = PhysicsBehavior ModuleTag_Physics
    Mass = 10.0
  End
  Locomotor = SET_NORMAL GroundLegs AirRotor
  Geometry = CYLINDER
  GeometryMajorRadius = 5
  GeometryHeight = 10
End
Object AirOnlyUnit
  KindOf = VEHICLE
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100.0
    InitialHealth = 100.0
  End
  Behavior = AIUpdateInterface ModuleTag_AI
  End
  Behavior = PhysicsBehavior ModuleTag_Physics
    Mass = 10.0
  End
  Locomotor = SET_NORMAL AirRotor
  Geometry = CYLINDER
  GeometryMajorRadius = 5
  GeometryHeight = 10
End
";

fn new_game() -> GameData {
    let mut data = GameData::default();
    data.init_upgrade_center();
    data.load_ini(OBJECTS.as_bytes(), LoadType::Overwrite, None)
        .unwrap();
    data
}

fn with_world<F>(f: F)
where
    F: for<'a> FnOnce(&mut ObjectList, &mut NewObjectContext<'a>),
{
    let mut data = new_game();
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
        set(b"playerIsHuman", DictValue::Bool(name == "Player_1"));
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
    data.name_keys = keys;

    let height_map = WorldHeightMap {
        width: 61,
        height: 61,
        data: vec![0; 61 * 61],
        boundaries: vec![(60, 60)],
        ..WorldHeightMap::default()
    };
    let terrain = Terrain::new(&height_map, &[], false);
    let mut list = ObjectList::default();
    list.partition.init(&data.global_data, Some(&terrain));
    let own = players.players[1].default_team.unwrap();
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
    f(&mut list, &mut ctx, own);
}

/// Make the object before `Pathfinder::newMap` classifies the map: the
/// original's `chooseBestLocomotorForPosition` then has no cell to read,
/// leaving `m_curLocomotor` unknown.
fn spawn_unknown(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    name: &[u8],
    team: usize,
    pos: [f32; 3],
) -> usize {
    let template = ctx.things.find_index(name).expect("a template");
    new_object(list, ctx, template, Some(team), 0).unwrap()
        .tap(|&object| {
            list.objects[object].position = pos;
        })
}

trait Tap {
    fn tap(self, f: impl FnOnce(&Self)) -> Self;
}
impl<T> Tap for T {
    fn tap(self, f: impl FnOnce(&Self)) -> Self {
        f(&self);
        self
    }
}

fn ai_state(list: &ObjectList, object: usize) -> &AiState {
    let module = pathfind::ai_module(list, object).expect("an AI module");
    match &list.objects[object].modules[module].state {
        ModuleState::Ai(ai) => ai,
        _ => unreachable!("an AI module"),
    }
}

fn physics_module(list: &ObjectList, object: usize) -> usize {
    list.objects[object]
        .modules
        .iter()
        .position(|m| matches!(m.state, ModuleState::Physics(_)))
        .expect("a physics module")
}

fn goal_unit(list: &ObjectList, cell: [i32; 2]) -> Option<usize> {
    list.pathfinder
        .cell(cell[0], cell[1])
        .expect("a mapped cell")
        .info
        .map(|info| info.goal_unit)
}

/// `Pathfinder::updateGoal` through the real dispatch: a boat answering
/// `Ok(true)` claims the ground cells around its goal, while an `Ok(false)`
/// one takes the aircraft branch and claims nothing.
fn update_goal_ground(
    list: &mut ObjectList,
    ctx: &NewObjectContext<'_>,
    object: usize,
    pos: [f32; 3],
) -> std::io::Result<()> {
    pathfind::update_goal(list, ctx, object, pos, LAYER_GROUND)
}

#[test]
fn a_water_only_boat_with_an_unknown_current_is_doing_ground_movement() {
    with_world(|list, ctx, own| {
        let boat = spawn_unknown(list, ctx, b"CivilianVehiclePTBoat", own, [250.0, 250.0, 0.0]);
        pathfind::new_map(list, ctx);

        let template = ctx
            .locomotors
            .templates
            .values()
            .find(|t| t.name.as_slice() == b"BasicBoatLocomotor")
            .expect("BasicBoatLocomotor");
        assert_eq!(template.surfaces, 1 << 1, "BasicBoatLocomotor is WATER");
        assert_eq!(template.max_speed, 40.0);
        assert_eq!(template.max_speed_damaged, 30.0);

        let ai = ai_state(list, boat);
        assert_eq!(ai.current_locomotor, None);
        assert!(!ai.current_locomotor_known);
        assert_eq!(ai.locomotor_set.valid_surfaces, 1 << 1);

        let ai = ai_state(list, boat);
        assert_eq!(
            is_doing_ground_movement(list, ctx, boat, ai),
            Ok(true),
            "a water-only locomotor is doing ground movement"
        );

        update_goal_ground(list, ctx, boat, [250.0, 250.0, 0.0]).unwrap();
        let ai = ai_state(list, boat);
        assert_eq!(ai.pathfind_goal_cell, [25, 25]);
        assert_eq!(ai.destination_layer, Some(LAYER_GROUND));
        assert_eq!(goal_unit(list, [25, 25]), Some(list.objects[boat].id));
    });
}

#[test]
fn a_held_boat_is_not_doing_ground_movement() {
    with_world(|list, ctx, own| {
        let boat = spawn_unknown(list, ctx, b"CivilianVehiclePTBoat", own, [250.0, 250.0, 0.0]);
        pathfind::new_map(list, ctx);
        list.objects[boat].disabled_mask = 1 << DISABLED_HELD;

        let ai = ai_state(list, boat);
        assert_eq!(
            is_doing_ground_movement(list, ctx, boat, ai),
            Ok(false),
            "a held object is not doing ground movement"
        );

        update_goal_ground(list, ctx, boat, [250.0, 250.0, 0.0]).unwrap();
        let ai = ai_state(list, boat);
        assert_eq!(ai.pathfind_goal_cell, [-1, -1]);
        assert_eq!(ai.destination_layer, None);
        assert_eq!(goal_unit(list, [25, 25]), None);
    });
}

#[test]
fn a_falling_boat_is_not_doing_ground_movement() {
    with_world(|list, ctx, own| {
        // Ten cells above the flat ground, and allowed to fall.
        let boat = spawn_unknown(list, ctx, b"CivilianVehiclePTBoat", own, [250.0, 250.0, 100.0]);
        pathfind::new_map(list, ctx);
        let module = physics_module(list, boat);
        let ModuleState::Physics(physics) = &mut list.objects[boat].modules[module].state else {
            unreachable!("a physics module")
        };
        physics.flags |= ALLOW_TO_FALL;

        let ai = ai_state(list, boat);
        assert_eq!(
            is_doing_ground_movement(list, ctx, boat, ai),
            Ok(false),
            "airborne with ALLOW_TO_FALL is not doing ground movement"
        );

        update_goal_ground(list, ctx, boat, [250.0, 250.0, 100.0]).unwrap();
        let ai = ai_state(list, boat);
        assert_eq!(ai.pathfind_goal_cell, [-1, -1]);
        assert_eq!(ai.destination_layer, None);
        assert_eq!(goal_unit(list, [25, 25]), None);
    });
}

#[test]
fn a_mixed_air_and_non_air_set_keeps_the_unknown_locomotor_stop() {
    with_world(|list, ctx, own| {
        let mixed = spawn_unknown(list, ctx, b"MixedSurfaceUnit", own, [250.0, 250.0, 0.0]);
        pathfind::new_map(list, ctx);

        let ai = ai_state(list, mixed);
        assert_eq!(ai.current_locomotor, None);
        assert!(!ai.current_locomotor_known);
        assert_eq!(ai.locomotor_set.valid_surfaces, (1 << 0) | (1 << 3));

        let error = is_doing_ground_movement(list, ctx, mixed, ai).unwrap_err();
        assert_eq!(error.kind(), std::io::ErrorKind::Unsupported);
        assert_eq!(
            error.to_string(),
            "the current locomotor, which the pathfinder's cells pick, is not known"
        );

        let error = update_goal_ground(list, ctx, mixed, [250.0, 250.0, 0.0]).unwrap_err();
        assert_eq!(error.kind(), std::io::ErrorKind::Unsupported);
        assert_eq!(
            error.to_string(),
            "the current locomotor, which the pathfinder's cells pick, is not known"
        );
    });
}

#[test]
fn an_air_only_set_is_not_doing_ground_movement() {
    with_world(|list, ctx, own| {
        let air = spawn_unknown(list, ctx, b"AirOnlyUnit", own, [250.0, 250.0, 0.0]);
        pathfind::new_map(list, ctx);

        let ai = ai_state(list, air);
        assert_eq!(ai.current_locomotor, None);
        assert!(!ai.current_locomotor_known);
        assert_eq!(ai.locomotor_set.valid_surfaces, 1 << 3);

        assert_eq!(
            is_doing_ground_movement(list, ctx, air, ai),
            Ok(false),
            "air only is never ground movement"
        );

        update_goal_ground(list, ctx, air, [250.0, 250.0, 0.0]).unwrap();
        let ai = ai_state(list, air);
        assert_eq!(ai.pathfind_goal_cell, [-1, -1]);
        assert_eq!(ai.destination_layer, None);
        assert_eq!(goal_unit(list, [25, 25]), None);
    });
}
