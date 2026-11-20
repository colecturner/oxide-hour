// `MissileLauncherBuildingUpdate::initiateIntentToDoSpecialPower` and
// `BaikonurLaunchPower::doSpecialPowerAtLocation`: firing a missile
// launcher's power closes its door after the wait, and a Baikonur location
// order makes its detonation object at the target on the source's team.
// The values are retail's: `DoorOpenTime = 8000`, `DoorWaitOpenTime =
// 2000`, `DoorCloseTime = 8000` and `ReloadTime = 360000` ms for the
// neutron missile (`Data\INI\Object\factionbuilding.ini`,
// `Data\INI\SpecialPower.ini`).
use oxide_hour_core::dict::{Dict, DictValue};
use oxide_hour_core::name_key::NameKeyGenerator;
use oxide_hour_core::random::Random;
use oxide_hour_data::GameData;
use oxide_hour_formats::ini::{engine_ini_crc, LoadType};
use oxide_hour_formats::vfs::FileSystem;
use oxide_hour_logic::art::condition_bit;
use oxide_hour_logic::body::BodyGlobals;
use oxide_hour_logic::destroy::{destroy_object, process_destroy_list};
use oxide_hour_logic::frame::update_objects;
use oxide_hour_logic::minefield::MinefieldGlobals;
use oxide_hour_logic::module::ModuleState;
use oxide_hour_logic::object::{new_object, set_position, NewObjectContext, ObjectList};
use oxide_hour_logic::player::{NewGameContext, PlayerList};
use oxide_hour_logic::special_power::{
    do_special_power_at_location, do_special_power_at_object, DoorState, MissileLauncherState,
    SpecialPowerTimer,
};
use oxide_hour_logic::team::TeamFactory;
use oxide_hour_logic::terrain::Terrain;
use oxide_hour_map::height_map::WorldHeightMap;
use oxide_hour_map::sides::{SidesInfo, SidesList};
use std::path::Path;

const OBJECTS: &str = "\
PlayerTemplate FactionAmerica
  Side = America
  PlayableSide = Yes
End
SpecialPower SuperweaponNeutronMissile
  Enum = SPECIAL_NEUTRON_MISSILE
  ReloadTime = 360000
End
SpecialPower SuperweaponLaunchBaikonurRocket
  Enum = SPECIAL_LAUNCH_BAIKONUR_ROCKET
  ReloadTime = 1000
End
ObjectCreationList SUPERWEAPON_Nothing
End
FXList FX_DoorLaunch
End
Object ChinaNuclearMissileLauncher
  KindOf = STRUCTURE IMMOBILE
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100
    InitialHealth = 100
  End
  Behavior = OCLSpecialPower ModuleTag_Power
    SpecialPowerTemplate = SuperweaponNeutronMissile
    OCL = SUPERWEAPON_Nothing
    CreateLocation = CREATE_AT_LOCATION
  End
  Behavior = MissileLauncherBuildingUpdate ModuleTag_Door
    SpecialPowerTemplate = SuperweaponNeutronMissile
    DoorOpenTime = 8000
    DoorWaitOpenTime = 2000
    DoorCloseTime = 8000
    DoorWaitingToCloseFX = FX_DoorLaunch
    DoorOpenIdleAudio = BuildingNeutronMissileHiss
  End
  Geometry = BOX
  GeometryMajorRadius = 10
  GeometryMinorRadius = 10
  GeometryHeight = 10
End
Object ChinaNuclearMissileLauncherPaused
  KindOf = STRUCTURE IMMOBILE
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100
    InitialHealth = 100
  End
  Behavior = OCLSpecialPower ModuleTag_Power
    SpecialPowerTemplate = SuperweaponNeutronMissile
    OCL = SUPERWEAPON_Nothing
    CreateLocation = CREATE_AT_LOCATION
    StartsPaused = Yes
  End
  Behavior = MissileLauncherBuildingUpdate ModuleTag_Door
    SpecialPowerTemplate = SuperweaponNeutronMissile
    DoorOpenTime = 8000
    DoorWaitOpenTime = 2000
    DoorCloseTime = 8000
  End
  Geometry = BOX
  GeometryMajorRadius = 10
  GeometryMinorRadius = 10
  GeometryHeight = 10
End
Object PlainPad
  KindOf = STRUCTURE IMMOBILE
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100
    InitialHealth = 100
  End
  Behavior = OCLSpecialPower ModuleTag_Power
    SpecialPowerTemplate = SuperweaponNeutronMissile
    OCL = SUPERWEAPON_Nothing
    CreateLocation = CREATE_AT_LOCATION
  End
  Geometry = BOX
  GeometryMajorRadius = 10
  GeometryMinorRadius = 10
  GeometryHeight = 10
End
Object LauncherForOtherPower
  KindOf = STRUCTURE IMMOBILE
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100
    InitialHealth = 100
  End
  Behavior = OCLSpecialPower ModuleTag_Power
    SpecialPowerTemplate = SuperweaponLaunchBaikonurRocket
    OCL = SUPERWEAPON_Nothing
    CreateLocation = CREATE_AT_LOCATION
  End
  Behavior = MissileLauncherBuildingUpdate ModuleTag_Door
    SpecialPowerTemplate = SuperweaponNeutronMissile
    DoorOpenTime = 8000
    DoorWaitOpenTime = 2000
    DoorCloseTime = 8000
  End
  Geometry = BOX
  GeometryMajorRadius = 10
  GeometryMinorRadius = 10
  GeometryHeight = 10
End
Object RocketPad
  KindOf = STRUCTURE IMMOBILE
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100
    InitialHealth = 100
  End
  Behavior = BaikonurLaunchPower ModuleTag_Launch
    SpecialPowerTemplate = SuperweaponLaunchBaikonurRocket
    DetonationObject = RocketDetonation
  End
  Geometry = BOX
  GeometryMajorRadius = 10
  GeometryMinorRadius = 10
  GeometryHeight = 10
End
Object RocketPadNoDetonation
  KindOf = STRUCTURE IMMOBILE
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100
    InitialHealth = 100
  End
  Behavior = BaikonurLaunchPower ModuleTag_Launch
    SpecialPowerTemplate = SuperweaponLaunchBaikonurRocket
    DetonationObject = NoSuchDetonation
  End
  Geometry = BOX
  GeometryMajorRadius = 10
  GeometryMinorRadius = 10
  GeometryHeight = 10
End
Object RocketDetonation
  KindOf = STRUCTURE IMMOBILE
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100
    InitialHealth = 100
  End
  Geometry = BOX
  GeometryMajorRadius = 10
  GeometryMinorRadius = 10
  GeometryHeight = 10
End
Object TargetDummy
  KindOf = STRUCTURE IMMOBILE
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100
    InitialHealth = 100
  End
  Geometry = BOX
  GeometryMajorRadius = 10
  GeometryMinorRadius = 10
  GeometryHeight = 10
End
";

/// `DoorWaitOpenTime` and `DoorCloseTime` in frames.
const DOOR_WAIT_FRAMES: u32 = 60;
const DOOR_CLOSING_FRAMES: u32 = 240;
/// The neutron missile's 360000 ms reload, in frames.
const NEUTRON_RELOAD_FRAMES: u32 = 10_800;
/// The Baikonur power's 1000 ms reload, in frames.
const BAIKONUR_RELOAD_FRAMES: u32 = 30;

/// A second team owned by the human player. `validate_sides` makes the
/// default `teamHuman` singleton; this one is not, so the port's team
/// factory makes a distinct instance. Spawning the source on it makes a
/// detonation that fell back to the player's default team observable.
fn add_second_human_team(sides: &mut SidesList, keys: &mut NameKeyGenerator) {
    let mut team = Dict::default();
    let mut set = |key: &[u8], value| team.set(keys.name_to_key(key), value);
    set(
        b"teamName",
        DictValue::AsciiString(b"TeamHumanSecond".to_vec()),
    );
    set(b"teamOwner", DictValue::AsciiString(b"Human".to_vec()));
    sides.teams.push(team);
}

fn with_game<F>(f: F)
where
    F: for<'a> FnOnce(&mut ObjectList, &mut NewObjectContext<'a>, usize),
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
    add_second_human_team(&mut sides, &mut keys);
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
        .position(|p| p.player_type == oxide_hour_logic::player::PlayerType::Human)
        .expect("a human player");
    let height_map = WorldHeightMap {
        width: 41,
        height: 41,
        data: vec![0; 41 * 41],
        boundaries: vec![(20, 20)],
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
    oxide_hour_logic::pathfind::new_map(&mut list, &ctx);
    f(&mut list, &mut ctx, human);
}

/// Opt-in: `OXIDE_HOUR_INSTALL=<Zero Hour dir>`
/// [`OXIDE_HOUR_BASE_INSTALL=<Generals dir>`]. The engine's startup INIs,
/// as the headless gate loads them, so the stock objects can be made.
fn with_stock_installation<F>(f: F) -> std::io::Result<()>
where
    F: for<'a> FnOnce(&mut ObjectList, &mut NewObjectContext<'a>, usize),
{
    let Some(game) = oxide_hour_core::env::var_os("OXIDE_HOUR_INSTALL") else {
        eprintln!("skipped: set OXIDE_HOUR_INSTALL to a Zero Hour 1.04 directory");
        return Ok(());
    };
    let base = oxide_hour_core::env::var_os("OXIDE_HOUR_BASE_INSTALL");
    let mut fs = FileSystem::open(Path::new(&game), base.as_deref().map(Path::new))?;
    let mut data = GameData::default();
    for name in engine_ini_crc(&mut fs)?.files {
        if name.eq_ignore_ascii_case(b"Data\\INI\\Default\\Upgrade.ini") {
            data.init_upgrade_center();
        }
        let mut bytes = Vec::new();
        assert!(
            fs.copy(&name, &mut bytes)?.is_some(),
            "missing {}",
            String::from_utf8_lossy(&name)
        );
        data.load_ini(&bytes, LoadType::Overwrite, None)
            .unwrap_or_else(|e| panic!("{}: {e:?}", String::from_utf8_lossy(&name)));
    }

    let mut keys = std::mem::take(&mut data.name_keys);
    let mut sides = SidesList::default();
    for (name, human) in [("", false), ("Human", true)] {
        let mut dict = Dict::default();
        let mut set = |key: &[u8], value| dict.set(keys.name_to_key(key), value);
        set(b"playerName", DictValue::AsciiString(name.into()));
        set(b"playerIsHuman", DictValue::Bool(human));
        set(
            b"playerFaction",
            DictValue::AsciiString("FactionChina".into()),
        );
        sides.sides.push(SidesInfo {
            dict,
            ..SidesInfo::default()
        });
    }
    add_second_human_team(&mut sides, &mut keys);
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
        .position(|p| p.player_type == oxide_hour_logic::player::PlayerType::Human)
        .expect("a human player");
    let height_map = WorldHeightMap {
        width: 401,
        height: 401,
        data: vec![0; 401 * 401],
        boundaries: vec![(400, 400)],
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
    oxide_hour_logic::pathfind::new_map(&mut list, &ctx);
    f(&mut list, &mut ctx, human);
    Ok(())
}

fn spawn_on_team(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    team: usize,
    name: &[u8],
    pos: [f32; 3],
) -> usize {
    let template = ctx.things.find_index(name).expect("a template");
    let object = new_object(list, ctx, template, Some(team), 0).unwrap();
    set_position(list, ctx, object, pos).unwrap();
    object
}

fn spawn_for(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    player: usize,
    name: &[u8],
    pos: [f32; 3],
) -> usize {
    let team = ctx.players.players[player].default_team.unwrap();
    spawn_on_team(list, ctx, team, name, pos)
}

/// The second, non-default team of the human player.
fn second_team(ctx: &mut NewObjectContext<'_>, player: usize) -> usize {
    let default = ctx.players.players[player].default_team;
    let (teams, name_keys) = (&mut ctx.teams, &mut ctx.name_keys);
    let team = teams
        .find_team(b"TeamHumanSecond", name_keys)
        .expect("the second human team");
    assert_ne!(Some(team), default, "the source team is not the default");
    team
}

fn template_name<'a>(list: &ObjectList, ctx: &'a NewObjectContext<'_>, object: usize) -> &'a [u8] {
    &ctx.things.templates[list.objects[object].template].name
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

fn timer_mut(list: &mut ObjectList, object: usize) -> &mut SpecialPowerTimer {
    list.objects[object]
        .modules
        .iter_mut()
        .find_map(|m| match &mut m.state {
            ModuleState::SpecialPower(timer) => Some(timer),
            _ => None,
        })
        .expect("a SpecialPowerModule")
}

/// The launcher's `DOOR_1_*` model conditions, which `switchToState`
/// clears and sets with each door state.
fn door_conditions(list: &ObjectList, object: usize) -> u128 {
    let all = [
        "DOOR_1_OPENING",
        "DOOR_1_WAITING_OPEN",
        "DOOR_1_WAITING_TO_CLOSE",
        "DOOR_1_CLOSING",
    ]
    .map(condition_bit)
    .iter()
    .fold(0, |a, b| a | b);
    list.objects[object].module_conditions & all
}

fn door(list: &ObjectList, object: usize) -> &MissileLauncherState {
    list.objects[object]
        .modules
        .iter()
        .find_map(|m| match &m.state {
            ModuleState::MissileLauncher(state) => Some(state),
            _ => None,
        })
        .expect("a MissileLauncherBuildingUpdate")
}

#[test]
fn a_fired_missile_launcher_waits_then_closes_its_open_door() {
    with_game(|list, ctx, player| {
        ctx.frame = 5;
        let pad = spawn_for(
            list,
            ctx,
            player,
            b"ChinaNuclearMissileLauncher",
            [100.0, 100.0, 0.0],
        );
        timer_mut(list, pad).available_on_frame = ctx.frame;
        // The update pops a ready power's closed door open.
        update_objects(list, ctx).unwrap();
        assert_eq!(door(list, pad).door_state, DoorState::Open);
        assert_eq!(
            door_conditions(list, pad),
            condition_bit("DOOR_1_WAITING_OPEN")
        );

        let fire_frame = ctx.frame;
        do_special_power_at_location(
            list,
            ctx,
            pad,
            b"SuperweaponNeutronMissile",
            [400.0, 400.0, 0.0],
        )
        .unwrap();
        let state = door(list, pad);
        assert_eq!(state.door_state, DoorState::WaitingToClose);
        assert_eq!(state.timeout_frame, fire_frame + DOOR_WAIT_FRAMES);
        assert_eq!(state.timeout_state, DoorState::Closing);
        // The neutron missile's first update finds its launch bone in the
        // waiting-to-close state's model, so the condition must be set.
        assert_eq!(
            door_conditions(list, pad),
            condition_bit("DOOR_1_WAITING_TO_CLOSE")
        );
        assert_eq!(
            timer(list, pad).available_on_frame,
            fire_frame + NEUTRON_RELOAD_FRAMES,
            "the power recharges after the trigger"
        );

        let mut closing_frame = None;
        for _ in 0..1000 {
            let now = ctx.frame;
            update_objects(list, ctx).unwrap();
            let state = door(list, pad);
            if state.door_state == DoorState::Closing && closing_frame.is_none() {
                closing_frame = Some(now);
                // `now > m_timeoutFrame`, so the wait ends one frame late.
                assert_eq!(now, fire_frame + DOOR_WAIT_FRAMES + 1);
                assert_eq!(state.timeout_frame, now + DOOR_CLOSING_FRAMES);
                assert_eq!(state.timeout_state, DoorState::Closed);
                assert_eq!(door_conditions(list, pad), condition_bit("DOOR_1_CLOSING"));
            }
            if state.door_state == DoorState::Closed {
                assert_eq!(door_conditions(list, pad), 0);
                let closing = closing_frame.expect("the door started closing");
                assert_eq!(now, closing + DOOR_CLOSING_FRAMES + 1);
                return;
            }
        }
        panic!("the door never closed");
    });
}

/// `switchToState`'s FX and idle sound, and `aboutToDoSpecialPower`'s
/// superweapon-launched EVA, reach the client as events.
#[test]
fn a_launcher_door_plays_its_fx_and_idle_sound_and_the_launch_tells_eva() {
    use oxide_hour_logic::fx_events::{FxCause, FxEvent, HeldSound};
    with_game(|list, ctx, player| {
        ctx.frame = 5;
        let pad = spawn_for(
            list,
            ctx,
            player,
            b"ChinaNuclearMissileLauncher",
            [100.0, 100.0, 0.0],
        );
        let id = list.objects[pad].id;
        timer_mut(list, pad).available_on_frame = ctx.frame;
        list.fx_events.clear();
        update_objects(list, ctx).unwrap();
        assert!(list.fx_events.iter().any(|e| matches!(e,
            FxEvent::HeldSoundStart { holder, slot: HeldSound::MissileLauncherOpenIdle, event, unless_playing: true, .. }
                if *holder == id && event.as_slice() == b"BuildingNeutronMissileHiss")));

        list.fx_events.clear();
        do_special_power_at_location(
            list,
            ctx,
            pad,
            b"SuperweaponNeutronMissile",
            [400.0, 400.0, 0.0],
        )
        .unwrap();
        let neutron = oxide_hour_data::special_power::SPECIAL_POWER_NAMES
            .iter()
            .position(|n| *n == "SPECIAL_NEUTRON_MISSILE")
            .unwrap();
        let events: Vec<_> = list.fx_events.iter().cloned().collect();
        assert!(events.iter().any(|e| matches!(e,
            FxEvent::SuperweaponLaunched { power_type, player: p, .. }
                if *power_type == neutron && *p == player)));
        assert!(events.iter().any(|e| matches!(
            e,
            FxEvent::Fx {
                cause: FxCause::MissileLauncherDoor,
                primary: None,
                ..
            }
        )));
        assert!(events.iter().any(|e| matches!(e,
            FxEvent::HeldSoundStop { holder, slot: HeldSound::MissileLauncherOpenIdle }
                if *holder == id)));
    });
}

#[test]
fn a_baikonur_location_order_makes_its_detonation_on_the_source_team() {
    with_game(|list, ctx, player| {
        ctx.frame = 100;
        let default_team = ctx.players.players[player].default_team;
        let team = second_team(ctx, player);
        let pad = spawn_on_team(list, ctx, team, b"RocketPad", [100.0, 100.0, 0.0]);
        let target = spawn_for(list, ctx, player, b"TargetDummy", [300.0, 300.0, 0.0]);
        assert_eq!(list.objects[pad].team, team);
        let before = list.objects.len();

        do_special_power_at_location(
            list,
            ctx,
            pad,
            b"SuperweaponLaunchBaikonurRocket",
            [500.0, 600.0, 0.0],
        )
        .unwrap();

        assert_eq!(list.objects.len(), before + 1);
        let detonation = (before..list.objects.len())
            .find(|&object| template_name(list, ctx, object) == b"RocketDetonation")
            .expect("the detonation object");
        assert_eq!(list.objects[detonation].team, team);
        assert_ne!(
            list.objects[detonation].team,
            default_team.expect("the player's default team"),
            "the detonation follows the source object, not the player's default team"
        );
        assert_eq!(list.objects[detonation].position, [500.0, 600.0, 0.0]);
        assert_eq!(
            timer(list, pad).available_on_frame,
            100 + BAIKONUR_RELOAD_FRAMES
        );

        // The at-object form inherits the base trigger and makes no
        // detonation.
        ctx.frame = 200;
        let before = list.objects.len();
        do_special_power_at_object(list, ctx, pad, b"SuperweaponLaunchBaikonurRocket", target)
            .unwrap();
        assert_eq!(list.objects.len(), before);
        assert_eq!(
            timer(list, pad).available_on_frame,
            200 + BAIKONUR_RELOAD_FRAMES
        );

        // A name that resolves to no template makes no detonation, while
        // the base action still recharges the power.
        ctx.frame = 300;
        let no_detonation = spawn_for(
            list,
            ctx,
            player,
            b"RocketPadNoDetonation",
            [100.0, 100.0, 0.0],
        );
        let before = list.objects.len();
        do_special_power_at_location(
            list,
            ctx,
            no_detonation,
            b"SuperweaponLaunchBaikonurRocket",
            [700.0, 800.0, 0.0],
        )
        .unwrap();
        assert_eq!(list.objects.len(), before);
        assert_eq!(
            timer(list, no_detonation).available_on_frame,
            300 + BAIKONUR_RELOAD_FRAMES
        );

        // A disabled source does nothing at all.
        ctx.frame = 400;
        list.objects[pad].disabled_mask = 1;
        let before = list.objects.len();
        let ready = timer(list, pad).available_on_frame;
        do_special_power_at_location(
            list,
            ctx,
            pad,
            b"SuperweaponLaunchBaikonurRocket",
            [900.0, 900.0, 0.0],
        )
        .unwrap();
        assert_eq!(list.objects.len(), before);
        assert_eq!(timer(list, pad).available_on_frame, ready);
    });
}

#[test]
fn a_launcher_door_ignores_a_power_its_template_does_not_name() {
    with_game(|list, ctx, player| {
        ctx.frame = 30;
        let pad = spawn_for(
            list,
            ctx,
            player,
            b"LauncherForOtherPower",
            [100.0, 100.0, 0.0],
        );
        // The launcher's `SpecialPowerTemplate` is the neutron missile;
        // firing the Baikonur power must not switch its door.
        do_special_power_at_location(
            list,
            ctx,
            pad,
            b"SuperweaponLaunchBaikonurRocket",
            [300.0, 300.0, 0.0],
        )
        .unwrap();
        assert_eq!(door(list, pad).door_state, DoorState::Closed);
        assert_eq!(
            timer(list, pad).available_on_frame,
            ctx.frame + BAIKONUR_RELOAD_FRAMES,
            "the Baikonur module still triggers and recharges"
        );
    });
}

#[test]
fn a_non_launcher_power_still_triggers_and_a_paused_power_does_not() {
    with_game(|list, ctx, player| {
        ctx.frame = 10;
        let plain = spawn_for(list, ctx, player, b"PlainPad", [100.0, 100.0, 0.0]);
        timer_mut(list, plain).available_on_frame = ctx.frame;
        do_special_power_at_location(
            list,
            ctx,
            plain,
            b"SuperweaponNeutronMissile",
            [200.0, 200.0, 0.0],
        )
        .unwrap();
        assert_eq!(
            timer(list, plain).available_on_frame,
            ctx.frame + NEUTRON_RELOAD_FRAMES
        );
        assert!(!list.objects[plain]
            .modules
            .iter()
            .any(|m| matches!(m.state, ModuleState::MissileLauncher(_))));

        ctx.frame = 20;
        let paused = spawn_for(
            list,
            ctx,
            player,
            b"ChinaNuclearMissileLauncherPaused",
            [100.0, 200.0, 0.0],
        );
        assert!(timer(list, paused).paused_count > 0, "StartsPaused");
        // Let the launcher find its power module; a paused power never
        // pops the door open.
        update_objects(list, ctx).unwrap();
        assert_eq!(door(list, paused).door_state, DoorState::Closed);
        let before = timer(list, paused).available_on_frame;
        let objects = list.objects.len();
        do_special_power_at_location(
            list,
            ctx,
            paused,
            b"SuperweaponNeutronMissile",
            [400.0, 400.0, 0.0],
        )
        .unwrap();
        assert_eq!(door(list, paused).door_state, DoorState::Closed);
        assert_eq!(timer(list, paused).available_on_frame, before);
        assert_eq!(list.objects.len(), objects);
    });
}

#[test]
fn stock_missile_launcher_and_baikonur_pad_in_an_installation() -> std::io::Result<()> {
    with_stock_installation(|list, ctx, player| {
        ctx.frame = 10;
        // The stock launcher is `POWERED`; with no power plant the player
        // would brown out and the creation would disable (pause) it.
        ctx.players.players[player].energy_production = 10_000;
        let launcher = spawn_for(
            list,
            ctx,
            player,
            b"ChinaNuclearMissileLauncher",
            [500.0, 500.0, 0.0],
        );
        timer_mut(list, launcher).available_on_frame = ctx.frame;
        update_objects(list, ctx).unwrap();
        assert_eq!(door(list, launcher).door_state, DoorState::Open);

        let fire_frame = ctx.frame;
        let before_fire = list.objects.len();
        do_special_power_at_location(
            list,
            ctx,
            launcher,
            b"SuperweaponNeutronMissile",
            [1000.0, 1000.0, 0.0],
        )
        .unwrap();
        let state = door(list, launcher);
        assert_eq!(state.door_state, DoorState::WaitingToClose);
        assert_eq!(state.timeout_frame, fire_frame + DOOR_WAIT_FRAMES);
        assert_eq!(state.timeout_state, DoorState::Closing);
        assert_eq!(
            timer(list, launcher).available_on_frame,
            fire_frame + NEUTRON_RELOAD_FRAMES
        );

        // `SUPERWEAPON_NeutronMissile` is a `FireWeapon` list: the shot is
        // a `NeutronMissile` projectile whose impact `onDie` is the other
        // module's port (`death.rs`). Remove the launched payload before
        // advancing frames so the stock door's own wait and close run
        // without that unrelated stop.
        let launched: Vec<usize> = (before_fire..list.objects.len()).collect();
        assert_eq!(launched.len(), 1, "the stock OCL fires one neutron missile");
        assert_eq!(template_name(list, ctx, launched[0]), b"NeutronMissile");
        for &object in &launched {
            destroy_object(list, ctx, object).unwrap();
        }
        process_destroy_list(list, ctx).unwrap();

        let mut closing_frame = None;
        let mut closed_frame = None;
        for _ in 0..1000 {
            let now = ctx.frame;
            update_objects(list, ctx).unwrap();
            let state = door(list, launcher);
            if state.door_state == DoorState::Closing && closing_frame.is_none() {
                closing_frame = Some(now);
                assert_eq!(now, fire_frame + DOOR_WAIT_FRAMES + 1);
                assert_eq!(state.timeout_frame, now + DOOR_CLOSING_FRAMES);
                assert_eq!(state.timeout_state, DoorState::Closed);
            }
            if state.door_state == DoorState::Closed {
                closed_frame = Some(now);
                break;
            }
        }
        let closing = closing_frame.expect("the stock door started closing");
        let closed = closed_frame.expect("the stock door closed");
        assert_eq!(closed, closing + DOOR_CLOSING_FRAMES + 1);

        let default_team = ctx.players.players[player].default_team;
        let team = second_team(ctx, player);
        let pad = spawn_on_team(list, ctx, team, b"BaikonurRocketPad", [300.0, 300.0, 0.0]);
        assert_eq!(list.objects[pad].team, team);
        let before = list.objects.len();
        do_special_power_at_location(
            list,
            ctx,
            pad,
            b"SuperweaponLaunchBaikonurRocket",
            [1500.0, 1500.0, 0.0],
        )
        .unwrap();
        assert_eq!(list.objects.len(), before + 1);
        let detonation = (before..list.objects.len())
            .find(|&object| template_name(list, ctx, object) == b"BaikonurRocketDetonation")
            .expect("the stock detonation object");
        assert_eq!(list.objects[detonation].team, team);
        assert_ne!(
            list.objects[detonation].team,
            default_team.expect("the player's default team"),
            "the detonation follows the source object, not the player's default team"
        );
        assert_eq!(list.objects[detonation].position, [1500.0, 1500.0, 0.0]);
    })
}
