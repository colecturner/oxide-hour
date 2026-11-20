// `ChinookAIUpdate::privateCombatDrop`'s player-target gate: a player's
// order into a building asks `ActionManager::canEnterObject` in
// `COMBATDROP_INTO` mode, which skips container validity but rejects a
// faction structure, and rejects what is fogged or worse for the human.
// An AI's order skips the gate.
use oxide_hour_core::dict::{Dict, DictValue};
use oxide_hour_core::random::Random;
use oxide_hour_data::GameData;
use oxide_hour_formats::ini::LoadType;
use oxide_hour_logic::body::BodyGlobals;
use oxide_hour_logic::command_button::do_command_button_at_object;
use oxide_hour_logic::frame::update_objects;
use oxide_hour_logic::minefield::MinefieldGlobals;
use oxide_hour_logic::module::{AiStateId, CommandSource, ModuleState};
use oxide_hour_logic::object::{new_object, set_position, NewObjectContext, ObjectList};
use oxide_hour_logic::player::{NewGameContext, PlayerList, PlayerType, Relationship};
use oxide_hour_logic::team::TeamFactory;
use oxide_hour_logic::terrain::Terrain;
use oxide_hour_map::height_map::WorldHeightMap;
use oxide_hour_map::sides::{SidesInfo, SidesList};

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
  End
  Locomotor = SET_NORMAL Rotor
  Geometry = CYLINDER
  GeometryMajorRadius = 5.0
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
Object BareBunker
  KindOf = STRUCTURE
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100
    InitialHealth = 100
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
    players.players[1]
        .relations
        .insert(0, Relationship::Enemies);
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
    oxide_hour_logic::pathfind::new_map(&mut list, &ctx);
    oxide_hour_logic::ai_player::new_map(&mut list, &mut ctx).unwrap();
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

/// Every cell the target is on is fogged for the player:
/// `Object::getShroudedStatus` is `OBJECTSHROUD_FOGGED`.
fn fog_target(list: &mut ObjectList, target: usize, player: usize) {
    let cells = list.partition.data[target]
        .as_ref()
        .expect("a partitioned target")
        .cells
        .clone();
    assert!(!cells.is_empty(), "the target is on the map");
    for cell in cells {
        list.partition.cells[cell].shroud[player].current = 0;
    }
}

#[test]
fn a_player_combat_drop_into_a_non_faction_garrison_bunker_moves_to_the_building() {
    with_game(|list, ctx| {
        let mine = ctx.players.players[1].default_team;
        let neutral = ctx.players.players[0].default_team;
        let chinook = spawn(list, ctx, b"DropLifter", mine, [100.0, 200.0, 0.0]);
        let bunker = spawn(list, ctx, b"GarrisonBunker", neutral, [300.0, 200.0, 0.0]);
        update_objects(list, ctx).unwrap();
        reveal_map(list, human_player(ctx));

        order(list, ctx, chinook, bunker, CommandSource::Player).unwrap();

        // The drop is allowed even though the garrison would not normally
        // take an aircraft: COMBATDROP_INTO skips isValidContainerFor.
        assert!(matches!(
            ai_state(list, chinook),
            AiStateId::ChinookMoveToBuilding(_)
        ));
    });
}

#[test]
fn a_player_combat_drop_into_a_faction_structure_is_silently_ignored() {
    with_game(|list, ctx| {
        let mine = ctx.players.players[1].default_team;
        let neutral = ctx.players.players[0].default_team;
        let chinook = spawn(list, ctx, b"DropLifter", mine, [100.0, 200.0, 0.0]);
        let bunker = spawn(list, ctx, b"FactionBunker", neutral, [300.0, 200.0, 0.0]);
        update_objects(list, ctx).unwrap();
        reveal_map(list, human_player(ctx));

        order(list, ctx, chinook, bunker, CommandSource::Player).unwrap();

        assert_eq!(ai_state(list, chinook), AiStateId::Idle);
    });
}

#[test]
fn a_player_combat_drop_into_a_structure_without_a_contain_is_silently_ignored() {
    with_game(|list, ctx| {
        let mine = ctx.players.players[1].default_team;
        let neutral = ctx.players.players[0].default_team;
        let chinook = spawn(list, ctx, b"DropLifter", mine, [100.0, 200.0, 0.0]);
        let bunker = spawn(list, ctx, b"BareBunker", neutral, [300.0, 200.0, 0.0]);
        update_objects(list, ctx).unwrap();
        reveal_map(list, human_player(ctx));

        order(list, ctx, chinook, bunker, CommandSource::Player).unwrap();

        assert_eq!(ai_state(list, chinook), AiStateId::Idle);
    });
}

#[test]
fn a_player_combat_drop_into_a_fogged_bunker_is_silently_ignored() {
    with_game(|list, ctx| {
        let mine = ctx.players.players[1].default_team;
        let neutral = ctx.players.players[0].default_team;
        let chinook = spawn(list, ctx, b"DropLifter", mine, [100.0, 200.0, 0.0]);
        let bunker = spawn(list, ctx, b"GarrisonBunker", neutral, [300.0, 200.0, 0.0]);
        update_objects(list, ctx).unwrap();
        fog_target(list, bunker, human_player(ctx));

        order(list, ctx, chinook, bunker, CommandSource::Player).unwrap();

        // `isObjectShroudedForAction` rejects the order before the other
        // checks would have allowed it.
        assert_eq!(ai_state(list, chinook), AiStateId::Idle);
    });
}

#[test]
fn an_ai_combat_drop_into_the_same_faction_bunker_still_moves_to_the_building() {
    with_game(|list, ctx| {
        let mine = ctx.players.players[1].default_team;
        let neutral = ctx.players.players[0].default_team;
        let chinook = spawn(list, ctx, b"DropLifter", mine, [100.0, 200.0, 0.0]);
        let bunker = spawn(list, ctx, b"FactionBunker", neutral, [300.0, 200.0, 0.0]);
        update_objects(list, ctx).unwrap();

        // The player-only validity gate is skipped for an AI's order, so
        // even a shrouded target does not stop it.
        order(list, ctx, chinook, bunker, CommandSource::Ai).unwrap();

        assert!(matches!(
            ai_state(list, chinook),
            AiStateId::ChinookMoveToBuilding(_)
        ));
    });
}
