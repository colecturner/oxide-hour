//! `Team::updateState` sets a new team's destroyed threshold as
//! `m_destroyThreshold = m_curUnits - (m_curUnits * m_destroyedThreshold)`
//! (`reference/ea-Team.cpp:1830`): the difference is a Real, truncated only
//! as it is stored in the Int. For two units and a threshold of 0.75 that
//! is `(Int)0.5 = 0`, so `teamOnDestroyedScript` runs when the last unit
//! dies, not the first. In 00-31-22, China's "3RD Wave Tanks F" team of
//! two lost one tank at frame 11213; the port ran its destroyed script
//! there, cleared `_CT1_EXISTS3`, and its AI player chose a team 60 frames
//! before retail did.
use iron_dunes_core::dict::{Dict, DictValue};
use iron_dunes_core::random::Random;
use iron_dunes_data::GameData;
use iron_dunes_formats::ini::LoadType;
use iron_dunes_logic::body::BodyGlobals;
use iron_dunes_logic::minefield::MinefieldGlobals;
use iron_dunes_logic::object::{new_object, set_position, NewObjectContext, ObjectList};
use iron_dunes_logic::player::{NewGameContext, PlayerList};
use iron_dunes_logic::script_engine;
use iron_dunes_logic::team::TeamFactory;
use iron_dunes_logic::terrain::Terrain;
use iron_dunes_map::height_map::WorldHeightMap;
use iron_dunes_map::script::{Condition, Parameter, Script, ScriptAction, ScriptList};
use iron_dunes_map::script_templates::{action, condition, parameter};
use iron_dunes_map::sides::{SidesInfo, SidesList};

const TEMPLATES: &str = "\
PlayerTemplate FactionAmerica
  Side = America
  PlayableSide = Yes
End
Locomotor TankTracks
  Surfaces = GROUND
  Appearance = TREADS
  Speed = 30
  TurnRate = 180
  Acceleration = 100
  Braking = 100
End
Object AmericaTank
  KindOf = VEHICLE
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 1000
    InitialHealth = 1000
  End
  Behavior = AIUpdateInterface ModuleTag_AI
  End
  Locomotor = SET_NORMAL TankTracks
  Geometry = BOX
  GeometryMajorRadius = 10
  GeometryMinorRadius = 8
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

/// A subroutine that sets flag `Lost`.
fn lost_subroutine() -> Script {
    Script {
        name: b"WaveLost".to_vec(),
        comment: Vec::new(),
        condition_comment: Vec::new(),
        action_comment: Vec::new(),
        is_active: true,
        is_one_shot: false,
        easy: true,
        normal: true,
        hard: true,
        is_subroutine: true,
        delay_evaluation_seconds: 0,
        or_conditions: vec![vec![Condition {
            condition_type: condition::CONDITION_TRUE,
            parameters: Vec::new(),
        }]],
        actions: vec![ScriptAction {
            action_type: action::SET_FLAG,
            parameters: vec![
                Parameter {
                    string: b"Lost".to_vec(),
                    ..parameter(parameter::FLAG)
                },
                Parameter {
                    int: 1,
                    ..parameter(parameter::BOOLEAN)
                },
            ],
        }],
        false_actions: Vec::new(),
    }
}

fn side(keys: &mut iron_dunes_core::name_key::NameKeyGenerator, name: &str) -> SidesInfo {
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
    keys: &mut iron_dunes_core::name_key::NameKeyGenerator,
    name: &str,
    singleton: bool,
    on_destroyed: Option<f32>,
) -> Dict {
    let mut dict = Dict::default();
    let mut set = |key: &[u8], value| dict.set(keys.name_to_key(key), value);
    set(b"teamName", DictValue::AsciiString(name.into()));
    set(b"teamOwner", DictValue::AsciiString("Player_1".into()));
    set(b"teamIsSingleton", DictValue::Bool(singleton));
    if let Some(threshold) = on_destroyed {
        set(
            b"teamOnDestroyedScript",
            DictValue::AsciiString("WaveLost".into()),
        );
        set(b"teamDestroyedThreshold", DictValue::Real(threshold));
    }
    dict
}

fn lost(list: &ObjectList) -> bool {
    list.scripts
        .as_ref()
        .unwrap()
        .flags
        .iter()
        .any(|(name, value)| name == b"Lost" && *value)
}

#[test]
fn a_team_of_two_at_three_quarters_runs_its_destroyed_script_on_the_last_loss() {
    let mut data = GameData::default();
    data.init_upgrade_center();
    data.load_ini(TEMPLATES.as_bytes(), LoadType::Overwrite, None)
        .unwrap();
    let mut keys = std::mem::take(&mut data.name_keys);
    let mut sides = SidesList {
        sides: vec![side(&mut keys, ""), side(&mut keys, "Player_1")],
        teams: Vec::new(),
    };
    sides
        .teams
        .push(team(&mut keys, "teamPlayer_1", true, None));
    sides
        .teams
        .push(team(&mut keys, "WaveTeam", false, Some(0.75)));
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

    let height_map = WorldHeightMap {
        width: 61,
        height: 61,
        data: vec![0; 61 * 61],
        ..WorldHeightMap::default()
    };
    let terrain = Terrain::new(&height_map, &[], false);
    let mut list = ObjectList::default();
    list.partition.init(&data.global_data, Some(&terrain));
    let mut random = Random::new(1);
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
    iron_dunes_logic::pathfind::new_map(&mut list, &ctx);

    let wave = ctx.teams.find_team(b"WaveTeam", ctx.name_keys).unwrap();
    let tank = ctx.things.find_index(b"AmericaTank").unwrap();
    let first = new_object(&mut list, &mut ctx, tank, Some(wave), 0).unwrap();
    let second = new_object(&mut list, &mut ctx, tank, Some(wave), 0).unwrap();
    set_position(&mut list, &ctx, first, [100.0, 100.0, 0.0]).unwrap();
    set_position(&mut list, &ctx, second, [150.0, 100.0, 0.0]).unwrap();
    ctx.teams.teams[wave].set_active();

    let scripts = ScriptList {
        scripts: vec![lost_subroutine()],
        groups: Vec::new(),
    };
    let mut by_side = vec![None; ctx.players.players.len()];
    by_side[1] = Some(&scripts);
    list.scripts = Some(script_engine::new_map(
        ctx.teams,
        ctx.name_keys,
        ctx.random,
        &by_side,
    ));

    // The first update counts the two members and sets the threshold:
    // (Int)(2 - 2 * 0.75) = 0.
    script_engine::update(&mut list, &mut ctx).unwrap();
    assert_eq!(ctx.teams.teams[wave].cur_units, 2);
    assert_eq!(ctx.teams.teams[wave].destroy_threshold, 0);
    assert!(!lost(&list));

    list.objects[first].effectively_dead = true;
    ctx.frame += 1;
    script_engine::update(&mut list, &mut ctx).unwrap();
    assert_eq!(ctx.teams.teams[wave].cur_units, 1);
    assert!(!lost(&list), "one loss of two is above the threshold");

    list.objects[second].effectively_dead = true;
    ctx.frame += 1;
    script_engine::update(&mut list, &mut ctx).unwrap();
    assert!(lost(&list), "the last loss runs the destroyed script");
    assert_eq!(ctx.teams.teams[wave].destroy_threshold, -1);
}
