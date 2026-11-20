//! `TEAM_GARRISON_NEAREST_BUILDING` for a hacker's Internet Center.
//!
//! `ScriptActions::doTeamGarrisonNearestBuilding`
//! (`reference/ea-ScriptActions.cpp:3380-3450`) asks the nearest building
//! for `getContainMax() - getContainCount()` and orders its team's infantry
//! into it. A hacker leader looks only for `FS_INTERNET_CENTER`; anyone else
//! asks `PartitionFilterGarrisonableByPlayer`, which is structure-only. The
//! China Internet Center holds hackers with `InternetHackContain`, a
//! `TransportContain` whose max is its slot capacity, so the action must
//! order the hackers in rather than stop as unsupported.
use oxide_hour_core::dict::{Dict, DictValue};
use oxide_hour_core::random::Random;
use oxide_hour_data::GameData;
use oxide_hour_formats::ini::{engine_ini_crc, LoadType};
use oxide_hour_formats::vfs::FileSystem;
use oxide_hour_logic::body::BodyGlobals;
use oxide_hour_logic::frame::update_objects;
use oxide_hour_logic::minefield::MinefieldGlobals;
use oxide_hour_logic::module::{AiStateId, ModuleState};
use oxide_hour_logic::object::{new_object, set_position, NewObjectContext, ObjectId, ObjectList};
use oxide_hour_logic::partition;
use oxide_hour_logic::pathfind;
use oxide_hour_logic::player::{NewGameContext, PlayerList};
use oxide_hour_logic::script_engine::{self, new_map};
use oxide_hour_logic::team::TeamFactory;
use oxide_hour_logic::terrain::Terrain;
use oxide_hour_map::height_map::WorldHeightMap;
use oxide_hour_map::script::{Condition, Parameter, Script, ScriptAction, ScriptList};
use oxide_hour_map::script_templates::{action, condition, parameter};
use oxide_hour_map::sides::{SidesInfo, SidesList};
use std::io;
use std::path::Path;

/// The stock values of the two objects, reduced to the modules this action
/// reads. `ChinaInternetCenter` is the real `InternetHackContain ModuleTag_10`
/// (`Slots = 8`, `AllowInsideKindOf = MONEY_HACKER`, `ExitDelay = 500`,
/// `DamagePercentToUnits = 50%`); `ChinaInfantryHacker` is the real
/// `HackInternetAIUpdate ModuleTag_03` and `MONEY_HACKER` infantry.
const OBJECTS: &str = "\
PlayerTemplate FactionChina
  Side = China
  PlayableSide = Yes
End
AIData
  StructureSeconds = 10
  Wealthy = 100000
End
Locomotor Legs
  MinSpeed = 1
  Surfaces = GROUND
  Speed = 30
  MinTurnSpeed = 0
  TurnRate = 360
  Acceleration = 100
  Braking = 100
  Appearance = TWO_LEGS
End
Object ChinaInfantryHacker
  KindOf = INFANTRY MONEY_HACKER
  TransportSlotCount = 1
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100.0
    InitialHealth = 100.0
  End
  Behavior = HackInternetAIUpdate ModuleTag_AI
    UnpackTime = 7300
    PackTime = 5133
    CashUpdateDelay = 2000
    CashUpdateDelayFast = 1800
    RegularCashAmount = 5
    VeteranCashAmount = 6
    EliteCashAmount = 8
    HeroicCashAmount = 10
    XpPerCashUpdate = 1
    PackUnpackVariationFactor = 0.5
  End
  Locomotor = SET_NORMAL Legs
  Geometry = CYLINDER
  GeometryMajorRadius = 10.0
  GeometryMinorRadius = 10.0
  GeometryHeight = 12.0
End
Object ChinaInternetCenter
  KindOf = STRUCTURE IMMOBILE FS_INTERNET_CENTER
  Body = StructureBody ModuleTag_Body
    MaxHealth = 2500.0
    InitialHealth = 2500.0
  End
  Behavior = InternetHackContain ModuleTag_Contain
    PassengersAllowedToFire = No
    Slots = 8
    ScatterNearbyOnExit = No
    HealthRegen%PerSec = 10
    DamagePercentToUnits = 50%
    AllowInsideKindOf = MONEY_HACKER
    ExitDelay = 500
    NumberOfExitPaths = 1
    GoAggressiveOnExit = No
  End
  Behavior = DestroyDie ModuleTag_Die
  End
  Geometry = BOX
  GeometryMajorRadius = 50.0
  GeometryMinorRadius = 50.0
  GeometryHeight = 36.0
End
Object ChinaRedGuard
  KindOf = INFANTRY
  TransportSlotCount = 1
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100.0
    InitialHealth = 100.0
  End
  Behavior = AIUpdateInterface ModuleTag_AI
  End
  Locomotor = SET_NORMAL Legs
  Geometry = CYLINDER
  GeometryMajorRadius = 4.0
  GeometryHeight = 8.0
End
Object ChinaTransport
  KindOf = VEHICLE
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 200.0
    InitialHealth = 200.0
  End
  Behavior = TransportContain ModuleTag_Contain
    Slots = 2
    AllowInsideKindOf = INFANTRY
  End
  Geometry = BOX
  GeometryMajorRadius = 8.0
  GeometryMinorRadius = 5.0
  GeometryHeight = 7.0
End
Object ChinaTunnel
  KindOf = STRUCTURE IMMOBILE
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 200.0
    InitialHealth = 200.0
  End
  Behavior = TunnelContain ModuleTag_Contain
    TimeForFullHeal = 5000
  End
  Geometry = CYLINDER
  GeometryMajorRadius = 12.0
  GeometryHeight = 5.0
End
";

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

fn script(actions: Vec<ScriptAction>) -> ScriptList {
    ScriptList {
        scripts: vec![Script {
            name: b"TeamGarrison".to_vec(),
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

fn side(
    keys: &mut oxide_hour_core::name_key::NameKeyGenerator,
    name: &str,
    human: bool,
) -> SidesInfo {
    let mut dict = Dict::default();
    let mut set = |key: &[u8], value| dict.set(keys.name_to_key(key), value);
    set(b"playerName", DictValue::AsciiString(name.into()));
    set(b"playerIsHuman", DictValue::Bool(human));
    set(
        b"playerFaction",
        DictValue::AsciiString("FactionChina".into()),
    );
    SidesInfo {
        dict,
        ..SidesInfo::default()
    }
}

/// The neutral player and human `Player_1`, both China, with their default
/// teams; the script teams then name `Player_1`'s team as `teamPlayer_1`.
fn with_game<F>(mut data: GameData, f: F)
where
    F: for<'a> FnOnce(&mut ObjectList, &mut NewObjectContext<'a>, usize),
{
    let mut keys = std::mem::take(&mut data.name_keys);
    let mut sides = SidesList {
        sides: vec![
            side(&mut keys, "", false),
            side(&mut keys, "Player_1", true),
        ],
        teams: Vec::new(),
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
    let team = players.players[1].default_team.expect("Player_1's team");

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
    f(&mut list, &mut ctx, team);
}

fn synthetic_game() -> GameData {
    let mut data = GameData::default();
    data.init_upgrade_center();
    data.load_ini(OBJECTS.as_bytes(), LoadType::Overwrite, None)
        .unwrap();
    data
}

/// The engine's startup INIs, exactly as `skirmish_headless_gate.rs` loads
/// them, so the stock object definitions are the installation's.
fn install_game(game: &Path, base: Option<&Path>) -> io::Result<GameData> {
    let mut fs = FileSystem::open(game, base)?;
    let mut data = GameData::default();
    for name in engine_ini_crc(&mut fs)?.files {
        if name.eq_ignore_ascii_case(b"Data\\INI\\Default\\Upgrade.ini") {
            data.init_upgrade_center();
        }
        let mut bytes = Vec::new();
        fs.copy(&name, &mut bytes)?;
        data.load_ini(&bytes, LoadType::Overwrite, None)
            .unwrap_or_else(|e| panic!("{}: {e:?}", String::from_utf8_lossy(&name)));
    }
    Ok(data)
}

fn spawn(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    name: &[u8],
    team: usize,
    at: [f32; 3],
) -> usize {
    let template = ctx.things.find_index(name).expect("a template");
    let object = new_object(list, ctx, template, Some(team), 0).unwrap();
    set_position(list, ctx, object, at).unwrap();
    object
}

fn ai_module(list: &ObjectList, object: usize) -> usize {
    list.objects[object]
        .modules
        .iter()
        .rposition(|module| matches!(module.state, ModuleState::Ai(_)))
        .expect("an AI module")
}

fn enter_goal(list: &ObjectList, object: usize) -> Option<ObjectId> {
    let module = ai_module(list, object);
    let ModuleState::Ai(ai) = &list.objects[object].modules[module].state else {
        unreachable!("an AI module");
    };
    match ai.machine.as_ref().map(|machine| &machine.state) {
        Some(AiStateId::Enter(state)) => Some(state.goal),
        _ => None,
    }
}

fn ai_is_idle(list: &ObjectList, object: usize) -> bool {
    let module = ai_module(list, object);
    let ModuleState::Ai(ai) = &list.objects[object].modules[module].state else {
        unreachable!("an AI module");
    };
    ai.is_idle()
}

fn contained_count(list: &ObjectList, container: usize) -> usize {
    list.objects[container]
        .modules
        .iter()
        .find_map(|module| match &module.state {
            ModuleState::Transport(state) | ModuleState::Overlord(state) => {
                Some(state.contained.len())
            }
            ModuleState::Garrison(state) => Some(state.contain.contained.len()),
            _ => None,
        })
        .unwrap_or(0)
}

fn install_scripts(list: &mut ObjectList, ctx: &mut NewObjectContext<'_>, scripts: &ScriptList) {
    let mut sides = vec![None; ctx.players.players.len()];
    sides[1] = Some(scripts);
    list.scripts = Some(new_map(ctx.teams, ctx.name_keys, ctx.random, &sides));
}

fn run_until_contained(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    riders: &[usize],
    container: usize,
) {
    for _ in 0..900 {
        update_objects(list, ctx).unwrap();
        if riders
            .iter()
            .all(|&rider| list.objects[rider].contained_by == Some(container))
        {
            return;
        }
    }
    panic!(
        "the riders did not enter the container: {:?}",
        riders
            .iter()
            .map(|&rider| list.objects[rider].contained_by)
            .collect::<Vec<_>>()
    );
}

#[test]
fn a_hacker_team_garrisons_the_nearest_internet_center() {
    with_game(synthetic_game(), |list, ctx, team| {
        let center = spawn(list, ctx, b"ChinaInternetCenter", team, [160.0, 100.0, 0.0]);
        let first = spawn(list, ctx, b"ChinaInfantryHacker", team, [100.0, 100.0, 0.0]);
        let second = spawn(list, ctx, b"ChinaInfantryHacker", team, [110.0, 100.0, 0.0]);
        partition::update(list, ctx).unwrap();

        install_scripts(
            list,
            ctx,
            &script(vec![then(
                action::TEAM_GARRISON_NEAREST_BUILDING,
                vec![name_parameter(parameter::TEAM, b"teamPlayer_1")],
            )]),
        );
        script_engine::update(list, ctx).expect("TEAM_GARRISON_NEAREST_BUILDING must answer");

        let center_id = list.objects[center].id;
        assert_eq!(enter_goal(list, first), Some(center_id));
        assert_eq!(enter_goal(list, second), Some(center_id));

        run_until_contained(list, ctx, &[first, second], center);
        assert_eq!(contained_count(list, center), 2);
        // No one is left outside; the ordering consumed the first two members.
        assert_eq!(list.objects[first].contained_by, Some(center));
        assert_eq!(list.objects[second].contained_by, Some(center));
    });
}

/// `PartitionFilterGarrisonableByPlayer` asks
/// `ActionManager::canPlayerGarrison`, which requires `STRUCTURE` and a
/// `GarrisonContain`: a tunnel is a structure of another contain kind and a
/// transport is not a structure, so a non-hacker team ignores both.
#[test]
fn a_non_hacker_team_ignores_a_tunnel_and_a_transport() {
    with_game(synthetic_game(), |list, ctx, team| {
        let transport = spawn(list, ctx, b"ChinaTransport", team, [130.0, 100.0, 0.0]);
        let tunnel = spawn(list, ctx, b"ChinaTunnel", team, [160.0, 100.0, 0.0]);
        let first = spawn(list, ctx, b"ChinaRedGuard", team, [100.0, 100.0, 0.0]);
        let second = spawn(list, ctx, b"ChinaRedGuard", team, [110.0, 100.0, 0.0]);
        partition::update(list, ctx).unwrap();

        install_scripts(
            list,
            ctx,
            &script(vec![then(
                action::TEAM_GARRISON_NEAREST_BUILDING,
                vec![name_parameter(parameter::TEAM, b"teamPlayer_1")],
            )]),
        );
        script_engine::update(list, ctx).expect("TEAM_GARRISON_NEAREST_BUILDING must answer");

        assert!(ai_is_idle(list, first));
        assert!(ai_is_idle(list, second));
        assert_eq!(contained_count(list, transport), 0);
        assert_eq!(contained_count(list, tunnel), 0);
        assert_eq!(list.objects[first].contained_by, None);
        assert_eq!(list.objects[second].contained_by, None);
    });
}

/// Opt-in: `OXIDE_HOUR_INSTALL=<Zero Hour dir>
/// [OXIDE_HOUR_BASE_INSTALL=<Generals dir>]`. Uses the installation's stock
/// `ChinaInternetCenter` and `ChinaInfantryHacker` blocks, read only.
#[test]
fn a_hacker_team_enters_the_stock_internet_center() -> io::Result<()> {
    let Some(game) = oxide_hour_core::env::var_os("OXIDE_HOUR_INSTALL") else {
        eprintln!("skipped: set OXIDE_HOUR_INSTALL to a Zero Hour 1.04 directory");
        return Ok(());
    };
    let base = oxide_hour_core::env::var_os("OXIDE_HOUR_BASE_INSTALL");
    let data = install_game(Path::new(&game), base.as_deref().map(Path::new))?;
    with_game(data, |list, ctx, team| {
        assert!(ctx.things.find_index(b"ChinaInternetCenter").is_some());
        assert!(ctx.things.find_index(b"ChinaInfantryHacker").is_some());
        let center = spawn(list, ctx, b"ChinaInternetCenter", team, [160.0, 100.0, 0.0]);
        let first = spawn(list, ctx, b"ChinaInfantryHacker", team, [100.0, 100.0, 0.0]);
        let second = spawn(list, ctx, b"ChinaInfantryHacker", team, [110.0, 100.0, 0.0]);
        partition::update(list, ctx).unwrap();

        install_scripts(
            list,
            ctx,
            &script(vec![then(
                action::TEAM_GARRISON_NEAREST_BUILDING,
                vec![name_parameter(parameter::TEAM, b"teamPlayer_1")],
            )]),
        );
        script_engine::update(list, ctx).expect("TEAM_GARRISON_NEAREST_BUILDING must answer");
        let center_id = list.objects[center].id;
        // The stock `HackInternetAIUpdate` is a moving AI; the order is an
        // enter command to the stock structure either way.
        assert_eq!(enter_goal(list, first), Some(center_id));
        assert_eq!(enter_goal(list, second), Some(center_id));
        run_until_contained(list, ctx, &[first, second], center);
        assert_eq!(contained_count(list, center), 2);
    });
    Ok(())
}
