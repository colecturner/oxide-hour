// Wave-053 movement stops: the stock AI modules are all admitted by the
// moving dispatch, and the `AIInternalMoveToState::onEnter` failure for an
// `OBJECT_STATUS_IMMOBILE` object is handled by the states whose entry
// lives in `ai/moving/`. References: reference/ea-AIStates.cpp:1621-1650,
// 2149-2195, 6221-6280; reference/ea-AIUpdate.cpp:2888-2920,
// 3351-3410, 3582-3620, 3735-3800; reference/ea-StateMachine.cpp:563-650;
// reference/ea-AIStateMachine.h:160-166.
use iron_dunes_core::dict::{Dict, DictValue};
use iron_dunes_core::random::Random;
use iron_dunes_data::GameData;
use iron_dunes_formats::ini::LoadType;
use iron_dunes_logic::ai::moving::{ai_enter, ai_move_away_from_unit, ai_move_to_position};
use iron_dunes_logic::ai_player::new_map;
use iron_dunes_logic::body::BodyGlobals;
use iron_dunes_logic::death::status_bit;
use iron_dunes_logic::frame::update_objects;
use iron_dunes_logic::locomotor::ALLOW_INVALID_POSITION;
use iron_dunes_logic::minefield::MinefieldGlobals;
use iron_dunes_logic::module::{AiMachine, AiState, AiStateId, CommandSource, ModuleState};
use iron_dunes_logic::object::{
    new_object, set_position, NewObjectContext, ObjectList, INVALID_ID,
};
use iron_dunes_logic::pathfind;
use iron_dunes_logic::player::{NewGameContext, PlayerList};
use iron_dunes_logic::team::TeamFactory;
use iron_dunes_logic::terrain::Terrain;
use iron_dunes_map::height_map::WorldHeightMap;
use iron_dunes_map::sides::{SidesInfo, SidesList};

const OBJECTS: &str = "\
PlayerTemplate FactionChina
  Side = China
  PlayableSide = Yes
End
Locomotor Wheels
  Surfaces = GROUND
  Appearance = FOUR_WHEELS
  Speed = 40
  TurnRate = 120
  Acceleration = 1000
  Braking = 1000
End
Object Trooper
  KindOf = VEHICLE
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 200.0
    InitialHealth = 200.0
  End
  Behavior = AIUpdateInterface ModuleTag_AI
  End
  Locomotor = SET_NORMAL Wheels
  Geometry = BOX
  GeometryMajorRadius = 10.0
  GeometryMinorRadius = 8.0
  GeometryHeight = 10.0
  GeometryIsSmall = No
End
Object Rover
  KindOf = VEHICLE
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 200.0
    InitialHealth = 200.0
  End
  Behavior = AIUpdateInterface ModuleTag_AI
  End
  Behavior = PhysicsBehavior ModuleTag_Physics
  End
  Locomotor = SET_NORMAL Wheels
  Geometry = BOX
  GeometryMajorRadius = 10.0
  GeometryMinorRadius = 8.0
  GeometryHeight = 10.0
  GeometryIsSmall = No
End
Object Airfield
  KindOf = STRUCTURE
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 1000
    InitialHealth = 1000
  End
  Behavior = FlightDeckBehavior ModuleTag_AI
  End
  Geometry = BOX
  GeometryMajorRadius = 20
  GeometryMinorRadius = 20
  GeometryHeight = 10
End
Object Rifleman
  KindOf = INFANTRY
  TransportSlotCount = 1
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 120.0
    InitialHealth = 120.0
  End
  Behavior = AIUpdateInterface ModuleTag_AI
  End
  Locomotor = SET_NORMAL Wheels
  Geometry = CYLINDER
  GeometryMajorRadius = 7.0
  GeometryMinorRadius = 7.0
  GeometryHeight = 12.0
  GeometryIsSmall = Yes
End
Object Hauler
  KindOf = VEHICLE TRANSPORT
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 200.0
    InitialHealth = 200.0
  End
  Behavior = AIUpdateInterface ModuleTag_AI
  End
  Behavior = TransportContain ModuleTag_Contain
    Slots = 4
    AllowInsideKindOf = INFANTRY
    AllowAlliesInside = Yes
  End
  Locomotor = SET_NORMAL Wheels
  Geometry = BOX
  GeometryMajorRadius = 12.0
  GeometryMinorRadius = 8.0
  GeometryHeight = 10.0
  GeometryIsSmall = No
End
";

fn with_game<F>(f: F)
where
    F: for<'a> FnOnce(&mut ObjectList, &mut NewObjectContext<'a>, usize),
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
            DictValue::AsciiString("FactionChina".into()),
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
    let team = players.players[1].default_team.expect("the human's team");
    let height_map = WorldHeightMap {
        width: 41,
        height: 41,
        data: vec![0; 41 * 41],
        boundaries: vec![(40, 40)],
        ..WorldHeightMap::default()
    };
    let mut terrain = Terrain::new(&height_map, &[], false);
    let waypoints: Vec<iron_dunes_map::terrain_logic::Waypoint> = Vec::new();
    terrain.waypoints = &waypoints;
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
    f(&mut list, &mut ctx, team);
}

fn ai_module(list: &ObjectList, object: usize) -> usize {
    list.objects[object]
        .modules
        .iter()
        .rposition(|m| matches!(m.state, ModuleState::Ai(_)))
        .expect("an AI module")
}

fn ai_state(list: &ObjectList, object: usize) -> &AiState {
    let module = ai_module(list, object);
    let ModuleState::Ai(state) = &list.objects[object].modules[module].state else {
        unreachable!("an AI module")
    };
    state
}

fn machine(list: &ObjectList, object: usize) -> &AiMachine {
    ai_state(list, object).machine.as_ref().expect("a machine")
}

fn state_of(list: &ObjectList, object: usize) -> &AiStateId {
    &machine(list, object).state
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

/// `AIEnterState::onEnter` returns `STATE_FAILURE` on an
/// `OBJECT_STATUS_IMMOBILE` unit; `AI_ENTER`'s failure state is
/// `AI_IDLE`. The original still runs `AIEnterState::onExit` for the
/// failed `onEnter`, which stops ignoring the goal and stops allowing an
/// invalid position; the goal object and position are kept because
/// `privateEnter` set them before the state was entered.
#[test]
fn an_immobile_units_enter_fails_and_clears_its_enter_flags() {
    with_game(|list, ctx, team| {
        let drop = spawn(list, ctx, b"Hauler", team, [205.0, 205.0, 0.0]);
        let unit = spawn(list, ctx, b"Rifleman", team, [100.0, 100.0, 0.0]);
        let module = ai_module(list, unit);
        assert!(
            iron_dunes_logic::ai::guard::can_enter_object(
                list,
                ctx,
                unit,
                drop,
                CommandSource::Ai,
                true
            )
            .unwrap(),
            "the immobile rifleman may enter the transport"
        );
        list.objects[unit].status |= status_bit("IMMOBILE");

        ai_enter(list, ctx, unit, module, drop, CommandSource::Player)
            .expect("an immobile unit's enter fails to idle");

        assert!(
            matches!(state_of(list, unit), AiStateId::Idle),
            "{:?}",
            state_of(list, unit)
        );
        assert_eq!(machine(list, unit).goal_position, [205.0, 205.0, 0.0]);
        assert_eq!(
            ai_state(list, unit).last_command_source,
            CommandSource::Player
        );
        assert_eq!(
            ai_state(list, unit).ignore_obstacle,
            INVALID_ID,
            "the failed enter stops ignoring the goal"
        );
        assert!(
            ai_state(list, unit).movement_complete,
            "AIInternalMoveToState::onExit ends the failed move"
        );
        assert!(!ai_state(list, unit).is_moving);
        let current = ai_state(list, unit)
            .current_locomotor
            .expect("a current locomotor");
        assert_eq!(
            ai_state(list, unit).locomotor_set.locomotors[current].flags & ALLOW_INVALID_POSITION,
            0,
            "the failed enter stops allowing an invalid position"
        );
    });
}

/// `AIMoveOutOfTheWayState::onEnter` passes on
/// `AIInternalMoveToState::onEnter`'s `OBJECT_STATUS_IMMOBILE` failure.
/// `AIStateMachine::setTemporaryState` then exits the state it entered,
/// whose `onExit` destroys the path and clears the through-units and
/// moved-out-of-way flags, and keeps no temporary state.
#[test]
fn an_immobile_unit_ordered_out_of_the_way_keeps_no_temporary_state() {
    with_game(|list, ctx, team| {
        let mover = spawn(list, ctx, b"Trooper", team, [55.0, 205.0, 0.0]);
        let target = spawn(list, ctx, b"Trooper", team, [205.0, 205.0, 0.0]);
        let mover_module = ai_module(list, mover);
        let target_module = ai_module(list, target);

        // The mover's path runs past the immobile target.
        ai_move_to_position(
            list,
            ctx,
            mover,
            mover_module,
            [355.0, 205.0, 0.0],
            CommandSource::Ai,
        )
        .unwrap();
        for _ in 0..2 {
            update_objects(list, ctx).expect("the path is found");
        }
        assert!(ai_state(list, mover).path.is_some(), "the mover has a path");

        list.objects[target].status |= status_bit("IMMOBILE");
        ai_move_away_from_unit(list, ctx, target, target_module, mover)
            .expect("an immobile unit's move out of the way fails");

        let state = ai_state(list, target);
        assert!(
            machine(list, target).temporary.is_none(),
            "the failed temporary state is not kept"
        );
        assert!(
            state.path.is_none(),
            "AIMoveOutOfTheWayState::onExit destroys the path"
        );
        assert!(!state.can_path_through_units);
        assert_eq!(state.move_out_of_way, [INVALID_ID, INVALID_ID]);
        assert!(!state.is_moving);
        assert_eq!(state.machine.as_ref().unwrap().goal_position, [0.0; 3]);
    });
}

/// `FlightDeckBehavior` is an `AIUpdateInterface` whose `aiDoCommand`
/// records only its designated order and never calls the base; a
/// move-to-position resets that order to `AICMD_NO_COMMAND` and leaves
/// the deck's machine alone. `aiMoveToPosition` therefore never reaches
/// the base's private move on a stock airfield.
#[test]
fn a_flight_decks_move_to_position_is_handled_by_its_own_command() {
    with_game(|list, ctx, team| {
        let deck = spawn(list, ctx, b"Airfield", team, [205.0, 205.0, 0.0]);
        let module = ai_module(list, deck);
        assert!(
            ai_state(list, deck).flight_deck.is_some(),
            "a flight deck has its own AI state"
        );

        ai_move_to_position(
            list,
            ctx,
            deck,
            module,
            [105.0, 105.0, 0.0],
            CommandSource::Player,
        )
        .expect("a flight deck handles its own move to position");

        assert!(
            matches!(state_of(list, deck), AiStateId::Idle),
            "{:?}",
            state_of(list, deck)
        );
        assert_eq!(
            ai_state(list, deck)
                .flight_deck
                .as_ref()
                .expect("a flight deck")
                .designated_command,
            None,
            "a move to position is AICMD_NO_COMMAND on a flight deck"
        );
    });
}

/// `privateMoveToPosition` from the AI for a busy unit only sets
/// `AI_MOVE_TO` as the machine's temporary state. `setTemporaryState`
/// neither clears the machine nor sets its state, so nothing calls
/// `friend_notifyStateMachineChanged`, and the sleeping module is not
/// woken: it wakes when its path arrives (`setPath`), not the next frame
/// (`reference/ea-AIUpdate.cpp:3351-3380`, `AIStates.cpp:927-970`).
#[test]
fn an_ai_move_of_a_busy_unit_does_not_wake_it() {
    use iron_dunes_logic::update::{Phase, UpdateRef};

    with_game(|list, ctx, team| {
        let unit = spawn(list, ctx, b"Trooper", team, [55.0, 205.0, 0.0]);
        let module = ai_module(list, unit);
        ctx.frame = 10;
        if let ModuleState::Ai(state) = &mut list.objects[unit].modules[module].state {
            state.machine.as_mut().unwrap().state = AiStateId::Busy;
        }
        let at = UpdateRef {
            object: unit,
            module,
        };
        list.sleepy_updates
            .set_wake_frame(&mut list.objects, at, 10, 100, Phase::Normal);
        let next = |list: &ObjectList| {
            list.objects[unit].modules[module]
                .update
                .expect("an update module")
                .next_call_frame()
        };
        assert_eq!(next(list), 110);

        ai_move_to_position(
            list,
            ctx,
            unit,
            module,
            [355.0, 205.0, 0.0],
            CommandSource::Ai,
        )
        .unwrap();

        assert!(
            machine(list, unit).temporary.is_some(),
            "the busy unit moves in a temporary state"
        );
        assert!(matches!(state_of(list, unit), AiStateId::Busy));
        assert_eq!(next(list), 110, "the module keeps sleeping");
    });
}

#[test]
fn a_unit_already_under_motive_force_takes_the_moving_condition_as_its_move_begins() {
    let moving = iron_dunes_logic::art::condition_bit("MOVING");
    with_game(|list, ctx, team| {
        let still = spawn(list, ctx, b"Rover", team, [55.0, 205.0, 0.0]);
        let pushed = spawn(list, ctx, b"Rover", team, [55.0, 255.0, 0.0]);
        ctx.frame = 10;
        for module in &mut list.objects[pushed].modules {
            if let ModuleState::Physics(physics) = &mut module.state {
                physics.motive_force_expires = 12;
            }
        }
        for (unit, y) in [(still, 205.0), (pushed, 255.0)] {
            let module = ai_module(list, unit);
            ai_move_to_position(
                list,
                ctx,
                unit,
                module,
                [355.0, y, 0.0],
                CommandSource::Player,
            )
            .unwrap();
        }
        assert_eq!(
            list.objects[pushed].module_conditions & moving,
            moving,
            "a unit already moving goes straight to its moving animation"
        );
        assert_eq!(
            list.objects[still].module_conditions & moving,
            0,
            "a standing unit waits for its first move update"
        );
    });
}
