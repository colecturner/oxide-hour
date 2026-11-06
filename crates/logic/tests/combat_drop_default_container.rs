// `AIUpdateInterface::privateCombatDrop`'s default (`AICMD_COMBATDROP`): a
// unit with no bespoke combat-drop state empties its container through the
// container's own `removeAllContained(FALSE)` path and leaves its AI alone.
// `ChinookAIUpdate`'s override still runs its player-target gate and its drop
// state machine, and the generic default never preempts it. `aiDoCommand`'s
// gate and a railed transport's player filter apply before dispatch.
use iron_dunes_core::dict::{Dict, DictValue};
use iron_dunes_core::random::Random;
use iron_dunes_data::GameData;
use iron_dunes_formats::ini::LoadType;
use iron_dunes_logic::body::BodyGlobals;
use iron_dunes_logic::command_button::do_command_button_at_object;
use iron_dunes_logic::frame::update_objects;
use iron_dunes_logic::minefield::MinefieldGlobals;
use iron_dunes_logic::module::{AiStateId, CommandSource, ModuleState};
use iron_dunes_logic::object::{new_object, set_position, NewObjectContext, ObjectList};
use iron_dunes_logic::player::{NewGameContext, PlayerList, PlayerType};
use iron_dunes_logic::properties::DISABLED_HELD;
use iron_dunes_logic::team::TeamFactory;
use iron_dunes_logic::terrain::Terrain;
use iron_dunes_map::height_map::WorldHeightMap;
use iron_dunes_map::sides::{SidesInfo, SidesList};

const OBJECTS: &str = "\
PlayerTemplate FactionAmerica
  Side = America
  PlayableSide = Yes
End
Locomotor Stride
  Surfaces = GROUND
  Speed = 60
  MinSpeed = 0
  Acceleration = 200
  Braking = 200
  TurnRate = 360
  Appearance = TWO_LEGS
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
End
Object GenericTransport
  KindOf = VEHICLE
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 200
    InitialHealth = 200
  End
  Behavior = TransportContain ModuleTag_Contain
    ContainMax = 2
    Slots = 2
    AllowInsideKindOf = INFANTRY
    InitialPayload = Rifleman 1
  End
  Behavior = AIUpdateInterface ModuleTag_AI
  End
  Locomotor = SET_NORMAL Stride
  Geometry = CYLINDER
  GeometryMajorRadius = 8.0
  GeometryHeight = 4.0
End
Object Rifleman
  KindOf = INFANTRY
  TransportSlotCount = 1
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100
    InitialHealth = 100
  End
  Behavior = AIUpdateInterface ModuleTag_AI
  End
  Locomotor = SET_NORMAL Stride
  Geometry = CYLINDER
  GeometryMajorRadius = 4.0
  GeometryHeight = 8.0
End
Object DropLifter
  KindOf = VEHICLE AIRCRAFT
  Behavior = PhysicsBehavior ModuleTag_Physics
    Mass = 10
  End
  Behavior = ChinookAIUpdate ModuleTag_AI
    MinDropHeight = 5
    NumRopes = 2
  End
  Behavior = TransportContain ModuleTag_Contain
    ContainMax = 2
    Slots = 2
    AllowInsideKindOf = INFANTRY
    InitialPayload = Rifleman 1
  End
  Locomotor = SET_NORMAL Rotor
  Geometry = CYLINDER
  GeometryMajorRadius = 5.0
End
Object ForbidTransport
  KindOf = VEHICLE
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 200
    InitialHealth = 200
  End
  Behavior = TransportContain ModuleTag_Contain
    ContainMax = 2
    Slots = 2
    AllowInsideKindOf = INFANTRY
    InitialPayload = Rifleman 1
  End
  Behavior = AIUpdateInterface ModuleTag_AI
    ForbidPlayerCommands = Yes
  End
  Locomotor = SET_NORMAL Stride
  Geometry = CYLINDER
  GeometryMajorRadius = 8.0
  GeometryHeight = 4.0
End
Object JetTransport
  KindOf = VEHICLE AIRCRAFT
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 200
    InitialHealth = 200
  End
  Behavior = TransportContain ModuleTag_Contain
    ContainMax = 2
    Slots = 2
    AllowInsideKindOf = INFANTRY
    InitialPayload = Rifleman 1
  End
  Behavior = JetAIUpdate ModuleTag_AI
    NeedsRunway = No
  End
  Locomotor = SET_NORMAL Rotor
  Geometry = CYLINDER
  GeometryMajorRadius = 8.0
  GeometryHeight = 4.0
End
Object TrainTransport
  KindOf = VEHICLE
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 200
    InitialHealth = 200
  End
  Behavior = TransportContain ModuleTag_Contain
    ContainMax = 2
    Slots = 2
    AllowInsideKindOf = INFANTRY
    InitialPayload = Rifleman 1
  End
  Behavior = RailedTransportAIUpdate ModuleTag_AI
  End
  Locomotor = SET_NORMAL Stride
  Geometry = CYLINDER
  GeometryMajorRadius = 8.0
  GeometryHeight = 4.0
End
Object OverlordCarrier
  KindOf = VEHICLE
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 200
    InitialHealth = 200
  End
  Behavior = OverlordContain ModuleTag_Contain
    Slots = 1
    AllowInsideKindOf = PORTABLE_STRUCTURE
    PayloadTemplateName = PortableBunker
  End
  Behavior = AIUpdateInterface ModuleTag_AI
  End
  Locomotor = SET_NORMAL Stride
  Geometry = BOX
  GeometryMajorRadius = 10.0
  GeometryMinorRadius = 8.0
  GeometryHeight = 5.0
End
Object PortableBunker
  KindOf = PORTABLE_STRUCTURE
  TransportSlotCount = 1
  Body = StructureBody ModuleTag_Body
    MaxHealth = 100
    InitialHealth = 100
  End
  Behavior = TransportContain ModuleTag_Contain
    ContainMax = 2
    Slots = 2
    AllowInsideKindOf = INFANTRY
    InitialPayload = Rifleman 1
  End
  Geometry = BOX
  GeometryMajorRadius = 6.0
  GeometryMinorRadius = 6.0
  GeometryHeight = 8.0
End
Object GarrisonBunker
  KindOf = STRUCTURE
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100
    InitialHealth = 100
  End
  Behavior = GarrisonContain ModuleTag_Contain
    ContainMax = 2
    AllowInsideKindOf = INFANTRY
  End
  Geometry = BOX
  GeometryMajorRadius = 15.0
  GeometryMinorRadius = 15.0
  GeometryHeight = 20.0
End
Object FactionBunker
  KindOf = STRUCTURE FS_BASE_DEFENSE
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100
    InitialHealth = 100
  End
  Behavior = GarrisonContain ModuleTag_Contain
    ContainMax = 2
    AllowInsideKindOf = INFANTRY
  End
  Geometry = BOX
  GeometryMajorRadius = 15.0
  GeometryMinorRadius = 15.0
  GeometryHeight = 20.0
End
CommandButton Command_CombatDrop
  Command = COMBATDROP
End
";

fn with_game<F>(f: F)
where
    F: for<'a> FnOnce(&mut ObjectList, &mut NewObjectContext<'a>),
{
    let mut data = GameData::default();
    data.load_ini(OBJECTS.as_bytes(), LoadType::Overwrite, None)
        .unwrap();
    let height_map = WorldHeightMap {
        width: 41,
        height: 41,
        data: vec![0; 41 * 41],
        boundaries: vec![(40, 40)],
        ..WorldHeightMap::default()
    };
    let terrain = Terrain::new(&height_map, &[], false);
    let mut keys = std::mem::take(&mut data.name_keys);
    let mut sides = SidesList::default();
    for name in ["", "Human"] {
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
    iron_dunes_logic::pathfind::new_map(&mut list, &ctx);
    iron_dunes_logic::ai_player::new_map(&mut list, &mut ctx).unwrap();
    f(&mut list, &mut ctx);
}

fn spawn(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    name: &[u8],
    team: Option<usize>,
    pos: [f32; 3],
) -> usize {
    let template = ctx.things.find_index(name).expect("a template");
    let object = new_object(list, ctx, template, team, 0).unwrap();
    set_position(list, ctx, object, pos).unwrap();
    object
}

fn contained(list: &ObjectList, object: usize) -> Vec<usize> {
    let module = list.objects[object]
        .modules
        .iter()
        .position(|m| {
            matches!(
                m.state,
                ModuleState::Transport(_) | ModuleState::Overlord(_)
            )
        })
        .expect("a contain module");
    match &list.objects[object].modules[module].state {
        ModuleState::Transport(contain) | ModuleState::Overlord(contain) => {
            contain.contained.clone()
        }
        _ => unreachable!("a contain module"),
    }
}

fn ai_state(list: &ObjectList, object: usize) -> AiStateId {
    let module = list.objects[object]
        .modules
        .iter()
        .rposition(|m| matches!(m.state, ModuleState::Ai(_)))
        .expect("an AI module");
    let ModuleState::Ai(ai) = &list.objects[object].modules[module].state else {
        unreachable!("an AI module");
    };
    ai.machine.as_ref().expect("a state machine").state.clone()
}

fn order(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    object: usize,
    target: usize,
    source: CommandSource,
) -> std::io::Result<()> {
    let button = ctx
        .commands
        .find_button(b"Command_CombatDrop")
        .expect("a combat drop button");
    do_command_button_at_object(list, ctx, object, button, target, source)
}

/// The human player whose command this is.
fn human_player(ctx: &NewObjectContext<'_>) -> usize {
    ctx.players
        .players
        .iter()
        .position(|p| p.player_type == PlayerType::Human)
        .expect("a human player")
}

/// `PartitionManager::revealMapForPlayerPermanently`: every cell is seen.
fn reveal_map(list: &mut ObjectList, player: usize) {
    list.partition.reveal_map_for_player_permanently(player);
}

/// Three frames make an `InitialPayload` transport's riders.
fn make_payload(list: &mut ObjectList, ctx: &mut NewObjectContext<'_>) {
    for _ in 0..3 {
        update_objects(list, ctx).unwrap();
    }
}

#[test]
fn a_non_chinook_combat_drop_empties_its_transport() {
    with_game(|list, ctx| {
        let mine = ctx.players.players[1].default_team;
        let neutral = ctx.players.players[0].default_team;
        let transport = spawn(list, ctx, b"GenericTransport", mine, [100.0, 200.0, 0.0]);
        let bunker = spawn(list, ctx, b"GarrisonBunker", neutral, [300.0, 200.0, 0.0]);
        make_payload(list, ctx);
        reveal_map(list, human_player(ctx));

        let riders = contained(list, transport);
        assert_eq!(riders.len(), 1);
        let rider = riders[0];
        assert_eq!(list.objects[rider].contained_by, Some(transport));

        // `AIUpdateInterface::privateCombatDrop` ignores the target and calls
        // `OpenContain::removeAllContained(FALSE)`.
        order(list, ctx, transport, bunker, CommandSource::Player).unwrap();

        assert_eq!(list.objects[rider].contained_by, None);
        assert!(contained(list, transport).is_empty());
        assert!(!list.objects[rider].effectively_dead);
        assert_eq!(ai_state(list, transport), AiStateId::Idle);
        // The rider is let out at the transport, not killed or left held.
        assert_eq!(
            list.objects[rider].position,
            list.objects[transport].position
        );
        assert_eq!(list.objects[rider].disabled_mask & (1 << DISABLED_HELD), 0);
    });
}

#[test]
fn a_non_chinook_default_has_no_target_relationship_gate() {
    with_game(|list, ctx| {
        let mine = ctx.players.players[1].default_team;
        let neutral = ctx.players.players[0].default_team;
        let transport = spawn(list, ctx, b"GenericTransport", mine, [100.0, 200.0, 0.0]);
        // A faction structure is rejected by `ChinookAIUpdate::privateCombatDrop`'s
        // player gate; the base default never reads the target at all.
        let bunker = spawn(list, ctx, b"FactionBunker", neutral, [300.0, 200.0, 0.0]);
        make_payload(list, ctx);
        reveal_map(list, human_player(ctx));
        let rider = contained(list, transport)[0];

        order(list, ctx, transport, bunker, CommandSource::Player).unwrap();

        assert_eq!(list.objects[rider].contained_by, None);
        assert!(contained(list, transport).is_empty());
        assert!(!list.objects[rider].effectively_dead);
    });
}

#[test]
fn a_chinook_player_drop_rejected_by_the_target_gate_keeps_its_riders() {
    with_game(|list, ctx| {
        let mine = ctx.players.players[1].default_team;
        let neutral = ctx.players.players[0].default_team;
        let chinook = spawn(list, ctx, b"DropLifter", mine, [100.0, 200.0, 0.0]);
        let bunker = spawn(list, ctx, b"FactionBunker", neutral, [300.0, 200.0, 0.0]);
        make_payload(list, ctx);
        reveal_map(list, human_player(ctx));
        let rider = contained(list, chinook)[0];

        // `ActionManager::canEnterObject(..., COMBATDROP_INTO)` refuses the
        // faction structure, so the drop is silently ignored.
        order(list, ctx, chinook, bunker, CommandSource::Player).unwrap();

        assert_eq!(list.objects[rider].contained_by, Some(chinook));
        assert_eq!(contained(list, chinook), [rider]);
        assert!(!list.objects[rider].effectively_dead);
        assert_eq!(ai_state(list, chinook), AiStateId::Idle);
    });
}

#[test]
fn a_forbidden_player_combat_drop_is_ignored_but_a_script_order_is_not() {
    with_game(|list, ctx| {
        let mine = ctx.players.players[1].default_team;
        let neutral = ctx.players.players[0].default_team;
        let transport = spawn(list, ctx, b"ForbidTransport", mine, [100.0, 200.0, 0.0]);
        let bunker = spawn(list, ctx, b"GarrisonBunker", neutral, [300.0, 200.0, 0.0]);
        make_payload(list, ctx);
        reveal_map(list, human_player(ctx));
        let rider = contained(list, transport)[0];

        // `isAllowedToRespondToAiCommands` refuses a player's command to a
        // module that forbids them, before storing or dispatching anything.
        order(list, ctx, transport, bunker, CommandSource::Player).unwrap();
        assert_eq!(list.objects[rider].contained_by, Some(transport));
        assert_eq!(contained(list, transport), [rider]);

        // Only the player's source is filtered; a script's still drops.
        order(list, ctx, transport, bunker, CommandSource::Script).unwrap();
        assert_eq!(list.objects[rider].contained_by, None);
        assert!(contained(list, transport).is_empty());
    });
}

#[test]
fn a_railed_transport_ignores_a_players_combat_drop_but_not_a_scripts() {
    with_game(|list, ctx| {
        let mine = ctx.players.players[1].default_team;
        let neutral = ctx.players.players[0].default_team;
        let transport = spawn(list, ctx, b"TrainTransport", mine, [100.0, 200.0, 0.0]);
        let bunker = spawn(list, ctx, b"GarrisonBunker", neutral, [300.0, 200.0, 0.0]);
        make_payload(list, ctx);
        reveal_map(list, human_player(ctx));
        let rider = contained(list, transport)[0];

        // `RailedTransportAIUpdate::aiDoCommand` passes only execute-transit
        // and evacuate from the player; every other player command returns.
        order(list, ctx, transport, bunker, CommandSource::Player).unwrap();
        assert_eq!(list.objects[rider].contained_by, Some(transport));
        assert_eq!(contained(list, transport), [rider]);

        order(list, ctx, transport, bunker, CommandSource::Script).unwrap();
        assert_eq!(list.objects[rider].contained_by, None);
        assert!(contained(list, transport).is_empty());
    });
}

#[test]
fn a_sleeping_computer_transport_ignores_the_combat_drop_order() {
    with_game(|list, ctx| {
        // `isAllowedToRespondToAiCommands` reads the controller and mood: a
        // computer player's sleeping unit ignores the order even from a
        // script.
        ctx.players.players[1].player_type = PlayerType::Computer;
        let mine = ctx.players.players[1].default_team;
        let neutral = ctx.players.players[0].default_team;
        let transport = spawn(list, ctx, b"GenericTransport", mine, [100.0, 200.0, 0.0]);
        let bunker = spawn(list, ctx, b"GarrisonBunker", neutral, [300.0, 200.0, 0.0]);
        make_payload(list, ctx);
        let rider = contained(list, transport)[0];
        let module = list.objects[transport]
            .modules
            .iter()
            .rposition(|m| matches!(m.state, ModuleState::Ai(_)))
            .expect("an AI module");
        let ModuleState::Ai(ai) = &mut list.objects[transport].modules[module].state else {
            unreachable!("an AI module");
        };
        ai.attitude = -2; // `AI_SLEEP`.

        order(list, ctx, transport, bunker, CommandSource::Script).unwrap();

        assert_eq!(list.objects[rider].contained_by, Some(transport));
        assert_eq!(contained(list, transport), [rider]);
    });
}

#[test]
fn a_non_chinook_jet_replays_a_pending_drop_through_the_base_default() {
    with_game(|list, ctx| {
        let mine = ctx.players.players[1].default_team;
        let neutral = ctx.players.players[0].default_team;
        let transport = spawn(list, ctx, b"JetTransport", mine, [100.0, 200.0, 0.0]);
        let bunker = spawn(list, ctx, b"GarrisonBunker", neutral, [300.0, 200.0, 0.0]);
        make_payload(list, ctx);
        reveal_map(list, human_player(ctx));
        let rider = contained(list, transport)[0];

        // Parked at an airfield: the setup `getProducerLocation` would leave,
        // with no producer to take off from modelled.
        let module = list.objects[transport]
            .modules
            .iter()
            .rposition(|m| matches!(m.state, ModuleState::Ai(_)))
            .expect("an AI module");
        let ModuleState::Ai(ai) = &mut list.objects[transport].modules[module].state else {
            unreachable!("an AI module");
        };
        let jet = ai.jet.as_mut().expect("a jet's state");
        jet.has_producer_location = true;
        jet.allow_air_loco = false;

        // A parked jet stores the command until it has taken off. Replaying
        // it must reach `privateCombatDrop`'s base default, not the Chinook
        // override that would read the Chinook module data.
        order(list, ctx, transport, bunker, CommandSource::Player).unwrap();
        assert_eq!(contained(list, transport), [rider]);

        for _ in 0..30 {
            update_objects(list, ctx).unwrap();
        }

        assert_eq!(list.objects[rider].contained_by, None);
        assert!(contained(list, transport).is_empty());
        assert!(!list.objects[rider].effectively_dead);
    });
}

#[test]
fn a_redirected_overlord_empties_its_riders_container_not_itself() {
    with_game(|list, ctx| {
        let mine = ctx.players.players[1].default_team;
        let neutral = ctx.players.players[0].default_team;
        let overlord = spawn(list, ctx, b"OverlordCarrier", mine, [100.0, 200.0, 0.0]);
        let bunker = spawn(list, ctx, b"GarrisonBunker", neutral, [300.0, 200.0, 0.0]);
        reveal_map(list, human_player(ctx));
        let portable = contained(list, overlord)[0];
        // A portable structure's own initial payload is not made while it is
        // held; put a rifleman on its list directly, as entering would.
        let rider = spawn(list, ctx, b"Rifleman", mine, [100.0, 200.0, 0.0]);
        let module = list.objects[portable]
            .modules
            .iter()
            .position(|m| matches!(m.state, ModuleState::Transport(_)))
            .expect("a transport module");
        let ModuleState::Transport(contain) = &mut list.objects[portable].modules[module].state
        else {
            unreachable!("a transport module");
        };
        contain.contained.push(rider);
        list.objects[rider].contained_by = Some(portable);
        assert_eq!(list.objects[portable].contained_by, Some(overlord));
        assert_eq!(list.objects[rider].contained_by, Some(portable));

        // `OverlordContain::removeAllContained` delegates to the portable
        // structure's own container; the structure stays on the overlord.
        order(list, ctx, overlord, bunker, CommandSource::Player).unwrap();

        assert_eq!(list.objects[rider].contained_by, None);
        assert!(contained(list, portable).is_empty());
        assert_eq!(list.objects[portable].contained_by, Some(overlord));
        assert_eq!(contained(list, overlord), [portable]);
        assert!(!list.objects[rider].effectively_dead);
    });
}

#[test]
fn a_chinook_combat_drop_still_enters_the_state_machine() {
    with_game(|list, ctx| {
        let mine = ctx.players.players[1].default_team;
        let neutral = ctx.players.players[0].default_team;
        let chinook = spawn(list, ctx, b"DropLifter", mine, [100.0, 200.0, 0.0]);
        let bunker = spawn(list, ctx, b"GarrisonBunker", neutral, [300.0, 200.0, 0.0]);
        make_payload(list, ctx);
        let rider = contained(list, chinook)[0];

        // A script's order skips the player-only gate, and the Chinook's own
        // `privateCombatDrop` sets MOVE_TO_COMBAT_DROP instead of reaching the
        // default that empties the container.
        order(list, ctx, chinook, bunker, CommandSource::Script).unwrap();

        assert!(matches!(
            ai_state(list, chinook),
            AiStateId::ChinookMoveToBuilding(_)
        ));
        assert_eq!(list.objects[rider].contained_by, Some(chinook));
        assert_eq!(contained(list, chinook), [rider]);
    });
}
