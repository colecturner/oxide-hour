//! `AIUpdateInterface::isDoingGroundMovement` for the stock
//! `BasicBoatLocomotor`: a chosen water locomotor is a non-air locomotor,
//! so it is doing ground movement. Where the pathfinder's cells (which
//! choose the current locomotor) are unknown, a water-only set can be left
//! with no current locomotor on a cell it does not match, and EA's null
//! current is not ground movement; such a set no longer stops. Only a set
//! mixing air and non-air locomotors keeps `Unsupported`, because there the
//! pathfinder's choice decides. The tests create real INI templates and
//! objects, then take the pathfinder entry points that dispatch through the
//! predicate.
use iron_dunes_core::dict::{Dict, DictValue};
use iron_dunes_core::random::Random;
use iron_dunes_data::GameData;
use iron_dunes_formats::ini::LoadType;
use iron_dunes_logic::body::BodyGlobals;
use iron_dunes_logic::minefield::MinefieldGlobals;
use iron_dunes_logic::module::{AiState, ModuleState};
use iron_dunes_logic::object::{
    new_object, set_position, NewObjectContext, ObjectId, ObjectList, LAYER_GROUND,
};
use iron_dunes_logic::pathfind;
use iron_dunes_logic::physics::{is_doing_ground_movement, ALLOW_TO_FALL};
use iron_dunes_logic::player::{NewGameContext, PlayerList};
use iron_dunes_logic::properties::DISABLED_HELD;
use iron_dunes_logic::team::TeamFactory;
use iron_dunes_logic::terrain::{Bridge, BridgeInfo, Terrain};
use iron_dunes_map::height_map::WorldHeightMap;
use iron_dunes_map::polygon_trigger::PolygonTrigger;
use iron_dunes_map::sides::{SidesInfo, SidesList};

/// `BasicBoatLocomotor` and the engineering parts of
/// `CivilianVehiclePTBoat`, as defined in the stock INI; the two extra
/// locomotor templates make a ground/air pair and an air-only set.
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

/// The stock map has water where the boat is placed to choose its water
/// locomotor; the dry map has none.
fn water_triggers() -> Vec<PolygonTrigger> {
    vec![PolygonTrigger {
        is_water_area: true,
        points: vec![[0, 0, 50], [610, 0, 50], [610, 610, 50], [0, 610, 50]],
        ..PolygonTrigger::default()
    }]
}

fn with_world<F>(water: bool, f: F)
where
    F: for<'a> FnOnce(&mut ObjectList, &mut NewObjectContext<'a>, usize),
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
    let triggers = if water { water_triggers() } else { Vec::new() };
    let terrain = Terrain::new(&height_map, &triggers, false);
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

fn spawn(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    name: &[u8],
    team: usize,
    pos: [f32; 3],
) -> usize {
    let template = ctx.things.find_index(name).expect("a template");
    let object = new_object(list, ctx, template, Some(team), 0).unwrap();
    set_position(list, ctx, object, pos).unwrap();
    object
}

/// Make the object before `Pathfinder::newMap` classifies the map: the
/// original's `chooseBestLocomotorForPosition` then has no cell to read,
/// leaving `m_curLocomotor` unknown.
fn spawn_before_map(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    name: &[u8],
    team: usize,
    pos: [f32; 3],
) -> usize {
    let template = ctx.things.find_index(name).expect("a template");
    let object = new_object(list, ctx, template, Some(team), 0).unwrap();
    set_position(list, ctx, object, pos).unwrap();
    object
}

/// A vertical bridge makes `Pathfinder::newMap` fail to classify the cells,
/// as it does for a bridge whose height cannot be read: production then
/// makes the ordinary map objects after `newMap`, so their current
/// locomotor stays unknown too.
fn make_map_unclassifiable(list: &mut ObjectList) {
    let info = BridgeInfo {
        from: [0.0, 0.0, 0.0],
        to: [0.0, 0.0, 10.0],
        bridge_width: 10.0,
        from_left: [0.0, 0.0, 0.0],
        from_right: [10.0, 0.0, 0.0],
        to_left: [0.0, 0.0, 10.0],
        to_right: [10.0, 0.0, 10.0],
    };
    let mut bridge = Bridge::new(b"TestBridge".to_vec(), info);
    bridge.layer = list.pathfinder.add_bridge(list.bridges.len());
    list.bridges.push(bridge);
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

fn goal_unit(list: &ObjectList, cell: [i32; 2]) -> Option<ObjectId> {
    list.pathfinder
        .cell(cell[0], cell[1])
        .expect("a mapped cell")
        .info
        .map(|info| info.goal_unit)
}

fn goal_aircraft(list: &ObjectList, cell: [i32; 2]) -> Option<ObjectId> {
    list.pathfinder
        .cell(cell[0], cell[1])
        .expect("a mapped cell")
        .info
        .map(|info| info.goal_aircraft)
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
fn a_water_only_boat_with_a_known_water_current_is_doing_ground_movement() {
    with_world(true, |list, ctx, own| {
        pathfind::new_map(list, ctx);
        let boat = spawn(
            list,
            ctx,
            b"CivilianVehiclePTBoat",
            own,
            [250.0, 250.0, 0.0],
        );

        let template = ctx
            .locomotors
            .templates
            .values()
            .find(|t| t.name.as_slice() == b"BasicBoatLocomotor")
            .expect("BasicBoatLocomotor");
        assert_eq!(template.surfaces, 1 << 1, "BasicBoatLocomotor is WATER");
        // `parseVelocityReal` stores Speed in distance per frame.
        assert_eq!(
            template.max_speed,
            iron_dunes_data::fields::velocity_secs_to_frames(40.0)
        );
        assert_eq!(
            template.max_speed_damaged,
            iron_dunes_data::fields::velocity_secs_to_frames(30.0)
        );
        // A water cell accepts WATER | AIR; the first matching locomotor is
        // the boat's water one.
        assert_eq!(
            list.pathfinder
                .valid_surfaces_at(iron_dunes_logic::object::LAYER_GROUND, 250.0, 250.0),
            Some(1 << 1 | 1 << 3)
        );

        let ai = ai_state(list, boat);
        assert_eq!(ai.current_locomotor, Some(0));
        assert!(ai.current_locomotor_known);
        assert_eq!(ai.locomotor_set.valid_surfaces, 1 << 1);

        assert!(
            is_doing_ground_movement(list, ctx, boat, ai).unwrap(),
            "a water locomotor is doing ground movement"
        );

        update_goal_ground(list, ctx, boat, [250.0, 250.0, 0.0]).unwrap();
        let ai = ai_state(list, boat);
        assert_eq!(ai.pathfind_goal_cell, [25, 25]);
        assert_eq!(ai.destination_layer, Some(LAYER_GROUND));
        assert_eq!(goal_unit(list, [25, 25]), Some(list.objects[boat].id));
    });
}

#[test]
fn a_water_only_boat_with_an_unknown_current_is_not_doing_ground_movement() {
    with_world(false, |list, ctx, own| {
        let boat = spawn_before_map(
            list,
            ctx,
            b"CivilianVehiclePTBoat",
            own,
            [250.0, 250.0, 0.0],
        );
        pathfind::new_map(list, ctx);

        let ai = ai_state(list, boat);
        assert_eq!(ai.current_locomotor, None);
        assert!(!ai.current_locomotor_known);
        assert_eq!(ai.locomotor_set.valid_surfaces, 1 << 1);

        // No current locomotor is EA's false, not the removed stop: on a
        // cell the water locomotor does not match, the pathfinder's
        // ground fallback finds nothing either.
        assert!(
            !is_doing_ground_movement(list, ctx, boat, ai).unwrap(),
            "a cell the water-only set does not match leaves no locomotor"
        );

        update_goal_ground(list, ctx, boat, [250.0, 250.0, 0.0]).unwrap();
        let ai = ai_state(list, boat);
        assert_eq!(ai.pathfind_goal_cell, [-1, -1]);
        assert_eq!(ai.destination_layer, None);
        assert_eq!(goal_unit(list, [25, 25]), None);
        assert_eq!(goal_aircraft(list, [25, 25]), None);
    });
}

#[test]
fn a_water_only_boat_made_after_an_unclassifiable_map_has_no_current() {
    with_world(false, |list, ctx, own| {
        make_map_unclassifiable(list);
        pathfind::new_map(list, ctx);
        assert!(list.pathfinder.unknown.is_some());
        assert!(!list.pathfinder.map_ready);

        // Production makes ordinary map objects after `newMap`; when the
        // cells stay unknown, their current locomotor is unknown too.
        let boat = spawn(
            list,
            ctx,
            b"CivilianVehiclePTBoat",
            own,
            [250.0, 250.0, 0.0],
        );
        let ai = ai_state(list, boat);
        assert_eq!(ai.current_locomotor, None);
        assert!(!ai.current_locomotor_known);

        assert!(
            !is_doing_ground_movement(list, ctx, boat, ai).unwrap(),
            "an unknown current is EA's no-locomotor answer"
        );

        update_goal_ground(list, ctx, boat, [250.0, 250.0, 0.0]).unwrap();
        let ai = ai_state(list, boat);
        assert_eq!(ai.pathfind_goal_cell, [-1, -1]);
        assert_eq!(ai.destination_layer, None);
        assert!(list.pathfinder.cell(25, 25).is_none());
    });
}

#[test]
fn a_held_water_boat_is_not_doing_ground_movement() {
    with_world(true, |list, ctx, own| {
        pathfind::new_map(list, ctx);
        let boat = spawn(
            list,
            ctx,
            b"CivilianVehiclePTBoat",
            own,
            [250.0, 250.0, 0.0],
        );
        list.objects[boat].disabled_mask = 1 << DISABLED_HELD;

        let ai = ai_state(list, boat);
        assert_eq!(ai.current_locomotor, Some(0));
        assert!(
            !is_doing_ground_movement(list, ctx, boat, ai).unwrap(),
            "a held object is not doing ground movement"
        );
    });
}

#[test]
fn a_falling_water_boat_is_not_doing_ground_movement() {
    with_world(true, |list, ctx, own| {
        pathfind::new_map(list, ctx);
        // Ten cells above the flat ground, and allowed to fall.
        let boat = spawn(
            list,
            ctx,
            b"CivilianVehiclePTBoat",
            own,
            [250.0, 250.0, 100.0],
        );
        let module = physics_module(list, boat);
        let ModuleState::Physics(physics) = &mut list.objects[boat].modules[module].state else {
            unreachable!("a physics module")
        };
        physics.flags |= ALLOW_TO_FALL;

        let ai = ai_state(list, boat);
        assert_eq!(ai.current_locomotor, Some(0));
        assert!(
            !is_doing_ground_movement(list, ctx, boat, ai).unwrap(),
            "airborne with ALLOW_TO_FALL is not doing ground movement"
        );
    });
}

#[test]
fn a_mixed_air_and_non_air_set_keeps_the_unknown_locomotor_stop() {
    with_world(false, |list, ctx, own| {
        let mixed = spawn_before_map(list, ctx, b"MixedSurfaceUnit", own, [250.0, 250.0, 0.0]);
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
    with_world(false, |list, ctx, own| {
        let air = spawn_before_map(list, ctx, b"AirOnlyUnit", own, [250.0, 250.0, 0.0]);
        pathfind::new_map(list, ctx);

        let ai = ai_state(list, air);
        assert_eq!(ai.current_locomotor, None);
        assert!(!ai.current_locomotor_known);
        assert_eq!(ai.locomotor_set.valid_surfaces, 1 << 3);

        assert!(
            !is_doing_ground_movement(list, ctx, air, ai).unwrap(),
            "air only is never ground movement"
        );

        update_goal_ground(list, ctx, air, [250.0, 250.0, 0.0]).unwrap();
        let ai = ai_state(list, air);
        assert_eq!(ai.pathfind_goal_cell, [-1, -1]);
        assert_eq!(ai.destination_layer, None);
        assert_eq!(goal_unit(list, [25, 25]), None);
    });
}

/// `Locomotor::moveTowardsPositionHover` sets its `OVER_WATER` flag and
/// `MODELCONDITION_OVER_WATER` as a hover locomotor moves over water
/// (`Locomotor.cpp:1981-2004`); only a change touches them.
#[test]
fn a_hover_boat_moving_over_water_sets_the_over_water_flag_and_condition() {
    with_world(true, |list, ctx, own| {
        pathfind::new_map(list, ctx);
        let boat = spawn(
            list,
            ctx,
            b"CivilianVehiclePTBoat",
            own,
            [250.0, 250.0, 0.0],
        );
        let over_water = iron_dunes_logic::art::condition_bit("OVER_WATER");
        assert_eq!(list.objects[boat].module_conditions & over_water, 0);
        let module = pathfind::ai_module(list, boat).expect("an AI");
        iron_dunes_logic::ai::moving::ai_move_to_position(
            list,
            ctx,
            boat,
            module,
            [400.0, 250.0, 0.0],
            iron_dunes_logic::module::CommandSource::Player,
        )
        .unwrap();
        for _ in 0..10 {
            iron_dunes_logic::partition::update(list, ctx).unwrap();
            iron_dunes_logic::frame::update_objects(list, ctx).unwrap();
            ctx.frame += 1;
        }
        assert_ne!(list.objects[boat].module_conditions & over_water, 0);
        let ai = ai_state(list, boat);
        let current = ai.current_locomotor.expect("a locomotor");
        assert_ne!(
            ai.locomotor_set.locomotors[current].flags & iron_dunes_logic::locomotor::OVER_WATER,
            0
        );
    });
}
