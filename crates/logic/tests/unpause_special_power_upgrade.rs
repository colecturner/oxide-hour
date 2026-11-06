// `UnpauseSpecialPowerUpgrade`'s `upgradeImplementation`, through a real
// object upgrade that `GrantUpgradeCreate` grants on build complete: every
// module of the named special power unpauses, and only the last unpause
// shifts its ready frame by the time it spent paused.
use iron_dunes_core::dict::{Dict, DictValue};
use iron_dunes_core::random::Random;
use iron_dunes_data::GameData;
use iron_dunes_formats::ini::LoadType;
use iron_dunes_logic::body::BodyGlobals;
use iron_dunes_logic::destroy::destroy_object;
use iron_dunes_logic::frame::update_objects;
use iron_dunes_logic::minefield::MinefieldGlobals;
use iron_dunes_logic::module::ModuleState;
use iron_dunes_logic::object::{new_object, NewObjectContext, ObjectList};
use iron_dunes_logic::pathfind;
use iron_dunes_logic::player::{NewGameContext, PlayerList};
use iron_dunes_logic::special_power::SpecialPowerTimer;
use iron_dunes_logic::team::TeamFactory;
use iron_dunes_logic::upgrade::on_build_complete;
use iron_dunes_map::script::{Condition, Parameter, Script, ScriptAction, ScriptList};
use iron_dunes_map::script_templates::{action, condition};
use iron_dunes_map::sides::{SidesInfo, SidesList};

const OBJECTS: &str = "\
PlayerTemplate FactionAmerica
  Side = America
  PlayableSide = Yes
End
; 3333 ms is 100 logic frames at 30 Hz; 3000 ms is 90 frames.
SpecialPower PausedPower
  ReloadTime = 3333
End
SpecialPower OtherPower
  ReloadTime = 3333
End
Upgrade UnpausePaused
  Type = OBJECT
End
Upgrade UnpauseOther
  Type = OBJECT
End
Upgrade UnpauseUnknown
  Type = OBJECT
End
Upgrade UnpauseMissing
  Type = OBJECT
End
Object TwoPowerTower
  KindOf = STRUCTURE IMMOBILE
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100
    InitialHealth = 100
  End
  Behavior = SpecialAbility ModuleTag_First
    SpecialPowerTemplate = PausedPower
    StartsPaused = Yes
  End
  Behavior = SpecialAbility ModuleTag_Second
    SpecialPowerTemplate = PausedPower
    StartsPaused = Yes
  End
  Behavior = SpecialAbility ModuleTag_AlreadyRunning
    SpecialPowerTemplate = PausedPower
  End
  Behavior = GrantUpgradeCreate ModuleTag_Grant
    UpgradeToGrant = UnpausePaused
  End
  Behavior = UnpauseSpecialPowerUpgrade ModuleTag_Unpause
    TriggeredBy = UnpausePaused
    SpecialPowerTemplate = PausedPower
  End
  Geometry = BOX
  GeometryMajorRadius = 10
  GeometryMinorRadius = 10
  GeometryHeight = 10
End
Object OtherPowerTower
  KindOf = STRUCTURE IMMOBILE
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100
    InitialHealth = 100
  End
  Behavior = SpecialAbility ModuleTag_Power
    SpecialPowerTemplate = OtherPower
    StartsPaused = Yes
  End
  Behavior = GrantUpgradeCreate ModuleTag_Grant
    UpgradeToGrant = UnpauseOther
  End
  Behavior = UnpauseSpecialPowerUpgrade ModuleTag_Unpause
    TriggeredBy = UnpauseOther
    SpecialPowerTemplate = PausedPower
  End
  Geometry = BOX
  GeometryMajorRadius = 10
  GeometryMinorRadius = 10
  GeometryHeight = 10
End
Object UnknownPowerTower
  KindOf = STRUCTURE IMMOBILE
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100
    InitialHealth = 100
  End
  Behavior = SpecialAbility ModuleTag_Power
    SpecialPowerTemplate = PausedPower
    StartsPaused = Yes
  End
  Behavior = GrantUpgradeCreate ModuleTag_Grant
    UpgradeToGrant = UnpauseUnknown
  End
  Behavior = UnpauseSpecialPowerUpgrade ModuleTag_Unpause
    TriggeredBy = UnpauseUnknown
    SpecialPowerTemplate = NoSuchPower
  End
  Geometry = BOX
  GeometryMajorRadius = 10
  GeometryMinorRadius = 10
  GeometryHeight = 10
End
Object MissingPowerTower
  KindOf = STRUCTURE IMMOBILE
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100
    InitialHealth = 100
  End
  Behavior = SpecialAbility ModuleTag_Power
    SpecialPowerTemplate = PausedPower
    StartsPaused = Yes
  End
  Behavior = GrantUpgradeCreate ModuleTag_Grant
    UpgradeToGrant = UnpauseMissing
  End
  Behavior = UnpauseSpecialPowerUpgrade ModuleTag_Unpause
    TriggeredBy = UnpauseMissing
  End
  Geometry = BOX
  GeometryMajorRadius = 10
  GeometryMinorRadius = 10
  GeometryHeight = 10
End
";

fn with_game<F>(f: F)
where
    F: for<'a> FnOnce(&mut ObjectList, &mut NewObjectContext<'a>),
{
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
        terrain: None,
        art: None,
    };
    pathfind::new_map(&mut list, &ctx);
    f(&mut list, &mut ctx);
}

fn template(ctx: &NewObjectContext<'_>, name: &[u8]) -> usize {
    ctx.things.find_index(name).expect("a template")
}

fn spawn(list: &mut ObjectList, ctx: &mut NewObjectContext<'_>, name: &[u8], team: usize) -> usize {
    new_object(list, ctx, template(ctx, name), Some(team), 0).unwrap()
}

fn timers(list: &ObjectList, object: usize) -> Vec<&SpecialPowerTimer> {
    list.objects[object]
        .modules
        .iter()
        .filter_map(|module| match &module.state {
            ModuleState::SpecialPower(timer) => Some(timer),
            _ => None,
        })
        .collect()
}

/// `SpecialPowerModule::getPercentReady` for a local power, from the
/// timer's public fields: the real method is private to `special_power.rs`.
fn percent_ready(timer: &SpecialPowerTimer, reload_time: u32, now: u32) -> f32 {
    if timer.paused_count > 0 && timer.paused_percent == 1.0 {
        return 0.99999;
    }
    if timer.paused_count == 0 && now >= timer.available_on_frame {
        return 1.0;
    }
    if timer.paused_count > 0 {
        return timer.paused_percent;
    }
    let left = timer.available_on_frame.wrapping_sub(now);
    1.0 - left as f32 / reload_time as f32
}

fn upgrade_executed(
    list: &ObjectList,
    ctx: &NewObjectContext<'_>,
    object: usize,
    tag: &[u8],
) -> bool {
    let template = &ctx.things.templates[list.objects[object].template];
    let module = list.objects[object]
        .modules
        .iter()
        .position(|module| {
            matches!(module.kind, iron_dunes_logic::module::ModuleKind::Behavior(i)
                if template.behavior_modules[i].tag == tag)
        })
        .unwrap_or_else(|| panic!("a {} module", String::from_utf8_lossy(tag)));
    list.objects[object].modules[module]
        .upgrade
        .as_ref()
        .unwrap_or_else(|| panic!("an upgrade mux on {}", String::from_utf8_lossy(tag)))
        .executed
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

fn int_parameter(value: i32) -> Parameter {
    Parameter {
        int: value,
        ..name_parameter(b"")
    }
}

/// A one-shot `SKIRMISH_SPECIAL_POWER_READY` script that sets `Ready` when
/// the named player's power is ready, as the control bar and scripts ask.
fn install_ready_script(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    object: usize,
    player: &[u8],
    power: &[u8],
) {
    list.objects[object].name = b"Tower".to_vec();
    let scripts = ScriptList {
        scripts: vec![Script {
            name: b"Ready".to_vec(),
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
                condition_type: condition::SKIRMISH_SPECIAL_POWER_READY,
                parameters: vec![name_parameter(player), name_parameter(power)],
            }]],
            actions: vec![ScriptAction {
                action_type: action::SET_FLAG,
                parameters: vec![name_parameter(b"Ready"), int_parameter(1)],
            }],
            false_actions: Vec::new(),
        }],
        groups: Vec::new(),
    };
    list.scripts = Some(iron_dunes_logic::script_engine::new_map(
        &*ctx.teams,
        &mut *ctx.name_keys,
        &mut *ctx.random,
        &[None, Some(&scripts)],
    ));
}

#[test]
fn every_matching_special_power_unpauses_and_the_last_unpause_shifts_its_ready_frame() {
    with_game(|list, ctx| {
        let team = ctx.players.players[1].default_team.unwrap();
        let object = spawn(list, ctx, b"TwoPowerTower", team);
        {
            let timers = timers(list, object);
            assert_eq!(timers.len(), 3);
            for timer in &timers[..2] {
                assert_eq!(timer.power, b"PausedPower");
                assert_eq!(timer.available_on_frame, 100);
                assert_eq!(timer.paused_count, 1);
                assert_eq!(timer.paused_on_frame, 0);
                assert_eq!(timer.paused_percent, 0.0);
            }
            // The third module was never paused, so it keeps its own
            // 100-frame recharge.
            assert_eq!(timers[2].paused_count, 0);
            assert_eq!(timers[2].available_on_frame, 100);

            // A timer paused at creation records the percent it had then
            // (0.0, with a full 100-frame recharge ahead), and retail
            // returns that recorded value while it stays paused.
            assert_eq!(percent_ready(timers[0], 100, 50), 0.0);
        }

        // Building the tower at frame 50 grants the object upgrade and runs
        // its unpause module. The paused modules have spent 50 frames
        // paused, so their ready frames move from 100 to 150; the already
        // running third module does not move.
        ctx.frame = 50;
        on_build_complete(list, object, ctx).unwrap();
        assert!(upgrade_executed(list, ctx, object, b"ModuleTag_Unpause"));
        let timers = timers(list, object);
        for timer in &timers[..2] {
            assert_eq!(timer.paused_count, 0);
            assert_eq!(timer.available_on_frame, 150);
            assert_eq!(timer.paused_on_frame, 0);
        }
        assert_eq!(timers[2].paused_count, 0);
        assert_eq!(timers[2].available_on_frame, 100);

        // At frame 149 the power is one frame short; at 150 it is exactly
        // ready.
        assert!(percent_ready(timers[0], 100, 149) < 1.0);
        assert_eq!(percent_ready(timers[0], 100, 150), 1.0);

        // The real `SKIRMISH_SPECIAL_POWER_READY` query asks the module's
        // percent-ready: not ready at 149, ready at 150.
        install_ready_script(list, ctx, object, b"Player_1", b"PausedPower");
        ctx.frame = 149;
        update_objects(list, ctx).unwrap();
        assert_ne!(list.scripts.as_ref().unwrap().flag(b"Ready"), Some(true));
        ctx.frame = 150;
        update_objects(list, ctx).unwrap();
        assert_eq!(list.scripts.as_ref().unwrap().flag(b"Ready"), Some(true));
    });
}

#[test]
fn another_power_and_unknown_or_missing_power_names_leave_the_timer_paused() {
    with_game(|list, ctx| {
        let team = ctx.players.players[1].default_team.unwrap();
        let other = spawn(list, ctx, b"OtherPowerTower", team);
        let unknown = spawn(list, ctx, b"UnknownPowerTower", team);
        let missing = spawn(list, ctx, b"MissingPowerTower", team);
        assert!(ctx.special_powers.find(b"NoSuchPower").is_none());

        ctx.frame = 50;
        for object in [other, unknown, missing] {
            on_build_complete(list, object, ctx).unwrap();
            assert!(upgrade_executed(list, ctx, object, b"ModuleTag_Unpause"));
        }

        for object in [other, unknown, missing] {
            let timers = timers(list, object);
            assert_eq!(timers.len(), 1);
            assert_eq!(timers[0].paused_count, 1);
            assert_eq!(timers[0].available_on_frame, 100);
            assert_eq!(timers[0].paused_on_frame, 0);
            assert_eq!(timers[0].paused_percent, 0.0);
        }
        assert_eq!(timers(list, other)[0].power, b"OtherPower");
        assert_eq!(timers(list, unknown)[0].power, b"PausedPower");
        assert_eq!(timers(list, missing)[0].power, b"PausedPower");
    });
}

#[test]
fn the_upgrades_on_delete_path_does_not_pause_the_power_again() {
    with_game(|list, ctx| {
        let team = ctx.players.players[1].default_team.unwrap();
        let object = spawn(list, ctx, b"TwoPowerTower", team);
        ctx.frame = 50;
        on_build_complete(list, object, ctx).unwrap();

        // `UnpauseSpecialPowerUpgrade` inherits `UpgradeModule`'s empty
        // `onDelete`; deleting the object must not pause its powers again.
        destroy_object(list, ctx, object).unwrap();
        let timers = timers(list, object);
        for timer in &timers[..2] {
            assert_eq!(timer.paused_count, 0);
            assert_eq!(timer.available_on_frame, 150);
        }
        assert_eq!(timers[2].paused_count, 0);
        assert_eq!(timers[2].available_on_frame, 100);
    });
}
