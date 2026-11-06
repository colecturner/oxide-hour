//! `setScriptStatus` clears the disabledness it set: map properties and the
//! `Enabled`/`Powered` panel flags reach the body's disabled mask and its
//! radar edge in both directions.

use iron_dunes_core::dict::{Dict, DictValue};
use iron_dunes_core::random::Random;
use iron_dunes_data::GameData;
use iron_dunes_formats::ini::LoadType;
use iron_dunes_logic::body::BodyGlobals;
use iron_dunes_logic::frame::update_objects;
use iron_dunes_logic::minefield::MinefieldGlobals;
use iron_dunes_logic::object::{new_object, NewObjectContext, ObjectList};
use iron_dunes_logic::pathfind;
use iron_dunes_logic::player::{NewGameContext, PlayerList};
use iron_dunes_logic::properties::{
    update_obj_values_from_map_properties, DISABLED_SCRIPT_DISABLED, DISABLED_SCRIPT_UNDERPOWERED,
    OBJECT_STATUS_SCRIPT_DISABLED, OBJECT_STATUS_SCRIPT_UNPOWERED,
};
use iron_dunes_logic::script_engine::new_map;
use iron_dunes_logic::team::TeamFactory;
use iron_dunes_map::script::{Condition, Parameter, Script, ScriptAction, ScriptList};
use iron_dunes_map::script_templates::{action, condition};
use iron_dunes_map::sides::{SidesInfo, SidesList};

/// A structure with a radar upgrade, so that both the disabled mask and the
/// radar edge can be observed.
const OBJECTS: &str = "\
PlayerTemplate FactionAmerica
  Side = America
  PlayableSide = Yes
End
Upgrade Upgrade_Radar
End
Object Bunker
  KindOf = STRUCTURE SELECTABLE
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100.0
    InitialHealth = 100.0
  End
  Behavior = GrantUpgradeCreate ModuleTag_GrantRadar
    UpgradeToGrant = Upgrade_Radar
    ExemptStatus = UNDER_CONSTRUCTION
  End
  Behavior = RadarUpgrade ModuleTag_Radar
    TriggeredBy = Upgrade_Radar
  End
End
";

struct Game {
    data: GameData,
    players: PlayerList,
    teams: TeamFactory,
}

/// A new game with a neutral player and `Player_1`, both America.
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

/// Makes a `Bunker` on `Player_1`'s team on frame 0, then hands the world to
/// `f`. With scripts, `Player_1`'s side runs them.
fn with_bunker(
    scripts: Option<ScriptList>,
    f: impl FnOnce(&mut ObjectList, &mut NewObjectContext<'_>, usize),
) {
    let Game {
        mut data,
        mut players,
        mut teams,
    } = new_game();
    let mut list = ObjectList::default();
    let team = players.players[1].default_team;
    let mut random = Random::new(1);
    let mut keys = std::mem::take(&mut data.name_keys);
    if let Some(scripts) = &scripts {
        list.scripts = Some(new_map(
            &teams,
            &mut keys,
            &mut random,
            &[None, Some(scripts)],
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
    let template = data.things.find_index(b"Bunker").unwrap();
    let made = new_object(&mut list, &mut ctx, template, team, 0).unwrap();
    f(&mut list, &mut ctx, made);
}

fn set_properties(ctx: &mut NewObjectContext<'_>, values: &[(&str, DictValue)]) -> Dict {
    let mut properties = Dict::default();
    for (name, value) in values {
        properties.set(ctx.name_keys.name_to_key(name.as_bytes()), value.clone());
    }
    properties
}

#[test]
fn map_properties_disable_then_enable_restores_the_mask_and_radar() {
    with_bunker(None, |list, ctx, made| {
        // The radar is granted as the bunker is made.
        assert_eq!(ctx.players.players[1].radar_count, 1);
        let properties = set_properties(
            ctx,
            &[
                ("objectEnabled", DictValue::Bool(false)),
                ("objectPowered", DictValue::Bool(false)),
            ],
        );
        update_obj_values_from_map_properties(list, made, &properties, ctx).unwrap();
        let object = &list.objects[made];
        // The two script statuses are disabled and unpowered.
        assert_eq!(
            object.script_status,
            OBJECT_STATUS_SCRIPT_DISABLED | OBJECT_STATUS_SCRIPT_UNPOWERED
        );
        assert_eq!(
            object.disabled_mask,
            (1 << DISABLED_SCRIPT_DISABLED) | (1 << DISABLED_SCRIPT_UNDERPOWERED)
        );
        assert_eq!(ctx.players.players[1].radar_count, 0);

        // `setScriptStatus` clears the disabledness when the script status
        // goes away, including the forever frame and the radar edge.
        let properties = set_properties(
            ctx,
            &[
                ("objectEnabled", DictValue::Bool(true)),
                ("objectPowered", DictValue::Bool(true)),
            ],
        );
        update_obj_values_from_map_properties(list, made, &properties, ctx).unwrap();
        let object = &list.objects[made];
        assert_eq!(
            object.script_status & (OBJECT_STATUS_SCRIPT_DISABLED | OBJECT_STATUS_SCRIPT_UNPOWERED),
            0
        );
        assert_eq!(object.disabled_mask, 0);
        assert_eq!(object.disabled_till_frame[DISABLED_SCRIPT_DISABLED], 0);
        assert_eq!(object.disabled_till_frame[DISABLED_SCRIPT_UNDERPOWERED], 0);
        assert_eq!(ctx.players.players[1].radar_count, 1);
    });
}

#[test]
fn script_panel_flags_disable_and_enable_the_same_object() {
    let team = || name_parameter(b"teamPlayer_1");
    let flag = |value: i32| {
        then(
            action::TEAM_AFFECT_OBJECT_PANEL_FLAGS,
            vec![team(), name_parameter(b"Enabled"), int_parameter(value)],
        )
    };
    let power = |value: i32| {
        then(
            action::TEAM_AFFECT_OBJECT_PANEL_FLAGS,
            vec![team(), name_parameter(b"Powered"), int_parameter(value)],
        )
    };
    // The enable script is first so that it sees the flag the one-shot
    // disable script sets at the end of its frame; the next frame turns the
    // panel flags back on through the real action dispatch.
    let scripts = ScriptList {
        scripts: vec![
            script(
                b"Enable",
                vec![when(
                    condition::FLAG,
                    vec![name_parameter(b"Disabled"), int_parameter(1)],
                )],
                vec![flag(1), power(1)],
            ),
            Script {
                is_one_shot: true,
                ..script(
                    b"Disable",
                    vec![when(condition::CONDITION_TRUE, Vec::new())],
                    vec![
                        flag(0),
                        power(0),
                        then(
                            action::SET_FLAG,
                            vec![name_parameter(b"Disabled"), int_parameter(1)],
                        ),
                    ],
                )
            },
        ],
        groups: Vec::new(),
    };
    with_bunker(Some(scripts), |list, ctx, made| {
        let mut frame = 0;
        loop {
            let object = &list.objects[made];
            if frame == 0 {
                assert_eq!(object.script_status, 0);
                assert_eq!(object.disabled_mask, 0);
                assert_eq!(ctx.players.players[1].radar_count, 1);
            } else if frame == 1 {
                // Disabled by `Enabled 0` and `Powered 0`, with the radar
                // edge taken at the first one.
                assert_eq!(
                    object.script_status,
                    OBJECT_STATUS_SCRIPT_DISABLED | OBJECT_STATUS_SCRIPT_UNPOWERED
                );
                assert_eq!(
                    object.disabled_mask,
                    (1 << DISABLED_SCRIPT_DISABLED) | (1 << DISABLED_SCRIPT_UNDERPOWERED)
                );
                assert_eq!(ctx.players.players[1].radar_count, 0);
            } else if frame == 2 {
                // Enabled by the next frame's script; both bits gone and
                // the radar returned by the final clear's edge.
                assert_eq!(object.script_status, 0);
                assert_eq!(object.disabled_mask, 0);
                assert_eq!(ctx.players.players[1].radar_count, 1);
            }
            if frame == 2 {
                break;
            }
            update_objects(list, ctx).unwrap();
            frame += 1;
        }
    });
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

fn script(name: &[u8], conditions: Vec<Condition>, actions: Vec<ScriptAction>) -> Script {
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
        or_conditions: vec![conditions],
        actions,
        false_actions: Vec::new(),
    }
}

fn when(condition_type: i32, parameters: Vec<Parameter>) -> Condition {
    Condition {
        condition_type,
        parameters,
    }
}

fn then(action_type: i32, parameters: Vec<Parameter>) -> ScriptAction {
    ScriptAction {
        action_type,
        parameters,
    }
}
