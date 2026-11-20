// `ChinookAIUpdate::isAvailableForSupplying` (reference/ea-ChinookAIUpdate.cpp
// 1006-1017, and the same in the community copy): after the supply truck
// check, a Chinook is unavailable without a container, while anyone wants to
// enter or leave it, while it holds anyone, or with an overlord-style
// container. The want is the snapshot `ChinookAIUpdate::update` keeps in
// `chinook_waiting`.
use oxide_hour_core::dict::{Dict, DictValue};
use oxide_hour_core::random::Random;
use oxide_hour_data::GameData;
use oxide_hour_formats::ini::LoadType;
use oxide_hour_logic::ai::moving::ai_enter;
use oxide_hour_logic::body::BodyGlobals;
use oxide_hour_logic::frame::update_objects;
use oxide_hour_logic::minefield::MinefieldGlobals;
use oxide_hour_logic::module::{
    AiStateId, ChinookFlightStatus, CommandSource, ModuleState, SupplyTruckState,
};
use oxide_hour_logic::object::{new_object, set_position, NewObjectContext, ObjectList};
use oxide_hour_logic::partition;
use oxide_hour_logic::pathfind;
use oxide_hour_logic::player::{NewGameContext, PlayerList, PlayerType};
use oxide_hour_logic::team::TeamFactory;
use oxide_hour_logic::terrain::Terrain;
use oxide_hour_logic::upgrade::on_build_complete;
use oxide_hour_map::height_map::WorldHeightMap;
use oxide_hour_map::sides::{SidesInfo, SidesList};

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
Locomotor Wheels
  Surfaces = GROUND
  Speed = 30
  MinSpeed = 1
  Acceleration = 100
  Braking = 100
  TurnRate = 360
  MinTurnSpeed = 0
  Appearance = FOUR_WHEELS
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
Object SupplyDump
  KindOf = STRUCTURE IMMOBILE SUPPLY_SOURCE
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100
    InitialHealth = 100
  End
  Behavior = SupplyWarehouseCreate ModuleTag_Create
  End
  Behavior = SupplyWarehouseDockUpdate ModuleTag_Dock
    StartingBoxes = 5
    NumberApproachPositions = 2
  End
  Geometry = BOX
  GeometryMajorRadius = 10
  GeometryMinorRadius = 10
  GeometryHeight = 10
End
Object SupplyDepot
  KindOf = STRUCTURE IMMOBILE
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100
    InitialHealth = 100
  End
  Behavior = SupplyCenterCreate ModuleTag_Create
  End
  Behavior = SupplyCenterDockUpdate ModuleTag_Dock
    NumberApproachPositions = 2
  End
  Geometry = BOX
  GeometryMajorRadius = 10
  GeometryMinorRadius = 10
  GeometryHeight = 10
End
Object Chinook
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
  Locomotor = SET_NORMAL Rotor
  Geometry = CYLINDER
  GeometryMajorRadius = 5
End
Object OverlordChinook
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
  Behavior = OverlordContain ModuleTag_Contain
    Slots = 2
    AllowInsideKindOf = INFANTRY
  End
  Locomotor = SET_NORMAL Rotor
  Geometry = CYLINDER
  GeometryMajorRadius = 5
End
Object HelixChinook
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
  Behavior = HelixContain ModuleTag_Contain
    ContainMax = 2
    Slots = 2
    AllowInsideKindOf = INFANTRY
  End
  Locomotor = SET_NORMAL Rotor
  Geometry = CYLINDER
  GeometryMajorRadius = 5
End
Object Truck
  KindOf = HARVESTER
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100
    InitialHealth = 100
  End
  Behavior = SupplyTruckAIUpdate ModuleTag_AI
    MaxBoxes = 2
    SupplyWarehouseActionDelay = 3
    SupplyWarehouseScanDistance = 300
  End
  Locomotor = SET_NORMAL Wheels
  Geometry = CYLINDER
  GeometryMajorRadius = 5
  GeometryHeight = 5
End
";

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
    let player = 1;
    // A computer avoids the human-only shroud check in
    // `canTransferSuppliesAt`; the fixture is not testing shroud.
    players.players[player].player_type = PlayerType::Computer;
    let team = players.players[player].default_team.unwrap();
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
    f(&mut list, &mut ctx, player, team);
}

fn spawn(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    name: &[u8],
    team: usize,
    position: [f32; 3],
) -> usize {
    let template = ctx.things.find_index(name).expect("a template");
    let object = new_object(list, ctx, template, Some(team), 0).expect("an object");
    set_position(list, ctx, object, position).expect("a position");
    object
}

fn ai_module(list: &ObjectList, object: usize) -> usize {
    list.objects[object]
        .modules
        .iter()
        .position(|m| matches!(m.state, ModuleState::Ai(_)))
        .expect("an AI module")
}

fn ai_state(list: &ObjectList, object: usize) -> &oxide_hour_logic::module::AiState {
    let module = ai_module(list, object);
    let ModuleState::Ai(state) = &list.objects[object].modules[module].state else {
        unreachable!("an AI module")
    };
    state
}

fn ai_state_mut(list: &mut ObjectList, object: usize) -> &mut oxide_hour_logic::module::AiState {
    let module = ai_module(list, object);
    let ModuleState::Ai(state) = &mut list.objects[object].modules[module].state else {
        unreachable!("an AI module")
    };
    state
}

/// Put the supply truck machine in `SupplyTruckWantsToPickUpOrDeliverBoxes`,
/// the state whose search asks `isAvailableForSupplying`.
fn want_supplies(list: &mut ObjectList, object: usize) {
    ai_state_mut(list, object).supply_truck = Some(SupplyTruckState::Wanting);
}

fn is_docking(list: &ObjectList, object: usize) -> bool {
    matches!(
        ai_state(list, object).machine.as_ref().map(|m| &m.state),
        Some(AiStateId::Dock(_))
    )
}

/// `OpenContain::addToContain` as far as an integration test can reach: the
/// rider is in the container's list and knows where it is.
fn contain(list: &mut ObjectList, ctx: &NewObjectContext<'_>, container: usize, rider: usize) {
    let module = list.objects[container]
        .modules
        .iter()
        .position(|m| matches!(m.state, ModuleState::Transport(_)))
        .expect("a transport");
    let ModuleState::Transport(contain) = &mut list.objects[container].modules[module].state else {
        unreachable!("a transport")
    };
    contain.contained.push(rider);
    list.set_contained_by(rider, Some(container));
    list.objects[rider].contained_by_frame = ctx.frame;
}

/// Run updates until the object docks, but no further than `frames`.
fn docks_within(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    object: usize,
    frames: u32,
) -> bool {
    for _ in 0..frames {
        update_objects(list, ctx).expect("an update without an error");
        if is_docking(list, object) {
            return true;
        }
    }
    false
}

#[test]
fn an_empty_chinook_docks_but_one_with_an_enter_wanting_does_not() {
    with_game(|list, ctx, _player, team| {
        spawn(list, ctx, b"SupplyDump", team, [160.0, 160.0, 0.0]);
        let chinook = spawn(list, ctx, b"Chinook", team, [100.0, 160.0, 0.0]);
        partition::update(list, ctx).unwrap();
        assert!(!ai_state(list, chinook).chinook_waiting);
        want_supplies(list, chinook);
        assert!(
            docks_within(list, ctx, chinook, 4),
            "an empty Chinook with nobody wanting in docks"
        );
    });

    with_game(|list, ctx, _player, team| {
        spawn(list, ctx, b"SupplyDump", team, [160.0, 160.0, 0.0]);
        let chinook = spawn(list, ctx, b"Chinook", team, [100.0, 160.0, 0.0]);
        // Far enough away that the enter state is still pending when the
        // supply state runs.
        let rider = spawn(list, ctx, b"Trooper", team, [10.0, 10.0, 0.0]);
        partition::update(list, ctx).unwrap();
        ai_enter(
            list,
            ctx,
            rider,
            ai_module(list, rider),
            chinook,
            CommandSource::Ai,
        )
        .unwrap();
        assert!(matches!(
            ai_state(list, rider).machine.as_ref().unwrap().state,
            AiStateId::Enter(_)
        ));
        want_supplies(list, chinook);
        let mut saw_waiting = false;
        for _ in 0..6 {
            update_objects(list, ctx).expect("a refusal is not an error");
            // `ChinookAIUpdate::update` has seen the rider's enter state.
            saw_waiting |= ai_state(list, chinook).chinook_waiting;
            assert!(
                !is_docking(list, chinook),
                "a Chinook with someone entering it does not dock"
            );
        }
        assert!(saw_waiting, "the Chinook's update saw the enter state");
    });
}

#[test]
fn a_chinook_carrying_a_rider_does_not_dock() {
    with_game(|list, ctx, _player, team| {
        spawn(list, ctx, b"SupplyDump", team, [160.0, 160.0, 0.0]);
        let chinook = spawn(list, ctx, b"Chinook", team, [100.0, 160.0, 0.0]);
        let rider = spawn(list, ctx, b"Trooper", team, [10.0, 10.0, 0.0]);
        contain(list, ctx, chinook, rider);
        partition::update(list, ctx).unwrap();
        want_supplies(list, chinook);
        for _ in 0..4 {
            update_objects(list, ctx).expect("a refusal is not an error");
            assert!(
                !is_docking(list, chinook),
                "a Chinook with a rider does not dock"
            );
        }
    });
}

#[test]
fn overlord_and_helix_containers_do_not_dock() {
    with_game(|list, ctx, _player, team| {
        spawn(list, ctx, b"SupplyDump", team, [160.0, 160.0, 0.0]);
        let overlord = spawn(list, ctx, b"OverlordChinook", team, [100.0, 160.0, 0.0]);
        let helix = spawn(list, ctx, b"HelixChinook", team, [100.0, 180.0, 0.0]);
        partition::update(list, ctx).unwrap();
        want_supplies(list, overlord);
        want_supplies(list, helix);
        for _ in 0..4 {
            update_objects(list, ctx).expect("a refusal is not an error");
            assert!(
                !is_docking(list, overlord),
                "an overlord-style container does not dock"
            );
            assert!(
                !is_docking(list, helix),
                "a helix-style container does not dock"
            );
        }
    });
}

#[test]
fn a_waiting_chinook_with_boxes_does_not_dock_a_supply_center() {
    with_game(|list, ctx, _player, team| {
        let center = spawn(list, ctx, b"SupplyDepot", team, [160.0, 160.0, 0.0]);
        on_build_complete(list, center, ctx).unwrap();
        let chinook = spawn(list, ctx, b"Chinook", team, [100.0, 160.0, 0.0]);
        partition::update(list, ctx).unwrap();
        {
            let state = ai_state_mut(list, chinook);
            state.number_boxes = 1;
        }
        want_supplies(list, chinook);
        assert!(
            docks_within(list, ctx, chinook, 4),
            "a Chinook with boxes docks the supply center when nobody waits"
        );
    });

    with_game(|list, ctx, player, team| {
        let center = spawn(list, ctx, b"SupplyDepot", team, [160.0, 160.0, 0.0]);
        on_build_complete(list, center, ctx).unwrap();
        assert!(ctx.players.players[player]
            .supply_centers
            .contains(&list.objects[center].id));
        let chinook = spawn(list, ctx, b"Chinook", team, [100.0, 160.0, 0.0]);
        let rider = spawn(list, ctx, b"Trooper", team, [10.0, 10.0, 0.0]);
        partition::update(list, ctx).unwrap();
        ai_enter(
            list,
            ctx,
            rider,
            ai_module(list, rider),
            chinook,
            CommandSource::Ai,
        )
        .unwrap();
        {
            let state = ai_state_mut(list, chinook);
            // A landed Chinook keeps its boxes; a take-off for the waiting
            // rider would drop them (`begin_flight`).
            state.chinook = Some(ChinookFlightStatus::Landed);
            state.number_boxes = 1;
        }
        want_supplies(list, chinook);
        let mut saw_waiting = false;
        for _ in 0..6 {
            update_objects(list, ctx).expect("a refusal is not an error");
            saw_waiting |= ai_state(list, chinook).chinook_waiting;
            assert!(
                !is_docking(list, chinook),
                "a waiting Chinook with boxes does not dock a supply center"
            );
        }
        assert!(saw_waiting, "the Chinook's update saw the enter state");
    });
}

#[test]
fn a_non_chinook_supply_truck_is_unaffected() {
    with_game(|list, ctx, _player, team| {
        spawn(list, ctx, b"SupplyDump", team, [160.0, 160.0, 0.0]);
        let truck = spawn(list, ctx, b"Truck", team, [100.0, 160.0, 0.0]);
        partition::update(list, ctx).unwrap();
        {
            let state = ai_state_mut(list, truck);
            // This snapshot belongs to a Chinook; a supply truck ignores it.
            state.chinook_waiting = true;
            state.supply_truck = Some(SupplyTruckState::Wanting);
        }
        assert!(
            docks_within(list, ctx, truck, 4),
            "a supply truck still docks with a Chinook's waiting flag set"
        );
    });
}

/// `SupplyTruckStateMachine`'s docking conditions leave for wanting on
/// `ownerAvailableForSupplying`: idle *and* `isAvailableForSupplying`
/// (reference/ea-SupplyTruckAIUpdate.cpp 432 and 795-812). A Chinook that is
/// idle after its dock but still carries a rider stays docking; it does not
/// go on to want, fail and regroup (which draws a `findPositionAround`
/// angle). Crafted p1-fallenempire-hard-ffa4: Chinook 263 still carrying
/// object 527 regrouped at 22282 in the port.
#[test]
fn an_idle_docking_chinook_with_a_rider_stays_docking() {
    with_game(|list, ctx, _player, team| {
        let chinook = spawn(list, ctx, b"Chinook", team, [100.0, 160.0, 0.0]);
        let rider = spawn(list, ctx, b"Trooper", team, [10.0, 10.0, 0.0]);
        contain(list, ctx, chinook, rider);
        partition::update(list, ctx).unwrap();
        ai_state_mut(list, chinook).supply_truck = Some(SupplyTruckState::Docking);
        for _ in 0..3 {
            update_objects(list, ctx).unwrap();
            assert_eq!(
                ai_state(list, chinook).supply_truck,
                Some(SupplyTruckState::Docking),
                "a Chinook with a rider left the docking state"
            );
        }
    });

    with_game(|list, ctx, _player, team| {
        let chinook = spawn(list, ctx, b"Chinook", team, [100.0, 160.0, 0.0]);
        partition::update(list, ctx).unwrap();
        ai_state_mut(list, chinook).supply_truck = Some(SupplyTruckState::Docking);
        for _ in 0..3 {
            update_objects(list, ctx).unwrap();
        }
        assert_ne!(
            ai_state(list, chinook).supply_truck,
            Some(SupplyTruckState::Docking),
            "an empty idle Chinook goes on from docking"
        );
    });
}
