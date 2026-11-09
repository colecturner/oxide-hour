//! `SKIRMISH_TECH_BUILDING_WITHIN_DISTANCE`: the retail filters accept any
//! tech building the player does not own whose relationship is *not*
//! `ALLIES` (`reference/checkouts/ea/.../ScriptConditions.cpp:2276-2284`).
//! The 00-31-22 replay's `China Tech Building Detect` script sets its
//! `China Tech Building Near` counter from a neutral tech building, and the
//! `China Tech Capture Team` production condition gates on that counter.
//!
//! Each test loads a real map trigger (`[Skirmish]MyInnerPerimeter`) named
//! from the player's start index, a `TECH_BUILDING` object, and a script with
//! the condition and a flag action, then runs the per-frame script engine.
use iron_dunes_core::dict::{Dict, DictValue};
use iron_dunes_core::random::Random;
use iron_dunes_data::GameData;
use iron_dunes_formats::ini::LoadType;
use iron_dunes_logic::body::BodyGlobals;
use iron_dunes_logic::minefield::MinefieldGlobals;
use iron_dunes_logic::object::{new_object, set_position, NewObjectContext, ObjectList};
use iron_dunes_logic::player::{NewGameContext, PlayerList, Relationship};
use iron_dunes_logic::script_engine;
use iron_dunes_logic::team::TeamFactory;
use iron_dunes_logic::terrain::Terrain;
use iron_dunes_map::height_map::WorldHeightMap;
use iron_dunes_map::polygon_trigger::PolygonTrigger;
use iron_dunes_map::script::{Condition, Parameter, Script, ScriptAction, ScriptList};
use iron_dunes_map::script_templates::{action, condition, parameter};
use iron_dunes_map::sides::{SidesInfo, SidesList};

const OBJECTS: &str = "\
PlayerTemplate FactionAmerica
  Side = America
  PlayableSide = Yes
End
Object TechCenter
  KindOf = STRUCTURE IMMOBILE TECH_BUILDING
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100
    InitialHealth = 100
  End
  Geometry = BOX
  GeometryMajorRadius = 10
  GeometryMinorRadius = 5
  GeometryHeight = 10
End
";

fn parameter(parameter_type: i32) -> Parameter {
    Parameter {
        parameter_type,
        initialized: true,
        ..Parameter::new(parameter_type, 0)
    }
}

fn name_parameter(parameter_type: i32, name: &[u8]) -> Parameter {
    Parameter {
        string: name.to_vec(),
        ..parameter(parameter_type)
    }
}

/// A script that sets `TechSeen` when the tech condition holds and
/// `TechSeen_false` when it does not.
fn tech_script() -> Script {
    Script {
        name: b"TechBuildingDetect".to_vec(),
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
            condition_type: condition::SKIRMISH_TECH_BUILDING_WITHIN_DISTANCE,
            parameters: vec![
                name_parameter(parameter::SIDE, b"<This Player>"),
                Parameter {
                    real: 500.0,
                    ..parameter(parameter::REAL)
                },
                name_parameter(parameter::TRIGGER_AREA, b"[Skirmish]MyInnerPerimeter"),
            ],
        }]],
        actions: vec![ScriptAction {
            action_type: action::SET_FLAG,
            parameters: vec![
                name_parameter(parameter::FLAG, b"TechSeen"),
                Parameter::new(parameter::BOOLEAN, 1),
            ],
        }],
        false_actions: vec![ScriptAction {
            action_type: action::SET_FLAG,
            parameters: vec![
                name_parameter(parameter::FLAG, b"TechSeen_false"),
                Parameter::new(parameter::BOOLEAN, 1),
            ],
        }],
    }
}

/// The four filter cases share this setup: players 0 (neutral), 1 (script
/// owner) and 2, a flat map and `InnerPerimeter1` with radius 100 around the
/// origin. `owner` is the player owning the tech building, `position` its
/// world position.
fn run_tech_condition(
    owner: usize,
    position: [f32; 3],
    player_relationship: Relationship,
    team_relationship: Option<Relationship>,
    check: impl FnOnce(bool),
) {
    let mut data = GameData::default();
    data.init_upgrade_center();
    data.load_ini(OBJECTS.as_bytes(), LoadType::Overwrite, None)
        .unwrap();
    data.global_data.partition_cell_size = 40.0;
    let mut keys = std::mem::take(&mut data.name_keys);
    let mut sides = SidesList::default();
    for name in ["", "Player_1", "Player_2"] {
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
    players.players[1].mp_start_index = 0;
    players.players[1].set_player_relationship(owner, player_relationship);

    let height_map = WorldHeightMap {
        width: 41,
        height: 41,
        data: vec![16; 41 * 41],
        boundaries: vec![(40, 40)],
        ..WorldHeightMap::default()
    };
    let triggers = [PolygonTrigger {
        trigger_name: b"InnerPerimeter1".to_vec(),
        points: vec![
            [-100, -100, 0],
            [100, -100, 0],
            [100, 100, 0],
            [-100, 100, 0],
        ],
        ..PolygonTrigger::default()
    }];
    let terrain = Terrain::new(&height_map, &triggers, false);

    let scripts = ScriptList {
        scripts: vec![tech_script()],
        groups: Vec::new(),
    };
    let mut random = Random::new(1);
    let mut list = ObjectList::default();
    list.partition.init(&data.global_data, Some(&terrain));
    list.scripts = Some(script_engine::new_map(
        &teams,
        &mut keys,
        &mut random,
        &[None, Some(&scripts), None],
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
    let tech = data.things.find_index(b"TechCenter").unwrap();
    let team = ctx.players.players[owner].default_team;
    let object = new_object(&mut list, &mut ctx, tech, team, 0).unwrap();
    set_position(&mut list, &ctx, object, position).unwrap();
    iron_dunes_logic::partition::update(&mut list, &mut ctx).unwrap();
    if let Some(relationship) = team_relationship {
        let object_team = list.objects[object].team;
        ctx.players.players[1]
            .team_relations
            .insert(object_team, relationship);
    }

    script_engine::update(&mut list, &mut ctx).unwrap();
    let engine = list.scripts.as_ref().unwrap();

    check(engine.flag(b"TechSeen").is_some());
}

#[test]
fn neutral_tech_building_passes_the_retail_affiliation_filter() {
    // `PartitionFilterPlayerAffiliation(player, ALLOW_ALLIES, false)` rejects
    // allies; neutral objects pass. Before the fix the port required
    // `ALLIES`, so the 00-31-22 gate stayed false at frame 778.
    run_tech_condition(0, [0.0, 0.0, 0.0], Relationship::Neutral, None, |seen| {
        assert!(seen, "a neutral tech building within range must pass")
    });
}

#[test]
fn the_players_own_tech_building_is_rejected() {
    run_tech_condition(1, [0.0, 0.0, 0.0], Relationship::Allies, None, |seen| {
        assert!(
            !seen,
            "PartitionFilterPlayer excludes the player's own object"
        )
    });
}

#[test]
fn an_allied_tech_building_is_rejected() {
    run_tech_condition(2, [0.0, 0.0, 0.0], Relationship::Allies, None, |seen| {
        assert!(!seen, "ALLOW_ALLIES with match=false rejects allies")
    });
}

#[test]
fn an_enemy_tech_building_passes() {
    run_tech_condition(2, [0.0, 0.0, 0.0], Relationship::Enemies, None, |seen| {
        assert!(seen, "enemies are not in the rejected affiliation set")
    });
}

#[test]
fn a_tech_building_outside_the_radius_is_ignored() {
    // Radius 100 + 500 = 600; the object at x=700 is outside.
    run_tech_condition(0, [700.0, 0.0, 0.0], Relationship::Neutral, None, |seen| {
        assert!(!seen, "getClosestObject only searches the trigger radius")
    });
}

#[test]
fn team_relationship_overrides_the_player_relationship() {
    // Player::getRelationship checks m_teamRelations first. An allies player
    // relationship overridden to neutral passes, as retail's filter reads
    // the team relationship.
    run_tech_condition(
        2,
        [0.0, 0.0, 0.0],
        Relationship::Allies,
        Some(Relationship::Neutral),
        |seen| {
            assert!(
                seen,
                "the team override makes the object non-allied for this filter"
            )
        },
    );
}
