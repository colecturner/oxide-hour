// Wave 53: the stock-map script actions that used to stop by name.
//
// `ScriptActions::executeAction`'s fallback still names every action the port
// has not implemented, but the stock campaign, challenge and skirmish scripts
// only reach two kinds of stop: the two sequential-only
// `TEAM_WAIT_FOR_NOT_CONTAINED_*` waits and `CAMERA_MOD_FREEZE_TIME`. The
// waits belong to `ScriptEngine::update`; reaching `executeAction` with one is
// a release no-op in the original, which only `DEBUG_CRASH`es there
// (`reference/ea-ScriptActions.cpp:7358-7367`). `CAMERA_MOD_FREEZE_TIME`
// latches W3DView's camera freeze (`reference/ea-ScriptActions.cpp:6530-6532`),
// and `GameLogic::update` skips the rest of the logic frame while that flag is
// set and a camera movement is unfinished
// (`reference/ea-GameLogic.cpp:3627-3636`); with a client's view the view
// times the freeze, and without one the port keeps an explicit stop.
//
// These tests run the actions through the real per-frame script engine. The
// enumeration over the stock installation (149 maps plus
// `SkirmishScripts.scb`) found no other unported action and no unported
// condition.
use iron_dunes_core::dict::{Dict, DictValue};
use iron_dunes_core::random::Random;
use iron_dunes_data::GameData;
use iron_dunes_formats::ini::LoadType;
use iron_dunes_logic::body::BodyGlobals;
use iron_dunes_logic::frame::update_objects;
use iron_dunes_logic::minefield::MinefieldGlobals;
use iron_dunes_logic::object::{new_object, NewObjectContext, ObjectList};
use iron_dunes_logic::pathfind;
use iron_dunes_logic::player::{NewGameContext, PlayerList};
use iron_dunes_logic::script_engine;
use iron_dunes_logic::team::TeamFactory;
use iron_dunes_logic::terrain::Terrain;
use iron_dunes_map::height_map::WorldHeightMap;
use iron_dunes_map::script::{Condition, Parameter, Script, ScriptAction, ScriptList};
use iron_dunes_map::script_templates::{action, condition};
use iron_dunes_map::sides::{SidesInfo, SidesList};
use std::cell::RefCell;
use std::io;
use std::rc::Rc;

const OBJECTS: &str = "\
PlayerTemplate FactionAmerica
  Side = America
  PlayableSide = Yes
End
Object WaitTower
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

fn action(action_type: i32, parameters: Vec<Parameter>) -> ScriptAction {
    ScriptAction {
        action_type,
        parameters,
    }
}

/// One always-true script, so its actions run on the first engine update.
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

/// Runs `scripts` for `Player_1` through the real per-frame script engine.
fn run_scripts(scripts: Vec<Script>, check: impl FnOnce(io::Result<&script_engine::ScriptEngine>)) {
    run_scripts_with_view(scripts, None, |result, list| {
        check(result.map(|()| &**list.scripts.as_ref().unwrap()))
    });
}

/// [`run_scripts`] with a client's view on the engine.
fn run_scripts_with_view(
    scripts: Vec<Script>,
    view: Option<script_engine::ViewHook>,
    check: impl FnOnce(io::Result<()>, &ObjectList),
) {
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

    let scripts = ScriptList {
        scripts,
        groups: Vec::new(),
    };
    let mut random = Random::new(1);
    let mut list = ObjectList::default();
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
    list.scripts.as_mut().unwrap().view = view;
    let result = script_engine::update(&mut list, &mut ctx);
    check(result, &list);
}

/// A view that takes the client's actions and latches the freeze, its
/// camera moving until told otherwise.
#[derive(Default)]
struct TestView {
    actions: Vec<i32>,
    frozen: bool,
    finished: bool,
}

impl script_engine::ScriptView for TestView {
    fn action(&mut self, a: &ScriptAction, _: &ObjectList, _: &NewObjectContext<'_>) {
        self.actions.push(a.action_type);
        if a.action_type == action::CAMERA_MOD_FREEZE_TIME {
            self.frozen = true;
        }
    }
    fn is_time_frozen(&self) -> bool {
        self.frozen
    }
    fn is_camera_movement_finished(&self) -> bool {
        self.finished
    }
    fn has_music_track_completed(&self, track: &[u8], times: i32) -> bool {
        track == b"Track" && times == 2
    }
}

/// One script that runs `actions` once `conditions` all hold.
fn script_when(name: &[u8], conditions: Vec<Condition>, actions: Vec<ScriptAction>) -> Script {
    Script {
        or_conditions: vec![conditions],
        ..script(name, actions)
    }
}

#[test]
fn camera_mod_freeze_time_freezes_through_a_view_until_its_camera_stops() {
    let view = Rc::new(RefCell::new(TestView::default()));
    let hook = script_engine::ViewHook(view.clone());
    let finished = |name: &[u8]| {
        script_when(
            name,
            vec![Condition {
                condition_type: condition::CAMERA_MOVEMENT_FINISHED,
                parameters: Vec::new(),
            }],
            vec![action(
                action::SET_FLAG,
                vec![name_parameter(name), int_parameter(1)],
            )],
        )
    };
    let music = script_when(
        b"MusicDone",
        vec![Condition {
            condition_type: condition::MUSIC_TRACK_HAS_COMPLETED,
            parameters: vec![name_parameter(b"Track"), int_parameter(2)],
        }],
        vec![action(
            action::SET_FLAG,
            vec![name_parameter(b"MusicDone"), int_parameter(1)],
        )],
    );
    run_scripts_with_view(
        vec![
            script(
                b"CameraFreeze",
                vec![
                    action(action::MOVE_CAMERA_TO, vec![name_parameter(b"W")]),
                    action(action::CAMERA_MOD_FREEZE_TIME, Vec::new()),
                ],
            ),
            finished(b"Finished"),
            music,
        ],
        Some(hook),
        |result, list| {
            result.unwrap();
            // The view had both actions as they ran.
            assert_eq!(
                view.borrow().actions,
                [action::MOVE_CAMERA_TO, action::CAMERA_MOD_FREEZE_TIME]
            );
            let engine = list.scripts.as_ref().unwrap();
            assert_eq!(engine.flag(b"Finished"), None);
            assert_eq!(engine.flag(b"MusicDone"), Some(true));
            // `GameLogic::update` stops the frame until the camera stops.
            assert!(!engine.freeze_by_script);
            assert!(script_engine::time_frozen_by_view(list));
            view.borrow_mut().finished = true;
            assert!(!script_engine::time_frozen_by_view(list));
        },
    );
}

/// A two-player game on a 100 by 100 map with the named `Player_1` teams,
/// following `skirmish_wait_command_button.rs`'s sequential-script harness.
fn with_sequential_game<S, R>(scripts: Vec<Script>, team_names: &[&str], setup: S, run: R)
where
    S: for<'a> FnOnce(&mut ObjectList, &mut NewObjectContext<'a>),
    R: for<'a> FnOnce(&mut ObjectList, &mut NewObjectContext<'a>),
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
        setup(&mut list, &mut ctx);
    }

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
        terrain: Some(&terrain),
        art: None,
    };
    run(&mut list, &mut ctx);
}

fn team_instance(ctx: &mut NewObjectContext<'_>, name: &[u8]) -> usize {
    let proto = ctx
        .teams
        .find_team_prototype(name, ctx.name_keys)
        .expect("a team prototype");
    ctx.teams.prototypes[proto].instances[0]
}

fn spawn(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    team: Option<usize>,
    name: &[u8],
) -> usize {
    let template = ctx.things.find_index(name).expect("a template");
    new_object(list, ctx, template, team, 0).expect("an object")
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

/// The current instruction of the team's first sequential script.
fn instruction(list: &ObjectList, team: usize) -> Option<i32> {
    list.scripts
        .as_ref()
        .expect("the script engine")
        .sequential_scripts
        .iter()
        .find(|s| s.team == Some(team))
        .map(|s| s.current_instruction)
}

/// The sequential wait holds while the team is contained: `_ALL` waits only
/// while every member is contained, so one member leaving advances it;
/// `_PARTIAL` waits while any member is contained, so it advances after the
/// last one leaves.
#[test]
fn team_wait_for_not_contained_holds_then_advances_in_a_sequential_script() {
    with_sequential_game(
        vec![
            start_script(b"StartAllWait", b"AllWaitTeam", b"WaitAllOnce"),
            sequence_script(
                b"WaitAllOnce",
                vec![
                    action(
                        action::TEAM_WAIT_FOR_NOT_CONTAINED_ALL,
                        vec![name_parameter(b"AllWaitTeam")],
                    ),
                    action(
                        action::SET_FLAG,
                        vec![name_parameter(b"AllWaitFinished"), int_parameter(1)],
                    ),
                ],
            ),
            start_script(b"StartPartialWait", b"PartialWaitTeam", b"WaitPartialOnce"),
            sequence_script(
                b"WaitPartialOnce",
                vec![
                    action(
                        action::TEAM_WAIT_FOR_NOT_CONTAINED_PARTIAL,
                        vec![name_parameter(b"PartialWaitTeam")],
                    ),
                    action(
                        action::SET_FLAG,
                        vec![name_parameter(b"PartialWaitFinished"), int_parameter(1)],
                    ),
                ],
            ),
        ],
        &["AllWaitTeam", "PartialWaitTeam"],
        |list, ctx| {
            // A separate, unteamed object stands in for the container; the
            // wait only asks whether each member's containedBy id is set.
            let container = spawn(list, ctx, None, b"WaitTower");
            for name in [b"AllWaitTeam".as_slice(), b"PartialWaitTeam".as_slice()] {
                let team = team_instance(ctx, name);
                for _ in 0..2 {
                    let member = spawn(list, ctx, Some(team), b"WaitTower");
                    list.objects[member].contained_by = Some(container);
                }
            }
        },
        |list, ctx| {
            let all = team_instance(ctx, b"AllWaitTeam");
            let partial = team_instance(ctx, b"PartialWaitTeam");
            let all_members = ctx.teams.teams[all].members.clone();
            let partial_members = ctx.teams.teams[partial].members.clone();

            // Both teams are fully contained, so both waits hold.
            for frame in 0..=2 {
                assert_eq!(ctx.frame, frame);
                update_objects(list, ctx).unwrap();
                assert_eq!(instruction(list, all), Some(0));
                assert_eq!(instruction(list, partial), Some(0));
                assert_eq!(
                    list.scripts.as_ref().unwrap().flag(b"AllWaitFinished"),
                    None
                );
                assert_eq!(
                    list.scripts.as_ref().unwrap().flag(b"PartialWaitFinished"),
                    None
                );
            }

            // One member leaves on each team. ALL waits only while every
            // member is contained, so it advances now; PARTIAL waits while
            // any member is contained, so it keeps waiting for the other.
            list.objects[all_members[0]].contained_by = None;
            list.objects[partial_members[0]].contained_by = None;
            update_objects(list, ctx).unwrap();
            assert_eq!(instruction(list, all), None);
            assert_eq!(
                list.scripts.as_ref().unwrap().flag(b"AllWaitFinished"),
                Some(true)
            );
            assert_eq!(instruction(list, partial), Some(0));
            assert_eq!(
                list.scripts.as_ref().unwrap().flag(b"PartialWaitFinished"),
                None
            );

            // The last PARTIAL member leaves, so PARTIAL advances too.
            for &member in &partial_members[1..] {
                list.objects[member].contained_by = None;
            }
            update_objects(list, ctx).unwrap();
            assert_eq!(instruction(list, partial), None);
            assert_eq!(
                list.scripts.as_ref().unwrap().flag(b"PartialWaitFinished"),
                Some(true)
            );
        },
    );
}

#[test]
fn team_wait_for_not_contained_is_a_release_noop_when_dispatched() {
    // MD_CHI01 carries 195 `TEAM_WAIT_FOR_NOT_CONTAINED_ALL` actions; the
    // engine handles them as sequential waits, and a direct dispatch must
    // fall through instead of stopping the map.
    run_scripts(
        vec![script(
            b"TeamWaitDispatched",
            vec![
                action(
                    action::TEAM_WAIT_FOR_NOT_CONTAINED_ALL,
                    vec![name_parameter(b"NoSuchTeam")],
                ),
                action(
                    action::TEAM_WAIT_FOR_NOT_CONTAINED_PARTIAL,
                    vec![name_parameter(b"NoSuchTeam")],
                ),
                action(
                    action::SET_FLAG,
                    vec![name_parameter(b"TeamWaitDispatched"), int_parameter(1)],
                ),
            ],
        )],
        |result| {
            let engine = result.unwrap();
            assert_eq!(engine.flag(b"TeamWaitDispatched"), Some(true));
        },
    );
}

#[test]
fn camera_mod_freeze_time_keeps_the_explicit_camera_timing_stop() {
    // maps\GLA07\GLA07.map uses CAMERA_MOD_FREEZE_TIME. Retail freezes the
    // rest of the logic frame until the view's camera movement finishes, so
    // the port must not silently run through it without that timing.
    run_scripts(
        vec![script(
            b"CameraFreeze",
            vec![
                action(action::CAMERA_MOD_FREEZE_TIME, Vec::new()),
                action(
                    action::SET_FLAG,
                    vec![name_parameter(b"CameraFreezeDispatched"), int_parameter(1)],
                ),
            ],
        )],
        |result| {
            let error = result.expect_err("CAMERA_MOD_FREEZE_TIME must stop");
            assert_eq!(error.kind(), io::ErrorKind::Unsupported);
            assert!(error.to_string().contains("camera movement"));
            assert!(
                error.to_string().contains("camera paths' timing"),
                "the stop must name the missing camera timing: {error}"
            );
        },
    );
}

#[test]
fn freeze_time_still_latches_the_script_freeze() {
    // Control for the camera action: FREEZE_TIME is the logic-side latch
    // (`reference/ea-ScriptActions.cpp:6978-6982`,
    // `reference/ea-GameLogic.cpp:3628`), so it must still stop the rest of
    // the frame rather than becoming a no-op.
    run_scripts(
        vec![script(
            b"ScriptFreeze",
            vec![
                action(action::FREEZE_TIME, Vec::new()),
                action(
                    action::SET_FLAG,
                    vec![name_parameter(b"ScriptFreezeDispatched"), int_parameter(1)],
                ),
            ],
        )],
        |result| {
            let engine = result.unwrap();
            assert_eq!(engine.flag(b"ScriptFreezeDispatched"), Some(true));
            assert!(engine.freeze_by_script);
        },
    );
}
