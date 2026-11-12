//! A temporary `AI_MOVE_TO` whose mood matrix says a move is an attack
//! move becomes one, as `AIMoveToState::update` does for the machine's
//! temporary move (`reference/ea-AIStates.cpp:2076-2089`), while a
//! passive, player-controlled or mob member's move stays a move
//! (`reference/ea-AIUpdate.cpp:4371-4425`). The temporary state came from
//! `privateMoveToPosition` (`reference/ea-AIUpdate.cpp:2888-2920`), and
//! `AIStateMachine::updateStateMachine` runs it in place of the current
//! state (`reference/ea-AIStates.cpp:868-885`).

use iron_dunes_core::dict::{Dict, DictValue};
use iron_dunes_core::random::Random;
use iron_dunes_data::armor::{DAMAGE_TYPE_NAMES, DEATH_NAMES};
use iron_dunes_data::fields::LOGICFRAMES_PER_SECOND;
use iron_dunes_data::GameData;
use iron_dunes_formats::ini::LoadType;
use iron_dunes_logic::ai::face::ai_face_command;
use iron_dunes_logic::ai::moving::ai_move_to_position;
use iron_dunes_logic::body::{attempt_damage, max_health, BodyGlobals, DamageInfo};
use iron_dunes_logic::frame::update_objects;
use iron_dunes_logic::minefield::MinefieldGlobals;
use iron_dunes_logic::module::{AiState, AiStateId, CommandSource, ModuleState};
use iron_dunes_logic::object::{new_object, set_position, NewObjectContext, ObjectList};
use iron_dunes_logic::pathfind;
use iron_dunes_logic::player::{NewGameContext, PlayerList, PlayerType};
use iron_dunes_logic::team::TeamFactory;
use iron_dunes_logic::terrain::Terrain;
use iron_dunes_map::height_map::WorldHeightMap;
use iron_dunes_map::sides::{SidesInfo, SidesList};

const OBJECTS: &str = "\
PlayerTemplate FactionAmerica
  Side = America
  PlayableSide = Yes
End
Locomotor Legs
  Surfaces = GROUND
  Speed = 30
  TurnRate = 360
  Acceleration = 100
  Braking = 100
End
Object Trooper
  KindOf = INFANTRY
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100
    InitialHealth = 100
  End
  Behavior = AIUpdateInterface ModuleTag_AI
  End
  Locomotor = SET_NORMAL Legs
  Geometry = CYLINDER
  GeometryMajorRadius = 5
  GeometryMinorRadius = 5
  GeometryHeight = 5
End
Object DyingTrooper
  KindOf = INFANTRY
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100
    InitialHealth = 100
  End
  Behavior = AIUpdateInterface ModuleTag_AI
  End
  Behavior = SlowDeathBehavior ModuleTag_Death
    DestructionDelay = 10000
  End
  Locomotor = SET_NORMAL Legs
  Geometry = CYLINDER
  GeometryMajorRadius = 5
  GeometryMinorRadius = 5
  GeometryHeight = 5
End
Object MobMember
  KindOf = INFANTRY IGNORED_IN_GUI
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100
    InitialHealth = 100
  End
  Behavior = AIUpdateInterface ModuleTag_AI
  End
  Locomotor = SET_NORMAL Legs
  Geometry = CYLINDER
  GeometryMajorRadius = 5
  GeometryMinorRadius = 5
  GeometryHeight = 5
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
    Game {
        data,
        players,
        teams,
    }
}

/// A game with a 41x41 flat map and its pathfinder and partition ready;
/// the closure is handed the human's and the computer's player.
fn with_game<F>(f: F)
where
    F: for<'a> FnOnce(&mut ObjectList, &mut NewObjectContext<'a>, usize, usize),
{
    let Game {
        mut data,
        mut players,
        mut teams,
    } = new_game();
    let human = players
        .players
        .iter()
        .position(|p| p.player_type == PlayerType::Human)
        .expect("a human player");
    let computer = players
        .players
        .iter()
        .position(|p| p.player_type == PlayerType::Computer)
        .expect("a computer player");
    let height_map = WorldHeightMap {
        width: 41,
        height: 41,
        data: vec![0; 41 * 41],
        boundaries: vec![(40, 40)],
        ..WorldHeightMap::default()
    };
    let terrain = Terrain::new(&height_map, &[], false);
    let mut list = ObjectList::default();
    list.partition.init(&data.global_data, Some(&terrain));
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
    f(&mut list, &mut ctx, human, computer);
}

fn team(ctx: &NewObjectContext<'_>, player: usize) -> usize {
    ctx.players.players[player]
        .default_team
        .expect("a default team")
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

fn ai_module(list: &ObjectList, object: usize) -> usize {
    pathfind::ai_module(list, object).expect("an AI module")
}

fn ai_state(list: &ObjectList, object: usize) -> &AiState {
    let module = ai_module(list, object);
    match &list.objects[object].modules[module].state {
        ModuleState::Ai(state) => state,
        _ => unreachable!("an AI module"),
    }
}

fn set_attitude(list: &mut ObjectList, object: usize, attitude: i32) {
    let module = ai_module(list, object);
    let ModuleState::Ai(state) = &mut list.objects[object].modules[module].state else {
        unreachable!("an AI module")
    };
    state.attitude = attitude;
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Controller {
    Human,
    Computer,
}

/// Put a unit in its face state, then give it the AI's move to `goal`, which
/// becomes a 20-second temporary `AI_MOVE_TO`; let the AI update it and
/// check whether it became an attack move.
fn check_temporary_move(
    name: &[u8],
    controller: Controller,
    attitude: i32,
    becomes_attack_move: bool,
) {
    with_game(|list, ctx, human, computer| {
        let player = match controller {
            Controller::Human => human,
            Controller::Computer => computer,
        };
        let start = [100.0, 100.0, 0.0];
        let goal = [200.0, 200.0, 0.0];
        let unit = spawn(list, ctx, name, team(ctx, player), start);
        // Let the new object's AI take its idle state, as a game's first
        // frame does, so the commands below come from a real lifecycle.
        update_objects(list, ctx).unwrap();
        let module = ai_module(list, unit);
        set_attitude(list, unit, attitude);

        ai_face_command(
            list,
            ctx,
            unit,
            module,
            None,
            [start[0], start[1] + 100.0, 0.0],
            CommandSource::Script,
        )
        .unwrap();
        let machine = ai_state(list, unit).machine.as_ref().unwrap();
        assert!(
            matches!(machine.state, AiStateId::Face { .. }),
            "{:?}",
            machine.state
        );

        // Not idle, so this is the AI's internally generated move: it sets
        // the machine's goal and enters the temporary `AI_MOVE_TO` for 20s.
        ai_move_to_position(list, ctx, unit, module, goal, CommandSource::Ai).unwrap();
        let machine = ai_state(list, unit).machine.as_ref().unwrap();
        let temporary = machine.temporary.as_ref().expect("a temporary state");
        assert!(temporary.is_move_to);
        assert_eq!(temporary.frame_end, ctx.frame + 20 * LOGICFRAMES_PER_SECOND);
        assert_eq!(machine.goal_position, goal);
        // `AIInternalMoveToState::onEnter` adjusts the state's own goal to
        // a cell the unit can reach; that is the goal the mood matrix
        // hands to the attack move.
        let move_goal = temporary.move_to.goal_position;

        // The command woke the AI; the next AI update runs the temporary
        // state in place of the face state.
        for _ in 0..3 {
            update_objects(list, ctx).unwrap();
        }

        let state = ai_state(list, unit);
        let machine = state.machine.as_ref().expect("a machine");
        if becomes_attack_move {
            assert!(
                matches!(machine.state, AiStateId::AttackMoveTo(_)),
                "{:?}",
                machine.state
            );
            // `AIStateMachine::clear` keeps the temporary state under
            // `RETAIL_COMPATIBLE_CRC` (`reference/community-AIStates.cpp:
            // 1025-1045`), so a temporary move whose own update continues
            // stays and converts again on the following frames.
            let temporary = machine
                .temporary
                .as_ref()
                .expect("a continuing temporary state");
            assert!(temporary.is_move_to);
            assert_eq!(machine.goal_position, move_goal);
            let AiStateId::AttackMoveTo(attack) = &machine.state else {
                unreachable!()
            };
            assert_eq!(attack.move_to.goal_position, move_goal);
            assert_eq!(attack.command_source, CommandSource::Ai);
            assert_eq!(state.last_command_source, CommandSource::Ai);
            // The attack state's move is still there for it when the
            // temporary finally ends.
            assert!(state.is_moving, "the attack move's move was ended");
            assert!(state.path.is_some(), "the attack move's path was lost");
        } else {
            assert!(
                matches!(machine.state, AiStateId::Face { .. }),
                "{:?}",
                machine.state
            );
            let temporary = machine.temporary.as_ref().expect("a temporary state");
            assert!(temporary.is_move_to);
            assert_eq!(temporary.move_to.goal_position, move_goal);
        }
    });
}

#[test]
fn an_aggressive_computer_units_temporary_move_becomes_an_attack_move() {
    check_temporary_move(b"Trooper", Controller::Computer, 2, true);
}

#[test]
fn an_alert_computer_units_temporary_move_becomes_an_attack_move() {
    check_temporary_move(b"Trooper", Controller::Computer, 1, true);
}

#[test]
fn a_passive_computer_units_temporary_move_stays_a_move() {
    check_temporary_move(b"Trooper", Controller::Computer, -1, false);
}

#[test]
fn a_human_units_temporary_move_stays_a_move() {
    check_temporary_move(b"Trooper", Controller::Human, 2, false);
}

#[test]
fn a_mob_members_temporary_move_stays_a_move() {
    check_temporary_move(b"MobMember", Controller::Computer, 2, false);
}

/// `aiAttackMoveToPosition` is ignored for an object that cannot move when
/// the AI asks, so its temporary move must not give way to an attack move
/// that never started (`reference/ea-AIUpdate.cpp:3582-3596`). A held
/// object still updates its AI, so the command reaches the disabled check.
#[test]
fn an_ignored_attack_move_leaves_the_temporary_move() {
    with_game(|list, ctx, _human, computer| {
        let start = [100.0, 100.0, 0.0];
        let goal = [200.0, 200.0, 0.0];
        let unit = spawn(list, ctx, b"Trooper", team(ctx, computer), start);
        update_objects(list, ctx).unwrap();
        let module = ai_module(list, unit);
        set_attitude(list, unit, 2);

        ai_face_command(
            list,
            ctx,
            unit,
            module,
            None,
            [start[0], start[1] + 100.0, 0.0],
            CommandSource::Script,
        )
        .unwrap();
        ai_move_to_position(list, ctx, unit, module, goal, CommandSource::Ai).unwrap();
        let machine = ai_state(list, unit).machine.as_ref().unwrap();
        let move_goal = machine
            .temporary
            .as_ref()
            .expect("a temporary state")
            .move_to
            .goal_position;

        // `DISABLED_HELD` is one the AI module still updates under.
        list.objects[unit].disabled_mask |= 1 << 3;
        list.objects[unit].disabled_till_frame[3] = u32::MAX;
        for _ in 0..3 {
            update_objects(list, ctx).unwrap();
        }

        let machine = ai_state(list, unit).machine.as_ref().unwrap();
        assert!(
            matches!(machine.state, AiStateId::Face { .. }),
            "{:?}",
            machine.state
        );
        let temporary = machine.temporary.as_ref().expect("a temporary state");
        assert!(temporary.is_move_to);
        assert_eq!(temporary.move_to.goal_position, move_goal);
    });
}

/// Only `AIMoveOutOfTheWayState::update` ends for a dead owner; a
/// temporary `AI_MOVE_TO` has no such check (`reference/ea-AIStates.cpp:
/// 2076-2155, 2177-2182`), and `AIStateMachine::clear` leaves it when the
/// AI enters `AI_DEAD` (`reference/ea-AIUpdate.cpp:1109-1117`). So it runs
/// on in place of the dead state until its frame limit, as it kept a
/// shot-down cargo plane flying to its goal in 18-13-02.
#[test]
fn a_dead_units_temporary_move_runs_on() {
    with_game(|list, ctx, _human, computer| {
        let start = [100.0, 100.0, 0.0];
        let goal = [200.0, 200.0, 0.0];
        let unit = spawn(list, ctx, b"DyingTrooper", team(ctx, computer), start);
        update_objects(list, ctx).unwrap();
        let module = ai_module(list, unit);
        set_attitude(list, unit, -1);

        ai_face_command(
            list,
            ctx,
            unit,
            module,
            None,
            [start[0], start[1] + 100.0, 0.0],
            CommandSource::Script,
        )
        .unwrap();
        ai_move_to_position(list, ctx, unit, module, goal, CommandSource::Ai).unwrap();
        let frame_end = ai_state(list, unit)
            .machine
            .as_ref()
            .unwrap()
            .temporary
            .as_ref()
            .expect("a temporary state")
            .frame_end;

        let info = DamageInfo {
            damage_type: DAMAGE_TYPE_NAMES
                .iter()
                .position(|n| *n == "UNRESISTABLE")
                .expect("a damage type"),
            death_type: DEATH_NAMES
                .iter()
                .position(|n| *n == "NORMAL")
                .expect("a death type"),
            source: None,
            amount: max_health(&list.objects[unit]),
            kill: true,
            status_type: 0,
        };
        attempt_damage(list, ctx, unit, &info).unwrap();
        assert!(list.objects[unit].effectively_dead);
        for _ in 0..3 {
            update_objects(list, ctx).unwrap();
        }

        let machine = ai_state(list, unit).machine.as_ref().unwrap();
        assert!(
            matches!(machine.state, AiStateId::Dead),
            "{:?}",
            machine.state
        );
        let temporary = machine
            .temporary
            .as_ref()
            .expect("the temporary move ended for the dead unit");
        assert!(temporary.is_move_to);
        assert_eq!(temporary.frame_end, frame_end);
    });
}

/// The same holds for a temporary `AI_MOVE_TO` that the mood matrix has
/// turned into an attack move: `AIMoveToState::update` calls
/// `aiAttackMoveToPosition` and then `AIInternalMoveToState::update`, and
/// neither ends the state for a dead owner (`reference/ea-AIStates.cpp:
/// 2076-2139`). In 15-07-24 an aggressive Tank Hunter on such a move died
/// at frame 12134. Retail kept its temporary state, so its
/// `AIDeadState::update` never slowed it; the port ended the temporary
/// move and scrubbed its speed.
#[test]
fn a_dead_units_converted_temporary_move_runs_on() {
    with_game(|list, ctx, _human, computer| {
        let start = [100.0, 100.0, 0.0];
        let goal = [200.0, 200.0, 0.0];
        let unit = spawn(list, ctx, b"DyingTrooper", team(ctx, computer), start);
        update_objects(list, ctx).unwrap();
        let module = ai_module(list, unit);
        set_attitude(list, unit, 2);

        ai_face_command(
            list,
            ctx,
            unit,
            module,
            None,
            [start[0], start[1] + 100.0, 0.0],
            CommandSource::Script,
        )
        .unwrap();
        ai_move_to_position(list, ctx, unit, module, goal, CommandSource::Ai).unwrap();
        for _ in 0..3 {
            update_objects(list, ctx).unwrap();
        }
        let machine = ai_state(list, unit).machine.as_ref().unwrap();
        assert!(
            matches!(machine.state, AiStateId::AttackMoveTo(_)),
            "{:?}",
            machine.state
        );
        let frame_end = machine
            .temporary
            .as_ref()
            .expect("a temporary state")
            .frame_end;

        let info = DamageInfo {
            damage_type: DAMAGE_TYPE_NAMES
                .iter()
                .position(|n| *n == "UNRESISTABLE")
                .expect("a damage type"),
            death_type: DEATH_NAMES
                .iter()
                .position(|n| *n == "NORMAL")
                .expect("a death type"),
            source: None,
            amount: max_health(&list.objects[unit]),
            kill: true,
            status_type: 0,
        };
        attempt_damage(list, ctx, unit, &info).unwrap();
        assert!(list.objects[unit].effectively_dead);
        // The next AI update runs the converted temporary move, still in
        // `AI_ATTACK_MOVE_TO`, before the death check enters `AI_DEAD`.
        update_objects(list, ctx).unwrap();

        let machine = ai_state(list, unit).machine.as_ref().unwrap();
        assert!(
            matches!(machine.state, AiStateId::Dead),
            "{:?}",
            machine.state
        );
        let temporary = machine
            .temporary
            .as_ref()
            .expect("the converted temporary move ended for the dead unit");
        assert!(temporary.is_move_to);
        assert_eq!(temporary.frame_end, frame_end);
    });
}
