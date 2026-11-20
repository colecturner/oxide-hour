//! `Team::notifyTeamOfObjectDeath`: `Object::onDie` runs a team prototype's
//! `teamOnUnitDestroyedScript`, as that team, for every member death. An
//! empty name does nothing, and neither does a missing script engine.
//!
//! The script mirrors the retail team hook: an unnamed `CREATE_OBJECT` puts
//! a `Marker` at the map's `Origin` waypoint, so each death is observable
//! as one more marker rather than as a reused name.

use oxide_hour_core::dict::{Dict, DictValue};
use oxide_hour_core::random::Random;
use oxide_hour_data::GameData;
use oxide_hour_formats::ini::LoadType;
use oxide_hour_logic::body::{attempt_damage, max_health, BodyGlobals, DamageInfo};
use oxide_hour_logic::minefield::MinefieldGlobals;
use oxide_hour_logic::object::{new_object, NewObjectContext, ObjectList, INVALID_ID};
use oxide_hour_logic::pathfind;
use oxide_hour_logic::player::{NewGameContext, PlayerList};
use oxide_hour_logic::script_engine;
use oxide_hour_logic::team::TeamFactory;
use oxide_hour_map::script::{Condition, Parameter, Script, ScriptAction, ScriptList};
use oxide_hour_map::script_templates::{action, condition, parameter};
use oxide_hour_map::sides::{SidesInfo, SidesList};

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
Object GI
  KindOf = INFANTRY
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100
    InitialHealth = 100
  End
  Behavior = DestroyDie ModuleTag_Die
  End
  Behavior = AIUpdateInterface ModuleTag_AI
  End
  Locomotor = SET_NORMAL Legs
  Geometry = CYLINDER
  GeometryMajorRadius = 4
  GeometryHeight = 8
End
Object Marker
  KindOf = INERT
End
";

/// The map's `Origin` waypoint location. `CREATE_OBJECT`'s third parameter
/// is a `COORD3D`, so the test threads the waypoint's location into the
/// action as a map's team-death script would.
const ORIGIN: [f32; 3] = [100.0, 200.0, 0.0];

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

fn coord_parameter(coord: [f32; 3]) -> Parameter {
    Parameter {
        coord,
        ..parameter(parameter::COORD3D)
    }
}

fn then(action_type: i32, parameters: Vec<Parameter>) -> ScriptAction {
    ScriptAction {
        action_type,
        parameters,
    }
}

/// `teamOnUnitDestroyedScript=DeathScript`: a subroutine, so the sides'
/// script updates never run it on their own. It creates an unnamed Marker
/// on the calling team at the `Origin` waypoint, as an original map's
/// team-death script would.
fn death_script() -> ScriptList {
    ScriptList {
        scripts: vec![Script {
            name: b"DeathScript".to_vec(),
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
            actions: vec![then(
                action::CREATE_OBJECT,
                vec![
                    name_parameter(parameter::OBJECT_TYPE, b"Marker"),
                    // `Team::notifyTeamOfObjectDeath` latches the dying
                    // member's team as `m_callingTeam`, which `<This Team>`
                    // resolves to.
                    name_parameter(parameter::TEAM, b"<This Team>"),
                    coord_parameter(ORIGIN),
                    parameter(parameter::ANGLE),
                ],
            )],
            false_actions: Vec::new(),
        }],
        groups: Vec::new(),
    }
}

struct Game {
    data: GameData,
    keys: oxide_hour_core::name_key::NameKeyGenerator,
    players: PlayerList,
    teams: TeamFactory,
    random: Random,
}

impl Game {
    /// A game whose `TeamA` has `team_script` as its
    /// `teamOnUnitDestroyedScript`; none leaves the field out of its
    /// dictionary, as a map without the hook does.
    fn new(team_script: Option<&str>) -> Self {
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
        let mut team_dict = Dict::default();
        team_dict.set(
            keys.name_to_key(b"teamName"),
            DictValue::AsciiString(b"TeamA".to_vec()),
        );
        team_dict.set(
            keys.name_to_key(b"teamOwner"),
            DictValue::AsciiString(b"Player_1".to_vec()),
        );
        if let Some(script) = team_script {
            team_dict.set(
                keys.name_to_key(b"teamOnUnitDestroyedScript"),
                DictValue::AsciiString(script.as_bytes().to_vec()),
            );
        }
        sides.teams.push(team_dict);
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
        Self {
            data,
            keys,
            players,
            teams,
            random: Random::new(1),
        }
    }

    /// Runs `f` with the map's scripts loaded when `scripts` is given, as
    /// a map with no scripts gives the list no engine.
    fn run<F>(&mut self, scripts: Option<&ScriptList>, f: F)
    where
        F: for<'a> FnOnce(&mut ObjectList, &mut NewObjectContext<'a>),
    {
        let mut list = ObjectList::default();
        if let Some(scripts) = scripts {
            list.scripts = Some(script_engine::new_map(
                &self.teams,
                &mut self.keys,
                &mut self.random,
                &[None, Some(scripts)],
            ));
        }
        let mut ctx = NewObjectContext {
            things: &self.data.things,
            locomotors: &self.data.locomotors,
            players: &mut self.players,
            teams: &mut self.teams,
            name_keys: &mut self.keys,
            random: &mut self.random,
            enable_repulsors: false,
            frame: 2,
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
            terrain: None,
            art: None,
        };
        pathfind::new_map(&mut list, &ctx);
        f(&mut list, &mut ctx);
    }
}

fn make(list: &mut ObjectList, ctx: &mut NewObjectContext<'_>, name: &[u8], team: usize) -> usize {
    let template = ctx.things.find_index(name).unwrap();
    new_object(list, ctx, template, Some(team), 0).unwrap()
}

/// `Object::kill` through the body's damage entry point, without the
/// frame's destroy-list pass, as the other focused death tests do.
fn kill(list: &mut ObjectList, ctx: &mut NewObjectContext<'_>, object: usize) {
    let info = DamageInfo {
        damage_type: oxide_hour_data::armor::DAMAGE_TYPE_NAMES
            .iter()
            .position(|name| *name == "UNRESISTABLE")
            .expect("a damage type"),
        death_type: oxide_hour_data::armor::DEATH_NAMES
            .iter()
            .position(|name| *name == "NORMAL")
            .expect("a death type"),
        source: None,
        amount: max_health(&list.objects[object]),
        kill: true,
        status_type: 0,
    };
    attempt_damage(list, ctx, object, &info).unwrap();
}

/// The marker's team and position: `notifyTeamOfObjectDeath` runs the
/// script as the dying member's team, so `<This Team>` must be `TeamA`,
/// not the neutral team or another instance's.
fn markers(list: &ObjectList, ctx: &NewObjectContext<'_>) -> Vec<(usize, [f32; 3])> {
    let template = ctx.things.find_index(b"Marker").expect("a Marker");
    list.objects
        .iter()
        .filter(|object| object.id != INVALID_ID && object.template == template)
        .map(|object| (object.team, object.position))
        .collect()
}

#[test]
fn team_script_runs_once_per_member_death() {
    let scripts = death_script();
    let mut game = Game::new(Some("DeathScript"));
    game.run(Some(&scripts), |list, ctx| {
        let team_a = ctx.teams.create_team(b"TeamA", ctx.name_keys).unwrap();
        let first = make(list, ctx, b"GI", team_a);
        let second = make(list, ctx, b"GI", team_a);
        assert!(markers(list, ctx).is_empty());

        kill(list, ctx, first);
        assert_eq!(markers(list, ctx), [(team_a, ORIGIN)]);

        kill(list, ctx, second);
        assert_eq!(markers(list, ctx), [(team_a, ORIGIN), (team_a, ORIGIN)]);
    });
}

#[test]
fn team_without_the_field_is_unchanged() {
    let scripts = death_script();
    let mut game = Game::new(None);
    game.run(Some(&scripts), |list, ctx| {
        let team_a = ctx.teams.create_team(b"TeamA", ctx.name_keys).unwrap();
        let unit = make(list, ctx, b"GI", team_a);

        kill(list, ctx, unit);
        assert!(markers(list, ctx).is_empty());
    });
}

#[test]
fn non_subroutine_script_is_a_no_op() {
    let mut scripts = death_script();
    scripts.scripts[0].is_subroutine = false;
    let mut game = Game::new(Some("DeathScript"));
    game.run(Some(&scripts), |list, ctx| {
        let team_a = ctx.teams.create_team(b"TeamA", ctx.name_keys).unwrap();
        let unit = make(list, ctx, b"GI", team_a);

        // `ScriptEngine::runScript` logs and skips a script that is not a
        // subroutine; it is not an error and creates nothing.
        kill(list, ctx, unit);
        assert!(markers(list, ctx).is_empty());
    });
}

#[test]
fn no_script_engine_is_a_no_op() {
    let mut game = Game::new(Some("DeathScript"));
    game.run(None, |list, ctx| {
        assert!(list.scripts.is_none());
        let team_a = ctx.teams.create_team(b"TeamA", ctx.name_keys).unwrap();
        let unit = make(list, ctx, b"GI", team_a);

        kill(list, ctx, unit);
        assert!(markers(list, ctx).is_empty());
    });
}
