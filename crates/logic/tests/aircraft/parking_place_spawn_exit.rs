// `SpawnBehavior`'s parking-place exit: reserving a space's door before a
// slave is made, putting it on the hangar's internal bone and out along the
// parking exit path, refusing a burst when no space is free, making a
// helipad unit without a space, and keeping the space a budding path
// reserved but never used, as retail does. See
// reference/ea-ParkingPlaceBehavior.cpp:719-858,
// reference/ea-SpawnBehavior.cpp:604-750 and reference/ea-Object.cpp:2559-2582.
use oxide_hour_core::dict::{Dict, DictValue};
use oxide_hour_core::random::Random;
use oxide_hour_data::GameData;
use oxide_hour_formats::ini::{engine_ini_crc, LoadType};
use oxide_hour_formats::vfs::FileSystem;
use oxide_hour_logic::art::ArtLibrary;
use oxide_hour_logic::body::BodyGlobals;
use oxide_hour_logic::frame::update_objects;
use oxide_hour_logic::minefield::MinefieldGlobals;
use oxide_hour_logic::module::{AiStateId, ModuleState, TaxiMode};
use oxide_hour_logic::object::{
    new_object, set_position, NewObjectContext, ObjectList, INVALID_ID,
};
use oxide_hour_logic::parking_place::{
    reserve_door_for_exit, unreserve_door_for_exit, ParkingExitDoor,
};
use oxide_hour_logic::pathfind;
use oxide_hour_logic::player::{NewGameContext, PlayerList};
use oxide_hour_logic::spawn::Spawn;
use oxide_hour_logic::team::TeamFactory;
use oxide_hour_map::sides::{SidesInfo, SidesList};
use std::cell::RefCell;
use std::path::Path;

/// A 1x1 airfield. The draw module makes `HeliPark01` public so the
/// synthetic art can find it, as the stock art does.
const OBJECTS: &str = "\
PlayerTemplate FactionAmerica
  Side = America
  PlayableSide = Yes
End
Locomotor Legs
  AirborneTargetingHeight = 10
  MinSpeed = 0
  Surfaces = GROUND
  Speed = 30
  MinTurnSpeed = 0
  TurnRate = 360
  Acceleration = 100
  Braking = 100
  Appearance = TWO_LEGS
End
Object ParkingSpawner
  KindOf = FS_AIRFIELD STRUCTURE IMMOBILE
  Scale = 1.0
  Draw = W3DModelDraw ModuleTag_Draw
    ExtraPublicBone = HeliPark01
    ExtraPublicBone = Runway1Park1Han
    ExtraPublicBone = Runway1Parking1
    DefaultConditionState
      Model = AIRFIELD
    End
  End
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 200
    InitialHealth = 200
  End
  Behavior = SpawnBehavior ModuleTag_Spawn
    SpawnNumber = 1
    SpawnReplaceDelay = 30000
    SpawnTemplateName = SpawnFighter
    InitialBurst = 1
    SpawnedRequireSpawner = No
  End
  Behavior = ParkingPlaceBehavior ModuleTag_Parking
    NumRows = 1
    NumCols = 1
    HasRunways = No
  End
  Geometry = BOX
  GeometryMajorRadius = 30
  GeometryMinorRadius = 20
  GeometryHeight = 10
End
Object HelipadParkingSpawner
  KindOf = FS_AIRFIELD STRUCTURE IMMOBILE
  Scale = 1.0
  Draw = W3DModelDraw ModuleTag_Draw
    ExtraPublicBone = HeliPark01
    ExtraPublicBone = Runway1Park1Han
    ExtraPublicBone = Runway1Parking1
    DefaultConditionState
      Model = AIRFIELD
    End
  End
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 200
    InitialHealth = 200
  End
  Behavior = SpawnBehavior ModuleTag_Spawn
    SpawnNumber = 1
    SpawnReplaceDelay = 30000
    SpawnTemplateName = SpawnHeli
    InitialBurst = 1
    SpawnedRequireSpawner = No
  End
  Behavior = ParkingPlaceBehavior ModuleTag_Parking
    NumRows = 1
    NumCols = 1
    HasRunways = No
  End
  Geometry = BOX
  GeometryMajorRadius = 30
  GeometryMinorRadius = 20
  GeometryHeight = 10
End
Object BuddingParkingSpawner
  KindOf = INFANTRY NO_COLLIDE
  Scale = 1.0
  Draw = W3DModelDraw ModuleTag_Draw
    ExtraPublicBone = HeliPark01
    ExtraPublicBone = Runway1Park1Han
    ExtraPublicBone = Runway1Parking1
    DefaultConditionState
      Model = AIRFIELD
    End
  End
  Behavior = SpawnBehavior ModuleTag_Spawn
    SpawnNumber = 1
    SpawnReplaceDelay = 30000
    SpawnTemplateName = SpawnMember
    InitialBurst = 1
    ExitByBudding = Yes
    SpawnedRequireSpawner = No
  End
  Behavior = ParkingPlaceBehavior ModuleTag_Parking
    NumRows = 1
    NumCols = 1
    HasRunways = No
  End
  Geometry = CYLINDER
  GeometryMajorRadius = 5
End
Object ParkingProducer
  KindOf = FS_AIRFIELD STRUCTURE IMMOBILE
  Scale = 1.0
  Draw = W3DModelDraw ModuleTag_Draw
    ExtraPublicBone = HeliPark01
    ExtraPublicBone = Runway1Park1Han
    ExtraPublicBone = Runway1Parking1
    DefaultConditionState
      Model = AIRFIELD
    End
  End
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 200
    InitialHealth = 200
  End
  Behavior = ParkingPlaceBehavior ModuleTag_Parking
    NumRows = 1
    NumCols = 1
    HasRunways = No
  End
  Geometry = BOX
  GeometryMajorRadius = 30
  GeometryMinorRadius = 20
  GeometryHeight = 10
End
Object BuddingMob
  KindOf = INFANTRY NO_COLLIDE
  Behavior = SpawnBehavior ModuleTag_Spawn
    SpawnNumber = 1
    SpawnReplaceDelay = 30000
    SpawnTemplateName = SpawnFighter
    InitialBurst = 1
    ExitByBudding = Yes
    SpawnedRequireSpawner = No
  End
  Behavior = DefaultProductionExitUpdate ModuleTag_Exit
    UnitCreatePoint = X: 0 Y: 0 Z: 0
    NaturalRallyPoint = X: 0 Y: 0 Z: 0
  End
  Geometry = CYLINDER
  GeometryMajorRadius = 5
End
Object SpawnFighter
  KindOf = AIRCRAFT
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100
    InitialHealth = 100
  End
  Behavior = JetAIUpdate ModuleTag_AI
    ReturnToBaseIdleTime = 1000000
  End
  Locomotor = SET_NORMAL Legs
  Locomotor = SET_TAXIING Legs
  Geometry = CYLINDER
  GeometryMajorRadius = 5
  GeometryHeight = 4
End
Object SpawnHeli
  KindOf = AIRCRAFT PRODUCED_AT_HELIPAD
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100
    InitialHealth = 100
  End
  Behavior = JetAIUpdate ModuleTag_AI
    NeedsRunway = No
    ReturnToBaseIdleTime = 1000000
  End
  Locomotor = SET_NORMAL Legs
  Locomotor = SET_TAXIING Legs
  Geometry = CYLINDER
  GeometryMajorRadius = 5
  GeometryHeight = 4
End
Object SpawnMember
  KindOf = INFANTRY
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100
    InitialHealth = 100
  End
  Geometry = CYLINDER
  GeometryMajorRadius = 2
  GeometryHeight = 4
End
";

/// The stock installation has no spawner that makes a jet or a helipad
/// unit, so the opt-in stock test adds these minimal units and spawners
/// over the real data. The airfield and its `ABArFrcCmd` bones stay stock.
const STOCK_SPAWNERS: &str = "\
Locomotor StockLegs
  AirborneTargetingHeight = 10
  MinSpeed = 0
  Surfaces = GROUND
  Speed = 30
  MinTurnSpeed = 0
  TurnRate = 360
  Acceleration = 100
  Braking = 100
  Appearance = TWO_LEGS
End
Object StockArtFighter
  KindOf = AIRCRAFT
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100
    InitialHealth = 100
  End
  Behavior = JetAIUpdate ModuleTag_AI
    ReturnToBaseIdleTime = 1000000
  End
  Locomotor = SET_NORMAL StockLegs
  Locomotor = SET_TAXIING StockLegs
  Geometry = CYLINDER
  GeometryMajorRadius = 5
  GeometryHeight = 4
End
Object StockArtHeli
  KindOf = AIRCRAFT PRODUCED_AT_HELIPAD
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100
    InitialHealth = 100
  End
  Behavior = JetAIUpdate ModuleTag_AI
    NeedsRunway = No
    ReturnToBaseIdleTime = 1000000
  End
  Locomotor = SET_NORMAL StockLegs
  Locomotor = SET_TAXIING StockLegs
  Geometry = CYLINDER
  GeometryMajorRadius = 5
  GeometryHeight = 4
End
Object StockHangarSpawner
  KindOf = INFANTRY NO_COLLIDE
  Behavior = SpawnBehavior ModuleTag_Spawn
    SpawnNumber = 1
    SpawnReplaceDelay = 30000
    SpawnTemplateName = StockArtFighter
    InitialBurst = 1
    ExitByBudding = Yes
    SpawnedRequireSpawner = No
  End
  Behavior = DefaultProductionExitUpdate ModuleTag_Exit
    UnitCreatePoint = X: 0 Y: 0 Z: 0
    NaturalRallyPoint = X: 0 Y: 0 Z: 0
  End
  Geometry = CYLINDER
  GeometryMajorRadius = 5
End
Object StockHelipadSpawner
  KindOf = INFANTRY NO_COLLIDE
  Behavior = SpawnBehavior ModuleTag_Spawn
    SpawnNumber = 1
    SpawnReplaceDelay = 30000
    SpawnTemplateName = StockArtHeli
    InitialBurst = 1
    ExitByBudding = Yes
    SpawnedRequireSpawner = No
  End
  Behavior = DefaultProductionExitUpdate ModuleTag_Exit
    UnitCreatePoint = X: 0 Y: 0 Z: 0
    NaturalRallyPoint = X: 0 Y: 0 Z: 0
  End
  Geometry = CYLINDER
  GeometryMajorRadius = 5
End
";

fn with_game<F>(art: Option<&RefCell<ArtLibrary>>, f: F)
where
    F: for<'a> FnOnce(&mut ObjectList, &mut NewObjectContext<'a>, usize),
{
    let mut data = GameData::default();
    data.init_upgrade_center();
    data.load_ini(OBJECTS.as_bytes(), LoadType::Overwrite, None)
        .unwrap();
    with_data(data, art, f);
}

fn with_data<F>(mut data: GameData, art: Option<&RefCell<ArtLibrary>>, f: F)
where
    F: for<'a> FnOnce(&mut ObjectList, &mut NewObjectContext<'a>, usize),
{
    let mut keys = std::mem::take(&mut data.name_keys);
    let mut sides = SidesList::default();
    for (name, human) in [("", false), ("Human", true)] {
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
        .position(|p| p.player_type == oxide_hour_logic::player::PlayerType::Human)
        .expect("a human player");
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
        art,
    };
    pathfind::new_map(&mut list, &ctx);
    f(&mut list, &mut ctx, human);
}

fn template(ctx: &NewObjectContext<'_>, name: &[u8]) -> usize {
    ctx.things.find_index(name).expect("a template")
}

fn spawn(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    name: &[u8],
    team: usize,
    position: [f32; 3],
) -> usize {
    let template = template(ctx, name);
    let object = new_object(list, ctx, template, Some(team), 0).unwrap();
    set_position(list, ctx, object, position).unwrap();
    object
}

fn parking_module(list: &ObjectList, object: usize) -> usize {
    list.objects[object]
        .modules
        .iter()
        .position(|m| matches!(m.state, ModuleState::ParkingPlace(_)))
        .expect("a parking place")
}

fn parking_state(
    list: &ObjectList,
    object: usize,
    module: usize,
) -> &oxide_hour_logic::module::ParkingPlace {
    let ModuleState::ParkingPlace(state) = &list.objects[object].modules[module].state else {
        unreachable!("a parking place");
    };
    state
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

fn object_of_template(list: &ObjectList, template: usize) -> Option<usize> {
    list.objects
        .iter()
        .position(|o| o.id != INVALID_ID && o.template == template)
}

fn ai_state(list: &ObjectList, object: usize) -> &AiStateId {
    let module = list.objects[object]
        .modules
        .iter()
        .rposition(|m| matches!(m.state, ModuleState::Ai(_)))
        .expect("an AI module");
    let ModuleState::Ai(state) = &list.objects[object].modules[module].state else {
        unreachable!("an AI module");
    };
    &state.machine.as_ref().expect("a machine").state
}

fn run_until(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    template: usize,
    frames: usize,
) -> Option<usize> {
    for _ in 0..frames {
        update_objects(list, ctx).unwrap();
        if let Some(object) = object_of_template(list, template) {
            return Some(object);
        }
    }
    None
}

#[test]
fn a_spawners_parking_exit_reserves_a_door_and_puts_the_slave_on_its_hangar_bone() {
    let art = airfield_art();
    with_game(Some(&art), |list, ctx, human| {
        let team = ctx.players.players[human].default_team.unwrap();
        let spawner = spawn(list, ctx, b"ParkingSpawner", team, [100.0, 200.0, 5.0]);
        let module = parking_module(list, spawner);
        let fighter = template(ctx, b"SpawnFighter");
        let before = list.objects.len();

        // A map object's burst is due at the source's produced boolean
        // (`FALSE`), so its replacement time is 0 and frame 1 makes it.
        ctx.frame = 1;
        let made = run_until(list, ctx, fighter, 1).expect("the slave was never made");
        assert_eq!(list.objects.len(), before + 1);

        // The exit took the reserved space on the hangar's internal bone
        // and its AI follows the parking exit path to the parking place.
        assert_eq!(list.objects[made].position, [110.0, 200.0, 6.0]);
        assert_eq!(list.objects[made].orientation, 0.0);
        assert_eq!(list.objects[made].producer, list.objects[spawner].id);
        let state = parking_state(list, spawner, module);
        assert_eq!(state.spaces[0].object_in_space, list.objects[made].id);
        assert!(!state.spaces[0].reserved_for_exit);
        assert!(
            matches!(
                ai_state(list, made),
                AiStateId::Taxi(state) if state.mode == TaxiMode::FromHangar
            ),
            "{:?}",
            ai_state(list, made)
        );
        let spawn = spawn_of(list, spawner);
        assert_eq!(spawn.spawn_ids.len(), 1);
        assert_eq!(spawn.spawn_count, 1);
        assert!(spawn.replacement_times.is_empty());
    });
}

#[test]
fn a_spawners_parking_exit_refuses_the_burst_when_no_space_is_free() {
    with_game(None, |list, ctx, human| {
        let team = ctx.players.players[human].default_team.unwrap();
        let spawner = spawn(list, ctx, b"ParkingSpawner", team, [100.0, 200.0, 5.0]);
        let module = parking_module(list, spawner);
        let fighter = template(ctx, b"SpawnFighter");

        // The only space is already held for another exit, so the
        // reservation answers `DOOR_NONE_AVAILABLE`.
        assert_eq!(
            reserve_door_for_exit(list, ctx, spawner, module, fighter).unwrap(),
            ParkingExitDoor::Door(0)
        );
        assert!(parking_state(list, spawner, module).spaces[0].reserved_for_exit);

        ctx.frame = 1;
        for _ in 0..30 {
            update_objects(list, ctx).unwrap();
        }
        assert!(object_of_template(list, fighter).is_none());
        assert!(spawn_of(list, spawner).spawn_ids.is_empty());
        assert_eq!(spawn_of(list, spawner).spawn_count, 0xffff_ffff);

        // Giving the space back lets the next check make the slave.
        unreserve_door_for_exit(list, spawner, module, ParkingExitDoor::Door(0));
        let made = run_until(list, ctx, fighter, 40).expect("the slave was never made");
        let state = parking_state(list, spawner, module);
        assert_eq!(state.spaces[0].object_in_space, list.objects[made].id);
        assert!(!state.spaces[0].reserved_for_exit);
    });
}

#[test]
fn a_helipad_spawn_needs_no_parking_door_or_space() {
    let art = airfield_art();
    with_game(Some(&art), |list, ctx, human| {
        let team = ctx.players.players[human].default_team.unwrap();
        let spawner = spawn(
            list,
            ctx,
            b"HelipadParkingSpawner",
            team,
            [100.0, 200.0, 5.0],
        );
        let module = parking_module(list, spawner);
        let fighter = template(ctx, b"SpawnFighter");
        let heli = template(ctx, b"SpawnHeli");

        // Even with the only space already held, a helipad unit needs no
        // door (`DOOR_NONE_NEEDED`) and is made without reserving one.
        assert_eq!(
            reserve_door_for_exit(list, ctx, spawner, module, fighter).unwrap(),
            ParkingExitDoor::Door(0)
        );

        ctx.frame = 1;
        let made = run_until(list, ctx, heli, 1).expect("the helipad slave was never made");
        assert_eq!(list.objects[made].position, [120.0, 200.0, 7.0]);
        assert_eq!(list.objects[made].orientation, 0.0);
        let state = parking_state(list, spawner, module);
        assert_eq!(state.spaces[0].object_in_space, INVALID_ID);
        assert!(state.spaces[0].reserved_for_exit);
        assert!(matches!(ai_state(list, made), AiStateId::MoveTo(_)));
    });
}

#[test]
fn a_budding_spawner_keeps_the_parking_door_it_reserved() {
    with_game(None, |list, ctx, human| {
        let team = ctx.players.players[human].default_team.unwrap();
        let spawner = spawn(
            list,
            ctx,
            b"BuddingParkingSpawner",
            team,
            [100.0, 200.0, 5.0],
        );
        let module = parking_module(list, spawner);
        let member = template(ctx, b"SpawnMember");

        // With no producer to leave through and no earlier slave to bud
        // from, the original never calls the spawner's own exit and never
        // releases the space its reservation holds: the leak is retail.
        ctx.frame = 1;
        let made = run_until(list, ctx, member, 1).expect("the member was never made");
        assert_eq!(list.objects[made].producer, list.objects[spawner].id);
        let state = parking_state(list, spawner, module);
        assert_eq!(state.spaces[0].object_in_space, INVALID_ID);
        assert!(state.spaces[0].reserved_for_exit);
        assert_eq!(spawn_of(list, spawner).spawn_ids.len(), 1);
        assert_eq!(spawn_of(list, spawner).initial_burst_countdown, 1);
    });
}

#[test]
fn a_budding_spawners_initial_burst_leaves_through_its_producers_parking_place() {
    let art = airfield_art();
    with_game(Some(&art), |list, ctx, human| {
        let team = ctx.players.players[human].default_team.unwrap();
        let producer = spawn(list, ctx, b"ParkingProducer", team, [100.0, 200.0, 5.0]);
        let module = parking_module(list, producer);
        let mob = spawn(list, ctx, b"BuddingMob", team, [300.0, 300.0, 0.0]);
        list.objects[mob].producer = list.objects[producer].id;
        let fighter = template(ctx, b"SpawnFighter");

        // The mob was produced, so its burst is due at frame 2 and the
        // spawner's half-second checks come around again fifteen frames
        // later.
        ctx.frame = 1;
        let made = run_until(list, ctx, fighter, 20).expect("the slave was never made");

        // The producer's parking space was reserved and taken, and the
        // slave stands on its hangar's internal bone following the exit
        // path; it thinks the mob, not the airfield, produced it.
        assert_eq!(list.objects[made].position, [110.0, 200.0, 6.0]);
        assert_eq!(list.objects[made].producer, list.objects[mob].id);
        let state = parking_state(list, producer, module);
        assert_eq!(state.spaces[0].object_in_space, list.objects[made].id);
        assert!(!state.spaces[0].reserved_for_exit);
        assert_eq!(spawn_of(list, mob).initial_burst_countdown, 0);
    });
}

/// Opt-in: OXIDE_HOUR_INSTALL=<Zero Hour dir> [OXIDE_HOUR_BASE_INSTALL=<Generals dir>].
/// A stock airfield's parking place exits a budding spawner's initial burst
/// on the real `ABArFrcCmd` hangar bone, and a helipad unit on its
/// `HeliPark01` bone, through the real object INIs and art.
#[test]
fn a_stock_airfields_parking_place_exits_a_budding_burst() -> std::io::Result<()> {
    let Some(game) = oxide_hour_core::env::var_os("OXIDE_HOUR_INSTALL") else {
        eprintln!("skipped: set OXIDE_HOUR_INSTALL to a Zero Hour 1.04 directory");
        return Ok(());
    };
    let base = oxide_hour_core::env::var_os("OXIDE_HOUR_BASE_INSTALL");
    let base = base.as_deref().map(Path::new);
    let mut fs = FileSystem::open(Path::new(&game), base)?;

    // The engine's startup INIs, exactly as the headless gate loads them.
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
    for name in [
        &b"Data\\INI\\Default\\CommandButton.ini"[..],
        b"Data\\INI\\CommandButton.ini",
        b"Data\\INI\\CommandSet.ini",
    ] {
        let mut bytes = Vec::new();
        if fs.copy(name, &mut bytes)?.is_some() {
            data.load_ini(&bytes, LoadType::Overwrite, None)
                .unwrap_or_else(|e| panic!("{}: {e:?}", String::from_utf8_lossy(name)));
        }
    }
    data.load_ini(STOCK_SPAWNERS.as_bytes(), LoadType::Overwrite, None)
        .unwrap();

    let art = RefCell::new(ArtLibrary::new(move |name| {
        let mut out = Vec::new();
        Ok(fs.copy(name, &mut out)?.map(|_| out))
    }));
    with_data(data, Some(&art), |list, ctx, human| {
        let team = ctx.players.players[human].default_team.unwrap();
        let airfield_position = [100.0, 200.0, 5.0];
        let airfield = spawn(list, ctx, b"AmericaAirfield", team, airfield_position);
        let parking = parking_module(list, airfield);
        let scale = ctx.things.templates[list.objects[airfield].template].asset_scale;
        let (hangar_start, parking_space, helipad) = {
            let mut art = art.borrow_mut();
            let bones = art
                .pristine_bones(
                    b"ABArFrcCmd",
                    scale,
                    Some((b"ABArFrcCmd.ABArFrcCmd", false)),
                    [&b"Runway1Park1Han"[..], b"Runway1Parking1", b"HeliPark01"],
                )
                .unwrap();
            let find = |name: &[u8]| {
                bones
                    .iter()
                    .find(|(bone, _)| bone.eq_ignore_ascii_case(name))
                    .map(|(_, m)| m.translation())
                    .unwrap_or_else(|| {
                        panic!(
                            "the stock airfield has no {} bone",
                            String::from_utf8_lossy(name)
                        )
                    })
            };
            (
                find(b"Runway1Park1Han"),
                find(b"Runway1Parking1"),
                find(b"HeliPark01"),
            )
        };
        let world = |bone: [f32; 3]| {
            [
                airfield_position[0] + bone[0],
                airfield_position[1] + bone[1],
                airfield_position[2] + bone[2],
            ]
        };

        // The spawner's initial burst leaves through the airfield's parking
        // place: its slave stands on the real hangar bone.
        let hangar_spawner = spawn(list, ctx, b"StockHangarSpawner", team, [300.0, 300.0, 0.0]);
        list.objects[hangar_spawner].producer = list.objects[airfield].id;
        let fighter = template(ctx, b"StockArtFighter");
        ctx.frame = 1;
        let made = run_until(list, ctx, fighter, 20).expect("the hangar slave was never made");
        assert_eq!(list.objects[made].position, world(hangar_start));
        assert_eq!(list.objects[made].producer, list.objects[hangar_spawner].id);
        // The slave still thinks the spawner produced it while the exit
        // asks its AI to taxi, so the taxi step finds no producer parking
        // place and ends at once, as in retail; it stays on the bone.
        assert_eq!(ai_state(list, made), &AiStateId::ParkOrient);
        let state = parking_state(list, airfield, parking);
        let space = state
            .spaces
            .iter()
            .find(|space| space.object_in_space == list.objects[made].id)
            .expect("the slave took the airfield's space");
        assert!(!space.reserved_for_exit);
        // The real parking-space bone is where its exit path leads.
        assert_eq!(space.location, world(parking_space));

        // A helipad unit needs no space and stands on the real HeliPark01.
        let helipad_spawner = spawn(list, ctx, b"StockHelipadSpawner", team, [400.0, 400.0, 0.0]);
        list.objects[helipad_spawner].producer = list.objects[airfield].id;
        let heli_template = template(ctx, b"StockArtHeli");
        let heli =
            run_until(list, ctx, heli_template, 20).expect("the helipad slave was never made");
        assert_eq!(list.objects[heli].position, world(helipad));
        assert!(matches!(ai_state(list, heli), AiStateId::MoveTo(_)));
        let state = parking_state(list, airfield, parking);
        assert_eq!(state.spaces[0].object_in_space, list.objects[made].id);
    });
    Ok(())
}

/// A W3D file of one model and its tree, named `name`: a root, then
/// each bone on it with its translation and quaternion.
fn w3d_model(model: &str, bones: &[(&str, [f32; 3], [f32; 4])]) -> Vec<u8> {
    fn chunk(id: u32, sub: bool, data: &[u8]) -> Vec<u8> {
        let mut out = id.to_le_bytes().to_vec();
        out.extend((data.len() as u32 | if sub { 0x8000_0000 } else { 0 }).to_le_bytes());
        out.extend(data);
        out
    }
    fn name(s: &str, len: usize) -> Vec<u8> {
        let mut out = s.as_bytes().to_vec();
        out.resize(len, 0);
        out
    }
    let floats = |v: &[f32]| v.iter().flat_map(|f| f.to_le_bytes()).collect::<Vec<u8>>();
    let pivot = |n: &str, parent: u32, t: [f32; 3], q: [f32; 4]| {
        let mut out = name(n, 16);
        out.extend(parent.to_le_bytes());
        out.extend(floats(&t));
        out.extend(floats(&[0.0; 3]));
        out.extend(floats(&q));
        out
    };
    let mut pivots = vec![pivot(
        "ROOTTRANSFORM",
        u32::MAX,
        [0.0; 3],
        [0.0, 0.0, 0.0, 1.0],
    )];
    for &(n, t, q) in bones {
        pivots.push(pivot(n, 0, t, q));
    }
    let mut header = (4u32 << 16).to_le_bytes().to_vec();
    header.extend(name(model, 16));
    header.extend((pivots.len() as u32).to_le_bytes());
    header.extend(floats(&[0.0; 3]));
    let mut tree = chunk(0x101, false, &header);
    tree.extend(chunk(0x102, false, &pivots.concat()));
    let mut file = chunk(0x100, true, &tree);
    let mut header = (1u32 << 16).to_le_bytes().to_vec();
    header.extend(0u32.to_le_bytes());
    header.extend(name(model, 16));
    header.extend(name(model, 16));
    file.extend(chunk(0x700, true, &chunk(0x701, false, &header)));
    file
}

/// `Art\W3D\AIRFIELD.w3d`: a hangar internal bone at the model's (10, 0, 1),
/// a parking place at (30, 0, 0) and `HELIPARK01` at (20, 0, 2).
fn airfield_art() -> RefCell<ArtLibrary> {
    let w3d = w3d_model(
        "AIRFIELD",
        &[
            ("RUNWAY1PARK1HAN", [10.0, 0.0, 1.0], [0.0, 0.0, 0.0, 1.0]),
            ("RUNWAY1PARKING1", [30.0, 0.0, 0.0], [0.0, 0.0, 0.0, 1.0]),
            ("HELIPARK01", [20.0, 0.0, 2.0], [0.0, 0.0, 0.0, 1.0]),
        ],
    );
    RefCell::new(ArtLibrary::new(move |name| {
        Ok(name
            .eq_ignore_ascii_case(b"Art\\W3D\\AIRFIELD.w3d")
            .then(|| w3d.clone()))
    }))
}
