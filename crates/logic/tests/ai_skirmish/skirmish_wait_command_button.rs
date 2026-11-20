// `SKIRMISH_WAIT_FOR_COMMANDBUTTON_AVAILABLE_ALL` and `_PARTIAL` in
// sequential scripts: EA `ScriptEngine::update` keeps the instruction while
// `evaluateSkirmishCommandButtonIsReady` says it is not ready, using command
// button parameters 1 (team) and 2 (button). These tests use real INI, team
// prototypes, the object lifecycle and the per-frame script engine.
use oxide_hour_core::dict::{Dict, DictValue};
use oxide_hour_core::random::Random;
use oxide_hour_data::GameData;
use oxide_hour_formats::ini::LoadType;
use oxide_hour_logic::body::BodyGlobals;
use oxide_hour_logic::frame::update_objects;
use oxide_hour_logic::minefield::MinefieldGlobals;
use oxide_hour_logic::object::{new_object, NewObjectContext, ObjectList};
use oxide_hour_logic::pathfind;
use oxide_hour_logic::player::{NewGameContext, PlayerList};
use oxide_hour_logic::team::TeamFactory;
use oxide_hour_logic::terrain::Terrain;
use oxide_hour_map::height_map::WorldHeightMap;
use oxide_hour_map::script::{Condition, Parameter, Script, ScriptAction, ScriptList};
use oxide_hour_map::script_templates::{action, condition};
use oxide_hour_map::sides::{SidesInfo, SidesList};

const OBJECTS: &str = "\
PlayerTemplate FactionAmerica
  Side = America
  PlayableSide = Yes
End
SpecialPower WaitPowerFast
  ReloadTime = 1000
End
CommandButton Command_WaitPowerFast
  Command = SPECIAL_POWER
  SpecialPower = WaitPowerFast
End
CommandSet WaitFastSet
  1 = Command_WaitPowerFast
End
ObjectCreationList OCL_WaitPower
  CreateObject
    ObjectNames = WaitMarker
  End
End
Object WaitMarker
  Geometry = SPHERE
  GeometryMajorRadius = 1
End
Object WaitFastTower
  KindOf = STRUCTURE IMMOBILE
  CommandSet = WaitFastSet
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100
    InitialHealth = 100
  End
  Behavior = OCLSpecialPower ModuleTag_Power
    SpecialPowerTemplate = WaitPowerFast
    OCL = OCL_WaitPower
  End
  Geometry = BOX
  GeometryMajorRadius = 10
  GeometryMinorRadius = 10
  GeometryHeight = 10
End
Object PlainTower
  KindOf = STRUCTURE IMMOBILE
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100
    InitialHealth = 100
  End
  Geometry = BOX
  GeometryMajorRadius = 10
  GeometryMinorRadius = 10
  GeometryHeight = 10
End
";

/// A two-player game on a 100 by 100 map, with the named teams of
/// `Player_1` created before `setup`. The scripts run through the real
/// per-frame engine once `run` is entered.
fn with_game<S, R>(scripts: Vec<Script>, team_names: &[&str], setup: S, run: R)
where
    S: for<'a> FnOnce(&mut ObjectList, &mut NewObjectContext<'a>, usize),
    R: for<'a> FnOnce(&mut ObjectList, &mut NewObjectContext<'a>, usize),
{
    let scripts = ScriptList {
        scripts,
        groups: Vec::new(),
    };
    let mut data = GameData::default();
    data.init_upgrade_center();
    data.load_ini(OBJECTS.as_bytes(), LoadType::Overwrite, None)
        .unwrap();
    let mut keys = std::mem::take(&mut data.name_keys);
    let mut sides = SidesList::default();
    for (name, human) in [("", false), ("Player_1", true)] {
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
    for name in team_names {
        let mut dict = Dict::default();
        dict.set(
            keys.name_to_key(b"teamName"),
            DictValue::AsciiString(name.as_bytes().to_vec()),
        );
        dict.set(
            keys.name_to_key(b"teamOwner"),
            DictValue::AsciiString(b"Player_1".to_vec()),
        );
        sides.teams.push(dict);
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
    for name in team_names {
        teams.create_team(name.as_bytes(), &mut keys).unwrap();
    }

    let height_map = WorldHeightMap {
        width: 100,
        height: 100,
        data: vec![16; 100 * 100],
        boundaries: vec![(99, 99)],
        ..WorldHeightMap::default()
    };
    let terrain = Terrain::new(&height_map, &[], false);
    let mut random = Random::new(1);
    let mut list = ObjectList::default();
    list.partition.init(&data.global_data, Some(&terrain));
    {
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
        setup(&mut list, &mut ctx, 1);
    }

    list.scripts = Some(oxide_hour_logic::script_engine::new_map(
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
        terrain: Some(&terrain),
        art: None,
    };
    run(&mut list, &mut ctx, 1);
}

fn parameter() -> Parameter {
    Parameter {
        parameter_type: 0,
        initialized: true,
        int: 0,
        real: 0.0,
        string: Vec::new(),
        coord: [0.0; 3],
        object_status: 0,
    }
}

fn int_parameter(int: i32) -> Parameter {
    Parameter { int, ..parameter() }
}

fn name_parameter(name: &[u8]) -> Parameter {
    Parameter {
        string: name.to_vec(),
        ..parameter()
    }
}

fn wait_action(action_type: i32, team: &[u8], button: &[u8]) -> ScriptAction {
    ScriptAction {
        action_type,
        parameters: vec![
            name_parameter(b"Player_1"),
            name_parameter(team),
            name_parameter(button),
        ],
    }
}

fn set_flag_action(name: &[u8]) -> ScriptAction {
    ScriptAction {
        action_type: action::SET_FLAG,
        parameters: vec![name_parameter(name), int_parameter(1)],
    }
}

fn script(name: &[u8], actions: Vec<ScriptAction>) -> Script {
    Script {
        name: name.to_vec(),
        comment: Vec::new(),
        condition_comment: Vec::new(),
        action_comment: Vec::new(),
        is_active: true,
        is_one_shot: false,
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

fn start_script(name: &[u8], team: &[u8], sequence: &[u8]) -> Script {
    Script {
        is_one_shot: true,
        ..script(
            name,
            vec![ScriptAction {
                action_type: action::TEAM_EXECUTE_SEQUENTIAL_SCRIPT,
                parameters: vec![name_parameter(team), name_parameter(sequence)],
            }],
        )
    }
}

fn sequence_script(name: &[u8], actions: Vec<ScriptAction>) -> Script {
    Script {
        is_subroutine: true,
        ..script(name, actions)
    }
}

fn flag(list: &ObjectList, name: &[u8]) -> Option<bool> {
    list.scripts.as_ref().expect("the script engine").flag(name)
}

fn team_instance(ctx: &mut NewObjectContext<'_>, name: &[u8]) -> usize {
    let proto = ctx
        .teams
        .find_team_prototype(name, ctx.name_keys)
        .expect("a team prototype");
    ctx.teams.prototypes[proto].instances[0]
}

fn spawn(list: &mut ObjectList, ctx: &mut NewObjectContext<'_>, team: usize, name: &[u8]) -> usize {
    let template = ctx.things.find_index(name).expect("a template");
    new_object(list, ctx, template, Some(team), 0).expect("an object")
}

/// Make a spawned object's special power ready at a later frame, standing in
/// for a member whose recharge started later than its team's first member.
fn delay_power(list: &mut ObjectList, object: usize, frame: u32) {
    let timer = list.objects[object]
        .modules
        .iter_mut()
        .find_map(|module| match &mut module.state {
            oxide_hour_logic::module::ModuleState::SpecialPower(timer) => Some(timer),
            _ => None,
        })
        .expect("a SpecialPowerModule");
    timer.available_on_frame = frame;
}

/// The current instruction of the team's first sequential script, if it is
/// still running.
fn instruction(list: &ObjectList, team: usize) -> Option<i32> {
    list.scripts
        .as_ref()
        .expect("the script engine")
        .sequential_scripts
        .iter()
        .find(|s| s.team == Some(team))
        .map(|s| s.current_instruction)
}

/// Run the update at every frame from zero through `last`, checking the
/// instruction and the flag after each.
fn run_until(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    last: u32,
    team: usize,
    flag_name: &[u8],
    ready_frame: u32,
) {
    for frame in 0..=last {
        assert_eq!(ctx.frame, frame);
        update_objects(list, ctx).unwrap();
        if frame < ready_frame {
            assert_eq!(
                instruction(list, team),
                Some(0),
                "the wait must stay on instruction 0 at frame {frame}"
            );
            assert_eq!(
                flag(list, flag_name),
                None,
                "the wait advanced at frame {frame}"
            );
        } else {
            assert_eq!(
                flag(list, flag_name),
                Some(true),
                "the wait did not advance at frame {frame}"
            );
            assert_eq!(instruction(list, team), None);
        }
    }
}

#[test]
fn wait_all_stays_until_the_only_member_power_is_ready() {
    with_game(
        vec![
            start_script(b"StartAll", b"AllTeam", b"WaitAllOnce"),
            sequence_script(
                b"WaitAllOnce",
                vec![
                    wait_action(
                        action::SKIRMISH_WAIT_FOR_COMMANDBUTTON_AVAILABLE_ALL,
                        b"AllTeam",
                        b"Command_WaitPowerFast",
                    ),
                    set_flag_action(b"AllFinished"),
                ],
            ),
        ],
        &["AllTeam"],
        |list, ctx, _| {
            let team = team_instance(ctx, b"AllTeam");
            spawn(list, ctx, team, b"WaitFastTower");
        },
        |list, ctx, _| {
            let team = team_instance(ctx, b"AllTeam");
            // The OCLSpecialPower's ReloadTime is 1000ms, 30 logic frames.
            run_until(list, ctx, 30, team, b"AllFinished", 30);
        },
    );
}

#[test]
fn wait_partial_advances_when_one_of_two_members_is_ready() {
    with_game(
        vec![
            start_script(b"StartPartial", b"PartialTeam", b"WaitPartialOnce"),
            sequence_script(
                b"WaitPartialOnce",
                vec![
                    wait_action(
                        action::SKIRMISH_WAIT_FOR_COMMANDBUTTON_AVAILABLE_PARTIAL,
                        b"PartialTeam",
                        b"Command_WaitPowerFast",
                    ),
                    set_flag_action(b"PartialFinished"),
                ],
            ),
        ],
        &["PartialTeam"],
        |list, ctx, _| {
            let team = team_instance(ctx, b"PartialTeam");
            spawn(list, ctx, team, b"WaitFastTower");
            let later = spawn(list, ctx, team, b"WaitFastTower");
            delay_power(list, later, 60);
        },
        |list, ctx, _| {
            let team = team_instance(ctx, b"PartialTeam");
            // Only the first tower's power is ready at frame 30; PARTIAL
            // only needs one eligible member, not both.
            run_until(list, ctx, 30, team, b"PartialFinished", 30);
        },
    );
}

#[test]
fn wait_all_with_two_members_waits_until_both_powers_are_ready() {
    with_game(
        vec![
            start_script(b"StartBoth", b"BothTeam", b"WaitBothOnce"),
            sequence_script(
                b"WaitBothOnce",
                vec![
                    wait_action(
                        action::SKIRMISH_WAIT_FOR_COMMANDBUTTON_AVAILABLE_ALL,
                        b"BothTeam",
                        b"Command_WaitPowerFast",
                    ),
                    set_flag_action(b"BothFinished"),
                ],
            ),
        ],
        &["BothTeam"],
        |list, ctx, _| {
            let team = team_instance(ctx, b"BothTeam");
            spawn(list, ctx, team, b"WaitFastTower");
            let later = spawn(list, ctx, team, b"WaitFastTower");
            delay_power(list, later, 60);
        },
        |list, ctx, _| {
            let team = team_instance(ctx, b"BothTeam");
            // The first tower is ready at frame 30 and the second at frame
            // 60; ALL waits for the later one.
            run_until(list, ctx, 60, team, b"BothFinished", 60);
        },
    );
}

#[test]
fn a_team_with_no_eligible_member_passes_all_but_not_partial() {
    with_game(
        vec![
            start_script(b"StartEmptyAll", b"EmptyAllTeam", b"WaitEmptyAll"),
            sequence_script(
                b"WaitEmptyAll",
                vec![
                    wait_action(
                        action::SKIRMISH_WAIT_FOR_COMMANDBUTTON_AVAILABLE_ALL,
                        b"EmptyAllTeam",
                        b"Command_WaitPowerFast",
                    ),
                    set_flag_action(b"EmptyAllFinished"),
                ],
            ),
            start_script(
                b"StartEmptyPartial",
                b"EmptyPartialTeam",
                b"WaitEmptyPartial",
            ),
            sequence_script(
                b"WaitEmptyPartial",
                vec![
                    wait_action(
                        action::SKIRMISH_WAIT_FOR_COMMANDBUTTON_AVAILABLE_PARTIAL,
                        b"EmptyPartialTeam",
                        b"Command_WaitPowerFast",
                    ),
                    set_flag_action(b"EmptyPartialFinished"),
                ],
            ),
        ],
        &["EmptyAllTeam", "EmptyPartialTeam"],
        |list, ctx, _| {
            for name in [b"EmptyAllTeam".as_slice(), b"EmptyPartialTeam".as_slice()] {
                let team = team_instance(ctx, name);
                spawn(list, ctx, team, b"PlainTower");
            }
        },
        |list, ctx, _| {
            let all_team = team_instance(ctx, b"EmptyAllTeam");
            let partial_team = team_instance(ctx, b"EmptyPartialTeam");
            // A button with no eligible member is vacuously ready for ALL
            // and not ready for PARTIAL, exactly as the condition evaluates.
            for frame in 0..=60 {
                assert_eq!(ctx.frame, frame);
                update_objects(list, ctx).unwrap();
                assert_eq!(
                    flag(list, b"EmptyAllFinished"),
                    Some(true),
                    "ALL did not advance at frame {frame}"
                );
                assert_eq!(instruction(list, all_team), None);
                assert_eq!(instruction(list, partial_team), Some(0));
                assert_eq!(flag(list, b"EmptyPartialFinished"), None);
            }
        },
    );
}
