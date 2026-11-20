// `SpawnBehavior::createSpawn` and `SlavedUpdate::startSlavedEffects`: a
// stealthed slaver grants its slave's own `StealthUpdate` stealth with no
// frames, after the guard point and unselectable status. The values below
// come from the stock `Slth_GLAStingerSite` and `Slth_GLAInfantryStingerSoldier`
// blocks (2500 ms stealth delay, InnateStealth); the objects go through the
// real INI and object lifecycle. The site's art-driven spawn-point exit is
// replaced by a plain production exit so the test needs no W3D art; the
// enslave path is the same.
use iron_dunes_core::dict::{Dict, DictValue};
use iron_dunes_core::random::Random;
use iron_dunes_data::GameData;
use iron_dunes_formats::ini::LoadType;
use iron_dunes_logic::body::BodyGlobals;
use iron_dunes_logic::death::status_bit;
use iron_dunes_logic::frame::update_objects;
use iron_dunes_logic::minefield::MinefieldGlobals;
use iron_dunes_logic::module::ModuleState;
use iron_dunes_logic::object::{new_object, set_position, NewObjectContext, ObjectId, ObjectList};
use iron_dunes_logic::pathfind;
use iron_dunes_logic::player::{NewGameContext, PlayerList};
use iron_dunes_logic::spawn::Spawn;
use iron_dunes_logic::stealth::receive_grant;
use iron_dunes_logic::team::TeamFactory;
use iron_dunes_logic::update::UPDATE_SLEEP_FOREVER;
use iron_dunes_map::sides::{SidesInfo, SidesList};

const OBJECTS: &str = "\
PlayerTemplate FactionAmerica
  Side = America
  PlayableSide = Yes
End
Object Slth_GLAStingerSite
  KindOf = STRUCTURE IMMOBILE SPAWNS_ARE_THE_WEAPONS
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 1000
    InitialHealth = 1000
  End
  Behavior = SpawnBehavior ModuleTag_Spawn
    SpawnNumber = 3
    SpawnReplaceDelay = 30000
    SpawnTemplateName = Slth_GLAInfantryStingerSoldier
    CanReclaimOrphans = No
    SpawnedRequireSpawner = Yes
    SlavesHaveFreeWill = No
  End
  Behavior = DefaultProductionExitUpdate ModuleTag_Exit
    UnitCreatePoint = X: 0 Y: 0 Z: 0
    NaturalRallyPoint = X: 0 Y: 0 Z: 0
  End
  Behavior = StealthUpdate ModuleTag_Stealth
    StealthDelay = 2500
    StealthForbiddenConditions = ATTACKING USING_ABILITY TAKING_DAMAGE
    MoveThresholdSpeed = 3
    InnateStealth = Yes
    OrderIdleEnemiesToAttackMeUponReveal = Yes
  End
  Geometry = BOX
  GeometryMajorRadius = 20
  GeometryMinorRadius = 10
  GeometryHeight = 10
End
Object GLAStingerSite
  KindOf = STRUCTURE IMMOBILE SPAWNS_ARE_THE_WEAPONS
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 1000
    InitialHealth = 1000
  End
  Behavior = SpawnBehavior ModuleTag_Spawn
    SpawnNumber = 3
    SpawnReplaceDelay = 30000
    SpawnTemplateName = GLAInfantryStingerSoldier
    CanReclaimOrphans = No
    SpawnedRequireSpawner = Yes
    SlavesHaveFreeWill = No
  End
  Behavior = DefaultProductionExitUpdate ModuleTag_Exit
    UnitCreatePoint = X: 0 Y: 0 Z: 0
    NaturalRallyPoint = X: 0 Y: 0 Z: 0
  End
  Behavior = StealthUpdate ModuleTag_Stealth
    StealthDelay = 2500
    StealthForbiddenConditions = ATTACKING USING_ABILITY TAKING_DAMAGE
    MoveThresholdSpeed = 3
    InnateStealth = No
    OrderIdleEnemiesToAttackMeUponReveal = Yes
  End
  Geometry = BOX
  GeometryMajorRadius = 20
  GeometryMinorRadius = 10
  GeometryHeight = 10
End
Object StealthedSiteWithPlainSlave
  KindOf = STRUCTURE IMMOBILE SPAWNS_ARE_THE_WEAPONS
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 1000
    InitialHealth = 1000
  End
  Behavior = SpawnBehavior ModuleTag_Spawn
    SpawnNumber = 3
    SpawnReplaceDelay = 30000
    SpawnTemplateName = PlainStingerSoldier
    CanReclaimOrphans = No
    SpawnedRequireSpawner = Yes
    SlavesHaveFreeWill = No
  End
  Behavior = DefaultProductionExitUpdate ModuleTag_Exit
    UnitCreatePoint = X: 0 Y: 0 Z: 0
    NaturalRallyPoint = X: 0 Y: 0 Z: 0
  End
  Geometry = BOX
  GeometryMajorRadius = 20
  GeometryMinorRadius = 10
  GeometryHeight = 10
End
Object Slth_GLAInfantryStingerSoldier
  KindOf = INFANTRY SPAWNS_ARE_THE_WEAPONS
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100
    InitialHealth = 100
  End
  Behavior = SlavedUpdate ModuleTag_Slaved
  End
  Behavior = StealthUpdate ModuleTag_Stealth
    StealthDelay = 2500
    StealthForbiddenConditions = ATTACKING USING_ABILITY TAKING_DAMAGE
    MoveThresholdSpeed = 3
    InnateStealth = Yes
    OrderIdleEnemiesToAttackMeUponReveal = Yes
  End
  Geometry = CYLINDER
  GeometryMajorRadius = 2
  GeometryHeight = 4
End
Object GLAInfantryStingerSoldier
  KindOf = INFANTRY SPAWNS_ARE_THE_WEAPONS
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100
    InitialHealth = 100
  End
  Behavior = SlavedUpdate ModuleTag_Slaved
  End
  Behavior = StealthUpdate ModuleTag_Stealth
    StealthDelay = 2500
    StealthForbiddenConditions = ATTACKING USING_ABILITY
    MoveThresholdSpeed = 3
    InnateStealth = No
    OrderIdleEnemiesToAttackMeUponReveal = Yes
  End
  Geometry = CYLINDER
  GeometryMajorRadius = 2
  GeometryHeight = 4
End
Object PlainStingerSoldier
  KindOf = INFANTRY SPAWNS_ARE_THE_WEAPONS
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100
    InitialHealth = 100
  End
  Behavior = SlavedUpdate ModuleTag_Slaved
  End
  Geometry = CYLINDER
  GeometryMajorRadius = 2
  GeometryHeight = 4
End
";

struct Game {
    data: GameData,
    players: PlayerList,
    teams: TeamFactory,
}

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

fn with_game<F>(f: F)
where
    F: for<'a> FnOnce(&mut ObjectList, &mut NewObjectContext<'a>),
{
    let Game {
        mut data,
        mut players,
        mut teams,
    } = new_game();
    let mut list = ObjectList::default();
    let mut random = Random::new(1);
    let mut keys = std::mem::take(&mut data.name_keys);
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
    f(&mut list, &mut ctx);
}

fn spawn(list: &mut ObjectList, ctx: &mut NewObjectContext<'_>, name: &[u8]) -> usize {
    let template = ctx.things.find_index(name).expect("a template");
    let team = ctx.players.players[1].default_team;
    let object = new_object(list, ctx, template, team, 0).unwrap();
    set_position(list, ctx, object, [100.0, 100.0, 0.0]).unwrap();
    object
}

fn has_status(list: &ObjectList, object: usize, name: &str) -> bool {
    list.objects[object].status & status_bit(name) != 0
}

fn spawn_of(list: &ObjectList, object: usize) -> &Spawn {
    list.objects[object]
        .modules
        .iter()
        .find_map(|m| match &m.state {
            ModuleState::Spawn(spawn) => Some(spawn),
            _ => None,
        })
        .expect("a SpawnBehavior")
}

fn living_spawns(list: &ObjectList, object: usize) -> Vec<usize> {
    spawn_of(list, object)
        .spawn_ids
        .iter()
        .map(|&id| list.find(id).expect("a living slave"))
        .collect()
}

fn stealth_module(list: &ObjectList, object: usize) -> Option<usize> {
    list.objects[object]
        .modules
        .iter()
        .position(|m| matches!(m.state, ModuleState::Stealth { .. }))
}

fn frames_granted(list: &ObjectList, object: usize) -> u32 {
    let module = stealth_module(list, object).expect("a StealthUpdate");
    match list.objects[object].modules[module].state {
        ModuleState::Stealth { frames_granted, .. } => frames_granted,
        _ => unreachable!("a stealth module"),
    }
}

fn slaved(list: &ObjectList, object: usize) -> (ObjectId, [f32; 3]) {
    list.objects[object]
        .modules
        .iter()
        .find_map(|m| match m.state {
            ModuleState::Slaved {
                slaver,
                guard_point_offset,
                ..
            } => Some((slaver, guard_point_offset)),
            _ => None,
        })
        .expect("a SlavedUpdate")
}

#[test]
fn a_temporary_grant_ending_this_update_sleeps_forever() {
    with_game(|list, ctx| {
        let site = spawn(list, ctx, b"Slth_GLAStingerSite");
        let module = stealth_module(list, site).expect("a StealthUpdate");
        receive_grant(list, ctx, site, module, true, 1).unwrap();
        assert_eq!(frames_granted(list, site), 1);

        // The last granted frame is used up now; `calcSleepTime` must see
        // the module disabled and sleep forever rather than wake next frame.
        ctx.frame = 1;
        update_objects(list, ctx).unwrap();
        assert!(!matches!(
            list.objects[site].modules[module].state,
            ModuleState::Stealth { enabled: true, .. }
        ));
        assert_eq!(
            list.objects[site].modules[module]
                .update
                .expect("a schedule")
                .next_call_frame(),
            UPDATE_SLEEP_FOREVER
        );
    });
}

#[test]
fn a_stealthed_stinger_site_grants_its_new_soldiers_stealth() {
    with_game(|list, ctx| {
        let site = spawn(list, ctx, b"Slth_GLAStingerSite");
        let site_id = list.objects[site].id;

        // The site's own 2500 ms (75 frame) delay has passed, so it is
        // stealthed. Jump to that frame and run the spawner's first check,
        // which makes all three replacement soldiers.
        ctx.frame = 75;
        list.objects[site].status |= status_bit("STEALTHED");
        update_objects(list, ctx).unwrap();

        let slaves = living_spawns(list, site);
        assert_eq!(slaves.len(), 3);
        for slave in slaves {
            assert!(has_status(list, slave, "CAN_STEALTH"));
            assert!(has_status(list, slave, "STEALTHED"));
            assert_eq!(frames_granted(list, slave), 0);
            assert_eq!(slaved(list, slave).0, site_id);
        }
        assert!(has_status(list, site, "STEALTHED"));
    });
}

#[test]
fn a_visible_stinger_site_does_not_grant_stealth() {
    with_game(|list, ctx| {
        let site = spawn(list, ctx, b"GLAStingerSite");

        // Its own 2500 ms delay has not elapsed: it is visible when the
        // soldiers are made.
        ctx.frame = 15;
        update_objects(list, ctx).unwrap();
        assert!(!has_status(list, site, "STEALTHED"));

        let slaves = living_spawns(list, site);
        assert_eq!(slaves.len(), 3);
        for &slave in &slaves {
            // The stock soldier's `InnateStealth = No`: without the grant
            // it cannot stealth, even after its own delay would pass.
            assert!(!has_status(list, slave, "CAN_STEALTH"));
            assert!(!has_status(list, slave, "STEALTHED"));
            assert_eq!(frames_granted(list, slave), 0);
        }

        for _ in 0..80 {
            update_objects(list, ctx).unwrap();
        }
        assert!(!has_status(list, site, "STEALTHED"));
        for slave in slaves {
            assert!(!has_status(list, slave, "CAN_STEALTH"));
            assert!(!has_status(list, slave, "STEALTHED"));
        }
    });
}

#[test]
fn a_visible_slth_site_lets_its_soldier_stealth_on_its_own_delay() {
    with_game(|list, ctx| {
        let site = spawn(list, ctx, b"Slth_GLAStingerSite");

        // The site and its soldiers are not stealthed at frame 15; the
        // soldier's own 2500 ms delay is measured from its creation.
        ctx.frame = 15;
        update_objects(list, ctx).unwrap();
        assert!(!has_status(list, site, "STEALTHED"));

        let slaves = living_spawns(list, site);
        assert_eq!(slaves.len(), 3);
        for &slave in &slaves {
            assert!(has_status(list, slave, "CAN_STEALTH"));
            assert!(!has_status(list, slave, "STEALTHED"));
            assert_eq!(frames_granted(list, slave), 0);
        }

        // At frame 90 its own delay has passed, without any grant.
        while ctx.frame < 91 {
            update_objects(list, ctx).unwrap();
        }
        for slave in slaves {
            assert!(has_status(list, slave, "STEALTHED"));
        }
    });
}

#[test]
fn a_stealthed_slaver_with_a_plain_slave_still_spawns_it() {
    with_game(|list, ctx| {
        let site = spawn(list, ctx, b"StealthedSiteWithPlainSlave");
        let site_id = list.objects[site].id;

        // `startSlavedEffects` reads the slaver's status alone, so the
        // synthetic site has no own `StealthUpdate` (one would reveal
        // itself because this slave has no stealth module).
        ctx.frame = 75;
        list.objects[site].status |= status_bit("STEALTHED");
        update_objects(list, ctx).unwrap();

        let slaves = living_spawns(list, site);
        assert_eq!(slaves.len(), 3);
        for slave in slaves {
            assert_eq!(stealth_module(list, slave), None);
            assert!(has_status(list, slave, "UNSELECTABLE"));
            let (slaver, guard_point) = slaved(list, slave);
            assert_eq!(slaver, site_id);
            // The stock Stinger soldier's SlavedUpdate reads no guard range,
            // so the guard point stays at zero whether or not stealth is
            // granted.
            assert_eq!(guard_point, [0.0; 3]);
        }
        assert!(has_status(list, site, "STEALTHED"));
    });
}
