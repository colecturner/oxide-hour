// Generals Challenge script aliases. The original reads the current
// campaign's `m_isChallengeCampaign` from `TheCampaignManager`:
// `getPlayerFromAsciiString` resolves `ThePlayer` to the local player
// (`reference/ea-ScriptEngine.cpp:5832-5838`), `getTeamNamed` resolves
// `teamThePlayer` to that player's default team
// (`reference/ea-ScriptEngine.cpp:5957-5963`), and `getSkirmishEnemyPlayer`
// skips a human whose player name key is `ThePlayer` while looking for its
// fallback enemy (`reference/ea-ScriptEngine.cpp:5803-5827`). The names come
// from `reference/ea-Scripts.h:48-49`. Without a challenge they stay ordinary
// names, as the original comments say for its single-player maps.
use oxide_hour_core::dict::{Dict, DictValue};
use oxide_hour_core::random::Random;
use oxide_hour_data::GameData;
use oxide_hour_formats::ini::LoadType;
use oxide_hour_logic::body::BodyGlobals;
use oxide_hour_logic::minefield::MinefieldGlobals;
use oxide_hour_logic::module::{AiState, AiStateId, ModuleState};
use oxide_hour_logic::object::{new_object, set_position, NewObjectContext, ObjectList};
use oxide_hour_logic::pathfind;
use oxide_hour_logic::player::{NewGameContext, PlayerList, PlayerType};
use oxide_hour_logic::script_engine;
use oxide_hour_logic::team::TeamFactory;
use oxide_hour_logic::terrain::Terrain;
use oxide_hour_map::height_map::WorldHeightMap;
use oxide_hour_map::script::{Condition, Parameter, Script, ScriptAction, ScriptList};
use oxide_hour_map::script_templates::{action, condition, parameter};
use oxide_hour_map::sides::{SidesInfo, SidesList};
use oxide_hour_map::terrain_logic::Waypoint;

const OBJECTS: &str = "\
PlayerTemplate FactionAmerica
  Side = America
  PlayableSide = Yes
End
Locomotor Legs
  Surfaces = GROUND
  Appearance = TWO_LEGS
  Speed = 30
  TurnRate = 360
  Acceleration = 100
  Braking = 100
End
Object ApproachRanger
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
";

/// The named player indexes these fixtures expose: the side literally named
/// `ThePlayer` and the local player.
#[derive(Clone, Copy)]
struct Players {
    the_player: usize,
    local: usize,
}

fn parameter() -> Parameter {
    Parameter {
        parameter_type: 0,
        initialized: true,
        int: 0,
        real: 0.0,
        string: Vec::new(),
        coord: [0.0; 3],
        object_status: 0,
    }
}

fn int_parameter(int: i32) -> Parameter {
    Parameter { int, ..parameter() }
}

fn name_parameter(parameter_type: i32, name: &[u8]) -> Parameter {
    Parameter {
        parameter_type,
        string: name.to_vec(),
        ..parameter()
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

fn side(
    keys: &mut oxide_hour_core::name_key::NameKeyGenerator,
    name: &str,
    human: bool,
    local: bool,
    start_index: i32,
) -> SidesInfo {
    let mut dict = Dict::default();
    let mut set = |key: &[u8], value| dict.set(keys.name_to_key(key), value);
    set(b"playerName", DictValue::AsciiString(name.into()));
    set(b"playerIsHuman", DictValue::Bool(human));
    set(
        b"playerFaction",
        DictValue::AsciiString("FactionAmerica".into()),
    );
    set(b"multiplayerIsLocal", DictValue::Bool(local));
    set(b"multiplayerStartIndex", DictValue::Int(start_index));
    SidesInfo {
        dict,
        ..SidesInfo::default()
    }
}

fn waypoint(id: u32, path_label: &[u8], x: f32, y: f32) -> Waypoint {
    Waypoint {
        id,
        name: Vec::new(),
        location: [x, y, 10.0],
        path_labels: [path_label.to_vec(), Vec::new(), Vec::new()],
        bi_directional: false,
        links: Vec::new(),
    }
}

/// A three-player map with a human literally named `ThePlayer` and a local
/// human. The neutral side carries the scripts, so `ThePlayer` is resolved
/// only by the script names under test.
fn with_game<F>(challenge: bool, scripts: Vec<Script>, f: F)
where
    F: for<'a> FnOnce(&mut ObjectList, &mut NewObjectContext<'a>, Players),
{
    with_game_sides(
        challenge,
        scripts,
        vec![
            ("", false, false, 0),
            ("ThePlayer", true, false, 0),
            ("Human", true, true, 1),
        ],
        Players {
            the_player: 1,
            local: 2,
        },
        f,
    );
}

/// `ThePlayer` last, after a local computer: the challenge fallback skips it
/// and the original's trailing `return enemy` still returns that dummy
/// (`reference/ea-ScriptEngine.cpp:5812-5823`).
fn with_the_player_last_game<F>(challenge: bool, scripts: Vec<Script>, f: F)
where
    F: for<'a> FnOnce(&mut ObjectList, &mut NewObjectContext<'a>, Players),
{
    with_game_sides(
        challenge,
        scripts,
        vec![
            ("", false, false, 0),
            ("Human", false, true, 0),
            ("ThePlayer", true, false, 1),
        ],
        Players {
            the_player: 2,
            local: 1,
        },
        f,
    );
}

fn with_game_sides<F>(
    challenge: bool,
    scripts: Vec<Script>,
    side_specs: Vec<(&str, bool, bool, i32)>,
    indexes: Players,
    f: F,
) where
    F: for<'a> FnOnce(&mut ObjectList, &mut NewObjectContext<'a>, Players),
{
    let scripts = ScriptList {
        scripts,
        groups: Vec::new(),
    };
    let mut data = GameData::default();
    data.init_upgrade_center();
    data.load_ini(OBJECTS.as_bytes(), LoadType::Overwrite, None)
        .unwrap();
    let mut keys = std::mem::take(&mut data.name_keys);
    let mut sides = SidesList::default();
    for &(name, human, local, start_index) in &side_specs {
        sides
            .sides
            .push(side(&mut keys, name, human, local, start_index));
    }
    sides.sides[0].scripts = Some(scripts);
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

    assert_eq!(players.player_count, side_specs.len());
    assert_eq!(players.local, indexes.local);
    for (player, &(name, human, _, start_index)) in side_specs.iter().enumerate() {
        if name.is_empty() {
            continue;
        }
        assert_eq!(players.players[player].name, name.as_bytes());
        assert_eq!(players.players[player].mp_start_index, start_index);
        let expected = if human {
            PlayerType::Human
        } else {
            PlayerType::Computer
        };
        assert_eq!(players.players[player].player_type, expected);
    }

    let height_map = WorldHeightMap {
        width: 100,
        height: 100,
        data: vec![16; 100 * 100],
        boundaries: vec![(99, 99)],
        ..WorldHeightMap::default()
    };
    // Both waypoints are at the team's position so only the enemy's start
    // index, which picks the path label, decides which one is followed.
    let waypoints = vec![
        waypoint(1, b"Flank1", 105.0, 105.0),
        waypoint(2, b"Flank2", 105.0, 105.0),
    ];
    let mut terrain = Terrain::new(&height_map, &[], false);
    terrain.waypoints = &waypoints;

    let mut random = Random::new(1);
    let engine = script_engine::new_map_for_campaign(
        &teams,
        &mut keys,
        &mut random,
        &sides,
        &players,
        challenge,
    );
    assert_eq!(engine.challenge, challenge);
    assert_eq!(engine.side_players, [Some(0), Some(1), Some(2)]);

    let mut list = ObjectList::default();
    list.partition.init(&data.global_data, Some(&terrain));
    list.scripts = Some(engine);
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
    pathfind::new_map(&mut list, &ctx);
    f(&mut list, &mut ctx, indexes);
}

fn spawn(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    team: usize,
    at: [f32; 3],
) -> usize {
    let template = ctx
        .things
        .find_index(b"ApproachRanger")
        .expect("a template");
    let object = new_object(list, ctx, template, Some(team), 0).unwrap();
    set_position(list, ctx, object, at).unwrap();
    object
}

fn ai(list: &ObjectList, object: usize) -> &AiState {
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
    &ai(list, object)
        .machine
        .as_ref()
        .expect("a state machine")
        .state
}

fn money_scripts() -> Vec<Script> {
    vec![script(
        b"GiveThePlayerMoney",
        vec![then(
            action::PLAYER_GIVE_MONEY,
            vec![
                name_parameter(parameter::SIDE, b"ThePlayer"),
                int_parameter(500),
            ],
        )],
    )]
}

fn team_scripts() -> Vec<Script> {
    vec![script(
        b"SetTeamThePlayerPriority",
        vec![
            then(
                action::SET_DEFAULT_ATTACK_PRIORITY,
                vec![
                    name_parameter(parameter::ATTACK_PRIORITY_SET, b"ChallengePriority"),
                    int_parameter(7),
                ],
            ),
            then(
                action::TEAM_APPLY_ATTACK_PRIORITY_SET,
                vec![
                    name_parameter(parameter::TEAM, b"teamThePlayer"),
                    name_parameter(parameter::ATTACK_PRIORITY_SET, b"ChallengePriority"),
                ],
            ),
        ],
    )]
}

fn follow_scripts() -> Vec<Script> {
    vec![script(
        b"FollowFlank",
        vec![then(
            action::SKIRMISH_FOLLOW_APPROACH_PATH,
            vec![
                name_parameter(parameter::TEAM, b"teamHuman"),
                name_parameter(parameter::SKIRMISH_WAYPOINT_PATH, b"Flank"),
                int_parameter(0),
            ],
        )],
    )]
}

fn money(ctx: &NewObjectContext<'_>) -> Vec<u32> {
    ctx.players.players.iter().map(|p| p.money).collect()
}

#[test]
fn challenge_the_player_money_goes_to_the_local_player() {
    with_game(true, money_scripts(), |list, ctx, players| {
        let before = money(ctx);
        script_engine::update(list, ctx).unwrap();
        let after = money(ctx);
        assert_eq!(after[players.local], before[players.local] + 500);
        assert_eq!(after[players.the_player], before[players.the_player]);
        assert_eq!(after[0], before[0]);
    });
}

#[test]
fn without_a_challenge_the_player_stays_an_ordinary_name() {
    with_game(false, money_scripts(), |list, ctx, players| {
        let before = money(ctx);
        script_engine::update(list, ctx).unwrap();
        let after = money(ctx);
        assert_eq!(after[players.the_player], before[players.the_player] + 500);
        assert_eq!(after[players.local], before[players.local]);
    });
}

#[test]
fn challenge_team_the_player_is_the_local_default_team() {
    with_game(true, team_scripts(), |list, ctx, players| {
        let local_team = ctx.players.players[players.local]
            .default_team
            .expect("the local player's default team");
        let the_player_team = ctx.players.players[players.the_player]
            .default_team
            .expect("ThePlayer's default team");
        let local_proto = ctx.teams.teams[local_team].prototype;
        let the_player_proto = ctx.teams.teams[the_player_team].prototype;
        assert_eq!(ctx.teams.prototypes[local_proto].name, b"teamHuman");
        assert_eq!(
            ctx.teams.prototypes[the_player_proto].name,
            b"teamThePlayer"
        );

        script_engine::update(list, ctx).unwrap();

        assert_eq!(
            ctx.teams.prototypes[local_proto].attack_priority_name,
            b"ChallengePriority"
        );
        assert!(ctx.teams.prototypes[the_player_proto]
            .attack_priority_name
            .is_empty());
    });
}

#[test]
fn without_a_challenge_team_the_player_stays_an_ordinary_name() {
    with_game(false, team_scripts(), |list, ctx, players| {
        let local_team = ctx.players.players[players.local]
            .default_team
            .expect("the local player's default team");
        let the_player_team = ctx.players.players[players.the_player]
            .default_team
            .expect("ThePlayer's default team");
        let local_proto = ctx.teams.teams[local_team].prototype;
        let the_player_proto = ctx.teams.teams[the_player_team].prototype;
        assert_eq!(ctx.teams.prototypes[local_proto].name, b"teamHuman");
        assert_eq!(
            ctx.teams.prototypes[the_player_proto].name,
            b"teamThePlayer"
        );

        script_engine::update(list, ctx).unwrap();

        assert_eq!(
            ctx.teams.prototypes[the_player_proto].attack_priority_name,
            b"ChallengePriority"
        );
        assert!(ctx.teams.prototypes[local_proto]
            .attack_priority_name
            .is_empty());
    });
}

#[test]
fn challenge_enemy_fallback_skips_the_player() {
    with_game(true, follow_scripts(), |list, ctx, players| {
        let team = ctx.players.players[players.local]
            .default_team
            .expect("the local player's default team");
        let unit = spawn(list, ctx, team, [105.0, 105.0, 10.0]);
        oxide_hour_logic::partition::update(list, ctx).unwrap();

        script_engine::update(list, ctx).unwrap();

        let AiStateId::FollowWaypointPath(follow) = state(list, unit) else {
            panic!(
                "the unit is not following its waypoint path: {:?}",
                state(list, unit)
            );
        };
        // The local player's start index is 1, so the label is `Flank2`,
        // not the `Flank1` of the skipped ThePlayer.
        assert_eq!(follow.current_waypoint, Some(1));
    });
}

#[test]
fn challenge_enemy_fallback_returns_a_last_the_player() {
    with_the_player_last_game(true, follow_scripts(), |list, ctx, players| {
        let team = ctx.players.players[players.local]
            .default_team
            .expect("the local player's default team");
        let unit = spawn(list, ctx, team, [105.0, 105.0, 10.0]);
        oxide_hour_logic::partition::update(list, ctx).unwrap();

        script_engine::update(list, ctx).unwrap();

        let AiStateId::FollowWaypointPath(follow) = state(list, unit) else {
            panic!(
                "the unit is not following its waypoint path: {:?}",
                state(list, unit)
            );
        };
        // The skipped dummy is the last player, so the original's trailing
        // `return enemy` still returns it. Its start index 1 picks `Flank2`.
        assert_eq!(follow.current_waypoint, Some(1));
    });
}

#[test]
fn without_a_challenge_enemy_fallback_uses_the_player() {
    with_game(false, follow_scripts(), |list, ctx, players| {
        let team = ctx.players.players[players.local]
            .default_team
            .expect("the local player's default team");
        let unit = spawn(list, ctx, team, [105.0, 105.0, 10.0]);
        oxide_hour_logic::partition::update(list, ctx).unwrap();

        script_engine::update(list, ctx).unwrap();

        let AiStateId::FollowWaypointPath(follow) = state(list, unit) else {
            panic!(
                "the unit is not following its waypoint path: {:?}",
                state(list, unit)
            );
        };
        // ThePlayer's start index is 0, so the label is `Flank1`.
        assert_eq!(follow.current_waypoint, Some(0));
    });
}
