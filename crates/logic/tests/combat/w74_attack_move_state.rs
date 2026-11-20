//! The shared `AI_MOVE_TO` / `AI_ATTACK_MOVE_TO` state instances retail keeps
//! in the machine's state map.
//!
//! `AIAttackMoveToState::onEnter` resets only the command source, retry count
//! and sleep frame; its `AIMoveToState::onEnter` keeps
//! `m_pathGoalPosition`, `m_blockedRepathTimestamp` and the state's
//! `m_pathTimestamp` (`reference/ea-AIStates.cpp:3575-3587,2023-2045`).
//! `setTemporaryState(AI_MOVE_TO)` reuses the same `AI_MOVE_TO` instance as
//! the current state, so a normal move that re-enters it while the temporary
//! move runs updates that instance's goal fields too
//! (`reference/ea-AIStates.cpp:927-965`).
use iron_dunes_core::dict::{Dict, DictValue};
use iron_dunes_core::random::Random;
use iron_dunes_data::GameData;
use iron_dunes_formats::ini::LoadType;
use iron_dunes_logic::ai::face::ai_face_command;
use iron_dunes_logic::ai::moving::{ai_attack_move_to_position, ai_move_to_position};
use iron_dunes_logic::body::BodyGlobals;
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
  KindOf = INFANTRY SELECTABLE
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
Object Depot
  KindOf = STRUCTURE SELECTABLE
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 200
    InitialHealth = 200
  End
  Geometry = BOX
  GeometryMajorRadius = 20
  GeometryMinorRadius = 10
  GeometryHeight = 10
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

fn with_game<F>(f: F)
where
    F: for<'a> FnOnce(&mut ObjectList, &mut NewObjectContext<'a>, usize),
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
    f(&mut list, &mut ctx, human);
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

fn ai_state_mut(list: &mut ObjectList, object: usize) -> &mut AiState {
    let module = ai_module(list, object);
    match &mut list.objects[object].modules[module].state {
        ModuleState::Ai(state) => state,
        _ => unreachable!("an AI module"),
    }
}

/// A second `aiAttackMoveToPosition` re-enters the same
/// `AI_ATTACK_MOVE_TO` instance, whose `m_pathGoalPosition`,
/// `m_blockedRepathTimestamp` and `m_pathTimestamp` a fresh `onEnter`
/// leaves untouched.
#[test]
fn reentering_an_attack_move_keeps_its_path_fields() {
    with_game(|list, ctx, computer| {
        let unit = spawn(
            list,
            ctx,
            b"Trooper",
            team(ctx, computer),
            [100.0, 100.0, 0.0],
        );
        update_objects(list, ctx).unwrap();
        let module = ai_module(list, unit);
        ai_attack_move_to_position(
            list,
            ctx,
            unit,
            module,
            [300.0, 100.0, 0.0],
            CommandSource::Ai,
        )
        .unwrap();
        {
            let state = ai_state_mut(list, unit);
            let machine = state.machine.as_mut().expect("a machine");
            let AiStateId::AttackMoveTo(attack) = &mut machine.state else {
                panic!("{:?}", machine.state);
            };
            attack.move_to.path_goal_position = [123.0, 456.0, 0.0];
            attack.move_to.blocked_repath_timestamp = 42;
            attack.move_to.path_timestamp = 77;
        }
        ai_attack_move_to_position(
            list,
            ctx,
            unit,
            module,
            [400.0, 200.0, 0.0],
            CommandSource::Ai,
        )
        .unwrap();
        let state = ai_state(list, unit);
        let machine = state.machine.as_ref().expect("a machine");
        let AiStateId::AttackMoveTo(attack) = &machine.state else {
            panic!("{:?}", machine.state);
        };
        assert_eq!(attack.move_to.path_goal_position, [123.0, 456.0, 0.0]);
        assert_eq!(attack.move_to.blocked_repath_timestamp, 42);
        assert_eq!(attack.move_to.path_timestamp, 77);
    });
}

/// A player's move re-enters the machine's single `AI_MOVE_TO` instance. If
/// a temporary `AI_MOVE_TO` is running, that instance is the temporary, so
/// its goal fields must become the normal move's too; otherwise the
/// temporary's stale goal resurfaces when it expires.
#[test]
fn a_normal_move_updates_the_running_temporary_move_state() {
    with_game(|list, ctx, computer| {
        let unit = spawn(
            list,
            ctx,
            b"Trooper",
            team(ctx, computer),
            [100.0, 100.0, 0.0],
        );
        update_objects(list, ctx).unwrap();
        let module = ai_module(list, unit);
        // Make the AI busy so the next AI move is temporary.
        ai_face_command(
            list,
            ctx,
            unit,
            module,
            None,
            [100.0, 200.0, 0.0],
            CommandSource::Script,
        )
        .unwrap();
        ai_move_to_position(
            list,
            ctx,
            unit,
            module,
            [300.0, 300.0, 0.0],
            CommandSource::Ai,
        )
        .unwrap();
        {
            let state = ai_state(list, unit);
            let machine = state.machine.as_ref().expect("a machine");
            assert!(machine.temporary.as_ref().is_some_and(|t| t.is_move_to));
        }
        // A normal (player) move re-enters AI_MOVE_TO while the temporary
        // move is running.
        ai_move_to_position(
            list,
            ctx,
            unit,
            module,
            [400.0, 400.0, 0.0],
            CommandSource::Player,
        )
        .unwrap();
        let state = ai_state(list, unit);
        let machine = state.machine.as_ref().expect("a machine");
        let AiStateId::MoveTo(normal) = &machine.state else {
            panic!("{:?}", machine.state);
        };
        let temporary = machine
            .temporary
            .as_ref()
            .expect("the temporary move is still running");
        assert!(temporary.is_move_to);
        assert_eq!(temporary.move_to.goal_position, normal.goal_position);
        assert_eq!(
            temporary.move_to.path_goal_position,
            normal.path_goal_position
        );
        assert_eq!(temporary.move_to.path_timestamp, normal.path_timestamp);
    });
}
