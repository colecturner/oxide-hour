// `ChinookAIUpdate::isIdle` and `isAvailableForSupplying` ask the container
// whether anyone wants to enter or leave it at the time of the call
// (`OpenContain::hasObjectsWantingToEnterOrExit`). A rider leaving a landed
// Chinook is still in `AIExitState` when `OpenContain::exitObjectViaDoor`
// asks whether its container is idle, so the Chinook is not taken off the
// pathfind map and re-marked at its own position, and the rider keeps the
// cell it stands on as its exit end (`OpenContain.cpp:1006-1022`). In a
// crafted Flooded Plains replay the port moved the rider three cells away.
use iron_dunes_core::dict::{Dict, DictValue};
use iron_dunes_core::random::Random;
use iron_dunes_data::GameData;
use iron_dunes_formats::ini::LoadType;
use iron_dunes_logic::body::BodyGlobals;
use iron_dunes_logic::frame::update_objects;
use iron_dunes_logic::minefield::MinefieldGlobals;
use iron_dunes_logic::module::{AiStateId, ChinookFlightStatus, CommandSource, ModuleState};
use iron_dunes_logic::object::{new_object, set_position, NewObjectContext, ObjectList};
use iron_dunes_logic::player::{NewGameContext, PlayerList};
use iron_dunes_logic::team::TeamFactory;
use iron_dunes_logic::terrain::Terrain;
use iron_dunes_logic::{partition, pathfind};
use iron_dunes_map::height_map::WorldHeightMap;
use iron_dunes_map::sides::{SidesInfo, SidesList};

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
Locomotor Taxi
  Surfaces = GROUND
  Appearance = FOUR_WHEELS
  Speed = 10
  TurnRate = 90
  Acceleration = 10
  Braking = 10
End
Locomotor Rotor
  Surfaces = AIR
  Appearance = HOVER
  ZAxisBehavior = SURFACE_RELATIVE_HEIGHT
  PreferredHeight = 10
  PreferredHeightDamping = 0.5
  Speed = 60
  TurnRate = 360
  Acceleration = 600
  Lift = 1800
  Braking = 600
  SpeedLimitZ = 60
  AllowAirborneMotiveForce = Yes
End
Object Trooper
  KindOf = INFANTRY
  TransportSlotCount = 1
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
Object Airlifter
  KindOf = VEHICLE
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100
    InitialHealth = 100
  End
  Behavior = PhysicsBehavior ModuleTag_Physics
    Mass = 10
  End
  Behavior = ChinookAIUpdate ModuleTag_AI
    MaxBoxes = 2
    SupplyWarehouseActionDelay = 3
    SupplyWarehouseScanDistance = 300
  End
  Behavior = TransportContain ModuleTag_Contain
    ContainMax = 2
    Slots = 2
    AllowInsideKindOf = INFANTRY
  End
  ; A Chinook dies slowly; an InstantDeathBehavior would destroy it at once.
  Behavior = SlowDeathBehavior ModuleTag_Die
    DestructionDelay = 100000
  End
  Locomotor = SET_NORMAL Rotor
  Locomotor = SET_TAXIING Taxi
  Geometry = CYLINDER
  GeometryMajorRadius = 5
End
Object Hauler
  KindOf = VEHICLE TRANSPORT
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 200
    InitialHealth = 200
  End
  Behavior = PhysicsBehavior ModuleTag_Physics
    Mass = 5
  End
  Behavior = AIUpdateInterface ModuleTag_AI
  End
  Behavior = TransportContain ModuleTag_Contain
    ContainMax = 2
    Slots = 2
    AllowInsideKindOf = INFANTRY
    ExitDelay = 30
  End
  Locomotor = SET_NORMAL Legs
  Geometry = CYLINDER
  GeometryMajorRadius = 8
End
";

fn with_game<F>(f: F)
where
    F: for<'a> FnOnce(&mut ObjectList, &mut NewObjectContext<'a>),
{
    let mut data = GameData::default();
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
    let height_map = WorldHeightMap {
        width: 61,
        height: 41,
        data: vec![0; 61 * 41],
        boundaries: vec![(60, 40)],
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
        terrain: Some(&terrain),
        art: None,
    };
    pathfind::new_map(&mut list, &ctx);
    f(&mut list, &mut ctx);
}

fn ai_module(list: &ObjectList, object: usize) -> usize {
    list.objects[object]
        .modules
        .iter()
        .rposition(|m| matches!(m.state, ModuleState::Ai(_)))
        .unwrap()
}

fn ai_of(list: &ObjectList, object: usize) -> &iron_dunes_logic::module::AiState {
    let module = ai_module(list, object);
    match &list.objects[object].modules[module].state {
        ModuleState::Ai(ai) => ai,
        _ => unreachable!("an AI module"),
    }
}

fn frame(list: &mut ObjectList, ctx: &mut NewObjectContext<'_>) {
    pathfind::process_pathfind_queue(list, ctx, ctx.frame).unwrap();
    partition::update(list, ctx).unwrap();
    update_objects(list, ctx).unwrap();
}

/// A Chinook that has landed with a rider wanting to leave is not idle, so
/// the rider's exit does not take it off the pathfind map: its goal cell
/// stays where the landing left it.
#[test]
fn a_rider_leaving_a_landed_chinook_does_not_find_it_idle() {
    with_game(|list, ctx| {
        let team = ctx.players.players[1].default_team.unwrap();
        let airlifter = ctx.things.find_index(b"Airlifter").unwrap();
        let chinook = new_object(list, ctx, airlifter, Some(team), 0).unwrap();
        set_position(list, ctx, chinook, [200.0, 200.0, 0.0]).unwrap();
        let module = ai_module(list, chinook);
        let ModuleState::Ai(ai) = &mut list.objects[chinook].modules[module].state else {
            unreachable!()
        };
        ai.chinook = Some(ChinookFlightStatus::Flying);
        ai.machine.as_mut().unwrap().state = AiStateId::Idle;
        let trooper = ctx.things.find_index(b"Trooper").unwrap();
        let rider = new_object(list, ctx, trooper, Some(team), 0).unwrap();
        set_position(list, ctx, rider, [200.0, 200.0, 0.0]).unwrap();
        iron_dunes_logic::contain::add_to_transport(list, ctx, chinook, rider).unwrap();
        iron_dunes_logic::ai::evacuate::group_evacuate(
            list,
            ctx,
            &[chinook],
            CommandSource::Player,
        )
        .unwrap();
        let mut landed_goal = None;
        for _ in 0..600 {
            if ai_of(list, chinook).chinook == Some(ChinookFlightStatus::Landed)
                && landed_goal.is_none()
                && list.objects[rider].contained_by.is_some()
            {
                landed_goal = Some(ai_of(list, chinook).pathfind_goal_cell);
            }
            frame(list, ctx);
            if list.objects[rider].contained_by.is_none() {
                break;
            }
        }
        assert_eq!(list.objects[rider].contained_by, None, "the rider left");
        let landed_goal = landed_goal.expect("the Chinook landed with the rider aboard");
        assert_eq!(
            ai_of(list, chinook).pathfind_goal_cell,
            landed_goal,
            "the exit left the Chinook on the pathfind map as it was"
        );
    });
}

/// A rider walking to board a landed Chinook keeps it waiting. Once the rider
/// is effectively dead the container's `OpenContain::update` prunes it
/// (`pruneDeadWanters`), though its enter state lasts until its own AI update,
/// and the Chinook stops waiting at once. In a crafted Flash Effect replay
/// the port kept waiting for a dead Missile Defender and took off a frame late.
#[test]
fn a_dead_rider_on_its_way_in_is_pruned_by_the_container_update() {
    with_game(|list, ctx| {
        let team = ctx.players.players[1].default_team.unwrap();
        let airlifter = ctx.things.find_index(b"Airlifter").unwrap();
        let chinook = new_object(list, ctx, airlifter, Some(team), 0).unwrap();
        set_position(list, ctx, chinook, [200.0, 200.0, 0.0]).unwrap();
        let module = ai_module(list, chinook);
        let ModuleState::Ai(ai) = &mut list.objects[chinook].modules[module].state else {
            unreachable!()
        };
        ai.chinook = Some(ChinookFlightStatus::Landed);
        ai.machine.as_mut().unwrap().state = AiStateId::Idle;
        let trooper = ctx.things.find_index(b"Trooper").unwrap();
        let rider = new_object(list, ctx, trooper, Some(team), 0).unwrap();
        set_position(list, ctx, rider, [150.0, 200.0, 0.0]).unwrap();
        let rider_ai = ai_module(list, rider);
        iron_dunes_logic::ai::moving::ai_enter(
            list,
            ctx,
            rider,
            rider_ai,
            chinook,
            CommandSource::Player,
        )
        .unwrap();
        assert!(
            matches!(
                ai_of(list, rider).machine.as_ref().unwrap().state,
                AiStateId::Enter(_)
            ),
            "the rider walks to board"
        );
        use iron_dunes_logic::ai::chinook::{
            has_objects_wanting_to_enter_or_exit as waiting, prune_dead_wanters,
        };
        assert!(waiting(list, chinook), "a living rider on its way in waits");
        prune_dead_wanters(list, chinook);
        assert!(waiting(list, chinook), "a living rider is not pruned");
        list.objects[rider].effectively_dead = true;
        assert!(
            waiting(list, chinook),
            "dead, it still counts until the container's update"
        );
        prune_dead_wanters(list, chinook);
        assert!(
            matches!(
                ai_of(list, rider).machine.as_ref().unwrap().state,
                AiStateId::Enter(_)
            ),
            "its enter state lasts"
        );
        assert!(!waiting(list, chinook), "the update pruned the dead rider");
    });
}

/// `OpenContain::xfer` saves `m_objectEnterExitInfo` after `pruneDeadWanters`
/// has erased a dead wanter, so a load in the frame between the wanter's death
/// and its own AI update still finds it gone. The port keeps the erasure as
/// the wanter's mark, in the object extras.
#[test]
fn a_pruned_wanter_stays_pruned_across_a_save() {
    use iron_dunes_core::xfer::{XferLoad, XferSave};
    use std::io::Cursor;
    with_game(|list, ctx| {
        let team = ctx.players.players[1].default_team.unwrap();
        let airlifter = ctx.things.find_index(b"Airlifter").unwrap();
        let chinook = new_object(list, ctx, airlifter, Some(team), 0).unwrap();
        set_position(list, ctx, chinook, [200.0, 200.0, 0.0]).unwrap();
        let module = ai_module(list, chinook);
        let ModuleState::Ai(ai) = &mut list.objects[chinook].modules[module].state else {
            unreachable!()
        };
        ai.chinook = Some(ChinookFlightStatus::Landed);
        ai.machine.as_mut().unwrap().state = AiStateId::Idle;
        let trooper = ctx.things.find_index(b"Trooper").unwrap();
        let rider = new_object(list, ctx, trooper, Some(team), 0).unwrap();
        set_position(list, ctx, rider, [150.0, 200.0, 0.0]).unwrap();
        let rider_ai = ai_module(list, rider);
        iron_dunes_logic::ai::moving::ai_enter(
            list,
            ctx,
            rider,
            rider_ai,
            chinook,
            CommandSource::Player,
        )
        .unwrap();
        use iron_dunes_logic::ai::chinook::{
            has_objects_wanting_to_enter_or_exit as waiting, prune_dead_wanters,
        };
        list.objects[rider].effectively_dead = true;
        prune_dead_wanters(list, chinook);
        assert!(!waiting(list, chinook), "the update pruned the dead rider");
        let mut bytes = Vec::new();
        {
            let mut save = XferSave::new(Cursor::new(&mut bytes));
            iron_dunes_logic::object_xfer::xfer_object_extras(&mut save, list, ctx).unwrap();
        }
        list.objects[rider].enter_exit_pruned = false;
        assert!(
            waiting(list, chinook),
            "without the mark it would count again"
        );
        let mut load = XferLoad::new(Cursor::new(&bytes[..]));
        iron_dunes_logic::object_xfer::xfer_object_extras(&mut load, list, ctx).unwrap();
        assert!(
            !waiting(list, chinook),
            "a load keeps the rider pruned, as retail's saved map does"
        );
    });
}

/// A rider deleted on its way in (a script removes it) leaves its enter state
/// without `onExit`: `~AIUpdateInterface` halts the machine, so no
/// `WANTS_NEITHER` erases it from `m_objectEnterExitInfo`. The Chinook still
/// waits until its container's update prunes the entry whose object is gone.
/// MD_CHI05: a Ranger walking to a landed Chinook was removed at 632, and
/// retail's Chinook took off at 634, a frame after the port's. The entry is
/// saved with the container.
#[test]
fn a_deleted_rider_on_its_way_in_counts_until_the_container_update() {
    use iron_dunes_core::xfer::{XferLoad, XferSave};
    use std::io::Cursor;
    with_game(|list, ctx| {
        let team = ctx.players.players[1].default_team.unwrap();
        let airlifter = ctx.things.find_index(b"Airlifter").unwrap();
        let chinook = new_object(list, ctx, airlifter, Some(team), 0).unwrap();
        set_position(list, ctx, chinook, [200.0, 200.0, 0.0]).unwrap();
        let module = ai_module(list, chinook);
        let ModuleState::Ai(ai) = &mut list.objects[chinook].modules[module].state else {
            unreachable!()
        };
        ai.chinook = Some(ChinookFlightStatus::Landed);
        ai.machine.as_mut().unwrap().state = AiStateId::Idle;
        let trooper = ctx.things.find_index(b"Trooper").unwrap();
        let rider = new_object(list, ctx, trooper, Some(team), 0).unwrap();
        set_position(list, ctx, rider, [150.0, 200.0, 0.0]).unwrap();
        let rider_ai = ai_module(list, rider);
        iron_dunes_logic::ai::moving::ai_enter(
            list,
            ctx,
            rider,
            rider_ai,
            chinook,
            CommandSource::Player,
        )
        .unwrap();
        use iron_dunes_logic::ai::chinook::{
            has_objects_wanting_to_enter_or_exit as waiting, prune_dead_wanters,
        };
        assert!(waiting(list, chinook), "a living rider on its way in waits");
        iron_dunes_logic::destroy::destroy_object(list, ctx, rider).unwrap();
        iron_dunes_logic::destroy::process_destroy_list(list, ctx).unwrap();
        assert!(
            !list.registered.contains(&rider),
            "the rider has left the object list"
        );
        assert!(
            waiting(list, chinook),
            "its entry outlives it until the container's update"
        );
        let mut bytes = Vec::new();
        {
            let mut save = XferSave::new(Cursor::new(&mut bytes));
            iron_dunes_logic::object_xfer::xfer_object_extras(&mut save, list, ctx).unwrap();
        }
        prune_dead_wanters(list, chinook);
        assert!(!waiting(list, chinook), "the update pruned the entry");
        let mut load = XferLoad::new(Cursor::new(&bytes[..]));
        iron_dunes_logic::object_xfer::xfer_object_extras(&mut load, list, ctx).unwrap();
        assert!(waiting(list, chinook), "a load keeps the unpruned entry");
    });
}
