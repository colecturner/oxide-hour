// `UNIT_GUARD_FOR_FRAMECOUNT` and `TEAM_GUARD_FOR_FRAMECOUNT`: EA's action
// table sends the unit action to `doUnitGuardForFramecount` and both team
// actions to `doTeamIdleForFramecount`. These run through the real script
// engine, spawning named units with `UNIT_SPAWN_NAMED_LOCATION_ORIENTATION`
// and then executing the guard actions inside sequential scripts.
use iron_dunes_core::dict::{Dict, DictValue};
use iron_dunes_core::random::Random;
use iron_dunes_data::GameData;
use iron_dunes_formats::ini::LoadType;
use iron_dunes_logic::body::BodyGlobals;
use iron_dunes_logic::frame::update_objects;
use iron_dunes_logic::minefield::MinefieldGlobals;
use iron_dunes_logic::module::{AiState, AiStateId, ModuleState};
use iron_dunes_logic::object::{NewObjectContext, ObjectList};
use iron_dunes_logic::pathfind;
use iron_dunes_logic::player::{NewGameContext, PlayerList};
use iron_dunes_logic::script_engine;
use iron_dunes_logic::team::TeamFactory;
use iron_dunes_map::script::{Condition, Parameter, Script, ScriptAction, ScriptList};
use iron_dunes_map::script_templates::{action, condition, parameter};
use iron_dunes_map::sides::{SidesInfo, SidesList};

const OBJECTS: &str = "\
PlayerTemplate FactionAmerica
  Side = America
  PlayableSide = Yes
End
Locomotor Legs
  MinSpeed = 0
  Surfaces = GROUND
  Speed = 30
  MinTurnSpeed = 0
  TurnRate = 360
  Acceleration = 100
  Braking = 100
  Appearance = TWO_LEGS
End
Object GuardUnit
  KindOf = INFANTRY
  Behavior = AIUpdateInterface ModuleTag_AI
  End
  Locomotor = SET_NORMAL Legs
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100
    InitialHealth = 100
  End
  Geometry = CYLINDER
  GeometryMajorRadius = 4
  GeometryHeight = 8
End
";

fn parameter(parameter_type: i32) -> Parameter {
    Parameter {
        parameter_type,
        initialized: true,
        int: 0,
        real: 0.0,
        string: Vec::new(),
        coord: [0.0; 3],
        object_status: 0,
    }
}

fn name_parameter(parameter_type: i32, name: &[u8]) -> Parameter {
    Parameter {
        string: name.to_vec(),
        ..parameter(parameter_type)
    }
}

fn int_parameter(value: i32) -> Parameter {
    Parameter {
        int: value,
        ..parameter(parameter::INT)
    }
}

fn coord_parameter(coord: [f32; 3]) -> Parameter {
    Parameter {
        coord,
        ..parameter(parameter::COORD3D)
    }
}

fn then(action_type: i32, parameters: Vec<Parameter>) -> ScriptAction {
    ScriptAction {
        action_type,
        parameters,
    }
}

fn spawn_named(name: &[u8], team: &[u8], coord: [f32; 3]) -> ScriptAction {
    then(
        action::UNIT_SPAWN_NAMED_LOCATION_ORIENTATION,
        vec![
            name_parameter(parameter::UNIT, name),
            name_parameter(parameter::OBJECT_TYPE, b"GuardUnit"),
            name_parameter(parameter::TEAM, team),
            coord_parameter(coord),
            parameter(parameter::ANGLE),
        ],
    )
}

fn script(name: &[u8], one_shot: bool, actions: Vec<ScriptAction>) -> Script {
    Script {
        name: name.to_vec(),
        comment: Vec::new(),
        condition_comment: Vec::new(),
        action_comment: Vec::new(),
        is_active: true,
        is_one_shot: one_shot,
        easy: true,
        normal: true,
        hard: true,
        is_subroutine: false,
        delay_evaluation_seconds: 0,
        or_conditions: vec![vec![Condition {
            condition_type: condition::CONDITION_TRUE,
            parameters: Vec::new(),
        }]],
        actions,
        false_actions: Vec::new(),
    }
}

/// A subroutine, so the main script loop does not run it on its own.
fn subroutine(name: &[u8], actions: Vec<ScriptAction>) -> Script {
    Script {
        is_subroutine: true,
        ..script(name, false, actions)
    }
}

fn with_game<F>(build_scripts: impl FnOnce(&[u8]) -> ScriptList, f: F)
where
    F: for<'a> FnOnce(&mut ObjectList, &mut NewObjectContext<'a>),
{
    let mut data = GameData::default();
    data.init_upgrade_center();
    data.load_ini(OBJECTS.as_bytes(), LoadType::Overwrite, None)
        .unwrap();
    let mut keys = std::mem::take(&mut data.name_keys);
    let mut sides = SidesList::default();
    for (name, human) in [("", false), ("Human", true)] {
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
    let team = players.players[human].default_team.expect("a team");
    let team_name = teams.prototypes[teams.teams[team].prototype].name.clone();
    let scripts = build_scripts(&team_name);
    let mut list = ObjectList::default();
    let mut random = Random::new(1);
    list.scripts = Some(script_engine::new_map(
        &teams,
        &mut keys,
        &mut random,
        &[None, Some(&scripts)],
    ));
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
        terrain: None,
        art: None,
    };
    pathfind::new_map(&mut list, &ctx);
    f(&mut list, &mut ctx);
}

fn named_object(list: &ObjectList, name: &[u8]) -> usize {
    list.objects
        .iter()
        .position(|object| object.name == name)
        .unwrap_or_else(|| panic!("the object {}", String::from_utf8_lossy(name)))
}

fn ai(list: &ObjectList, object: usize) -> &AiState {
    list.objects[object]
        .modules
        .iter()
        .rev()
        .find_map(|module| match &module.state {
            ModuleState::Ai(state) => Some(state),
            _ => None,
        })
        .expect("an AI module")
}

fn state(list: &ObjectList, object: usize) -> &AiStateId {
    &ai(list, object)
        .machine
        .as_ref()
        .expect("a state machine")
        .state
}

#[test]
fn unit_guard_for_framecount_guards_until_its_sequential_timer_runs_out() {
    let scripts = |team: &[u8]| ScriptList {
        scripts: vec![
            script(
                b"Start",
                true,
                vec![
                    spawn_named(b"GuardUnit", team, [20.0, 30.0, 0.0]),
                    then(
                        action::UNIT_EXECUTE_SEQUENTIAL_SCRIPT,
                        vec![
                            name_parameter(parameter::UNIT, b"GuardUnit"),
                            name_parameter(parameter::SCRIPT, b"GuardSeq"),
                        ],
                    ),
                ],
            ),
            subroutine(
                b"GuardSeq",
                vec![
                    then(
                        action::UNIT_GUARD_FOR_FRAMECOUNT,
                        vec![
                            name_parameter(parameter::UNIT, b"GuardUnit"),
                            int_parameter(3),
                        ],
                    ),
                    then(
                        action::SET_FLAG,
                        vec![
                            name_parameter(parameter::FLAG, b"GuardFinished"),
                            int_parameter(1),
                        ],
                    ),
                ],
            ),
        ],
        groups: Vec::new(),
    };
    with_game(scripts, |list, ctx| {
        update_objects(list, ctx).unwrap();
        let unit = named_object(list, b"GuardUnit");
        assert!(matches!(state(list, unit), AiStateId::Guard(_)));
        assert_eq!(
            list.scripts.as_ref().unwrap().sequential_scripts[0].frames_to_wait,
            3
        );
        assert_eq!(list.scripts.as_ref().unwrap().flag(b"GuardFinished"), None);

        // The guard state is not idle, so the timer counts one frame at a
        // time and only then lets the subroutine continue.
        for _ in 0..3 {
            update_objects(list, ctx).unwrap();
            assert_eq!(list.scripts.as_ref().unwrap().flag(b"GuardFinished"), None);
            assert!(matches!(state(list, unit), AiStateId::Guard(_)));
        }
        update_objects(list, ctx).unwrap();
        assert_eq!(
            list.scripts.as_ref().unwrap().flag(b"GuardFinished"),
            Some(true)
        );
        assert!(matches!(state(list, unit), AiStateId::Guard(_)));
    });
}

#[test]
fn team_guard_for_framecount_idles_every_member_and_holds_the_team_timer() {
    let scripts = |team: &[u8]| ScriptList {
        scripts: vec![
            script(
                b"Start",
                true,
                vec![
                    spawn_named(b"GuardA", team, [20.0, 30.0, 0.0]),
                    spawn_named(b"GuardB", team, [30.0, 30.0, 0.0]),
                    then(
                        action::TEAM_EXECUTE_SEQUENTIAL_SCRIPT,
                        vec![
                            name_parameter(parameter::TEAM, team),
                            name_parameter(parameter::SCRIPT, b"TeamSeq"),
                        ],
                    ),
                ],
            ),
            subroutine(
                b"TeamSeq",
                vec![
                    then(
                        action::TEAM_GUARD_FOR_FRAMECOUNT,
                        vec![name_parameter(parameter::TEAM, team), int_parameter(3)],
                    ),
                    then(
                        action::SET_FLAG,
                        vec![
                            name_parameter(parameter::FLAG, b"TeamFinished"),
                            int_parameter(1),
                        ],
                    ),
                ],
            ),
        ],
        groups: Vec::new(),
    };
    with_game(scripts, |list, ctx| {
        update_objects(list, ctx).unwrap();
        let a = named_object(list, b"GuardA");
        let b = named_object(list, b"GuardB");
        // EA dispatches TEAM_GUARD_FOR_FRAMECOUNT to doTeamIdleForFramecount,
        // not to the unused doTeamGuardForFramecount.
        assert!(matches!(state(list, a), AiStateId::Idle));
        assert!(matches!(state(list, b), AiStateId::Idle));
        assert_eq!(list.scripts.as_ref().unwrap().flag(b"TeamFinished"), None);
        // The action set the three-frame timer in this update, whose own
        // countdown has already taken one frame.
        assert_eq!(
            list.scripts.as_ref().unwrap().sequential_scripts[0].frames_to_wait,
            2
        );

        let mut waited = 0;
        while list.scripts.as_ref().unwrap().flag(b"TeamFinished") != Some(true) {
            assert!(waited < 8, "the team sequential timer never finished");
            update_objects(list, ctx).unwrap();
            // Both members stay idle throughout, including after the
            // subroutine's timer lets its next action run.
            assert!(matches!(state(list, a), AiStateId::Idle));
            assert!(matches!(state(list, b), AiStateId::Idle));
            waited += 1;
        }
        assert_eq!(waited, 3, "the team timer is the action's frame count");
        assert_eq!(
            list.scripts.as_ref().unwrap().flag(b"TeamFinished"),
            Some(true)
        );
    });
}

/// `MAP_SET_RANK_LEVEL_LIMIT` goes through `GameLogic::setRankLevelLimit`,
/// which raises a limit below 1 to 1, so a kill on MD_ShellMap is capped at
/// rank 1's skill points (0) rather than uncapped.
#[test]
fn a_rank_level_limit_below_one_is_one() {
    with_game(
        |_| ScriptList {
            scripts: vec![script(
                b"Limit",
                true,
                vec![then(
                    action::PLAYER_SET_RANKLEVELLIMIT,
                    vec![int_parameter(0)],
                )],
            )],
            groups: Vec::new(),
        },
        |list, ctx| {
            update_objects(list, ctx).unwrap();
            assert_eq!(list.rank_level_limit, 1);
        },
    );
}
