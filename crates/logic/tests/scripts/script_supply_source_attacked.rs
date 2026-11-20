// `SUPPLY_SOURCE_ATTACKED`: `Player::isSupplySourceAttacked`'s frame-0
// check, 10-frame scan, supply-source kinds and last-damage timestamp, plus
// the power conditions' sabotage-aware `Energy` accessors, reached through
// the script engine's real condition dispatch. These tests use a real INI,
// player teams, objects with active bodies and damage through
// `attempt_damage`.
use oxide_hour_core::dict::{Dict, DictValue};
use oxide_hour_core::random::Random;
use oxide_hour_data::GameData;
use oxide_hour_formats::ini::LoadType;
use oxide_hour_logic::body::{attempt_damage, BodyGlobals, DamageInfo};
use oxide_hour_logic::frame::update_objects;
use oxide_hour_logic::minefield::MinefieldGlobals;
use oxide_hour_logic::module::ModuleState;
use oxide_hour_logic::object::{new_object, NewObjectContext, ObjectList};
use oxide_hour_logic::pathfind;
use oxide_hour_logic::player::{NewGameContext, PlayerList};
use oxide_hour_logic::script_engine::new_map;
use oxide_hour_logic::team::TeamFactory;
use oxide_hour_logic::terrain::Terrain;
use oxide_hour_map::height_map::WorldHeightMap;
use oxide_hour_map::script::{Condition, Parameter, Script, ScriptAction, ScriptList};
use oxide_hour_map::script_templates::{action, condition};
use oxide_hour_map::sides::{SidesInfo, SidesList};

const OBJECTS: &str = "\
PlayerTemplate FactionAmerica
  Side = America
  PlayableSide = Yes
End
Object GLAInfantryWorker
  KindOf = INFANTRY DOZER
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100
    InitialHealth = 100
  End
  Geometry = CYLINDER
  GeometryMajorRadius = 4
  GeometryHeight = 8
End
Object GLACashGenerator
  KindOf = STRUCTURE CASH_GENERATOR
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100
    InitialHealth = 100
  End
  Geometry = BOX
  GeometryMajorRadius = 10
  GeometryMinorRadius = 10
  GeometryHeight = 10
End
Object GLATechnical
  KindOf = VEHICLE
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100
    InitialHealth = 100
  End
  Geometry = BOX
  GeometryMajorRadius = 10
  GeometryMinorRadius = 6
  GeometryHeight = 6
End
";

const SMALL_ARMS: usize = 3;
/// `Parameter::LESS_THAN`, `EQUAL` and `GREATER`.
const LESS: i32 = 0;
const EQUAL: i32 = 2;
const GREATER: i32 = 4;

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

fn name_parameter(name: &[u8]) -> Parameter {
    Parameter {
        string: name.to_vec(),
        ..parameter()
    }
}

fn condition_script(flag: &[u8], condition_type: i32, parameters: Vec<Parameter>) -> Script {
    Script {
        name: flag.to_vec(),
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
            parameters: vec![name_parameter(flag), int_parameter(1)],
        }],
        false_actions: Vec::new(),
    }
}

fn supply_script(flag: &[u8], player: &[u8]) -> Script {
    condition_script(
        flag,
        condition::SUPPLY_SOURCE_ATTACKED,
        vec![name_parameter(player)],
    )
}

/// A two-player game with no map objects; `Player_1` is a computer so the
/// player query has an AI, as the retail `Player::isSupplySourceAttacked`
/// does. The scripts are side 1's.
fn with_game(
    scripts: Vec<Script>,
    run: impl for<'a> FnOnce(&mut ObjectList, &mut NewObjectContext<'a>),
) {
    let mut data = GameData::default();
    data.init_upgrade_center();
    data.load_ini(OBJECTS.as_bytes(), LoadType::Overwrite, None)
        .unwrap();
    let mut keys = std::mem::take(&mut data.name_keys);
    let mut sides = SidesList::default();
    for (name, human) in [("", false), ("Player_1", false)] {
        let mut dict = Dict::default();
        let mut set = |key: &[u8], value| dict.set(keys.name_to_key(key), value);
        set(b"playerName", DictValue::AsciiString(name.into()));
        set(b"playerIsHuman", DictValue::Bool(human));
        // Keep `newGame` from making the first named side human when no side
        // claims to be local; `Player_1` stays the computer the condition
        // asks, as the retail `Player::isSupplySourceAttacked` requires.
        set(b"multiplayerIsLocal", DictValue::Bool(!name.is_empty()));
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
    let scripts = ScriptList {
        scripts,
        groups: Vec::new(),
    };
    let mut random = Random::new(1);
    let mut list = ObjectList::default();
    list.scripts = Some(new_map(
        &teams,
        &mut keys,
        &mut random,
        &[None, Some(&scripts)],
    ));
    let height_map = WorldHeightMap {
        width: 100,
        height: 100,
        data: vec![16; 100 * 100],
        boundaries: vec![(99, 99)],
        ..WorldHeightMap::default()
    };
    let terrain = Terrain::new(&height_map, &[], false);
    list.partition.init(&data.global_data, Some(&terrain));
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
    run(&mut list, &mut ctx);
}

fn spawn(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    name: &[u8],
    player: usize,
) -> usize {
    let template = ctx.things.find_index(name).expect("a template");
    let team = ctx.players.players[player].default_team;
    new_object(list, ctx, template, team, 0).expect("an object")
}

fn damage(list: &mut ObjectList, ctx: &mut NewObjectContext<'_>, object: usize, source: usize) {
    let info = DamageInfo {
        damage_type: SMALL_ARMS,
        death_type: 0,
        source: Some(source),
        amount: 1.0,
        kill: false,
        status_type: 0,
    };
    attempt_damage(list, ctx, object, &info).unwrap();
}

fn flag(list: &ObjectList, name: &[u8]) -> Option<bool> {
    list.scripts.as_ref().expect("the script engine").flag(name)
}

fn clear_flags(list: &mut ObjectList) {
    if let Some(engine) = list.scripts.as_mut() {
        for flag in &mut engine.flags {
            flag.1 = false;
        }
    }
}

fn step(list: &mut ObjectList, ctx: &mut NewObjectContext<'_>) {
    update_objects(list, ctx).unwrap();
}

fn body_mut(list: &mut ObjectList, object: usize) -> &mut oxide_hour_logic::body::ActiveBody {
    let module = list.objects[object].body.expect("an active body");
    match &mut list.objects[object].modules[module].state {
        ModuleState::ActiveBody(body) => body,
        _ => panic!("an active body"),
    }
}

#[test]
fn frame_zero_schedules_the_first_check_and_does_not_fire() {
    with_game(
        vec![supply_script(b"Attacked", b"Player_1")],
        |list, ctx| {
            let _dozer = spawn(list, ctx, b"GLAInfantryWorker", 1);
            assert_eq!(ctx.frame, 0);
            step(list, ctx);
            assert_eq!(flag(list, b"Attacked"), None);
            assert_eq!(ctx.players.players[1].supply_source_attack_check_frame, 10);
        },
    );
}

#[test]
fn a_damaged_dozer_is_recorded_at_the_ten_frame_check() {
    with_game(
        vec![supply_script(b"Attacked", b"Player_1")],
        |list, ctx| {
            let dozer = spawn(list, ctx, b"GLAInfantryWorker", 1);
            let attacker = spawn(list, ctx, b"GLATechnical", 0);
            step(list, ctx);
            assert_eq!(flag(list, b"Attacked"), None);
            assert_eq!(ctx.players.players[1].supply_source_attack_check_frame, 10);

            // The dozer is damaged five frames before the check at frame 100.
            ctx.frame = 95;
            damage(list, ctx, dozer, attacker);
            ctx.frame = 100;
            step(list, ctx);
            assert_eq!(flag(list, b"Attacked"), Some(true));
            assert_eq!(
                ctx.players.players[1].attacked_supply_center,
                list.objects[dozer].id
            );
            assert_eq!(ctx.players.players[1].supply_source_attack_check_frame, 110);

            // Before the next check the answer is false, even though the dozer's
            // damage is still inside the 10-frame window.
            clear_flags(list);
            ctx.frame = 105;
            step(list, ctx);
            assert_eq!(flag(list, b"Attacked"), Some(false));

            // At frame 110 a cash generator damaged at frame 101 wins.
            ctx.frame = 101;
            let cash = spawn(list, ctx, b"GLACashGenerator", 1);
            damage(list, ctx, cash, attacker);
            ctx.frame = 110;
            step(list, ctx);
            assert_eq!(flag(list, b"Attacked"), Some(true));
            assert_eq!(
                ctx.players.players[1].attacked_supply_center,
                list.objects[cash].id
            );
        },
    );
}

#[test]
fn only_recent_supply_source_damage_answers_true() {
    // A recently damaged ordinary vehicle is not a supply source.
    with_game(
        vec![supply_script(b"Attacked", b"Player_1")],
        |list, ctx| {
            let vehicle = spawn(list, ctx, b"GLATechnical", 1);
            let attacker = spawn(list, ctx, b"GLATechnical", 0);
            step(list, ctx);
            ctx.frame = 105;
            damage(list, ctx, vehicle, attacker);
            ctx.frame = 110;
            step(list, ctx);
            assert_eq!(flag(list, b"Attacked"), None);
        },
    );

    // Damage older than ten frames does not count, even though a vehicle
    // was damaged recently enough to keep the player-attack check open.
    with_game(
        vec![supply_script(b"Attacked", b"Player_1")],
        |list, ctx| {
            let dozer = spawn(list, ctx, b"GLAInfantryWorker", 1);
            let vehicle = spawn(list, ctx, b"GLATechnical", 1);
            let attacker = spawn(list, ctx, b"GLATechnical", 0);
            step(list, ctx);
            ctx.frame = 95;
            damage(list, ctx, dozer, attacker);
            ctx.frame = 105;
            damage(list, ctx, vehicle, attacker);
            ctx.frame = 110;
            step(list, ctx);
            assert_eq!(flag(list, b"Attacked"), None);
        },
    );

    // `clearLastAttacker` only affects `getClearableLastAttacker`; retail
    // `getLastDamageInfo` keeps the damage, so the recent hit still counts.
    with_game(
        vec![supply_script(b"Attacked", b"Player_1")],
        |list, ctx| {
            let dozer = spawn(list, ctx, b"GLAInfantryWorker", 1);
            let attacker = spawn(list, ctx, b"GLATechnical", 0);
            step(list, ctx);
            ctx.frame = 105;
            damage(list, ctx, dozer, attacker);
            body_mut(list, dozer).last_damage_cleared = true;
            ctx.frame = 110;
            step(list, ctx);
            assert_eq!(flag(list, b"Attacked"), Some(true));
            assert_eq!(
                ctx.players.players[1].attacked_supply_center,
                list.objects[dozer].id
            );
        },
    );

    // A missing player parameter answers false without an Unsupported stop.
    with_game(vec![supply_script(b"Attacked", b"Nobody")], |list, ctx| {
        step(list, ctx);
        ctx.frame = 100;
        step(list, ctx);
        assert_eq!(flag(list, b"Attacked"), None);
    });
}

#[test]
fn power_conditions_use_the_sabotaged_energy_accessors() {
    let scripts = vec![
        condition_script(
            b"HasPower",
            condition::PLAYER_HAS_POWER,
            vec![name_parameter(b"Player_1")],
        ),
        condition_script(
            b"NoPower",
            condition::PLAYER_HAS_NO_POWER,
            vec![name_parameter(b"Player_1")],
        ),
        condition_script(
            b"RatioHigh",
            condition::PLAYER_POWER_COMPARE_PERCENT,
            vec![
                name_parameter(b"Player_1"),
                int_parameter(GREATER),
                int_parameter(100),
            ],
        ),
        condition_script(
            b"RatioLow",
            condition::PLAYER_POWER_COMPARE_PERCENT,
            vec![
                name_parameter(b"Player_1"),
                int_parameter(LESS),
                int_parameter(100),
            ],
        ),
        condition_script(
            b"ExcessRaw",
            condition::PLAYER_EXCESS_POWER_COMPARE_VALUE,
            vec![
                name_parameter(b"Player_1"),
                int_parameter(EQUAL),
                int_parameter(60),
            ],
        ),
        condition_script(
            b"ExcessSabotaged",
            condition::PLAYER_EXCESS_POWER_COMPARE_VALUE,
            vec![
                name_parameter(b"Player_1"),
                int_parameter(EQUAL),
                int_parameter(-40),
            ],
        ),
    ];
    with_game(scripts, |list, ctx| {
        // 100 produced against 40 consumed: ratio 2.5 and excess 60.
        ctx.players.players[1].energy_production = 100;
        ctx.players.players[1].energy_consumption = 40;
        step(list, ctx);
        assert_eq!(flag(list, b"HasPower"), Some(true));
        assert_eq!(flag(list, b"NoPower"), None);
        assert_eq!(flag(list, b"RatioHigh"), Some(true));
        assert_eq!(flag(list, b"RatioLow"), None);
        assert_eq!(flag(list, b"ExcessRaw"), Some(true));
        assert_eq!(flag(list, b"ExcessSabotaged"), None);

        // During sabotage `getProduction` is zero, `getConsumption` stays 40,
        // `getEnergySupplyRatio` is 0 and `hasSufficientPower` is false.
        clear_flags(list);
        ctx.players.players[1].power_sabotaged_till_frame = 500;
        ctx.frame = 100;
        step(list, ctx);
        assert_eq!(flag(list, b"HasPower"), Some(false));
        assert_eq!(flag(list, b"NoPower"), Some(true));
        assert_eq!(flag(list, b"RatioHigh"), Some(false));
        assert_eq!(flag(list, b"RatioLow"), Some(true));
        assert_eq!(flag(list, b"ExcessRaw"), Some(false));
        assert_eq!(flag(list, b"ExcessSabotaged"), Some(true));
    });
}
