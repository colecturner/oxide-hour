//! `START_POSITION_IS`: the player's one-based multiplayer start index, as a
//! script condition. EA `evaluateSkirmishStartPosition`.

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
use oxide_hour_map::script::{Condition, Parameter, Script, ScriptAction, ScriptList};
use oxide_hour_map::script_templates::{action, condition};
use oxide_hour_map::sides::{SidesInfo, SidesList};

const OBJECTS: &str = "\
PlayerTemplate FactionAmerica
  Side = America
  PlayableSide = Yes
End
Object Dozer
  KindOf = INFANTRY
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100.0
    InitialHealth = 100.0
  End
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
    let mut ctx = NewGameContext {
        name_keys: &mut keys,
        player_templates: &mut data.player_templates,
        default_starting_cash: 0,
        game_info_starting_cash: None,
        force_skirmish_ai: false,
        ranks: &data.ranks,
        network: false,
        waypoints: &[],
    };
    players.new_game(&mut teams, &mut sides, &mut ctx).unwrap();
    data.name_keys = keys;
    Game {
        data,
        players,
        teams,
    }
}

fn int_parameter(int: i32) -> Parameter {
    Parameter {
        parameter_type: 0,
        initialized: true,
        int,
        real: 0.0,
        string: Vec::new(),
        coord: [0.0; 3],
        object_status: 0,
    }
}

fn name_parameter(name: &[u8]) -> Parameter {
    Parameter {
        string: name.to_vec(),
        ..int_parameter(0)
    }
}

fn script(name: &[u8], condition_type: i32, parameters: Vec<Parameter>) -> Script {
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
            condition_type,
            parameters,
        }]],
        actions: vec![ScriptAction {
            action_type: action::SET_FLAG,
            parameters: vec![name_parameter(name), int_parameter(1)],
        }],
        false_actions: Vec::new(),
    }
}

/// Runs `scripts` for side 1 with `Player_1`'s multiplayer start index set to
/// `start_index`, through the real per-frame script engine.
fn run_scripts(
    start_index: i32,
    scripts: Vec<Script>,
    check: impl FnOnce(&oxide_hour_logic::script_engine::ScriptEngine),
) {
    let Game {
        mut data,
        mut players,
        mut teams,
    } = new_game();
    players.players[1].mp_start_index = start_index;
    let mut list = ObjectList::default();
    let mut random = Random::new(1);
    let mut keys = std::mem::take(&mut data.name_keys);
    let scripts = ScriptList {
        scripts,
        groups: Vec::new(),
    };
    list.scripts = Some(oxide_hour_logic::script_engine::new_map(
        &teams,
        &mut keys,
        &mut random,
        &[None, Some(&scripts)],
    ));
    let player = players.players[1].default_team;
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
    let template = data.things.find_index(b"Dozer").unwrap();
    new_object(&mut list, &mut ctx, template, player, 0).unwrap();
    for _ in 0..2 {
        update_objects(&mut list, &mut ctx).unwrap();
    }
    check(list.scripts.as_ref().unwrap());
}

#[test]
fn start_position_is_compares_the_one_based_multiplayer_index() {
    run_scripts(
        2,
        vec![
            script(
                b"AtThree",
                condition::START_POSITION_IS,
                vec![name_parameter(b"Player_1"), int_parameter(3)],
            ),
            // The side running the script resolves through the current player.
            script(
                b"ThisAtThree",
                condition::START_POSITION_IS,
                vec![name_parameter(b"<This Player>"), int_parameter(3)],
            ),
            // Externally 1 is internally 0, so this must not match index 2.
            script(
                b"AtOne",
                condition::START_POSITION_IS,
                vec![name_parameter(b"Player_1"), int_parameter(1)],
            ),
            // An unknown side cannot answer, as playerFromParam returns null.
            script(
                b"UnknownAtThree",
                condition::START_POSITION_IS,
                vec![name_parameter(b"Nobody"), int_parameter(3)],
            ),
        ],
        |engine| {
            // The scripts set a flag only when their condition is true.
            assert_eq!(engine.flag(b"AtThree"), Some(true));
            assert_eq!(engine.flag(b"ThisAtThree"), Some(true));
            assert_eq!(engine.flag(b"AtOne"), None);
            assert_eq!(engine.flag(b"UnknownAtThree"), None);
        },
    );
}

#[test]
fn start_position_is_accepts_the_default_zero_index_as_position_one() {
    run_scripts(
        0,
        vec![
            script(
                b"AtOne",
                condition::START_POSITION_IS,
                vec![name_parameter(b"Player_1"), int_parameter(1)],
            ),
            script(
                b"ThisAtOne",
                condition::START_POSITION_IS,
                vec![name_parameter(b"<This Player>"), int_parameter(1)],
            ),
            script(
                b"AtThree",
                condition::START_POSITION_IS,
                vec![name_parameter(b"Player_1"), int_parameter(3)],
            ),
            script(
                b"UnknownAtOne",
                condition::START_POSITION_IS,
                vec![name_parameter(b"Nobody"), int_parameter(1)],
            ),
        ],
        |engine| {
            assert_eq!(engine.flag(b"AtOne"), Some(true));
            assert_eq!(engine.flag(b"ThisAtOne"), Some(true));
            assert_eq!(engine.flag(b"AtThree"), None);
            assert_eq!(engine.flag(b"UnknownAtOne"), None);
        },
    );
}
