//! `Player::countObjectsByThingTemplate`'s `ignoreUnderConstruction`
//! default (TRUE): `PLAYER_HAS_OBJECT_COMPARISON` and `BUILT_BY_PLAYER`
//! must not count a structure that is still being built
//! (`reference/ea-Player.h:473`, `reference/ea-Team.cpp:1617-1641`,
//! `reference/ea-ScriptConditions.cpp:1778-1852,904-928`). Counting the
//! unfinished `Lazr_AmericaPowerPlant` made Kana's "USA Upgrade Power
//! Plant - H1" script fire one frame after `SKIRMISH_BUILD_BUILDING`,
//! allocating AI group 60 where retail keeps group 5.

use oxide_hour_core::dict::{Dict, DictValue};
use oxide_hour_core::random::Random;
use oxide_hour_data::GameData;
use oxide_hour_formats::ini::LoadType;
use oxide_hour_logic::body::BodyGlobals;
use oxide_hour_logic::frame::update_objects;
use oxide_hour_logic::minefield::MinefieldGlobals;
use oxide_hour_logic::object::{
    new_object, NewObjectContext, ObjectList, OBJECT_STATUS_UNDER_CONSTRUCTION,
};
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
Object PowerPlant
  KindOf = STRUCTURE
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

/// Creates one `PowerPlant` owned by `Player_1`, under construction or
/// complete, and runs the two object-count conditions through the real
/// per-frame script engine.
fn run_object_count(status: u128) -> (Option<bool>, Option<bool>) {
    run_object_count_finishing(status, false)
}

/// As [`run_object_count`], and with `finish` the structure then completes
/// and the scripts run again: the counts read its status afresh, whatever
/// the first frames learned of its template.
fn run_object_count_finishing(status: u128, finish: bool) -> (Option<bool>, Option<bool>) {
    let Game {
        mut data,
        mut players,
        mut teams,
    } = new_game();
    let mut list = ObjectList::default();
    let mut random = Random::new(1);
    let mut keys = std::mem::take(&mut data.name_keys);
    let scripts = ScriptList {
        scripts: vec![
            script(
                b"HasPower",
                condition::PLAYER_HAS_OBJECT_COMPARISON,
                vec![
                    name_parameter(b"Player_1"),
                    int_parameter(2), // EQUAL
                    int_parameter(1),
                    name_parameter(b"PowerPlant"),
                ],
            ),
            script(
                b"BuiltPower",
                condition::BUILT_BY_PLAYER,
                vec![name_parameter(b"PowerPlant"), name_parameter(b"Player_1")],
            ),
        ],
        groups: Vec::new(),
    };
    list.scripts = Some(oxide_hour_logic::script_engine::new_map(
        &teams,
        &mut keys,
        &mut random,
        &[None, Some(&scripts)],
    ));
    let team = players.players[1].default_team;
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
    let template = data.things.find_index(b"PowerPlant").unwrap();
    let object = new_object(&mut list, &mut ctx, template, team, 0).unwrap();
    list.objects[object].status |= status;
    for _ in 0..2 {
        update_objects(&mut list, &mut ctx).unwrap();
    }
    if finish {
        assert_eq!(list.scripts.as_ref().unwrap().flag(b"HasPower"), None);
        // Completion changes the script engine's object count, as
        // `Player::onStructureConstructionComplete` tells it.
        list.objects[object].status &= !status;
        ctx.frame += 1;
        list.frame_object_count_changed = ctx.frame;
        for _ in 0..2 {
            update_objects(&mut list, &mut ctx).unwrap();
        }
    }
    let engine = list.scripts.as_ref().unwrap();
    (engine.flag(b"HasPower"), engine.flag(b"BuiltPower"))
}

#[test]
fn an_unfinished_structure_is_not_counted() {
    // `ignoreUnderConstruction` defaults to TRUE: retail's script waits
    // for the power plant to finish, so no group is allocated yet.
    assert_eq!(
        run_object_count(OBJECT_STATUS_UNDER_CONSTRUCTION),
        (None, None)
    );
}

#[test]
fn a_complete_structure_is_counted() {
    assert_eq!(run_object_count(0), (Some(true), Some(true)));
}

#[test]
fn a_structure_counts_once_it_is_finished() {
    // The answer for its template, learned while it was unfinished, does
    // not stop a later count from seeing it complete.
    assert_eq!(
        run_object_count_finishing(OBJECT_STATUS_UNDER_CONSTRUCTION, true),
        (Some(true), Some(true))
    );
}
