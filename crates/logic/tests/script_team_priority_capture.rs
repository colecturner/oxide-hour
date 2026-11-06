//! `TEAM_INCREASE_PRIORITY`, `TEAM_DECREASE_PRIORITY` and
//! `TEAM_CAPTURE_NEAREST_UNOWNED_FACTION_UNIT` through the real script
//! engine, object factory and team lifecycle.
//!
//! The priority actions add the template's success increase to or subtract
//! its failure decrease from `production_priority`. The capture action takes
//! the team's group center, then the closest object its owner may consider an
//! enemy or neutral that is `DISABLED_UNMANNED` and on the map, and sends
//! every group member into it with a script command.

use iron_dunes_core::dict::{Dict, DictValue};
use iron_dunes_core::name_key::NameKeyGenerator;
use iron_dunes_core::random::Random;
use iron_dunes_data::GameData;
use iron_dunes_formats::ini::LoadType;
use iron_dunes_logic::body::BodyGlobals;
use iron_dunes_logic::frame::update_objects;
use iron_dunes_logic::minefield::MinefieldGlobals;
use iron_dunes_logic::module::{AiStateId, CommandSource, ModuleState};
use iron_dunes_logic::object::{
    new_object, set_position, NewObjectContext, ObjectList, INVALID_ID,
};
use iron_dunes_logic::partition;
use iron_dunes_logic::pathfind;
use iron_dunes_logic::player::{NewGameContext, PlayerList};
use iron_dunes_logic::script_engine;
use iron_dunes_logic::team::TeamFactory;
use iron_dunes_logic::terrain::Terrain;
use iron_dunes_map::height_map::WorldHeightMap;
use iron_dunes_map::script::{Condition, Parameter, Script, ScriptAction, ScriptList};
use iron_dunes_map::script_templates::{action, condition, parameter};
use iron_dunes_map::sides::{SidesInfo, SidesList};

/// `DISABLED_UNMANNED`, the disabledness the capture action filters for.
const DISABLED_UNMANNED: u32 = 1 << 5;
/// `FOREVER`, as `setDisabled` leaves the bit.
const FOREVER: u32 = 0x3fff_ffff;

const OBJECTS: &str = "\
PlayerTemplate FactionAmerica
  Side = America
  PlayableSide = Yes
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
Object Infantry
  KindOf = INFANTRY
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100
    InitialHealth = 100
  End
  Behavior = AIUpdateInterface ModuleTag_AI
  End
  Locomotor = SET_NORMAL Legs
  Geometry = CYLINDER
  GeometryMajorRadius = 4
  GeometryHeight = 8
End
Object Vehicle
  KindOf = VEHICLE
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 200
    InitialHealth = 200
  End
  Geometry = BOX
  GeometryMajorRadius = 8
  GeometryMinorRadius = 8
  GeometryHeight = 8
End
";

struct Game {
    data: GameData,
    keys: NameKeyGenerator,
    players: PlayerList,
    teams: TeamFactory,
    random: Random,
}

impl Game {
    /// A game with the neutral player and Player_1, Player_2 (its ally) and
    /// Player_3 (its enemy), plus the teams the tests use. `TeamA`, `TeamB`
    /// and `TeamC` start at production priority 10 and carry the success and
    /// failure amounts from the action's stock-map usage.
    fn new() -> Self {
        let mut data = GameData::default();
        data.init_upgrade_center();
        data.load_ini(OBJECTS.as_bytes(), LoadType::Overwrite, None)
            .unwrap();
        let mut keys = std::mem::take(&mut data.name_keys);
        let mut sides = SidesList::default();
        for (name, human, allies, enemies) in [
            ("", false, "", ""),
            ("Player_1", true, "Player_2", "Player_3"),
            ("Player_2", true, "", ""),
            ("Player_3", true, "", ""),
        ] {
            let mut dict = Dict::default();
            let mut set = |key: &[u8], value| dict.set(keys.name_to_key(key), value);
            set(b"playerName", DictValue::AsciiString(name.into()));
            set(b"playerIsHuman", DictValue::Bool(human));
            set(
                b"playerFaction",
                DictValue::AsciiString("FactionAmerica".into()),
            );
            if !allies.is_empty() {
                set(b"playerAllies", DictValue::AsciiString(allies.into()));
            }
            if !enemies.is_empty() {
                set(b"playerEnemies", DictValue::AsciiString(enemies.into()));
            }
            sides.sides.push(SidesInfo {
                dict,
                ..SidesInfo::default()
            });
        }
        for (name, owner, priority) in [
            ("TeamA", "Player_1", true),
            ("TeamB", "Player_1", true),
            ("TeamC", "Player_1", true),
            ("AllyTeam", "Player_2", false),
            ("EnemyTeam", "Player_3", false),
            ("EmptyTeam", "Player_1", false),
        ] {
            let mut dict = Dict::default();
            let mut set = |key: &[u8], value| dict.set(keys.name_to_key(key), value);
            set(b"teamName", DictValue::AsciiString(name.into()));
            set(b"teamOwner", DictValue::AsciiString(owner.into()));
            if priority {
                set(b"teamProductionPriority", DictValue::Int(10));
                set(b"teamProductionPrioritySuccessIncrease", DictValue::Int(5));
                set(b"teamProductionPriorityFailureDecrease", DictValue::Int(3));
            }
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
        for name in [
            b"TeamA".as_slice(),
            b"TeamB".as_slice(),
            b"TeamC".as_slice(),
            b"AllyTeam".as_slice(),
            b"EnemyTeam".as_slice(),
            b"EmptyTeam".as_slice(),
        ] {
            teams.create_team(name, &mut keys).expect("a team");
        }
        Self {
            data,
            keys,
            players,
            teams,
            random: Random::new(1),
        }
    }

    /// Runs `f` with the map's scripts loaded for player 1 and the ordinary
    /// terrain, partition and pathfinder in place.
    fn run<F>(&mut self, scripts: &ScriptList, f: F)
    where
        F: for<'a> FnOnce(&mut ObjectList, &mut NewObjectContext<'a>),
    {
        let height_map = WorldHeightMap {
            width: 100,
            height: 100,
            data: vec![16; 100 * 100],
            boundaries: vec![(99, 99)],
            ..WorldHeightMap::default()
        };
        let terrain = Terrain::new(&height_map, &[], false);
        let mut list = ObjectList::default();
        list.partition.init(&self.data.global_data, Some(&terrain));
        list.scripts = Some(script_engine::new_map(
            &self.teams,
            &mut self.keys,
            &mut self.random,
            &[None, Some(scripts)],
        ));
        let mut ctx = NewObjectContext {
            things: &self.data.things,
            locomotors: &self.data.locomotors,
            players: &mut self.players,
            teams: &mut self.teams,
            name_keys: &mut self.keys,
            random: &mut self.random,
            enable_repulsors: false,
            frame: 0,
            base_regen_health_percent_per_second: 0.0,
            force_idle_frames: 1000,
            base_value_per_supply_box: 100,
            max_tunnel_capacity: 10,
            upgrades: &self.data.upgrades,
            commands: &self.data.commands,
            ai_data: &self.data.ai_data,
            weapons: &self.data.weapons,
            ocls: &self.data.ocls,
            fx_lists: &self.data.fx_lists,
            crates: &self.data.crates,
            ranks: &self.data.ranks,
            special_powers: &self.data.special_powers,
            sciences: &self.data.sciences,
            armors: &self.data.armor,
            player_templates: &self.data.player_templates,
            body: BodyGlobals::new(&self.data.global_data),
            minefield: MinefieldGlobals::new(&self.data.global_data),
            terrain: Some(&terrain),
            art: None,
        };
        pathfind::new_map(&mut list, &ctx);
        f(&mut list, &mut ctx);
    }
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

fn script_list(actions: Vec<ScriptAction>) -> ScriptList {
    ScriptList {
        scripts: vec![Script {
            name: b"TeamPriorityCapture".to_vec(),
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
    }
}

fn capture(team: &[u8]) -> ScriptAction {
    then(
        action::TEAM_CAPTURE_NEAREST_UNOWNED_FACTION_UNIT,
        vec![name_parameter(parameter::TEAM, team)],
    )
}

fn priority_team(ctx: &mut NewObjectContext<'_>, name: &[u8]) -> usize {
    let proto = ctx
        .teams
        .find_team_prototype(name, ctx.name_keys)
        .expect("a team prototype");
    ctx.teams.prototypes[proto].instances[0]
}

fn prototype_priority(ctx: &mut NewObjectContext<'_>, name: &[u8]) -> i32 {
    let proto = ctx
        .teams
        .find_team_prototype(name, ctx.name_keys)
        .expect("a team prototype");
    ctx.teams.prototypes[proto].template.production_priority
}

fn spawn(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    template: &[u8],
    team: usize,
    at: [f32; 3],
) -> usize {
    let template = ctx.things.find_index(template).expect("a template");
    let object = new_object(list, ctx, template, Some(team), 0).unwrap();
    set_position(list, ctx, object, at).unwrap();
    object
}

/// `setDisabled( DISABLED_UNMANNED )`, as a snipe or pilot kill leaves it.
fn disable_unmanned(list: &mut ObjectList, object: usize) {
    list.objects[object].disabled_till_frame[5] = FOREVER;
    list.objects[object].disabled_mask |= DISABLED_UNMANNED;
}

fn ai_state(list: &ObjectList, object: usize) -> &iron_dunes_logic::module::AiState {
    list.objects[object]
        .modules
        .iter()
        .rev()
        .find_map(|module| match &module.state {
            ModuleState::Ai(state) => Some(state),
            _ => None,
        })
        .expect("an AI module")
}

fn state(list: &ObjectList, object: usize) -> &AiStateId {
    &ai_state(list, object)
        .machine
        .as_ref()
        .expect("a state machine")
        .state
}

#[test]
fn increase_then_decrease_and_missing_team_names() {
    let scripts = script_list(vec![
        then(
            action::TEAM_INCREASE_PRIORITY,
            vec![name_parameter(parameter::TEAM, b"TeamA")],
        ),
        then(
            action::TEAM_DECREASE_PRIORITY,
            vec![name_parameter(parameter::TEAM, b"TeamA")],
        ),
        then(
            action::TEAM_INCREASE_PRIORITY,
            vec![name_parameter(parameter::TEAM, b"NoSuchTeam")],
        ),
        then(
            action::TEAM_DECREASE_PRIORITY,
            vec![name_parameter(parameter::TEAM, b"NoSuchTeam")],
        ),
    ]);
    let mut game = Game::new();
    game.run(&scripts, |list, ctx| {
        let before: Vec<i32> = ctx
            .teams
            .prototypes
            .iter()
            .map(|proto| proto.template.production_priority)
            .collect();
        update_objects(list, ctx).expect("the priority actions are ported");
        assert_eq!(prototype_priority(ctx, b"TeamA"), 12);
        // The unknown team resolves to no prototype, so nothing else moves.
        for (index, proto) in ctx.teams.prototypes.iter().enumerate() {
            if proto.name != b"TeamA" {
                assert_eq!(
                    proto.template.production_priority,
                    before[index],
                    "{} changed",
                    String::from_utf8_lossy(&proto.name)
                );
            }
        }
    });
}

#[test]
fn increase_alone_raises_priority() {
    let scripts = script_list(vec![then(
        action::TEAM_INCREASE_PRIORITY,
        vec![name_parameter(parameter::TEAM, b"TeamA")],
    )]);
    let mut game = Game::new();
    game.run(&scripts, |list, ctx| {
        assert_eq!(prototype_priority(ctx, b"TeamA"), 10);
        update_objects(list, ctx).expect("the increase action is ported");
        assert_eq!(prototype_priority(ctx, b"TeamA"), 15);
    });
}

#[test]
fn decrease_alone_lowers_priority() {
    let scripts = script_list(vec![then(
        action::TEAM_DECREASE_PRIORITY,
        vec![name_parameter(parameter::TEAM, b"TeamA")],
    )]);
    let mut game = Game::new();
    game.run(&scripts, |list, ctx| {
        assert_eq!(prototype_priority(ctx, b"TeamA"), 10);
        update_objects(list, ctx).expect("the decrease action is ported");
        assert_eq!(prototype_priority(ctx, b"TeamA"), 7);
    });
}

#[test]
fn capture_takes_the_nearest_allowed_unmanned_vehicle() {
    let scripts = script_list(vec![capture(b"TeamA")]);
    let mut game = Game::new();
    game.run(&scripts, |list, ctx| {
        let team = priority_team(ctx, b"TeamA");
        let ally = priority_team(ctx, b"AllyTeam");
        let enemy = priority_team(ctx, b"EnemyTeam");
        let neutral = ctx.players.players[0].default_team.unwrap();

        // The farther valid enemy, the neutral that the filters allow, and
        // the nearer objects each filter rejects.
        let farther_enemy = spawn(list, ctx, b"Vehicle", enemy, [200.0, 100.0, 0.0]);
        let manned = spawn(list, ctx, b"Vehicle", enemy, [120.0, 100.0, 0.0]);
        let allied = spawn(list, ctx, b"Vehicle", ally, [130.0, 100.0, 0.0]);
        let off_map = spawn(list, ctx, b"Vehicle", neutral, [140.0, 100.0, 0.0]);
        let target = spawn(list, ctx, b"Vehicle", neutral, [150.0, 100.0, 0.0]);
        list.objects[manned].disabled_mask = 0;
        disable_unmanned(list, allied);
        disable_unmanned(list, off_map);
        list.objects[off_map].off_map = true;
        disable_unmanned(list, farther_enemy);
        disable_unmanned(list, target);

        // Made second then first: the members are newest first, as the
        // group center and enter order use them.
        let second = spawn(list, ctx, b"Infantry", team, [110.0, 100.0, 0.0]);
        let first = spawn(list, ctx, b"Infantry", team, [100.0, 100.0, 0.0]);
        assert_eq!(ctx.teams.teams[team].members, [first, second]);

        partition::update(list, ctx).unwrap();
        update_objects(list, ctx).expect("the capture action is ported");

        let target_id = list.objects[target].id;
        assert_ne!(target_id, list.objects[farther_enemy].id);
        assert_ne!(target_id, list.objects[manned].id);
        assert_ne!(target_id, list.objects[allied].id);
        assert_ne!(target_id, list.objects[off_map].id);
        for member in [first, second] {
            let ai = ai_state(list, member);
            let AiStateId::Enter(enter) = &ai.machine.as_ref().unwrap().state else {
                panic!("not entering: {:?}", ai.machine.as_ref().unwrap().state);
            };
            assert_eq!(enter.goal, target_id);
            assert_eq!(ai.last_command_source, CommandSource::Script);
        }
    });
}

#[test]
fn missing_team_and_no_unmanned_object_are_no_ops() {
    let scripts = script_list(vec![capture(b"NoSuchTeam"), capture(b"TeamA")]);
    let mut game = Game::new();
    game.run(&scripts, |list, ctx| {
        let team = priority_team(ctx, b"TeamA");
        let enemy = priority_team(ctx, b"EnemyTeam");
        // Present but manned, so the unmanned filter rejects it.
        let manned = spawn(list, ctx, b"Vehicle", enemy, [150.0, 100.0, 0.0]);
        let second = spawn(list, ctx, b"Infantry", team, [110.0, 100.0, 0.0]);
        let first = spawn(list, ctx, b"Infantry", team, [100.0, 100.0, 0.0]);

        partition::update(list, ctx).unwrap();
        update_objects(list, ctx).expect("a non-matching action is a no-op");
        assert_eq!(list.objects[manned].disabled_mask, 0);
        for member in [first, second] {
            assert_eq!(state(list, member), &AiStateId::Idle);
            assert_eq!(
                ai_state(list, member).machine.as_ref().unwrap().goal_object,
                INVALID_ID
            );
        }
    });
}

#[test]
fn empty_group_is_a_no_op() {
    let scripts = script_list(vec![capture(b"EmptyTeam")]);
    let mut game = Game::new();
    game.run(&scripts, |list, ctx| {
        let neutral = ctx.players.players[0].default_team.unwrap();
        let target = spawn(list, ctx, b"Vehicle", neutral, [150.0, 100.0, 0.0]);
        disable_unmanned(list, target);

        let empty = priority_team(ctx, b"EmptyTeam");
        assert!(ctx.teams.teams[empty].members.is_empty());
        partition::update(list, ctx).unwrap();
        update_objects(list, ctx).expect("an empty group is a no-op");
        assert!(ctx.teams.teams[empty].members.is_empty());
        assert_eq!(list.objects[target].contained_by, None);
    });
}

#[test]
fn unported_action_still_reaches_the_named_unsupported_error() {
    let scripts = script_list(vec![then(
        action::PLAYER_ADD_SKILLPOINTS,
        vec![
            name_parameter(parameter::SIDE, b"Player_1"),
            int_parameter(1),
        ],
    )]);
    let mut game = Game::new();
    game.run(&scripts, |list, ctx| {
        let error = update_objects(list, ctx).expect_err("the action is not ported");
        assert_eq!(error.kind(), std::io::ErrorKind::Unsupported);
        assert!(
            error.to_string().contains("PLAYER_ADD_SKILLPOINTS"),
            "{error}"
        );
    });
}
