// `MAP_REVEAL_PERMANENTLY_AT_WAYPOINT` reads its parameters as
// `doRevealMapAtWaypointPermanent(waypoint, radius, player, lookName)`
// (`ScriptActions.cpp:6015, 7435-7437`): the look is named by the last one.
use iron_dunes_core::dict::{Dict, DictValue};
use iron_dunes_core::name_key::NameKeyGenerator;
use iron_dunes_core::random::Random;
use iron_dunes_data::GameData;
use iron_dunes_formats::ini::LoadType;
use iron_dunes_logic::body::BodyGlobals;
use iron_dunes_logic::frame::update_objects;
use iron_dunes_logic::minefield::MinefieldGlobals;
use iron_dunes_logic::object::{NewObjectContext, ObjectList};
use iron_dunes_logic::pathfind;
use iron_dunes_logic::player::{NewGameContext, PlayerList};
use iron_dunes_logic::script_engine;
use iron_dunes_logic::team::TeamFactory;
use iron_dunes_logic::terrain::Terrain;
use iron_dunes_map::height_map::WorldHeightMap;
use iron_dunes_map::script::{Condition, Parameter, Script, ScriptAction, ScriptList};
use iron_dunes_map::script_templates::{action, condition, parameter};
use iron_dunes_map::sides::{SidesInfo, SidesList};

const OBJECTS: &str = "\
PlayerTemplate FactionAmerica
  Side = America
  PlayableSide = Yes
End
";

fn with_game<F>(f: F)
where
    F: for<'a> FnOnce(&mut ObjectList, &mut NewObjectContext<'a>),
{
    let mut data = GameData::default();
    data.init_upgrade_center();
    data.load_ini(OBJECTS.as_bytes(), LoadType::Overwrite, None)
        .unwrap();
    let mut keys: NameKeyGenerator = std::mem::take(&mut data.name_keys);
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
    sides.validate_sides(&mut keys).unwrap();

    let mut players = PlayerList::new(&mut keys);
    let mut teams = TeamFactory::default();
    let mut game = NewGameContext {
        name_keys: &mut keys,
        player_templates: &mut data.player_templates,
        default_starting_cash: 0,
        game_info_starting_cash: None,
        force_skirmish_ai: false,
        waypoints: &[],
        ranks: &data.ranks,
        network: false,
    };
    players.new_game(&mut teams, &mut sides, &mut game).unwrap();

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
    list.partition.init(&data.global_data, Some(&terrain));
    pathfind::new_map(&mut list, &ctx);
    f(&mut list, &mut ctx);
}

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

fn side_parameter(name: &[u8]) -> Parameter {
    Parameter {
        string: name.to_vec(),
        ..parameter(parameter::SIDE)
    }
}

fn then(action_type: i32, parameters: Vec<Parameter>) -> ScriptAction {
    ScriptAction {
        action_type,
        parameters,
    }
}

/// Runs `actions` as a one-shot unconditional script of the local player.
fn install_script(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    actions: Vec<ScriptAction>,
) {
    let scripts = ScriptList {
        scripts: vec![Script {
            name: b"ExitActions".to_vec(),
            comment: Vec::new(),
            condition_comment: Vec::new(),
            action_comment: Vec::new(),
            is_active: true,
            is_one_shot: true,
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
        }],
        groups: Vec::new(),
    };
    let side = ctx.players.local;
    let mut sides: Vec<Option<&ScriptList>> = vec![None; side + 1];
    sides[side] = Some(&scripts);
    list.scripts = Some(script_engine::new_map(
        &*ctx.teams,
        &mut *ctx.name_keys,
        &mut *ctx.random,
        &sides,
    ));
}

#[test]
fn a_permanent_reveal_is_named_by_its_last_parameter() {
    with_game(|list, ctx| {
        install_script(
            list,
            ctx,
            vec![then(
                action::MAP_REVEAL_PERMANENTLY_AT_WAYPOINT,
                vec![
                    Parameter {
                        string: b"Reveal_WP".to_vec(),
                        ..parameter(parameter::WAYPOINT)
                    },
                    Parameter {
                        real: 150.0,
                        ..parameter(parameter::REAL)
                    },
                    side_parameter(b"Player_1"),
                    Parameter {
                        string: b"Look_1".to_vec(),
                        ..parameter(parameter::REVEALNAME)
                    },
                ],
            )],
        );
        update_objects(list, ctx).unwrap();
        let reveals = &list.scripts.as_ref().unwrap().named_reveals;
        assert_eq!(reveals.len(), 1);
        let reveal = &reveals[0];
        assert_eq!(reveal.name, b"Look_1".to_vec());
        assert_eq!(reveal.waypoint, b"Reveal_WP".to_vec());
        assert_eq!(reveal.radius, 150.0);
        assert_eq!(reveal.player, b"Player_1".to_vec());
    });
}
