// `SpecialPowerModule`'s timer: shared powers fall back to the module's own
// fields when no controlling player is at hand, and otherwise share one
// player frame.
use iron_dunes_core::dict::{Dict, DictValue};
use iron_dunes_core::random::Random;
use iron_dunes_data::GameData;
use iron_dunes_formats::ini::LoadType;
use iron_dunes_logic::ai_player::new_map;
use iron_dunes_logic::body::BodyGlobals;
use iron_dunes_logic::frame::update_objects;
use iron_dunes_logic::minefield::MinefieldGlobals;
use iron_dunes_logic::module::ModuleState;
use iron_dunes_logic::object::{
    new_object, NewObjectContext, ObjectList, OBJECT_STATUS_UNDER_CONSTRUCTION,
};
use iron_dunes_logic::pathfind;
use iron_dunes_logic::player::{NewGameContext, PlayerList};
use iron_dunes_logic::special_power::{do_special_power, SpecialPowerTimer, UplinkStatus};
use iron_dunes_logic::team::TeamFactory;
use iron_dunes_map::script::{Condition, Parameter, Script, ScriptAction, ScriptList};
use iron_dunes_map::script_templates::{action, condition};
use iron_dunes_map::sides::{SidesInfo, SidesList};

const OBJECTS: &str = "\
PlayerTemplate FactionAmerica
  Side = America
  PlayableSide = Yes
End
Science SHARED_SCIENCE
End
SpecialPower SharedPower
  SharedSyncedTimer = Yes
  ReloadTime = 3000
End
SpecialPower SharedPausedPower
  SharedSyncedTimer = Yes
  ReloadTime = 3000
End
SpecialPower LocalPausedPower
  ReloadTime = 3000
End
SpecialPower LocalPower
  ReloadTime = 3000
End
SpecialPower SharedSciencePower
  SharedSyncedTimer = Yes
  ReloadTime = 3000
  RequiredScience = SHARED_SCIENCE
End
Object ParticleUplinkCannon_OrbitalLaser
  KindOf = IMMOBILE
  Draw = W3DLaserDraw ModuleTag_Draw
    NumBeams = 12
    InnerBeamWidth = 0.6
    OuterBeamWidth = 26.0
  End
  ClientUpdate = LaserUpdate ModuleTag_Update
  End
End
Object SharedPausedTower
  KindOf = STRUCTURE IMMOBILE
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100
    InitialHealth = 100
  End
  Behavior = SpecialAbility ModuleTag_Power
    SpecialPowerTemplate = SharedPausedPower
    StartsPaused = Yes
  End
  Geometry = BOX
  GeometryMajorRadius = 10
  GeometryMinorRadius = 10
  GeometryHeight = 10
End
Object LocalPausedTower
  KindOf = STRUCTURE IMMOBILE
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100
    InitialHealth = 100
  End
  Behavior = SpecialAbility ModuleTag_Power
    SpecialPowerTemplate = LocalPausedPower
    StartsPaused = Yes
  End
  Geometry = BOX
  GeometryMajorRadius = 10
  GeometryMinorRadius = 10
  GeometryHeight = 10
End
Object SharedPausedCannon
  KindOf = STRUCTURE IMMOBILE
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100
    InitialHealth = 100
  End
  Behavior = SpecialAbility ModuleTag_Power
    SpecialPowerTemplate = SharedPausedPower
    StartsPaused = Yes
  End
  Behavior = ParticleUplinkCannonUpdate ModuleTag_Uplink
    SpecialPowerTemplate = SharedPausedPower
  End
  Geometry = BOX
  GeometryMajorRadius = 10
  GeometryMinorRadius = 10
  GeometryHeight = 10
End
Object SharedCannon
  KindOf = STRUCTURE IMMOBILE
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100
    InitialHealth = 100
  End
  Behavior = SpecialAbility ModuleTag_Power
    SpecialPowerTemplate = SharedPower
    UpdateModuleStartsAttack = Yes
  End
  Behavior = ParticleUplinkCannonUpdate ModuleTag_Uplink
    SpecialPowerTemplate = SharedPower
    ParticleBeamLaserName = ParticleUplinkCannon_OrbitalLaser
  End
  Geometry = BOX
  GeometryMajorRadius = 10
  GeometryMinorRadius = 10
  GeometryHeight = 10
End
Object PoweredCannon
  KindOf = STRUCTURE IMMOBILE POWERED
  EnergyProduction = -5
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100
    InitialHealth = 100
  End
  Behavior = SpecialAbility ModuleTag_Power
    SpecialPowerTemplate = LocalPower
  End
  Geometry = BOX
  GeometryMajorRadius = 10
  GeometryMinorRadius = 10
  GeometryHeight = 10
End
Object PoweredTower
  KindOf = STRUCTURE IMMOBILE POWERED
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100
    InitialHealth = 100
  End
  Behavior = SpecialAbility ModuleTag_Power
    SpecialPowerTemplate = LocalPower
  End
  Geometry = BOX
  GeometryMajorRadius = 10
  GeometryMinorRadius = 10
  GeometryHeight = 10
End
Object ScienceTower
  KindOf = STRUCTURE IMMOBILE
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100
    InitialHealth = 100
  End
  Behavior = SpecialAbility ModuleTag_Power
    SpecialPowerTemplate = SharedSciencePower
  End
  Geometry = BOX
  GeometryMajorRadius = 10
  GeometryMinorRadius = 10
  GeometryHeight = 10
End
";

/// A three-player game with no build lists or map objects.
fn with_game<F>(f: F)
where
    F: for<'a> FnOnce(&mut ObjectList, &mut NewObjectContext<'a>, usize, usize),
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
    let human = players
        .players
        .iter()
        .position(|p| p.player_type == iron_dunes_logic::player::PlayerType::Human)
        .expect("a human player");
    let computer = players
        .players
        .iter()
        .position(|p| p.ai.is_some())
        .expect("a computer player");
    let mut list = ObjectList::default();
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
        terrain: None,
        art: None,
    };
    pathfind::new_map(&mut list, &ctx);
    new_map(&mut list, &mut ctx).unwrap();
    f(&mut list, &mut ctx, human, computer);
}

fn template(ctx: &NewObjectContext<'_>, name: &[u8]) -> usize {
    ctx.things.find_index(name).expect("a template")
}

fn spawn(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    name: &[u8],
    team: usize,
    status: u128,
) -> usize {
    new_object(list, ctx, template(ctx, name), Some(team), status).unwrap()
}

fn timer(list: &ObjectList, object: usize) -> &SpecialPowerTimer {
    list.objects[object]
        .modules
        .iter()
        .find_map(|m| match &m.state {
            ModuleState::SpecialPower(timer) => Some(timer),
            _ => None,
        })
        .expect("a SpecialPowerModule")
}

fn uplink_status(list: &ObjectList, object: usize) -> UplinkStatus {
    list.objects[object]
        .modules
        .iter()
        .find_map(|m| match &m.state {
            ModuleState::Uplink(uplink) => Some(uplink.status),
            _ => None,
        })
        .expect("a ParticleUplinkCannonUpdate")
}

/// The player's shared ready frame for the power, if it has been started.
fn player_ready_frame(ctx: &NewObjectContext<'_>, player: usize, power: &[u8]) -> Option<u32> {
    ctx.players.players[player]
        .special_power_ready_timers
        .iter()
        .find_map(|(name, frame)| (name == power).then_some(*frame))
}

fn name_parameter(name: &[u8]) -> Parameter {
    Parameter {
        parameter_type: 0,
        initialized: true,
        int: 0,
        real: 0.0,
        string: name.to_vec(),
        coord: [0.0; 3],
        object_status: 0,
    }
}

fn script(conditions: Vec<Condition>, actions: Vec<ScriptAction>) -> Script {
    Script {
        name: b"Grant".to_vec(),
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
        or_conditions: vec![conditions],
        actions,
        false_actions: Vec::new(),
    }
}

/// A one-shot unconditional script, with the object known by `name` so a
/// named action finds it.
fn install_script(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    object: usize,
    name: &[u8],
    actions: Vec<ScriptAction>,
) {
    list.objects[object].name = name.to_vec();
    let scripts = ScriptList {
        scripts: vec![script(
            vec![Condition {
                condition_type: condition::CONDITION_TRUE,
                parameters: Vec::new(),
            }],
            actions,
        )],
        groups: Vec::new(),
    };
    list.scripts = Some(iron_dunes_logic::script_engine::new_map(
        &*ctx.teams,
        &mut *ctx.name_keys,
        &mut *ctx.random,
        &[None, Some(&scripts)],
    ));
}

fn int_parameter(value: i32) -> Parameter {
    Parameter {
        int: value,
        ..name_parameter(b"")
    }
}

#[test]
fn shared_starts_paused_creation_starts_the_player_frame_now() {
    with_game(|list, ctx, human, _| {
        ctx.frame = 7;
        let team = ctx.players.players[human].default_team.unwrap();
        // `pauseCountdown(TRUE)` calls `getPercentReady`, whose shared
        // `isReady` starts the player's ready frame at the current frame.
        let object = spawn(list, ctx, b"SharedPausedTower", team, 0);
        let timer = timer(list, object);
        assert_eq!(timer.available_on_frame, 0);
        assert_eq!(timer.paused_count, 1);
        assert_eq!(timer.paused_on_frame, 7);
        assert_eq!(timer.paused_percent, 1.0);
        assert_eq!(
            player_ready_frame(ctx, human, b"SharedPausedPower"),
            Some(7)
        );
    });
}

#[test]
fn unpausing_a_shared_starts_paused_power_before_a_query_keeps_its_creation_frame() {
    with_game(|list, ctx, human, _| {
        ctx.frame = 7;
        let team = ctx.players.players[human].default_team.unwrap();
        let object = spawn(list, ctx, b"SharedPausedCannon", team, 0);
        assert_eq!(
            player_ready_frame(ctx, human, b"SharedPausedPower"),
            Some(7)
        );

        // The script unpauses before the cannon's first ready query, in
        // the same frame. The player frame the constructor started stays.
        assert_eq!(timer(list, object).paused_count, 1);
        ctx.frame = 20;
        install_script(
            list,
            ctx,
            object,
            b"Tower",
            vec![ScriptAction {
                action_type: action::NAMED_START_SPECIAL_POWER_COUNTDOWN,
                parameters: vec![
                    name_parameter(b"Tower"),
                    name_parameter(b"SharedPausedPower"),
                ],
            }],
        );
        update_objects(list, ctx).unwrap();

        let timer = timer(list, object);
        assert_eq!(timer.paused_count, 0);
        assert_eq!(timer.paused_on_frame, 7);
        assert_eq!(timer.available_on_frame, 13);
        assert_eq!(
            player_ready_frame(ctx, human, b"SharedPausedPower"),
            Some(7)
        );
        assert_eq!(uplink_status(list, object), UplinkStatus::ReadyToFire);
    });
}

#[test]
fn a_script_set_ready_frame_keeps_a_shared_paused_power_s_creation_player_frame() {
    with_game(|list, ctx, human, _| {
        ctx.frame = 7;
        let team = ctx.players.players[human].default_team.unwrap();
        let object = spawn(list, ctx, b"SharedPausedCannon", team, 0);
        assert_eq!(
            player_ready_frame(ctx, human, b"SharedPausedPower"),
            Some(7)
        );

        // `setReadyFrame` changes only the module's local frame; a shared
        // power keeps reading the player frame the constructor started.
        ctx.frame = 20;
        install_script(
            list,
            ctx,
            object,
            b"Tower",
            vec![ScriptAction {
                action_type: action::NAMED_SET_SPECIAL_POWER_COUNTDOWN,
                parameters: vec![
                    name_parameter(b"Tower"),
                    name_parameter(b"SharedPausedPower"),
                    int_parameter(10),
                ],
            }],
        );
        update_objects(list, ctx).unwrap();

        let timer = timer(list, object);
        assert_eq!(timer.paused_count, 1);
        assert_eq!(timer.paused_on_frame, 20);
        assert_eq!(timer.available_on_frame, 20 + 10 * 30);
        assert_eq!(
            player_ready_frame(ctx, human, b"SharedPausedPower"),
            Some(7)
        );
        assert_eq!(uplink_status(list, object), UplinkStatus::ReadyToFire);
    });
}

#[test]
fn a_shared_starts_paused_power_under_construction_still_starts_the_player_frame() {
    with_game(|list, ctx, human, _| {
        ctx.frame = 7;
        let team = ctx.players.players[human].default_team.unwrap();
        let shared = spawn(
            list,
            ctx,
            b"SharedPausedTower",
            team,
            OBJECT_STATUS_UNDER_CONSTRUCTION,
        );
        let local = spawn(
            list,
            ctx,
            b"LocalPausedTower",
            team,
            OBJECT_STATUS_UNDER_CONSTRUCTION,
        );
        let shared = timer(list, shared);
        let local = timer(list, local);
        assert_eq!(shared.available_on_frame, local.available_on_frame);
        assert_eq!(shared.paused_count, local.paused_count);
        assert_eq!(shared.paused_on_frame, local.paused_on_frame);
        assert_eq!(shared.paused_percent, local.paused_percent);
        // A local power never touches the player's shared timers.
        assert_eq!(
            player_ready_frame(ctx, human, b"SharedPausedPower"),
            Some(7)
        );
        assert_eq!(player_ready_frame(ctx, human, b"LocalPausedPower"), None);
    });
}

#[test]
fn one_shared_power_use_recharges_every_module_on_the_player_frame() {
    with_game(|list, ctx, human, _| {
        ctx.frame = 1;
        let team = ctx.players.players[human].default_team.unwrap();
        let first = spawn(list, ctx, b"SharedCannon", team, 0);
        let second = spawn(list, ctx, b"SharedCannon", team, 0);
        // Both cannons start by finding the one shared ready frame. A
        // newly made object's modules wake at the next frame, not this one.
        update_objects(list, ctx).unwrap();
        assert_eq!(uplink_status(list, first), UplinkStatus::ReadyToFire);
        assert_eq!(uplink_status(list, second), UplinkStatus::ReadyToFire);
        assert_eq!(player_ready_frame(ctx, human, b"SharedPower"), Some(1));
        let started = ctx.players.players[human]
            .special_power_ready_timers
            .iter()
            .filter(|(name, _)| name == b"SharedPower")
            .count();
        assert_eq!(started, 1);

        // One cannon fires: the single player timer recharges. Its beam is
        // real, so the zero-length firing lifecycle finishes before the
        // shared frame; a cannon without a beam stays born and packing
        // forever, as the original does.
        do_special_power(list, ctx, first, b"SharedPower").unwrap();
        assert_eq!(ctx.frame, 2);
        assert_eq!(player_ready_frame(ctx, human, b"SharedPower"), Some(92));
        update_objects(list, ctx).unwrap();
        assert_eq!(uplink_status(list, first), UplinkStatus::Packing);
        assert_eq!(uplink_status(list, second), UplinkStatus::Packing);

        // Neither becomes ready before the shared frame; both do at it.
        while ctx.frame < 92 {
            update_objects(list, ctx).unwrap();
        }
        update_objects(list, ctx).unwrap();
        assert_eq!(uplink_status(list, first), UplinkStatus::ReadyToFire);
        assert_eq!(uplink_status(list, second), UplinkStatus::ReadyToFire);
    });
}

#[test]
fn a_science_wake_makes_a_shared_power_ready_now() {
    with_game(|list, ctx, human, _| {
        let team = ctx.players.players[human].default_team.unwrap();
        let object = spawn(list, ctx, b"ScienceTower", team, 0);
        assert_eq!(player_ready_frame(ctx, human, b"SharedSciencePower"), None);
        assert_eq!(timer(list, object).available_on_frame, 0);

        ctx.frame = 20;
        let scripts = ScriptList {
            scripts: vec![script(
                vec![Condition {
                    condition_type: condition::CONDITION_TRUE,
                    parameters: Vec::new(),
                }],
                vec![ScriptAction {
                    action_type: action::PLAYER_GRANT_SCIENCE,
                    parameters: vec![name_parameter(b"Human"), name_parameter(b"SHARED_SCIENCE")],
                }],
            )],
            groups: Vec::new(),
        };
        list.scripts = Some(iron_dunes_logic::script_engine::new_map(
            &*ctx.teams,
            &mut *ctx.name_keys,
            &mut *ctx.random,
            &[None, Some(&scripts)],
        ));
        update_objects(list, ctx).unwrap();

        let science = ctx.name_keys.name_to_key(b"SHARED_SCIENCE");
        assert!(ctx.players.players[human].has_science(science));
        // `addScience` calls `onSpecialPowerCreation` and then
        // `setReadyFrame(now)`: the shared power is ready now.
        assert_eq!(
            player_ready_frame(ctx, human, b"SharedSciencePower"),
            Some(20)
        );
        assert_eq!(timer(list, object).available_on_frame, 20);
        assert_eq!(timer(list, object).paused_on_frame, 20);
    });
}

/// `DISABLED_UNDERPOWERED`.
const DISABLED_UNDERPOWERED: u32 = 1 << 6;

#[test]
fn a_brownout_a_new_object_brings_does_not_pause_its_own_powers() {
    with_game(|list, ctx, human, _| {
        ctx.frame = 10;
        let team = ctx.players.players[human].default_team.unwrap();
        // A powered tower with no consumption of its own: no brownout yet.
        let tower = spawn(list, ctx, b"PoweredTower", team, 0);
        assert_eq!(list.objects[tower].disabled_mask, 0);
        assert_eq!(timer(list, tower).paused_count, 0);
        // The cannon's consumption, added as Object::Object joins its team
        // before any module is made, browns the player out. The tower's
        // made powers pause; the cannon is disabled with no module to
        // pause, so its SpecialPowerModule starts unpaused
        // (ea-Object.cpp:321, ea-SpecialPowerModule.cpp:100-107).
        let cannon = spawn(list, ctx, b"PoweredCannon", team, 0);
        assert_eq!(list.objects[tower].disabled_mask, DISABLED_UNDERPOWERED);
        assert_eq!(timer(list, tower).paused_count, 1);
        assert_eq!(list.objects[cannon].disabled_mask, DISABLED_UNDERPOWERED);
        assert_eq!(timer(list, cannon).paused_count, 0);
        assert_eq!(timer(list, cannon).available_on_frame, 100);
        // Power returning unpauses only what was paused: the cannon's
        // ready frame does not move (MD_CHI05_Intro's particle cannons).
        ctx.frame = 400;
        iron_dunes_logic::energy::adjust_power(list, ctx, human, 5, true);
        assert_eq!(list.objects[cannon].disabled_mask, 0);
        assert_eq!(timer(list, cannon).paused_count, 0);
        assert_eq!(timer(list, cannon).available_on_frame, 100);
        assert_eq!(timer(list, tower).paused_count, 0);
        assert_eq!(timer(list, tower).available_on_frame, 100 + 390);
    });
}
