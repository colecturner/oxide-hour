// Campaign-safe script condition arms: Zero Hour's `MISSION_ATTEMPTS` is a
// hardcoded false stub, the general-selection conditions are retired and
// return false, and `HAS_FINISHED_VIDEO` joins the clientless conditions that
// end at once because logic never plays the video.

use iron_dunes_core::dict::{Dict, DictValue};
use iron_dunes_core::random::Random;
use iron_dunes_data::GameData;
use iron_dunes_formats::ini::LoadType;
use iron_dunes_logic::body::BodyGlobals;
use iron_dunes_logic::minefield::MinefieldGlobals;
use iron_dunes_logic::object::{NewObjectContext, ObjectList};
use iron_dunes_logic::player::{NewGameContext, PlayerList};
use iron_dunes_logic::script_engine;
use iron_dunes_logic::team::TeamFactory;
use iron_dunes_map::script::{Condition, Parameter, Script, ScriptAction, ScriptList};
use iron_dunes_map::script_templates::{action, condition};
use iron_dunes_map::sides::{SidesInfo, SidesList};

const OBJECTS: &str = "\
PlayerTemplate FactionAmerica
  Side = America
  PlayableSide = Yes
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

fn condition(condition_type: i32, parameters: Vec<Parameter>) -> Condition {
    Condition {
        condition_type,
        parameters,
    }
}

/// Each script sets `<name>` when its condition is true and `<name>_false`
/// when it is false, so both answers are visible to the test.
fn script(name: &[u8], condition: Condition) -> Script {
    let mut false_name = name.to_vec();
    false_name.extend_from_slice(b"_false");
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
        or_conditions: vec![vec![condition]],
        actions: vec![ScriptAction {
            action_type: action::SET_FLAG,
            parameters: vec![name_parameter(name), int_parameter(1)],
        }],
        false_actions: vec![ScriptAction {
            action_type: action::SET_FLAG,
            parameters: vec![name_parameter(&false_name), int_parameter(1)],
        }],
    }
}

/// Runs `scripts` for `Player_1`, through the real per-frame script engine.
fn run_scripts(scripts: Vec<Script>, check: impl FnOnce(&script_engine::ScriptEngine)) {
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
    script_engine::update(&mut list, &mut ctx).unwrap();
    check(list.scripts.as_ref().unwrap());
}

#[test]
fn mission_attempts_is_a_hardcoded_false() {
    run_scripts(
        vec![script(
            b"MissionAttempts",
            condition(
                condition::MISSION_ATTEMPTS,
                vec![
                    name_parameter(b"Player_1"),
                    // Equal to zero would be true if the stub counted.
                    int_parameter(2),
                    int_parameter(0),
                ],
            ),
        )],
        |engine| {
            assert_eq!(engine.flag(b"MissionAttempts"), None);
            assert_eq!(engine.flag(b"MissionAttempts_false"), Some(true));
        },
    );
}

#[test]
fn retired_general_selection_conditions_are_false() {
    run_scripts(
        vec![
            script(
                b"SelectedGeneral",
                condition(condition::DEFUNCT_PLAYER_SELECTED_GENERAL, Vec::new()),
            ),
            script(
                b"SelectedGeneralFromNamed",
                condition(
                    condition::DEFUNCT_PLAYER_SELECTED_GENERAL_FROM_NAMED,
                    Vec::new(),
                ),
            ),
        ],
        |engine| {
            assert_eq!(engine.flag(b"SelectedGeneral"), None);
            assert_eq!(engine.flag(b"SelectedGeneral_false"), Some(true));
            assert_eq!(engine.flag(b"SelectedGeneralFromNamed"), None);
            assert_eq!(engine.flag(b"SelectedGeneralFromNamed_false"), Some(true));
        },
    );
}

#[test]
fn has_finished_video_is_complete_without_the_client() {
    run_scripts(
        vec![script(
            b"FinishedVideo",
            condition(
                condition::HAS_FINISHED_VIDEO,
                vec![name_parameter(b"MissionVideo")],
            ),
        )],
        |engine| {
            // A deliberate clientless compatibility decision: logic never
            // plays the video, so it has nothing to wait for.
            assert_eq!(engine.flag(b"FinishedVideo"), Some(true));
            assert_eq!(engine.flag(b"FinishedVideo_false"), None);
        },
    );
}
