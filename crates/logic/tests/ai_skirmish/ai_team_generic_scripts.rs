// The teams' generic script hooks: `Player::update` runs each of a player's
// teams' scripts in prototype, instance and hook order, through the real
// script engine. The team dictionaries come from INI, and the frame is the
// ordinary object update.
use oxide_hour_core::dict::{Dict, DictValue};
use oxide_hour_core::random::Random;
use oxide_hour_data::GameData;
use oxide_hour_formats::ini::LoadType;
use oxide_hour_logic::body::BodyGlobals;
use oxide_hour_logic::frame::update_objects;
use oxide_hour_logic::minefield::MinefieldGlobals;
use oxide_hour_logic::object::{NewObjectContext, ObjectList};
use oxide_hour_logic::pathfind;
use oxide_hour_logic::player::{NewGameContext, PlayerList, PlayerType};
use oxide_hour_logic::script_engine::{self, RunningScript};
use oxide_hour_logic::team::TeamFactory;
use oxide_hour_map::script::{Condition, Parameter, Script, ScriptAction, ScriptList};
use oxide_hour_map::script_templates::{action, condition, parameter};
use oxide_hour_map::sides::{SidesInfo, SidesList};
use std::rc::Rc;

const TEMPLATES: &str = "\
PlayerTemplate FactionAmerica
  Side = America
  PlayableSide = Yes
End
";

/// `COMPARE_EQUAL`, as `ScriptEngine::compare` reads a comparison.
const COMPARE_EQUAL: i32 = 2;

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

fn then(action_type: i32, parameters: Vec<Parameter>) -> ScriptAction {
    ScriptAction {
        action_type,
        parameters,
    }
}

fn increment(name: &[u8]) -> ScriptAction {
    then(
        action::INCREMENT_COUNTER,
        vec![int_parameter(1), name_parameter(parameter::COUNTER, name)],
    )
}

fn set_team_state(team: &[u8], state: &[u8]) -> ScriptAction {
    then(
        action::TEAM_SET_STATE,
        vec![
            name_parameter(parameter::TEAM, team),
            name_parameter(parameter::TEAM_STATE, state),
        ],
    )
}

fn condition_true() -> Condition {
    Condition {
        condition_type: condition::CONDITION_TRUE,
        parameters: Vec::new(),
    }
}

fn counter_is(name: &[u8], value: i32) -> Condition {
    Condition {
        condition_type: condition::COUNTER,
        parameters: vec![
            name_parameter(parameter::COUNTER, name),
            int_parameter(COMPARE_EQUAL),
            int_parameter(value),
        ],
    }
}

fn team_state_is(team: &[u8], state: &[u8]) -> Condition {
    Condition {
        condition_type: condition::TEAM_STATE_IS,
        parameters: vec![
            name_parameter(parameter::TEAM, team),
            name_parameter(parameter::TEAM_STATE, state),
        ],
    }
}

fn script(
    name: &[u8],
    one_shot: bool,
    or_conditions: Vec<Vec<Condition>>,
    actions: Vec<ScriptAction>,
) -> Script {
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
        // A generic hook is looked up by name; the ordinary side pass must
        // not also run it.
        is_subroutine: true,
        delay_evaluation_seconds: 0,
        or_conditions,
        actions,
        false_actions: Vec::new(),
    }
}

fn true_script(name: &[u8], one_shot: bool, actions: Vec<ScriptAction>) -> Script {
    script(name, one_shot, vec![vec![condition_true()]], actions)
}

fn side(keys: &mut oxide_hour_core::name_key::NameKeyGenerator, name: &str) -> SidesInfo {
    let mut dict = Dict::default();
    let mut set = |key: &[u8], value| dict.set(keys.name_to_key(key), value);
    set(b"playerName", DictValue::AsciiString(name.into()));
    set(b"playerIsHuman", DictValue::Bool(false));
    set(
        b"playerFaction",
        DictValue::AsciiString("FactionAmerica".into()),
    );
    SidesInfo {
        dict,
        ..SidesInfo::default()
    }
}

fn team(
    keys: &mut oxide_hour_core::name_key::NameKeyGenerator,
    name: &str,
    owner: &str,
    singleton: bool,
    hooks: &[(&str, &str)],
) -> Dict {
    let mut dict = Dict::default();
    let mut set = |key: &[u8], value| dict.set(keys.name_to_key(key), value);
    set(b"teamName", DictValue::AsciiString(name.into()));
    set(b"teamOwner", DictValue::AsciiString(owner.into()));
    set(b"teamIsSingleton", DictValue::Bool(singleton));
    for (slot, hook) in hooks {
        set(
            format!("teamGenericScriptHook{slot}").as_bytes(),
            DictValue::AsciiString((*hook).into()),
        );
    }
    dict
}

/// A neutral side and the two computer sides the tests' teams belong to.
fn with_game<F, T>(teams: T, scripts: Option<ScriptList>, f: F)
where
    T: FnOnce(&mut oxide_hour_core::name_key::NameKeyGenerator) -> Vec<Dict>,
    F: for<'a> FnOnce(&mut ObjectList, &mut NewObjectContext<'a>),
{
    let mut data = GameData::default();
    data.init_upgrade_center();
    data.load_ini(TEMPLATES.as_bytes(), LoadType::Overwrite, None)
        .unwrap();
    let mut keys = std::mem::take(&mut data.name_keys);
    let mut sides = SidesList {
        sides: vec![
            side(&mut keys, ""),
            side(&mut keys, "Player_1"),
            side(&mut keys, "Player_2"),
        ],
        teams: teams(&mut keys),
    };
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
    for player in 1..players.player_count {
        players.players[player].set_player_type(PlayerType::Computer, true, true);
    }

    let mut list = ObjectList::default();
    let mut random = Random::new(1);
    if let Some(scripts) = scripts {
        list.scripts = Some(script_engine::new_map(
            &teams,
            &mut keys,
            &mut random,
            &[Some(&scripts)],
        ));
    }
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

fn add_script(list: &mut ObjectList, script: Script) {
    let engine = list.scripts.as_mut().expect("a script engine");
    if engine.sides.is_empty() {
        engine.sides.push(script_engine::SideScripts::default());
    }
    engine.sides[0].scripts.push(RunningScript {
        script: Rc::new(script),
        active: true,
        frame_to_evaluate: 0,
        condition_team_name: Vec::new(),
    });
}

fn default_team(ctx: &NewObjectContext<'_>, player: usize) -> usize {
    ctx.players.players[player]
        .default_team
        .expect("a default team")
}

#[test]
fn a_true_generic_hook_sets_the_team_state_to_the_script_bytes() {
    // The script's state string is bytes, not text: the action stores it as
    // it stands.
    let state = b"Retail State \x80\xff";
    let scripts = ScriptList {
        scripts: vec![true_script(
            b"Hook",
            false,
            vec![set_team_state(b"<This Team>", state)],
        )],
        groups: Vec::new(),
    };
    with_game(
        |keys| {
            vec![team(
                keys,
                "teamPlayer_1",
                "Player_1",
                true,
                &[("0", "Hook")],
            )]
        },
        Some(scripts),
        |list, ctx| {
            let team = default_team(ctx, 1);
            update_objects(list, ctx).unwrap();
            assert_eq!(ctx.teams.teams[team].state, state);
            let mut expected = [false; oxide_hour_logic::team::MAX_GENERIC_SCRIPTS];
            expected[0] = true;
            assert_eq!(
                list.team_generic_script_attempted.get(&team),
                Some(&expected)
            );
        },
    );
}

#[test]
fn a_one_shot_hook_runs_once_and_a_repeating_hook_runs_every_frame() {
    let scripts = ScriptList {
        scripts: vec![
            true_script(b"Once", true, vec![increment(b"once")]),
            true_script(b"Every", false, vec![increment(b"every")]),
        ],
        groups: Vec::new(),
    };
    with_game(
        |keys| {
            vec![team(
                keys,
                "teamPlayer_1",
                "Player_1",
                true,
                &[("0", "Once"), ("1", "Every")],
            )]
        },
        Some(scripts),
        |list, ctx| {
            let team = default_team(ctx, 1);
            update_objects(list, ctx).unwrap();
            assert_eq!(list.scripts.as_ref().unwrap().counter(b"once"), Some(1));
            assert_eq!(list.scripts.as_ref().unwrap().counter(b"every"), Some(1));
            update_objects(list, ctx).unwrap();
            assert_eq!(list.scripts.as_ref().unwrap().counter(b"once"), Some(1));
            assert_eq!(list.scripts.as_ref().unwrap().counter(b"every"), Some(2));
            let mut expected = [false; oxide_hour_logic::team::MAX_GENERIC_SCRIPTS];
            expected[1] = true;
            assert_eq!(
                list.team_generic_script_attempted.get(&team),
                Some(&expected)
            );
        },
    );
}

#[test]
fn generic_hooks_run_in_player_prototype_instance_and_slot_order() {
    // Player_1's default team, then its two extra instances (the newest
    // first), then Player_2's. Each team is given the label matching its
    // place in that order; the shared script only increments the counter
    // when the team's label is the one expected for the counter's value.
    let labels: Vec<Vec<u8>> = (0..6).map(|i| format!("t{i}").into_bytes()).collect();
    let terms: Vec<Vec<Condition>> = (0..6)
        .map(|i| {
            vec![
                team_state_is(b"<This Team>", &labels[i]),
                counter_is(b"order", i as i32),
            ]
        })
        .collect();
    let scripts = ScriptList {
        scripts: vec![script(b"Order", false, terms, vec![increment(b"order")])],
        groups: Vec::new(),
    };
    with_game(
        |keys| {
            vec![
                team(keys, "teamPlayer_1", "Player_1", true, &[("0", "Order")]),
                team(keys, "P1Extra", "Player_1", false, &[("0", "Order")]),
                team(keys, "teamPlayer_2", "Player_2", true, &[("0", "Order")]),
                team(keys, "P2Extra", "Player_2", false, &[("0", "Order")]),
            ]
        },
        Some(scripts),
        |list, ctx| {
            for _ in 0..2 {
                ctx.teams
                    .create_inactive_team(b"P1Extra", ctx.name_keys)
                    .expect("a P1Extra team");
                ctx.teams
                    .create_inactive_team(b"P2Extra", ctx.name_keys)
                    .expect("a P2Extra team");
            }
            // `new_game` makes the two singleton teams first, in sides
            // order (ids 1 and 2), and `validate_sides` gives the neutral
            // side its "team" (id 3). The test then makes P1Extra and
            // P2Extra in turn, twice (ids 4, 5, 6 and 7). The pass must
            // walk Player_1's default team, P1Extra newest first, then
            // Player_2's default team, P2Extra newest first.
            let expected = [1u32, 6, 4, 2, 7, 5];
            let ordered: Vec<usize> = expected
                .iter()
                .map(|&id| {
                    ctx.teams
                        .find_team_by_id(id)
                        .expect("a team with the expected id")
                })
                .collect();
            for (i, &team) in ordered.iter().enumerate() {
                ctx.teams.teams[team].state.clone_from(&labels[i]);
            }
            update_objects(list, ctx).unwrap();
            assert_eq!(list.scripts.as_ref().unwrap().counter(b"order"), Some(6));
        },
    );
}

#[test]
fn generic_hooks_run_in_slot_order() {
    // Slot 1's condition can only hold after slot 0 has incremented the
    // counter, so one frame reaches 2 only when slot 0 runs first.
    let scripts = ScriptList {
        scripts: vec![
            script(
                b"First",
                false,
                vec![vec![counter_is(b"order", 0)]],
                vec![increment(b"order")],
            ),
            script(
                b"Second",
                false,
                vec![vec![counter_is(b"order", 1)]],
                vec![increment(b"order")],
            ),
        ],
        groups: Vec::new(),
    };
    with_game(
        |keys| {
            vec![team(
                keys,
                "teamPlayer_1",
                "Player_1",
                true,
                &[("0", "First"), ("1", "Second")],
            )]
        },
        Some(scripts),
        |list, ctx| {
            update_objects(list, ctx).unwrap();
            assert_eq!(list.scripts.as_ref().unwrap().counter(b"order"), Some(2));
        },
    );
}

#[test]
fn empty_and_missing_hooks_are_never_retried() {
    let scripts = ScriptList {
        scripts: vec![true_script(b"Hook", false, vec![increment(b"hook")])],
        groups: Vec::new(),
    };
    with_game(
        |keys| {
            vec![team(
                keys,
                "teamPlayer_1",
                "Player_1",
                true,
                &[("0", ""), ("1", "Missing")],
            )]
        },
        Some(scripts),
        |list, ctx| {
            let proto = ctx.players.players[1].team_prototypes[0];
            let team = default_team(ctx, 1);
            update_objects(list, ctx).unwrap();
            assert_eq!(
                list.team_generic_script_attempted.get(&team),
                Some(&[false; oxide_hour_logic::team::MAX_GENERIC_SCRIPTS])
            );
            // Both scripts exist now: the empty hook has a name, and the
            // missing hook's script has been added. Neither is retried.
            ctx.teams.prototypes[proto].template.team_generic_scripts[0] = b"Hook".to_vec();
            add_script(
                list,
                true_script(b"Missing", false, vec![increment(b"missing")]),
            );
            update_objects(list, ctx).unwrap();
            assert_eq!(list.scripts.as_ref().unwrap().counter(b"hook"), None);
            assert_eq!(list.scripts.as_ref().unwrap().counter(b"missing"), None);
            assert_eq!(
                list.team_generic_script_attempted.get(&team),
                Some(&[false; oxide_hour_logic::team::MAX_GENERIC_SCRIPTS])
            );
        },
    );
}

#[test]
fn a_prototype_resolves_its_hooks_once() {
    // `TeamPrototype::getGenericScript` duplicates every hook on the
    // prototype's first attempt. Replacing the engine's script of that
    // name afterwards leaves the pass running the copy it already has.
    let scripts = ScriptList {
        scripts: vec![true_script(b"Hook", false, vec![increment(b"first")])],
        groups: Vec::new(),
    };
    with_game(
        |keys| {
            vec![team(
                keys,
                "teamPlayer_1",
                "Player_1",
                true,
                &[("0", "Hook")],
            )]
        },
        Some(scripts),
        |list, ctx| {
            update_objects(list, ctx).unwrap();
            assert_eq!(list.scripts.as_ref().unwrap().counter(b"first"), Some(1));
            list.scripts.as_mut().unwrap().sides[0].scripts[0].script =
                Rc::new(true_script(b"Hook", false, vec![increment(b"second")]));
            update_objects(list, ctx).unwrap();
            assert_eq!(list.scripts.as_ref().unwrap().counter(b"first"), Some(2));
            assert_eq!(list.scripts.as_ref().unwrap().counter(b"second"), None);
        },
    );
}

#[test]
fn without_a_script_engine_generic_hooks_do_nothing() {
    with_game(
        |keys| {
            vec![team(
                keys,
                "teamPlayer_1",
                "Player_1",
                true,
                &[("0", "Hook")],
            )]
        },
        None,
        |list, ctx| {
            update_objects(list, ctx).unwrap();
            assert!(list.team_generic_script_attempted.is_empty());
            assert!(list.team_generic_scripts.is_empty());
            assert!(ctx.teams.teams[default_team(ctx, 1)].state.is_empty());
        },
    );
}
