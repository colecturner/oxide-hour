// `AISkirmishPlayer::checkBridges`: a unit whose locomotor set cannot
// quickly reach a waypoint looks for a destroyed bridge that joins the two
// points and returns true as soon as one is found, even if its id is
// invalid or no dozer exists. The id goes to `AIPlayer::repairStructure`,
// exactly as retail does, so a valid live damaged bridge joins the repair
// queue; the queue's `updateBridgeRepair` pass does the dozer work. The
// port's `can_repair_object` still refuses `KINDOF_BRIDGE`
// (docs/compatibility/frame-loop.md, "Findings on the frame loop", the
// `find_broken_bridge_for_repair` paragraph), so the last test asserts a real
// bridge-kind object is queued while starting no repair task.
use oxide_hour_core::dict::{Dict, DictValue};
use oxide_hour_core::random::Random;
use oxide_hour_data::GameData;
use oxide_hour_formats::ini::LoadType;
use oxide_hour_logic::ai::skirmish_build::check_bridges;
use oxide_hour_logic::body::BodyGlobals;
use oxide_hour_logic::minefield::MinefieldGlobals;
use oxide_hour_logic::module::{DozerIdle, ModuleState};
use oxide_hour_logic::object::{
    new_object, set_position, NewObjectContext, ObjectId, ObjectList, LAYER_GROUND,
};
use oxide_hour_logic::partition;
use oxide_hour_logic::pathfind;
use oxide_hour_logic::player::{AiKind, NewGameContext, PlayerList, PlayerType};
use oxide_hour_logic::team::TeamFactory;
use oxide_hour_logic::terrain::{Bridge, BridgeInfo, Terrain};
use oxide_hour_map::height_map::WorldHeightMap;
use oxide_hour_map::polygon_trigger::PolygonTrigger;
use oxide_hour_map::sides::{SidesInfo, SidesList};
use oxide_hour_map::terrain_logic::Waypoint;

const OBJECTS: &str = "\
PlayerTemplate FactionAmerica
  Side = America
  PlayableSide = Yes
End
AIData
  StructureSeconds = 10
  Wealthy = 100000
End
Locomotor Legs
  MinSpeed = 1
  Surfaces = GROUND
  Speed = 30
  MinTurnSpeed = 0
  TurnRate = 360
  Acceleration = 100
  Braking = 100
  Appearance = TWO_LEGS
End
Object Scout
  KindOf = VEHICLE
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100
    InitialHealth = 100
  End
  Behavior = AIUpdateInterface ModuleTag_AI
  End
  Locomotor = SET_NORMAL Legs
  Geometry = CYLINDER
  GeometryMajorRadius = 5
  GeometryMinorRadius = 5
  GeometryHeight = 5
End
Object Marker
  KindOf = STRUCTURE IMMOBILE
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100
    InitialHealth = 100
  End
  Geometry = BOX
  GeometryMajorRadius = 5
  GeometryMinorRadius = 5
  GeometryHeight = 5
End
Object Dozer
  KindOf = DOZER
  BuildCost = 300
  BuildTime = 0.1
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100
    InitialHealth = 100
  End
  Behavior = DozerAIUpdate ModuleTag_AI
    RepairHealthPercentPerSecond = 30
    BoredTime = 0
    BoredRange = 1000
  End
  Behavior = PhysicsBehavior ModuleTag_Physics
    Mass = 10
  End
  Locomotor = SET_NORMAL Legs
  Geometry = CYLINDER
  GeometryMajorRadius = 5
  GeometryMinorRadius = 5
  GeometryHeight = 5
End
Object BridgeDeck
  KindOf = STRUCTURE IMMOBILE BRIDGE
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100.0
    InitialHealth = 50.0
  End
  Geometry = BOX
  GeometryMajorRadius = 100.0
  GeometryMinorRadius = 20.0
End
Object BridgePost
  KindOf = STRUCTURE IMMOBILE
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100.0
    InitialHealth = 50.0
  End
  Geometry = BOX
  GeometryMajorRadius = 10.0
  GeometryMinorRadius = 10.0
  GeometryHeight = 10.0
End
Bridge BridgeDeck
End
";

/// Two waypoints: one on the unit's side of the water and one beyond the
/// bridge. Indices are what `check_bridges` takes, as the port's waypoint
/// list does.
fn waypoints() -> Vec<Waypoint> {
    [[150.0, 205.0, 0.0], [550.0, 205.0, 0.0]]
        .into_iter()
        .enumerate()
        .map(|(id, location)| Waypoint {
            id: id as u32,
            name: format!("Waypoint{id}").into_bytes(),
            location,
            path_labels: [Vec::new(), Vec::new(), Vec::new()],
            bi_directional: false,
            links: Vec::new(),
        })
        .collect()
}

/// A 600 by 400 map, all land unless `water` cuts a vertical strip between
/// x 250 and 350. The bridge's ends are at x 200 and 400 along y 205; it is
/// destroyed before the map is classified. `bridge_object` names the object
/// standing for the bridge in the damage system, if any.
fn with_game<F>(
    water: bool,
    destroyed: bool,
    bridge_object: Option<&[u8]>,
    unit_has_ai: bool,
    with_dozer: bool,
    f: F,
) where
    F: for<'a> FnOnce(&mut ObjectList, &mut NewObjectContext<'a>, usize, usize, Option<usize>),
{
    let mut data = GameData::default();
    data.init_upgrade_center();
    data.load_ini(OBJECTS.as_bytes(), LoadType::Overwrite, None)
        .unwrap();
    data.global_data.partition_cell_size = 40.0;
    data.global_data.allowed_height_variation_for_building = 100.0;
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
    let waypoints = waypoints();
    let mut game = NewGameContext {
        name_keys: &mut keys,
        player_templates: &mut data.player_templates,
        default_starting_cash: 0,
        game_info_starting_cash: None,
        force_skirmish_ai: true,
        ranks: &data.ranks,
        network: false,
        waypoints: &waypoints,
    };
    players.new_game(&mut teams, &mut sides, &mut game).unwrap();
    let computer = players
        .players
        .iter()
        .position(|p| p.ai.is_some())
        .expect("a computer player");
    let computer_team = players.players[computer]
        .default_team
        .expect("the computer's team");
    let height_map = WorldHeightMap {
        width: 61,
        height: 41,
        data: vec![0; 61 * 41],
        boundaries: vec![(60, 40)],
        ..WorldHeightMap::default()
    };
    let mut triggers = Vec::new();
    if water {
        triggers.push(PolygonTrigger {
            is_water_area: true,
            points: vec![
                [250, -10, 50],
                [350, -10, 50],
                [350, 410, 50],
                [250, 410, 50],
            ],
            ..PolygonTrigger::default()
        });
    }
    let mut terrain = Terrain::new(&height_map, &triggers, false);
    terrain.waypoints = &waypoints;
    let mut list = ObjectList::default();
    list.partition.init(&data.global_data, Some(&terrain));
    list.bridges.push(Bridge::new(
        b"BridgeDeck".to_vec(),
        BridgeInfo {
            from: [200.0, 205.0, 1.0],
            to: [400.0, 205.0, 1.0],
            bridge_width: 40.0,
            from_left: [200.0, 225.0, 1.0],
            from_right: [200.0, 185.0, 1.0],
            to_left: [400.0, 225.0, 1.0],
            to_right: [400.0, 185.0, 1.0],
        },
    ));
    let deck = list.pathfinder.add_bridge(0);
    list.bridges[0].layer = deck;
    assert_ne!(deck, LAYER_GROUND);
    list.pathfinder.layers[usize::from(deck)].destroyed = destroyed;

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

    if let Some(name) = bridge_object {
        let template = ctx.things.find_index(name).expect("a bridge object");
        let bridge = new_object(&mut list, &mut ctx, template, Some(computer_team), 0).unwrap();
        // A repair post on the unit's side of the water, so a dozer can
        // reach it without crossing the broken layer.
        set_position(&mut list, &ctx, bridge, [180.0, 205.0, 0.0]).unwrap();
        list.bridges[0].object = Some(list.objects[bridge].id);
    }
    let unit_name: &[u8] = if unit_has_ai { b"Scout" } else { b"Marker" };
    let unit = spawn(
        &mut list,
        &mut ctx,
        unit_name,
        computer_team,
        [50.0, 205.0, 0.0],
    );
    let dozer = with_dozer.then(|| {
        spawn(
            &mut list,
            &mut ctx,
            b"Dozer",
            computer_team,
            [50.0, 215.0, 0.0],
        )
    });
    partition::update(&mut list, &mut ctx).unwrap();
    f(&mut list, &mut ctx, computer, unit, dozer);
}

fn spawn(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    name: &[u8],
    team: usize,
    pos: [f32; 3],
) -> usize {
    let template = ctx.things.find_index(name).expect("a template");
    let object = new_object(list, ctx, template, Some(team), 0).unwrap();
    set_position(list, ctx, object, pos).unwrap();
    object
}

fn dozer_state(list: &ObjectList, dozer: usize) -> &DozerIdle {
    let module = list.objects[dozer]
        .modules
        .iter()
        .position(|m| matches!(m.state, ModuleState::Ai(_)))
        .expect("an AI module");
    let ModuleState::Ai(state) = &list.objects[dozer].modules[module].state else {
        unreachable!("an AI module")
    };
    state.dozer.as_ref().expect("a dozer's primary machine")
}

fn repair_target(list: &ObjectList, dozer: usize) -> Option<ObjectId> {
    dozer_state(list, dozer)
        .repair_task
        .as_ref()
        .map(|task| task.target)
}

fn queued(ctx: &NewObjectContext<'_>, player: usize) -> Vec<ObjectId> {
    ctx.players.players[player]
        .ai
        .as_ref()
        .expect("a computer player")
        .structures_to_repair
        .clone()
}

#[test]
fn a_damaged_stand_in_for_the_bridge_object_joins_the_repair_queue() {
    // The first waypoint is on the unit's side, so the original's quick
    // path succeeds and the loop continues. The second needs the bridge.
    // `BridgePost` is a stand-in for the bridge's damage-system object: the
    // real `KINDOF_BRIDGE` case is covered by the last test.
    with_game(
        true,
        true,
        Some(b"BridgePost"),
        true,
        true,
        |list, ctx, player, unit, dozer| {
            let dozer = dozer.expect("a dozer");
            let bridge = list.bridges[0].object.expect("the bridge's object");
            let bridge_index = list.find(bridge).expect("the bridge object");
            assert!(check_bridges(list, ctx, player, unit, &[0, 1]).unwrap());
            assert_eq!(queued(ctx, player), vec![bridge]);
            assert_eq!(
                repair_target(list, dozer),
                None,
                "checkBridges only queues; updateBridgeRepair sends the dozer"
            );
            assert_eq!(list.objects[bridge_index].id, bridge);
        },
    );
}

#[test]
fn an_intact_route_needs_no_bridge_repair() {
    // The bridge is destroyed, but terrain joins the two sides, so the
    // quick path succeeds before any broken-bridge lookup.
    with_game(
        false,
        true,
        Some(b"BridgePost"),
        true,
        true,
        |list, ctx, player, unit, dozer| {
            let dozer = dozer.expect("a dozer");
            assert!(!check_bridges(list, ctx, player, unit, &[0, 1]).unwrap());
            assert_eq!(repair_target(list, dozer), None);
        },
    );
}

#[test]
fn a_broken_bridge_without_a_dozer_still_returns_true_like_retail() {
    // Retail's `checkBridges` only queues the structure; it never looks for
    // a dozer, so the boolean is true and the queue fills even with no
    // dozer on the map.
    with_game(
        true,
        true,
        Some(b"BridgePost"),
        true,
        false,
        |list, ctx, player, unit, dozer| {
            assert!(dozer.is_none());
            let bridge = list.bridges[0].object.expect("the bridge's object");
            assert!(check_bridges(list, ctx, player, unit, &[1]).unwrap());
            assert_eq!(queued(ctx, player), vec![bridge]);
        },
    );
}

#[test]
fn a_unit_without_an_ai_is_ignored() {
    with_game(
        true,
        true,
        Some(b"BridgePost"),
        false,
        true,
        |list, ctx, player, unit, dozer| {
            let dozer = dozer.expect("a dozer");
            assert!(!check_bridges(list, ctx, player, unit, &[1]).unwrap());
            assert_eq!(repair_target(list, dozer), None);
        },
    );
}

#[test]
fn an_invalid_bridge_id_still_returns_true_without_a_repair() {
    // A connecting destroyed layer with no bridge object reads as
    // `INVALID_ID`; `findBrokenBridge` returns true and `repairStructure`
    // ignores the id, so retail's caller still sees true and the queue
    // stays empty.
    with_game(
        true,
        true,
        None,
        true,
        true,
        |list, ctx, player, unit, dozer| {
            let dozer = dozer.expect("a dozer");
            assert!(check_bridges(list, ctx, player, unit, &[1]).unwrap());
            assert!(queued(ctx, player).is_empty());
            assert_eq!(repair_target(list, dozer), None);
        },
    );
}

#[test]
fn a_campaign_ai_player_is_ignored_like_the_base_ai_player() {
    // `AIPlayer::checkBridges` returns false and only `AISkirmishPlayer`
    // overrides it (reference/ea-AIPlayer.h:189).
    with_game(
        true,
        true,
        Some(b"BridgePost"),
        true,
        false,
        |list, ctx, player, unit, dozer| {
            assert!(dozer.is_none());
            ctx.players.players[player]
                .ai
                .as_mut()
                .expect("a computer player")
                .kind = AiKind::Campaign;
            assert!(!check_bridges(list, ctx, player, unit, &[1]).unwrap());
        },
    );
}

#[test]
fn a_human_player_is_ignored_before_looking_for_a_dozer() {
    // `Player::checkBridges` returns false without an AI. With no dozer on
    // the map this also proves the old `find_dozer`/`queue_dozer` panic is
    // unreachable for a human player.
    with_game(
        true,
        true,
        Some(b"BridgePost"),
        true,
        false,
        |list, ctx, _player, unit, dozer| {
            assert!(dozer.is_none());
            let human = ctx
                .players
                .players
                .iter()
                .position(|player| player.player_type == PlayerType::Human)
                .expect("a human player");
            assert!(!check_bridges(list, ctx, human, unit, &[1]).unwrap());
        },
    );
}

#[test]
fn a_bridge_kind_object_returns_true_and_joins_the_queue() {
    // `can_repair_object` rejects `KINDOF_BRIDGE` (docs/compatibility/
    // frame-loop.md, the `find_broken_bridge_for_repair` paragraph), but
    // retail's `checkBridges` still
    // queues the object and returns true once the destroyed bridge joins
    // the points; `updateBridgeRepair` retries it without starting a task.
    with_game(
        true,
        true,
        Some(b"BridgeDeck"),
        true,
        true,
        |list, ctx, player, unit, dozer| {
            let dozer = dozer.expect("a dozer");
            let bridge = list.bridges[0].object.expect("the bridge's object");
            assert!(check_bridges(list, ctx, player, unit, &[1]).unwrap());
            assert_eq!(queued(ctx, player), vec![bridge]);
            assert_eq!(repair_target(list, dozer), None);
            assert_eq!(list.objects[list.find(bridge).unwrap()].id, bridge);
        },
    );
}
