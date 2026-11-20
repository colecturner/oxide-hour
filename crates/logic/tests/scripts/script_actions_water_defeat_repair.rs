// The seven stock-map actions that still reached the unported arm of
// `script_actions.rs`: the two water-height changes, `LOCALDEFEAT`,
// `PLAYER_REPAIR_NAMED_STRUCTURE`, `NAMED_SET_EVAC_LEFT_OR_RIGHT` and the
// two camera actions. These run through the real INI, script engine,
// terrain water areas, partition and AI player.
use oxide_hour_core::dict::{Dict, DictValue};
use oxide_hour_core::random::Random;
use oxide_hour_data::GameData;
use oxide_hour_formats::ini::LoadType;
use oxide_hour_logic::body::BodyGlobals;
use oxide_hour_logic::frame::update_objects;
use oxide_hour_logic::minefield::MinefieldGlobals;
use oxide_hour_logic::object::{new_object, set_position, NewObjectContext, ObjectList};
use oxide_hour_logic::partition;
use oxide_hour_logic::pathfind;
use oxide_hour_logic::player::{NewGameContext, PlayerList};
use oxide_hour_logic::script_engine;
use oxide_hour_logic::team::TeamFactory;
use oxide_hour_logic::terrain::Terrain;
use oxide_hour_map::height_map::WorldHeightMap;
use oxide_hour_map::polygon_trigger::PolygonTrigger;
use oxide_hour_map::script::{Condition, Parameter, Script, ScriptAction, ScriptList};
use oxide_hour_map::script_templates::{action, condition, parameter};
use oxide_hour_map::sides::{SidesInfo, SidesList};

const OBJECTS: &str = "\
PlayerTemplate FactionAmerica
  Side = America
  PlayableSide = Yes
End
AIData
  StructureSeconds = 10
  Wealthy = 100000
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
Object Victim
  KindOf = STRUCTURE IMMOBILE
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100
    InitialHealth = 100
  End
  Geometry = BOX
  GeometryMajorRadius = 5
  GeometryMinorRadius = 5
  GeometryHeight = 10
End
Object Damaged
  KindOf = STRUCTURE IMMOBILE
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100
    InitialHealth = 40
  End
  Geometry = BOX
  GeometryMajorRadius = 10
  GeometryMinorRadius = 10
  GeometryHeight = 10
End
Object Bunker
  KindOf = STRUCTURE IMMOBILE
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100
    InitialHealth = 100
  End
  Behavior = GarrisonContain ModuleTag_Garrison
    ContainMax = 5
  End
  Geometry = BOX
  GeometryMajorRadius = 10
  GeometryMinorRadius = 10
  GeometryHeight = 10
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

fn real_parameter(value: f32) -> Parameter {
    Parameter {
        real: value,
        ..parameter(parameter::REAL)
    }
}

fn then(action_type: i32, parameters: Vec<Parameter>) -> ScriptAction {
    ScriptAction {
        action_type,
        parameters,
    }
}

fn script(name: &[u8], actions: Vec<ScriptAction>) -> Script {
    Script {
        name: name.to_vec(),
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
    }
}

fn water_trigger(name: &[u8], height: i32) -> PolygonTrigger {
    PolygonTrigger {
        trigger_name: name.to_vec(),
        is_water_area: true,
        points: vec![
            [0, 0, height],
            [200, 0, height],
            [200, 200, height],
            [0, 200, height],
        ],
        ..PolygonTrigger::default()
    }
}

/// A two-player game with a computer player, an optional water area and
/// the objects named here made before the first frame (newest first in the
/// script engine's cache). The closure receives the computer player's
/// index.
fn with_game<F>(
    water: Option<Vec<PolygonTrigger>>,
    build_scripts: impl FnOnce(&[u8]) -> ScriptList,
    objects: &[(&[u8], &[u8], [f32; 3])],
    f: F,
) where
    F: for<'a> FnOnce(&mut ObjectList, &mut NewObjectContext<'a>, usize),
{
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
    let computer = players
        .players
        .iter()
        .position(|player| player.name == b"Computer")
        .expect("the computer player");
    let computer_team = players.players[computer].default_team.expect("a team");
    let team_name = teams.prototypes[teams.teams[computer_team].prototype]
        .name
        .clone();
    let scripts = build_scripts(&team_name);

    let height_map = WorldHeightMap {
        width: 81,
        height: 81,
        data: vec![0; 81 * 81],
        boundaries: vec![(80, 80)],
        ..WorldHeightMap::default()
    };
    let triggers = water.unwrap_or_default();
    let terrain = Terrain::new(&height_map, &triggers, false);
    let mut list = ObjectList::default();
    list.partition.init(&data.global_data, Some(&terrain));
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
        terrain: Some(&terrain),
        art: None,
    };
    for &(name, template, position) in objects {
        let template = ctx.things.find_index(template).expect("a template");
        let object = new_object(&mut list, &mut ctx, template, Some(computer_team), 0).unwrap();
        list.objects[object].name = name.to_vec();
        set_position(&mut list, &ctx, object, position).unwrap();
    }
    pathfind::new_map(&mut list, &ctx);
    partition::update(&mut list, &mut ctx).unwrap();
    f(&mut list, &mut ctx, computer);
}

fn named_object(list: &ObjectList, name: &[u8]) -> usize {
    list.objects
        .iter()
        .position(|object| object.name == name)
        .unwrap_or_else(|| panic!("the object {}", String::from_utf8_lossy(name)))
}

#[test]
fn water_change_height_raises_the_named_area_and_damages_objects_it_floods() {
    let scripts = |_team: &[u8]| ScriptList {
        scripts: vec![script(
            b"Start",
            vec![then(
                action::WATER_CHANGE_HEIGHT,
                vec![
                    name_parameter(parameter::TRIGGER_AREA, b"Lake"),
                    real_parameter(50.0),
                ],
            )],
        )],
        groups: Vec::new(),
    };
    with_game(
        Some(vec![water_trigger(b"Lake", 0)]),
        scripts,
        &[(b"Victim", b"Victim", [10.0, 10.0, 0.0])],
        |list, ctx, _| {
            let victim = named_object(list, b"Victim");
            let id = list.objects[victim].id;
            assert!(!ctx.terrain.unwrap().is_underwater(10.0, 10.0).unwrap());
            update_objects(list, ctx).unwrap();
            assert!(ctx.terrain.unwrap().is_underwater(10.0, 10.0).unwrap());
            assert_eq!(
                ctx.terrain.unwrap().surface_height(10.0, 10.0).unwrap(),
                50.0
            );
            // The rising water's damage is DAMAGE_WATER at 999999.9, so the
            // victim is killed by it.
            let object = list.find(id).expect("the victim still has a slot");
            assert_eq!(oxide_hour_logic::body::health(&list.objects[object]), 0.0);
            assert!(list.objects[object].effectively_dead);
        },
    );
}

#[test]
fn water_change_height_over_time_steps_once_per_update_to_the_target() {
    let scripts = |_team: &[u8]| ScriptList {
        scripts: vec![script(
            b"Start",
            vec![then(
                action::WATER_CHANGE_HEIGHT_OVER_TIME,
                vec![
                    name_parameter(parameter::TRIGGER_AREA, b"Lake"),
                    real_parameter(50.0),
                    real_parameter(0.1),
                    real_parameter(0.0),
                ],
            )],
        )],
        groups: Vec::new(),
    };
    with_game(
        Some(vec![water_trigger(b"Lake", 0)]),
        scripts,
        &[],
        |list, ctx, _| {
            // The frame queues the change, and TerrainLogic::update steps
            // it in the same frame after the scripts. 50 / (30 * 0.1) per
            // frame: the polygon's whole heights make the visible steps 16,
            // 33 and then the 50 target.
            for expected in [16.0, 33.0, 50.0] {
                update_objects(list, ctx).unwrap();
                assert_eq!(
                    ctx.terrain.unwrap().surface_height(10.0, 10.0).unwrap(),
                    expected
                );
            }
            assert!(ctx.terrain.unwrap().is_underwater(10.0, 10.0).unwrap());
        },
    );
}

#[test]
fn water_change_height_over_time_lowers_to_the_target() {
    let scripts = |_team: &[u8]| ScriptList {
        scripts: vec![script(
            b"Start",
            vec![then(
                action::WATER_CHANGE_HEIGHT_OVER_TIME,
                vec![
                    name_parameter(parameter::TRIGGER_AREA, b"Lake"),
                    real_parameter(0.0),
                    real_parameter(0.1),
                    real_parameter(0.0),
                ],
            )],
        )],
        groups: Vec::new(),
    };
    with_game(
        Some(vec![water_trigger(b"Lake", 50)]),
        scripts,
        &[],
        |list, ctx, _| {
            // (0 - 50) / (30 * 0.1) per frame from the frame that queues
            // it, with whole polygon heights.
            for expected in [33.0, 16.0, 0.0] {
                update_objects(list, ctx).unwrap();
                assert_eq!(
                    ctx.terrain.unwrap().surface_height(10.0, 10.0).unwrap(),
                    expected
                );
            }
            assert!(!ctx.terrain.unwrap().is_underwater(10.0, 10.0).unwrap());
        },
    );
}

#[test]
fn local_defeat_sets_the_campaign_result_and_leaves_the_game_running() {
    let scripts = |_team: &[u8]| ScriptList {
        scripts: vec![script(
            b"Start",
            vec![
                then(action::LOCALDEFEAT, Vec::new()),
                then(
                    action::SET_FLAG,
                    vec![name_parameter(parameter::FLAG, b"After"), int_parameter(1)],
                ),
            ],
        )],
        groups: Vec::new(),
    };
    with_game(None, scripts, &[], |list, ctx, _| {
        update_objects(list, ctx).unwrap();
        let engine = list.scripts.as_ref().unwrap();
        assert_eq!(engine.victorious, Some(false));
        // LOCALDEFEAT starts the close-window timer, not the end-game one,
        // so the rest of this script and later frames still run.
        assert_eq!(engine.end_game_timer, -1);
        assert_eq!(engine.flag(b"After"), Some(true));
    });
}

#[test]
fn player_repair_named_structure_queues_the_damaged_structure() {
    let scripts = |_team: &[u8]| ScriptList {
        scripts: vec![script(
            b"Start",
            vec![then(
                action::PLAYER_REPAIR_NAMED_STRUCTURE,
                vec![
                    name_parameter(parameter::SIDE, b"Computer"),
                    name_parameter(parameter::UNIT, b"Damaged"),
                ],
            )],
        )],
        groups: Vec::new(),
    };
    with_game(
        None,
        scripts,
        &[(b"Damaged", b"Damaged", [20.0, 20.0, 0.0])],
        |list, ctx, computer| {
            let id = list.objects[named_object(list, b"Damaged")].id;
            update_objects(list, ctx).unwrap();
            let ai = ctx.players.players[computer].ai.as_ref().expect("an AI");
            assert_eq!(ai.structures_to_repair, vec![id]);
        },
    );
}

#[test]
fn named_set_evac_left_or_right_sets_the_garrison_disposition() {
    let scripts = |_team: &[u8]| ScriptList {
        scripts: vec![script(
            b"Start",
            vec![then(
                action::NAMED_SET_EVAC_LEFT_OR_RIGHT,
                vec![name_parameter(parameter::UNIT, b"Bunker"), int_parameter(2)],
            )],
        )],
        groups: Vec::new(),
    };
    with_game(
        None,
        scripts,
        &[(b"Bunker", b"Bunker", [20.0, 20.0, 0.0])],
        |list, ctx, _| {
            let bunker = named_object(list, b"Bunker");
            let garrison = |list: &ObjectList| {
                list.objects[bunker]
                    .modules
                    .iter()
                    .find_map(|m| match &m.state {
                        oxide_hour_logic::module::ModuleState::Garrison(g) => {
                            Some(g.evac_disposition)
                        }
                        _ => None,
                    })
                    .expect("a garrison")
            };
            // EVAC_BURST_FROM_CENTER until the script runs.
            assert_eq!(garrison(list), 3);
            update_objects(list, ctx).unwrap();
            assert_eq!(garrison(list), 2);
        },
    );
}

#[test]
fn camera_motion_blur_end_follow_is_a_logic_noop() {
    let scripts = |_team: &[u8]| ScriptList {
        scripts: vec![script(
            b"Start",
            vec![
                then(action::CAMERA_MOTION_BLUR_END_FOLLOW, Vec::new()),
                then(
                    action::SET_FLAG,
                    vec![name_parameter(parameter::FLAG, b"After"), int_parameter(1)],
                ),
            ],
        )],
        groups: Vec::new(),
    };
    with_game(None, scripts, &[], |list, ctx, _| {
        update_objects(list, ctx).unwrap();
        assert_eq!(list.scripts.as_ref().unwrap().flag(b"After"), Some(true));
    });
}

#[test]
fn camera_mod_freeze_time_stops_on_the_unported_camera_freeze() {
    let scripts = |_team: &[u8]| ScriptList {
        scripts: vec![script(
            b"Start",
            vec![then(action::CAMERA_MOD_FREEZE_TIME, Vec::new())],
        )],
        groups: Vec::new(),
    };
    with_game(None, scripts, &[], |list, ctx, _| {
        let error = update_objects(list, ctx).unwrap_err();
        assert_eq!(error.kind(), std::io::ErrorKind::Unsupported);
        assert!(error.to_string().contains("CAMERA_MOD_FREEZE_TIME"));
    });
}

const AUDIO: &str = "\
AudioEvent Thunder
  Sounds = a b c
  Attack = x y
  Control = RANDOM
End
AudioEvent Ordered
  Sounds = a b
  Decay = z
End
DialogEvent Speech
  Filename = s
End
";

/// The logic random state after the first frame of a game whose script
/// plays these sounds, with or without the audio events' draws.
fn random_after_sounds(audio: Option<&oxide_hour_data::audio::AudioEvents>) -> Random {
    let play = |name: &[u8]| {
        then(
            action::PLAY_SOUND_EFFECT,
            vec![name_parameter(parameter::SOUND, name)],
        )
    };
    let scripts = |_team: &[u8]| ScriptList {
        scripts: vec![script(
            b"Start",
            vec![
                play(b"Thunder"),
                play(b"Ordered"),
                play(b"Missing"),
                play(b"NoSound"),
                then(
                    action::SPEECH_PLAY,
                    vec![
                        name_parameter(parameter::DIALOG, b"Speech"),
                        int_parameter(1),
                    ],
                ),
            ],
        )],
        groups: Vec::new(),
    };
    let mut out = None;
    with_game(None, scripts, &[], |list, ctx, _| {
        if let Some(audio) = audio {
            script_engine::set_logical_audio(list, audio);
        }
        update_objects(list, ctx).unwrap();
        out = Some(ctx.random.clone());
    });
    out.unwrap()
}

/// `doPlaySoundEffect` and `doSpeechPlay` make a logical sound, so
/// `AudioManager::addAudioEvent` draws from the logic random stream:
/// `generateFilename` a sound for a random sound effect, then
/// `generatePlayInfo` an attack and a decay (f5 at frame 456: a map's
/// scripted thunder). An unknown event, `NoSound` and a speech with no
/// attack or decay draw nothing.
#[test]
fn a_scripted_sound_draws_its_logical_random_values() {
    let mut data = GameData::default();
    data.load_ini(AUDIO.as_bytes(), LoadType::Overwrite, None)
        .unwrap();
    let draws = script_engine::logical_audio_draws(&data.audio);
    assert_eq!(draws[&b"Thunder".to_vec()], vec![2, 1]);
    assert_eq!(draws[&b"Ordered".to_vec()], vec![0]);
    assert_eq!(draws[&b"Speech".to_vec()], Vec::<i32>::new());

    let mut silent = random_after_sounds(None);
    let played = random_after_sounds(Some(&data.audio));
    assert_ne!(played, silent);
    for _ in 0..3 {
        silent.next_u32();
    }
    assert_eq!(played, silent);
}
