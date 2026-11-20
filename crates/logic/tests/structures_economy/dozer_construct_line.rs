//! `MSG_DOZER_CONSTRUCT_LINE` through `BuildAssistant::buildObjectLineNow`
//! and `buildTiledLocations` (`GameLogicDispatch.cpp:1388-1421`,
//! `BuildAssistant.cpp:454-478,1114-1218`): a dozer's line of a
//! LINEBUILD template is tiled from the start at the template's major
//! diameter, each later place legal for the dozer (revealed, clear of
//! objects), and every place is built at once by `buildObjectNow`.

use oxide_hour_core::dict::{Dict, DictValue};
use oxide_hour_core::random::Random;
use oxide_hour_data::GameData;
use oxide_hour_formats::ini::LoadType;
use oxide_hour_logic::ai_player::new_map;
use oxide_hour_logic::body::BodyGlobals;
use oxide_hour_logic::command_list::GameMessage;
use oxide_hour_logic::dispatch::economy::{handle, MSG_DOZER_CONSTRUCT, MSG_DOZER_CONSTRUCT_LINE};
use oxide_hour_logic::minefield::MinefieldGlobals;
use oxide_hour_logic::object::{
    new_object, set_position, NewObjectContext, ObjectList, OBJECT_STATUS_UNDER_CONSTRUCTION,
};
use oxide_hour_logic::partition;
use oxide_hour_logic::player::{NewGameContext, PlayerList};
use oxide_hour_logic::team::TeamFactory;
use oxide_hour_logic::terrain::Terrain;
use oxide_hour_map::height_map::WorldHeightMap;
use oxide_hour_map::sides::{SidesInfo, SidesList};

const HUMAN: usize = 1;

const OBJECTS: &str = "\
PlayerTemplate FactionAmerica
  Side = America
  PlayableSide = Yes
End
Locomotor Wheels
  Surfaces = GROUND
  Speed = 30
  TurnRate = 360
  Acceleration = 100
  Braking = 100
End
Object Wall
  KindOf = STRUCTURE LINEBUILD IMMOBILE
  BuildCost = 10
  BuildTime = 1
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 200
    InitialHealth = 200
  End
  Geometry = BOX
  GeometryMajorRadius = 10
  GeometryMinorRadius = 5
  GeometryHeight = 10
End
Object Barrel
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 20
    InitialHealth = 20
  End
  Geometry = CYLINDER
  GeometryMajorRadius = 2
  GeometryHeight = 4
End
Object Block
  KindOf = STRUCTURE IMMOBILE
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 200
    InitialHealth = 200
  End
  Geometry = BOX
  GeometryMajorRadius = 5
  GeometryMinorRadius = 5
  GeometryHeight = 10
End
Object Dozer
  KindOf = VEHICLE DOZER SELECTABLE
  CommandSet = DozerSet
  ShroudClearingRange = 400
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100
    InitialHealth = 100
  End
  Behavior = AIUpdateInterface ModuleTag_AI
  End
  Locomotor = SET_NORMAL Wheels
  Geometry = CYLINDER
  GeometryMajorRadius = 5
  GeometryHeight = 4
End
Object BlindDozer
  KindOf = VEHICLE DOZER SELECTABLE
  CommandSet = DozerSet
  ShroudClearingRange = 0
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100
    InitialHealth = 100
  End
  Behavior = AIUpdateInterface ModuleTag_AI
  End
  Locomotor = SET_NORMAL Wheels
  Geometry = CYLINDER
  GeometryMajorRadius = 5
  GeometryHeight = 4
End
Object PlainDozer
  KindOf = VEHICLE DOZER SELECTABLE
  ShroudClearingRange = 400
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100
    InitialHealth = 100
  End
  Behavior = AIUpdateInterface ModuleTag_AI
  End
  Locomotor = SET_NORMAL Wheels
  Geometry = CYLINDER
  GeometryMajorRadius = 5
  GeometryHeight = 4
End
Object Hut
  KindOf = STRUCTURE IMMOBILE
  BuildCost = 300
  BuildTime = 1
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 200
    InitialHealth = 200
  End
  Geometry = BOX
  GeometryMajorRadius = 10
  GeometryMinorRadius = 10
  GeometryHeight = 10
End
Object BuildDozer
  KindOf = VEHICLE DOZER SELECTABLE
  CommandSet = BuildDozerSet
  ShroudClearingRange = 400
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100
    InitialHealth = 100
  End
  Behavior = DozerAIUpdate ModuleTag_AI
    RepairHealthPercentPerSecond = 30
    BoredTime = 100000
    BoredRange = 0
  End
  Locomotor = SET_NORMAL Wheels
  Geometry = CYLINDER
  GeometryMajorRadius = 5
  GeometryHeight = 4
End
Object BlindBuildDozer
  KindOf = VEHICLE DOZER SELECTABLE
  CommandSet = BuildDozerSet
  ShroudClearingRange = 0
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100
    InitialHealth = 100
  End
  Behavior = DozerAIUpdate ModuleTag_AI
    RepairHealthPercentPerSecond = 30
    BoredTime = 100000
    BoredRange = 0
  End
  Locomotor = SET_NORMAL Wheels
  Geometry = CYLINDER
  GeometryMajorRadius = 5
  GeometryHeight = 4
End
CommandButton Command_ConstructWall
  Command = DOZER_CONSTRUCT
  Object = Wall
End
CommandButton Command_ConstructHut
  Command = DOZER_CONSTRUCT
  Object = Hut
End
CommandSet DozerSet
  1 = Command_ConstructWall
End
CommandSet BuildDozerSet
  1 = Command_ConstructHut
End
";

fn with_game<F>(f: F)
where
    F: for<'a> FnOnce(&mut ObjectList, &mut NewObjectContext<'a>),
{
    let mut data = GameData::default();
    data.init_upgrade_center();
    data.load_ini(OBJECTS.as_bytes(), LoadType::Overwrite, None)
        .unwrap();
    data.global_data.partition_cell_size = 40.0;
    data.global_data.allowed_height_variation_for_building = 100.0;
    // The stock `GameData.ini` value.
    data.global_data.max_line_build_objects = 50;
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
    for (name, owner) in [
        ("teamNeutral", ""),
        ("teamHuman", "Human"),
        ("teamComputer", "Computer"),
    ] {
        let mut dict = Dict::default();
        dict.set(
            keys.name_to_key(b"teamName"),
            DictValue::AsciiString(name.into()),
        );
        dict.set(
            keys.name_to_key(b"teamOwner"),
            DictValue::AsciiString(owner.into()),
        );
        sides.teams.push(dict);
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
    players.players[HUMAN].money = 1000;
    players.players[HUMAN].can_build_units = true;
    players.players[HUMAN].can_build_base = true;
    players.players[HUMAN].energy_production = 1;

    let height_map = WorldHeightMap {
        width: 41,
        height: 41,
        data: vec![16; 41 * 41],
        boundaries: vec![(40, 40)],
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
    oxide_hour_logic::pathfind::new_map(&mut list, &ctx);
    new_map(&mut list, &mut ctx).unwrap();
    f(&mut list, &mut ctx);
}

fn create(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    name: &[u8],
    at: [f32; 3],
) -> usize {
    let template = ctx.things.find_index(name).unwrap();
    let team = ctx.players.players[HUMAN].default_team;
    let object = new_object(list, ctx, template, team, 0).unwrap();
    set_position(list, ctx, object, at).unwrap();
    object
}

/// Sends the dozer's line order from `start` to `end` at angle 0, after the
/// partition has let the dozer look, and answers the walls' positions.
fn construct_line(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    dozer: usize,
    start: [f32; 3],
    end: [f32; 3],
) -> Vec<[f32; 3]> {
    partition::update(list, ctx).unwrap();
    let wall = ctx.things.find_index(b"Wall").unwrap();
    let group = list.ai_groups.create_group();
    let id = list.objects[dozer].id;
    list.ai_groups.add_member(group, id);
    let mut msg = GameMessage::new(MSG_DOZER_CONSTRUCT_LINE, HUMAN as i32);
    msg.append_integer_argument(i32::from(ctx.things.templates[wall].template_id))
        .append_location_argument(start)
        .append_real_argument(0.0)
        .append_location_argument(end);
    let mut group = Some(group);
    assert!(handle(list, ctx, &msg, &mut group).unwrap());
    let walls: Vec<usize> = (0..list.objects.len())
        .filter(|&o| list.objects[o].template == wall)
        .collect();
    for &w in &walls {
        // `buildObjectNow`'s instant branch: the dozer is the producer and
        // the structure starts under construction.
        assert_eq!(list.objects[w].producer, id);
        assert_ne!(list.objects[w].status & OBJECT_STATUS_UNDER_CONSTRUCTION, 0);
    }
    walls.iter().map(|&w| list.objects[w].position).collect()
}

/// Sends the dozer's `MSG_DOZER_CONSTRUCT` of a hut at `at`, after the
/// partition has let the dozer look, and answers the huts made.
fn construct_hut(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    dozer: usize,
    at: [f32; 3],
) -> Vec<usize> {
    partition::update(list, ctx).unwrap();
    let hut = ctx.things.find_index(b"Hut").unwrap();
    let group = list.ai_groups.create_group();
    let id = list.objects[dozer].id;
    list.ai_groups.add_member(group, id);
    let mut msg = GameMessage::new(MSG_DOZER_CONSTRUCT, HUMAN as i32);
    msg.append_integer_argument(i32::from(ctx.things.templates[hut].template_id))
        .append_location_argument(at)
        .append_real_argument(0.0);
    let mut group = Some(group);
    assert!(handle(list, ctx, &msg, &mut group).unwrap());
    (0..list.objects.len())
        .filter(|&o| list.objects[o].template == hut)
        .collect()
}

// `DozerAIUpdate::construct` for a human player's dozer
// (`DozerAIUpdate.cpp:1656-1686`): `canMakeUnit` must pass (the money
// among it) and `isLocationLegalToBuild` with `TERRAIN_RESTRICTIONS |
// CLEAR_PATH | NO_OBJECT_OVERLAP | SHROUD_REVEALED` for the dozer, else
// nothing is made or paid. Crafted replays had retail refuse a human's
// build (on a fogged site, at frame 30 before the site was seen) that the
// port placed.
#[test]
fn a_human_s_dozer_constructs_on_a_revealed_site_it_can_pay_for() {
    with_game(|list, ctx| {
        let dozer = create(list, ctx, b"BuildDozer", [100.0, 200.0, 0.0]);
        let huts = construct_hut(list, ctx, dozer, [100.0, 100.0, 0.0]);
        assert_eq!(huts.len(), 1);
        assert_eq!(ctx.players.players[HUMAN].money, 700);
    });
}

#[test]
fn a_human_s_dozer_does_not_construct_where_it_has_not_revealed() {
    with_game(|list, ctx| {
        let dozer = create(list, ctx, b"BlindBuildDozer", [100.0, 200.0, 0.0]);
        let huts = construct_hut(list, ctx, dozer, [100.0, 100.0, 0.0]);
        assert!(huts.is_empty());
        assert_eq!(ctx.players.players[HUMAN].money, 1000);
    });
}

#[test]
fn a_human_s_dozer_does_not_construct_what_the_player_cannot_pay_for() {
    with_game(|list, ctx| {
        ctx.players.players[HUMAN].money = 299;
        let dozer = create(list, ctx, b"BuildDozer", [100.0, 200.0, 0.0]);
        let huts = construct_hut(list, ctx, dozer, [100.0, 100.0, 0.0]);
        assert!(huts.is_empty());
        assert_eq!(ctx.players.players[HUMAN].money, 299);
    });
}

fn xs(positions: &[[f32; 3]]) -> Vec<f32> {
    positions.iter().map(|p| p[0]).collect()
}

#[test]
fn a_line_is_tiled_at_the_major_diameter_to_its_end() {
    with_game(|list, ctx| {
        let dozer = create(list, ctx, b"Dozer", [100.0, 200.0, 0.0]);
        let walls = construct_line(list, ctx, dozer, [100.0, 100.0, 0.0], [200.0, 100.0, 0.0]);
        // 100 / 20 = 5 spans, plus the start.
        assert_eq!(xs(&walls), [100.0, 120.0, 140.0, 160.0, 180.0, 200.0]);
        assert!(walls.iter().all(|p| p[1] == 100.0));
    });
}

#[test]
fn a_line_stops_at_max_line_build_objects() {
    with_game(|list, ctx| {
        ctx.minefield.max_line_build_objects = 3;
        let dozer = create(list, ctx, b"Dozer", [100.0, 200.0, 0.0]);
        let walls = construct_line(list, ctx, dozer, [100.0, 100.0, 0.0], [200.0, 100.0, 0.0]);
        assert_eq!(xs(&walls), [100.0, 120.0, 140.0]);
    });
}

#[test]
fn a_line_ends_before_the_first_illegal_place() {
    with_game(|list, ctx| {
        let dozer = create(list, ctx, b"Dozer", [100.0, 200.0, 0.0]);
        create(list, ctx, b"Block", [160.0, 100.0, 0.0]);
        let walls = construct_line(list, ctx, dozer, [100.0, 100.0, 0.0], [200.0, 100.0, 0.0]);
        // The immobile block stops the line at 160; the places after it
        // are not tried.
        assert_eq!(xs(&walls), [100.0, 120.0, 140.0]);
    });
}

#[test]
fn only_the_start_is_used_where_the_builder_sees_shroud() {
    with_game(|list, ctx| {
        let dozer = create(list, ctx, b"BlindDozer", [100.0, 200.0, 0.0]);
        let walls = construct_line(list, ctx, dozer, [100.0, 100.0, 0.0], [200.0, 100.0, 0.0]);
        assert_eq!(xs(&walls), [100.0]);
    });
}

#[test]
fn a_dozer_without_the_button_builds_nothing() {
    with_game(|list, ctx| {
        let dozer = create(list, ctx, b"PlainDozer", [100.0, 200.0, 0.0]);
        let walls = construct_line(list, ctx, dozer, [100.0, 100.0, 0.0], [200.0, 100.0, 0.0]);
        assert!(walls.is_empty());
    });
}

#[test]
fn a_human_s_place_with_something_unmovable_on_it_is_not_built() {
    with_game(|list, ctx| {
        let dozer = create(list, ctx, b"Dozer", [100.0, 200.0, 0.0]);
        // A neutral barrel has no AI: it does not stop the tiling (it is
        // neither immobile, disabled nor an enemy), but
        // `moveObjectsForConstruction` cannot move it, so a human's
        // `buildObjectNow` there makes nothing.
        let barrel = ctx.things.find_index(b"Barrel").unwrap();
        let neutral = ctx.players.players[0].default_team;
        let made = new_object(list, ctx, barrel, neutral, 0).unwrap();
        // On the ground, where the tiled place is tested.
        let z = ctx.terrain.unwrap().ground_height(140.0, 100.0);
        set_position(list, ctx, made, [140.0, 100.0, z]).unwrap();
        let walls = construct_line(list, ctx, dozer, [100.0, 100.0, 0.0], [200.0, 100.0, 0.0]);
        assert_eq!(xs(&walls), [100.0, 120.0, 160.0, 180.0, 200.0]);
    });
}
