// `GarrisonContain::exitObjectViaDoor` and `OpenContain::isExitBusy`, with
// `TransportContain::isSpecificRiderFreeToExit` asking the container's layer.
// A garrison scatters from the building's centre (front/back when its
// locomotor cannot stand there), keeps a non-enclosing rider's station x/y
// and drops it to the ground, and is never busy; a transport rider may leave
// onto a bridge where its locomotor can stand. A garrison that moves or turns
// forgets its stations and deals them out again.
use oxide_hour_core::dict::{Dict, DictValue};
use oxide_hour_core::random::Random;
use oxide_hour_data::GameData;
use oxide_hour_formats::ini::LoadType;
use oxide_hour_logic::ai::deliver::ai_exit;
use oxide_hour_logic::ai::moving::ai_enter;
use oxide_hour_logic::ai_player::new_map;
use oxide_hour_logic::body::BodyGlobals;
use oxide_hour_logic::frame::update_objects;
use oxide_hour_logic::minefield::MinefieldGlobals;
use oxide_hour_logic::module::{CommandSource, ModuleState};
use oxide_hour_logic::object::{new_object, set_layer, set_position, NewObjectContext, ObjectList};
use oxide_hour_logic::partition;
use oxide_hour_logic::pathfind;
use oxide_hour_logic::pathfind::destination::adjust_to_possible_destination;
use oxide_hour_logic::player::{NewGameContext, PlayerList};
use oxide_hour_logic::properties::DISABLED_HELD;
use oxide_hour_logic::team::TeamFactory;
use oxide_hour_logic::terrain::{Bridge, BridgeInfo, Terrain};
use oxide_hour_map::height_map::WorldHeightMap;
use oxide_hour_map::sides::{SidesInfo, SidesList};

const OBJECTS: &str = "\
PlayerTemplate FactionAmerica
  Side = America
  PlayableSide = Yes
End
Locomotor Legs
  MinSpeed = 0
  Surfaces = GROUND
  Speed = 30
  MinTurnSpeed = 0
  TurnRate = 360
  Acceleration = 100
  Braking = 100
  Appearance = TWO_LEGS
End
Object Bunker
  KindOf = STRUCTURE IMMOBILE
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100
    InitialHealth = 100
  End
  Behavior = GarrisonContain ModuleTag_Contain
    ContainMax = 2
    AllowInsideKindOf = INFANTRY
    IsEnclosingContainer = Yes
  End
  Behavior = DestroyDie ModuleTag_Die
  End
  Geometry = CYLINDER
  GeometryMajorRadius = 20
  GeometryHeight = 20
End
Object OpenBunker
  KindOf = STRUCTURE IMMOBILE
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100
    InitialHealth = 100
  End
  Behavior = GarrisonContain ModuleTag_Contain
    ContainMax = 2
    AllowInsideKindOf = INFANTRY
    IsEnclosingContainer = No
  End
  Behavior = DestroyDie ModuleTag_Die
  End
  Geometry = CYLINDER
  GeometryMajorRadius = 20
  GeometryHeight = 20
End
Object GI
  KindOf = INFANTRY
  TransportSlotCount = 1
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100
    InitialHealth = 100
  End
  Behavior = AIUpdateInterface ModuleTag_AI
  End
  Locomotor = SET_NORMAL Legs
  Behavior = DestroyDie ModuleTag_Die
  End
  Geometry = CYLINDER
  GeometryMajorRadius = 4
  GeometryHeight = 8
End
Object Transport
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 200
    InitialHealth = 200
  End
  Behavior = TransportContain ModuleTag_Contain
    Slots = 1
    InitialPayload = GI 1
  End
  Geometry = CYLINDER
  GeometryMajorRadius = 10
  GeometryHeight = 5
End
Object FallingGI
  KindOf = INFANTRY
  TransportSlotCount = 1
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100
    InitialHealth = 100
  End
  Behavior = AIUpdateInterface ModuleTag_AI
  End
  Behavior = PhysicsBehavior ModuleTag_Physics
  End
  Locomotor = SET_NORMAL Legs
  Geometry = CYLINDER
  GeometryMajorRadius = 4
  GeometryHeight = 8
End
Object PhysicsTransport
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 200
    InitialHealth = 200
  End
  Behavior = TransportContain ModuleTag_Contain
    Slots = 1
    InitialPayload = FallingGI 1
    DelayExitInAir = Yes
  End
  Geometry = CYLINDER
  GeometryMajorRadius = 10
  GeometryHeight = 5
End
Object Deck
  KindOf = STRUCTURE IMMOBILE BRIDGE
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100
    InitialHealth = 100
  End
  Behavior = BridgeBehavior ModuleTag_Bridge
  End
  Geometry = BOX
  GeometryMajorRadius = 100
  GeometryMinorRadius = 20
End
Bridge Deck
End
";

/// The garrison tests use a flat map without a bridge; the bridge test puts
/// a clear deck over the ground near cell (10,10).
fn with_game<F>(with_bridge: bool, f: F)
where
    F: for<'a> FnOnce(&mut ObjectList, &mut NewObjectContext<'a>, usize, usize),
{
    let mut data = GameData::default();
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
        .position(|p| p.player_type == oxide_hour_logic::player::PlayerType::Human)
        .expect("a human player");
    let computer = players
        .players
        .iter()
        .position(|p| p.ai.is_some())
        .expect("a computer player");
    let height_map = WorldHeightMap {
        width: 41,
        height: 41,
        data: vec![0; 41 * 41],
        boundaries: vec![(40, 40)],
        ..WorldHeightMap::default()
    };
    let terrain = Terrain::new(&height_map, &[], false);
    let mut list = ObjectList::default();
    list.partition.init(&data.global_data, Some(&terrain));
    if with_bridge {
        // A level deck 20 above the ground, so its cells are clear.
        list.bridges.push(Bridge::new(
            b"Deck".to_vec(),
            BridgeInfo {
                from: [95.0, 105.0, 20.0],
                to: [205.0, 105.0, 20.0],
                bridge_width: 40.0,
                from_left: [95.0, 125.0, 20.0],
                from_right: [95.0, 85.0, 20.0],
                to_left: [205.0, 125.0, 20.0],
                to_right: [205.0, 85.0, 20.0],
            },
        ));
        let deck = list.pathfinder.add_bridge(0);
        list.bridges[0].layer = deck;
        assert_ne!(deck, oxide_hour_logic::object::LAYER_GROUND);
    }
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
    pos: [f32; 3],
) -> usize {
    let object = new_object(list, ctx, template(ctx, name), Some(team), 0).unwrap();
    set_position(list, ctx, object, pos).unwrap();
    object
}

fn ai_module(list: &ObjectList, object: usize) -> usize {
    list.objects[object]
        .modules
        .iter()
        .rposition(|m| matches!(m.state, ModuleState::Ai(_)))
        .expect("an AI module")
}

fn garrison_module(list: &ObjectList, object: usize) -> usize {
    list.objects[object]
        .modules
        .iter()
        .position(|m| matches!(m.state, ModuleState::Garrison(_)))
        .expect("a garrison module")
}

fn contained_riders(list: &ObjectList, building: usize) -> Vec<usize> {
    let module = list.objects[building]
        .modules
        .iter()
        .position(|m| {
            matches!(
                m.state,
                ModuleState::Garrison(_) | ModuleState::Transport(_)
            )
        })
        .expect("a container module");
    match &list.objects[building].modules[module].state {
        ModuleState::Garrison(state) => state.contain.contained.clone(),
        ModuleState::Transport(contain) => contain.contained.clone(),
        _ => unreachable!("a container module"),
    }
}

/// Order the rider into the building through `AIEnterState`, as a player
/// or script order does.
fn enter_garrison(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    building: usize,
    rider: usize,
) {
    partition::update(list, ctx).unwrap();
    update_objects(list, ctx).unwrap();
    let module = ai_module(list, rider);
    ai_enter(list, ctx, rider, module, building, CommandSource::Script).unwrap();
    for _ in 0..600 {
        update_objects(list, ctx).unwrap();
        if list.objects[rider].contained_by == Some(building) {
            return;
        }
    }
    panic!("the rider did not enter the garrison");
}

fn set_station(list: &mut ObjectList, building: usize, rider: usize, position: [f32; 3]) {
    let rider_id = list.objects[rider].id;
    let module = garrison_module(list, building);
    let ModuleState::Garrison(state) = &mut list.objects[building].modules[module].state else {
        unreachable!("a garrison");
    };
    state.stations = vec![(position, rider_id)];
}

fn machine_goal(list: &ObjectList, object: usize) -> [f32; 3] {
    let module = ai_module(list, object);
    let ModuleState::Ai(ai) = &list.objects[object].modules[module].state else {
        unreachable!("an AI module");
    };
    ai.machine
        .as_ref()
        .expect("an AI state machine")
        .goal_position
}

fn expected_exit_goal(
    list: &ObjectList,
    ctx: &NewObjectContext<'_>,
    container: usize,
    rider: usize,
) -> [f32; 3] {
    let mut goal = list.objects[container].position;
    assert!(
        adjust_to_possible_destination(list, ctx, rider, &mut goal).unwrap(),
        "the container's position is a possible destination"
    );
    goal
}

#[test]
fn enclosing_garrison_rider_exits_at_the_container() {
    with_game(false, |list, ctx, human, computer| {
        let bunker_team = ctx.players.players[human].default_team.unwrap();
        let rider_team = ctx.players.players[computer].default_team.unwrap();
        let bunker = spawn(list, ctx, b"Bunker", bunker_team, [100.0, 100.0, 0.0]);
        assert_eq!(list.objects[bunker].orientation, 0.0);
        let original_team = list.objects[bunker].team;
        let rider = spawn(list, ctx, b"GI", rider_team, [100.0, 100.0, 0.0]);
        enter_garrison(list, ctx, bunker, rider);

        // The enclosing container took the rider to its centre and joined
        // its player.
        assert_eq!(list.objects[rider].contained_by, Some(bunker));
        assert_eq!(list.objects[rider].position, [100.0, 100.0, 0.0]);
        assert_eq!(list.objects[bunker].team, rider_team);
        assert_eq!(contained_riders(list, bunker), [rider]);

        let module = ai_module(list, rider);
        ai_exit(list, ctx, rider, module).unwrap();
        update_objects(list, ctx).unwrap();

        assert_eq!(list.objects[rider].contained_by, None);
        let ground = ctx.terrain.unwrap().ground_height(100.0, 100.0);
        assert_eq!(list.objects[rider].position, [100.0, 100.0, ground]);
        assert_eq!(list.objects[rider].orientation, 0.0);
        assert_eq!(list.objects[rider].disabled_mask & (1 << DISABLED_HELD), 0);
        // `WEAPONBONUSCONDITION_GARRISONED` is bit 0.
        assert_eq!(list.objects[rider].weapon_bonus_condition & 1, 0);
        // `OBJECT_STATUS_CAN_ATTACK` is bit 2.
        assert_eq!(list.objects[bunker].status & (1 << 2), 0);
        assert_eq!(list.objects[bunker].team, original_team);
        assert_eq!(
            machine_goal(list, rider),
            expected_exit_goal(list, ctx, bunker, rider)
        );
    });
}

/// `NAMED_SET_EVAC_LEFT_OR_RIGHT`'s `EVAC_TO_LEFT` (1) and `EVAC_TO_RIGHT`
/// (2): the rider starts in a random pocket beside the building, in its
/// local frame (orientation 0, so the building's +y is its left), and walks
/// ten half-widths out to that side.
#[test]
fn garrison_evac_disposition_sends_riders_to_a_side() {
    for (disposition, side) in [(1, 1.0f32), (2, -1.0f32)] {
        with_game(false, |list, ctx, human, computer| {
            let bunker_team = ctx.players.players[human].default_team.unwrap();
            let rider_team = ctx.players.players[computer].default_team.unwrap();
            let bunker = spawn(list, ctx, b"Bunker", bunker_team, [100.0, 100.0, 0.0]);
            let rider = spawn(list, ctx, b"GI", rider_team, [100.0, 100.0, 0.0]);
            enter_garrison(list, ctx, bunker, rider);
            oxide_hour_logic::contain::set_evac_disposition(list, bunker, disposition);

            let module = ai_module(list, rider);
            ai_exit(list, ctx, rider, module).unwrap();
            update_objects(list, ctx).unwrap();

            assert_eq!(list.objects[rider].contained_by, None);
            let geometry = list.objects[bunker].geometry;
            let (half_length, half_width) = (geometry.major_radius, geometry.minor_radius);
            let [x, y, _] = list.objects[rider].position;
            assert!((x - 100.0).abs() <= half_length / 4.0, "{x}");
            let offset = (y - 100.0) * side;
            assert!(
                offset >= half_width / 2.0 && offset <= half_width * 2.0,
                "{y}"
            );
            let goal = machine_goal(list, rider);
            assert!((goal[0] - 100.0).abs() <= half_length, "{goal:?}");
            assert!((goal[1] - 100.0) * side > half_width * 2.0, "{goal:?}");
        });
    }
}

#[test]
fn non_enclosing_garrison_keeps_the_station_xy_and_drops_to_ground() {
    with_game(false, |list, ctx, human, computer| {
        let bunker_team = ctx.players.players[human].default_team.unwrap();
        let rider_team = ctx.players.players[computer].default_team.unwrap();
        let bunker = spawn(list, ctx, b"OpenBunker", bunker_team, [100.0, 100.0, 0.0]);
        assert_eq!(list.objects[bunker].orientation, 0.0);
        let original_team = list.objects[bunker].team;
        let rider = spawn(list, ctx, b"GI", rider_team, [100.0, 100.0, 0.0]);
        enter_garrison(list, ctx, bunker, rider);

        // The building's art gives its first station point; without art the
        // fixture supplies the original-derived STATION bone value.
        set_station(list, bunker, rider, [110.0, 100.0, 20.0]);
        for _ in 0..3 {
            update_objects(list, ctx).unwrap();
        }
        assert_eq!(list.objects[rider].position, [110.0, 100.0, 20.0]);

        let module = ai_module(list, rider);
        ai_exit(list, ctx, rider, module).unwrap();
        update_objects(list, ctx).unwrap();

        assert_eq!(list.objects[rider].contained_by, None);
        let ground = ctx.terrain.unwrap().ground_height(110.0, 100.0);
        // `onRemoving` only drops the z of a non-enclosing rider's station.
        assert_eq!(list.objects[rider].position, [110.0, 100.0, ground]);
        assert_eq!(list.objects[rider].orientation, 0.0);
        assert_eq!(list.objects[bunker].team, original_team);
        // The exit path still starts and ends at the container's position.
        assert_eq!(
            machine_goal(list, rider),
            expected_exit_goal(list, ctx, bunker, rider)
        );
    });
}

#[test]
fn garrison_exit_is_never_busy() {
    with_game(false, |list, ctx, human, computer| {
        let bunker_team = ctx.players.players[human].default_team.unwrap();
        let rider_team = ctx.players.players[computer].default_team.unwrap();
        let bunker = spawn(list, ctx, b"Bunker", bunker_team, [100.0, 100.0, 0.0]);
        let rider = spawn(list, ctx, b"GI", rider_team, [100.0, 100.0, 0.0]);
        enter_garrison(list, ctx, bunker, rider);

        // `GarrisonContain` inherits `OpenContain::isExitBusy`, which is
        // always FALSE; a transport's delay must not hold it.
        let module = garrison_module(list, bunker);
        let ModuleState::Garrison(state) = &mut list.objects[bunker].modules[module].state else {
            unreachable!("a garrison");
        };
        state.contain.frame_exit_not_busy = u32::MAX;

        let module = ai_module(list, rider);
        ai_exit(list, ctx, rider, module).unwrap();
        update_objects(list, ctx).unwrap();

        assert_eq!(list.objects[rider].contained_by, None);
    });
}

#[test]
fn transport_rider_on_a_bridge_uses_the_container_layer() {
    with_game(true, |list, ctx, _human, _computer| {
        let player = ctx.players.players[0].default_team.unwrap();
        let deck = list.bridges[0].layer;

        let transport = spawn(list, ctx, b"Transport", player, [105.0, 105.0, 20.0]);
        set_layer(list, ctx, transport, deck).unwrap();
        // `REAL_TO_INT_FLOOR(105 / 10)` is pathfinder cell (10, 10).
        assert_eq!(
            (list.objects[transport].position[0] / pathfind::PATHFIND_CELL_SIZE_F).floor() as i32,
            10
        );
        assert_eq!(
            (list.objects[transport].position[1] / pathfind::PATHFIND_CELL_SIZE_F).floor() as i32,
            10
        );
        for _ in 0..3 {
            update_objects(list, ctx).unwrap();
        }
        let riders = contained_riders(list, transport);
        assert_eq!(riders.len(), 1);
        let rider = riders[0];
        assert!(list.objects[rider].contained_by == Some(transport));
        assert!(rider_has_ground_locomotor(list, rider));
        // The ground beneath the deck is water: only the container's own
        // clear deck cell can say the Legs rider may stand there.
        set_ground_cell(list, [105.0, 105.0, 0.0], pathfind::CellType::Water);
        assert_eq!(
            list.pathfinder.cell(10, 10).expect("a ground cell").kind,
            pathfind::CellType::Water
        );

        let module = ai_module(list, rider);
        ai_exit(list, ctx, rider, module).unwrap();
        update_objects(list, ctx).unwrap();

        // The container's layer is the deck, whose cell is clear, so the
        // Legs rider may leave; the old code stopped by name.
        assert_eq!(list.objects[rider].contained_by, None);

        // A ground transport over water cannot put the same rider out.
        let grounded = spawn(list, ctx, b"Transport", player, [305.0, 305.0, 0.0]);
        for _ in 0..3 {
            update_objects(list, ctx).unwrap();
        }
        let riders = contained_riders(list, grounded);
        assert_eq!(riders.len(), 1);
        let rider = riders[0];
        set_ground_cell(list, [305.0, 305.0, 0.0], pathfind::CellType::Water);

        let module = ai_module(list, rider);
        ai_exit(list, ctx, rider, module).unwrap();
        update_objects(list, ctx).unwrap();

        assert_eq!(list.objects[rider].contained_by, Some(grounded));
    });
}

/// `TransportContain`'s "in the air" tests (`isExitBusy` with
/// `DelayExitInAir`, and `onRemoving`'s allow-to-fall) ask
/// `getObject()->isAboveTerrain()`, which `Object::calculateHeightAboveTerrain`
/// measures from the container's own layer (`reference/ea-Object.cpp:2775-2781`,
/// `reference/ea-TransportContain.cpp:396-404, 637`). A transport parked on a
/// bridge deck is not in the air, though the deck is far above the ground, so
/// its rider leaves; one hovering above the ground keeps it inside.
/// g6-airforce-6ffa: a Red Guard left troop crawler 559 on a bridge at frame
/// 6208 and walked its exit path, where the port let it fall instead.
#[test]
fn a_transport_on_a_bridge_is_not_in_the_air() {
    with_game(true, |list, ctx, _human, _computer| {
        let player = ctx.players.players[0].default_team.unwrap();
        let deck = list.bridges[0].layer;
        for (pos, on_deck) in [([105.0, 105.0, 20.0], true), ([305.0, 305.0, 20.0], false)] {
            let transport = spawn(list, ctx, b"PhysicsTransport", player, pos);
            if on_deck {
                set_layer(list, ctx, transport, deck).unwrap();
            }
            for _ in 0..3 {
                update_objects(list, ctx).unwrap();
            }
            let riders = contained_riders(list, transport);
            assert_eq!(riders.len(), 1);
            let rider = riders[0];
            assert_eq!(list.objects[transport].position, pos);

            let module = ai_module(list, rider);
            ai_exit(list, ctx, rider, module).unwrap();
            for _ in 0..30 {
                update_objects(list, ctx).unwrap();
            }
            let expected = if on_deck { None } else { Some(transport) };
            assert_eq!(list.objects[rider].contained_by, expected, "{pos:?}");
            if on_deck {
                // Standing on the deck it has not been allowed to fall.
                assert!(!allowed_to_fall(list, rider));
            }
        }
    });
}

fn allowed_to_fall(list: &ObjectList, object: usize) -> bool {
    list.objects[object].modules.iter().any(|m| {
        matches!(&m.state, ModuleState::Physics(p)
            if p.flags & oxide_hour_logic::physics::ALLOW_TO_FALL != 0)
    })
}

fn rider_has_ground_locomotor(list: &ObjectList, rider: usize) -> bool {
    let module = ai_module(list, rider);
    let ModuleState::Ai(ai) = &list.objects[rider].modules[module].state else {
        unreachable!("an AI module");
    };
    // `SURFACE_TYPE_NAMES[0]` is GROUND.
    ai.current_locomotor.is_some() && ai.locomotor_set.valid_surfaces & 1 != 0
}

fn set_ground_cell(list: &mut ObjectList, pos: [f32; 3], kind: pathfind::CellType) {
    let x = (pos[0] / pathfind::PATHFIND_CELL_SIZE_F).floor() as i32;
    let y = (pos[1] / pathfind::PATHFIND_CELL_SIZE_F).floor() as i32;
    let at = (x * (list.pathfinder.extent_hi[1] + 1) + y) as usize;
    list.pathfinder.cells[at].kind = kind;
}

/// `OpenContain::removeFromContain` returns at once for a rider the
/// building does not contain (reference/ea-OpenContain.cpp:393-411), so a
/// stale exit order for a rider already outside skips `onRemoving`: the
/// rider is not put back at the building, does not look from there again
/// and keeps state `onRemoving` would clear. The rest of
/// `GarrisonContain::exitObjectViaDoor` still runs.
#[test]
fn a_stale_garrison_exit_order_does_not_remove_a_rider_already_out() {
    with_game(false, |list, ctx, human, computer| {
        let bunker_team = ctx.players.players[human].default_team.unwrap();
        let rider_team = ctx.players.players[computer].default_team.unwrap();
        let bunker = spawn(list, ctx, b"Bunker", bunker_team, [100.0, 100.0, 0.0]);
        let rider = spawn(list, ctx, b"GI", rider_team, [100.0, 100.0, 0.0]);
        enter_garrison(list, ctx, bunker, rider);
        let module = ai_module(list, rider);
        ai_exit(list, ctx, rider, module).unwrap();
        update_objects(list, ctx).unwrap();
        assert_eq!(list.objects[rider].contained_by, None);
        // `WEAPONBONUSCONDITION_GARRISONED` (bit 0), which `onRemoving`
        // clears, stands in for any state the remove would touch.
        list.objects[rider].weapon_bonus_condition |= 1;

        let bunker_id = list.objects[bunker].id;
        oxide_hour_logic::ai::deliver::ai_exit_from(
            list,
            ctx,
            rider,
            module,
            CommandSource::Player,
            Some(bunker_id),
        )
        .unwrap();
        update_objects(list, ctx).unwrap();

        assert_eq!(list.objects[rider].contained_by, None);
        assert_eq!(
            list.objects[rider].weapon_bonus_condition & 1,
            1,
            "the rider was not removed from a building it was not in"
        );
    });
}

/// `Object::reactToTransformChange` and `reactToTurretChange` call the
/// container's `containReactToTransformChange`, which is
/// `GarrisonContain::redeployOccupants` for a garrison: the station points
/// are forgotten, reloaded from the art and dealt out again in the riders'
/// order. Retail 00-41-30 frame 16103: a Fire Base's first rider had left,
/// and when its turret next turned the two riders still inside each moved
/// up a station. Without art the reload finds no station, which shows it
/// happened.
#[test]
fn a_garrison_that_moves_forgets_its_stations() {
    with_game(false, |list, ctx, human, computer| {
        let bunker_team = ctx.players.players[human].default_team.unwrap();
        let rider_team = ctx.players.players[computer].default_team.unwrap();
        let bunker = spawn(list, ctx, b"OpenBunker", bunker_team, [100.0, 100.0, 0.0]);
        let rider = spawn(list, ctx, b"GI", rider_team, [100.0, 100.0, 0.0]);
        enter_garrison(list, ctx, bunker, rider);
        set_station(list, bunker, rider, [110.0, 100.0, 20.0]);
        let module = garrison_module(list, bunker);
        let stations = |list: &ObjectList| {
            let ModuleState::Garrison(state) = &list.objects[bunker].modules[module].state else {
                unreachable!("a garrison");
            };
            (state.stations.len(), state.stations_loaded)
        };

        // Less than a hundredth is no move.
        set_position(list, ctx, bunker, [100.005, 100.0, 0.0]).unwrap();
        assert_eq!(stations(list), (1, true));

        set_position(list, ctx, bunker, [130.0, 100.0, 0.0]).unwrap();
        assert_eq!(stations(list), (0, true));
    });
}
