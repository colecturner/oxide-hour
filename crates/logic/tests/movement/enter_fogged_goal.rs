//! `ActionManager::canEnterObject` first asks `isObjectShroudedForAction`:
//! a human player's unit, asked by anything but a script, cannot enter a
//! goal fogged or worse for its player (`Common/RTS/ActionManager.cpp:100-125,
//! 544` in the EA checkout). `AIEnterState::update` asks it every update with
//! the unit's last command source (`reference/ea-AIStates.cpp:6312`), so an
//! enter fails, and the unit goes idle, as soon as its goal is fogged. In
//! 366648 at frame 11599 tunnel defender 9029 was on its way into Battle Bus
//! 6168 when the bus came out of a tunnel far away, in the fog: retail's
//! defender went idle, the port's walked on.
use oxide_hour_core::dict::{Dict, DictValue};
use oxide_hour_core::random::Random;
use oxide_hour_data::GameData;
use oxide_hour_formats::ini::LoadType;
use oxide_hour_logic::ai::moving::ai_enter;
use oxide_hour_logic::body::BodyGlobals;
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
  Speed = 20
  MinSpeed = 0
  Acceleration = 200
  Braking = 200
  TurnRate = 360
  Appearance = TWO_LEGS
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
  GeometryMajorRadius = 3.0
End
Object Hauler
  KindOf = VEHICLE
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100
    InitialHealth = 100
  End
  Behavior = TransportContain ModuleTag_Contain
    ContainMax = 2
    Slots = 2
    AllowInsideKindOf = INFANTRY
  End
  Geometry = BOX
  GeometryMajorRadius = 10.0
  GeometryMinorRadius = 5.0
  GeometryHeight = 10.0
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

fn ai_module(list: &ObjectList, object: usize) -> usize {
    list.objects[object]
        .modules
        .iter()
        .rposition(|m| matches!(m.state, ModuleState::Ai(_)))
        .expect("an AI module")
}

/// A human's rifleman ordered into the hauler with the map revealed, then
/// the hauler fogged for the human; returns the rifleman's state after the
/// next update.
fn enter_then_fog(source: CommandSource) -> (AiStateId, AiStateId) {
    let mut states = None;
    with_game(|list, ctx| {
        let mine = ctx.players.players[1].default_team;
        let rifleman = spawn(list, ctx, b"Rifleman", mine, [60.0, 60.0, 0.0]);
        let hauler = spawn(list, ctx, b"Hauler", mine, [330.0, 330.0, 0.0]);
        update_objects(list, ctx).unwrap();
        let human = human_player(ctx);
        reveal_map(list, human);
        let module = ai_module(list, rifleman);
        ai_enter(list, ctx, rifleman, module, hauler, source).unwrap();
        let entering = ai_state(list, rifleman);
        fog_target(list, hauler, human);
        ctx.frame += 1;
        update_objects(list, ctx).unwrap();
        states = Some((entering, ai_state(list, rifleman)));
    });
    states.expect("the game ran")
}

#[test]
fn a_players_enter_ends_when_its_goal_is_fogged() {
    let (entering, after) = enter_then_fog(CommandSource::Player);
    assert!(matches!(entering, AiStateId::Enter(_)), "{entering:?}");
    assert_eq!(after, AiStateId::Idle);
}

#[test]
fn a_scripted_enter_keeps_going_to_a_fogged_goal() {
    let (entering, after) = enter_then_fog(CommandSource::Script);
    assert!(matches!(entering, AiStateId::Enter(_)), "{entering:?}");
    assert!(matches!(after, AiStateId::Enter(_)), "{after:?}");
}
