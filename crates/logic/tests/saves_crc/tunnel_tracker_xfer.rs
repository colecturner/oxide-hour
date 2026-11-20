//! `TunnelTracker::xfer` and `TunnelTracker::loadPostProcess`, in the retail
//! 1.04 `RETAIL_COMPATIBLE_XFER_SAVE` layout. Expected bytes are the Win32
//! little-endian fields from `reference/ea-TunnelTracker.cpp:310-390` and
//! `reference/community-TunnelTracker.cpp:440-510`, not Rust's in-memory
//! layout.
use iron_dunes_core::dict::{Dict, DictValue};
use iron_dunes_core::random::Random;
use iron_dunes_core::xfer::{XferLoad, XferSave};
use iron_dunes_data::GameData;
use iron_dunes_formats::ini::LoadType;
use iron_dunes_logic::ai_player::new_map;
use iron_dunes_logic::body::BodyGlobals;
use iron_dunes_logic::contain::{
    tunnel_tracker_load_post_process, xfer_tunnel_tracker, TunnelTrackerPending,
};
use iron_dunes_logic::minefield::MinefieldGlobals;
use iron_dunes_logic::object::{new_object, set_position, NewObjectContext, ObjectList};
use iron_dunes_logic::pathfind;
use iron_dunes_logic::player::{NewGameContext, PlayerList, PlayerType, TunnelTracker};
use iron_dunes_logic::team::TeamFactory;
use iron_dunes_logic::terrain::Terrain;
use iron_dunes_map::height_map::WorldHeightMap;
use iron_dunes_map::sides::{SidesInfo, SidesList};
use std::io::{self, Cursor, ErrorKind};

const OBJECTS: &str = "\
PlayerTemplate FactionAmerica
  Side = America
  PlayableSide = Yes
End
Object Probe
  KindOf = INFANTRY
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100
    InitialHealth = 100
  End
  Geometry = CYLINDER
  GeometryMajorRadius = 4
  GeometryHeight = 8
End
";

/// A game with one human side, so `new_object` can make real objects with
/// IDs 1, 2 and so on.
fn with_game<F>(f: F)
where
    F: for<'a> FnOnce(&mut ObjectList, &mut NewObjectContext<'a>),
{
    let mut data = GameData::default();
    data.load_ini(OBJECTS.as_bytes(), LoadType::Overwrite, None)
        .unwrap();
    let mut keys = std::mem::take(&mut data.name_keys);
    let mut sides = SidesList::default();
    let mut dict = Dict::default();
    let mut set = |key: &[u8], value| dict.set(keys.name_to_key(key), value);
    set(b"playerName", DictValue::AsciiString(b"Human".to_vec()));
    set(b"playerIsHuman", DictValue::Bool(true));
    set(
        b"playerFaction",
        DictValue::AsciiString(b"FactionAmerica".to_vec()),
    );
    sides.sides.push(SidesInfo {
        dict,
        ..SidesInfo::default()
    });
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
        width: 21,
        height: 21,
        data: vec![0; 21 * 21],
        boundaries: vec![(20, 20)],
        ..WorldHeightMap::default()
    };
    let terrain = Terrain::new(&height_map, &[], false);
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
        terrain: Some(&terrain),
        art: None,
    };
    pathfind::new_map(&mut list, &ctx);
    new_map(&mut list, &mut ctx).unwrap();
    f(&mut list, &mut ctx);
}

fn human_team(ctx: &NewObjectContext<'_>) -> usize {
    let player = ctx
        .players
        .players
        .iter()
        .position(|p| p.player_type == PlayerType::Human)
        .expect("a human player");
    ctx.players.players[player]
        .default_team
        .expect("a default team")
}

fn spawn(list: &mut ObjectList, ctx: &mut NewObjectContext<'_>) -> usize {
    let template = ctx.things.find_index(b"Probe").expect("a Probe template");
    let object = new_object(list, ctx, template, Some(human_team(ctx)), 0).unwrap();
    set_position(list, ctx, object, [10.0, 10.0, 0.0]).unwrap();
    object
}

fn save(tracker: &mut TunnelTracker, list: &ObjectList) -> (Vec<u8>, TunnelTrackerPending) {
    let mut xfer = XferSave::new(Cursor::new(Vec::new()));
    let pending = tracker.xfer(list, &mut xfer).unwrap();
    (xfer.into_inner().into_inner(), pending)
}

fn load(
    tracker: &mut TunnelTracker,
    list: &ObjectList,
    bytes: Vec<u8>,
) -> io::Result<TunnelTrackerPending> {
    let mut xfer = XferLoad::new(Cursor::new(bytes));
    tracker.xfer(list, &mut xfer)
}

#[test]
fn retail_version_one_layout_has_the_inner_list_and_trailing_tunnel_count() {
    with_game(|list, ctx| {
        let first = spawn(list, ctx);
        let _second = spawn(list, ctx);
        let third = spawn(list, ctx);
        assert_eq!(list.objects[first].id, 1);
        assert_eq!(list.objects[third].id, 3);

        let mut tracker = TunnelTracker {
            tunnel_ids: vec![7, 9],
            contained: vec![third, first],
            cur_nemesis: 0,
            nemesis_timestamp: 0,
        };
        let mut xfer = XferSave::new(Cursor::new(Vec::new()));
        let pending = xfer_tunnel_tracker(&mut tracker, list, &mut xfer).unwrap();
        assert_eq!(pending.tunnel_count, 2);
        let bytes = xfer.into_inner().into_inner();
        assert_eq!(
            bytes,
            [
                0x01, // outer xfer version 1
                0x01, // xferSTLObjectIDList version 1
                0x02, 0x00, // two tunnel IDs
                0x07, 0x00, 0x00, 0x00, // tunnel ID 7
                0x09, 0x00, 0x00, 0x00, // tunnel ID 9
                0x02, 0x00, 0x00, 0x00, // two contained objects
                0x03, 0x00, 0x00, 0x00, // object ID 3
                0x01, 0x00, 0x00, 0x00, // object ID 1
                0x02, 0x00, 0x00, 0x00, // m_tunnelCount 2
            ]
        );
    });
}

#[test]
fn a_saved_tracker_round_trips_contained_objects_in_file_order() {
    with_game(|list, ctx| {
        let first = spawn(list, ctx);
        let _second = spawn(list, ctx);
        let third = spawn(list, ctx);
        assert_eq!(list.objects[first].id, 1);
        assert_eq!(list.objects[third].id, 3);

        let contained = vec![third, first];
        let mut tracker = TunnelTracker {
            tunnel_ids: vec![7, 9],
            contained: contained.clone(),
            cur_nemesis: 0,
            nemesis_timestamp: 0,
        };
        let (bytes, saved) = save(&mut tracker, list);
        assert!(saved.contain_ids.is_empty());
        assert_eq!(saved.tunnel_count, 2);

        let mut loaded = TunnelTracker::default();
        let pending = load(&mut loaded, list, bytes).unwrap();
        // The IDs are only read now; CHUNK_Players precedes CHUNK_GameLogic.
        assert!(loaded.contained.is_empty());
        assert_eq!(loaded.tunnel_ids, [7, 9]);
        assert_eq!(pending.contain_ids, [3, 1]);
        assert_eq!(pending.tunnel_count, 2);

        tunnel_tracker_load_post_process(&mut loaded, pending, list).unwrap();
        assert_eq!(loaded.contained, contained);
        assert_eq!(loaded.tunnel_ids, tracker.tunnel_ids);
    });
}

#[test]
fn a_missing_contained_object_id_fails_without_a_partial_list() {
    with_game(|list, ctx| {
        let first = spawn(list, ctx);
        let mut tracker = TunnelTracker::default();
        let pending = TunnelTrackerPending {
            contain_ids: vec![list.objects[first].id, 0xFFFF_FFFF],
            tunnel_count: 0,
        };
        let error = tunnel_tracker_load_post_process(&mut tracker, pending, list).unwrap_err();
        assert_eq!(error.kind(), ErrorKind::InvalidData);
        assert!(tracker.contained.is_empty());
    });
}

#[test]
fn the_nemesis_fields_are_not_saved_and_survive_a_load() {
    with_game(|list, ctx| {
        let first = spawn(list, ctx);
        let _second = spawn(list, ctx);
        let third = spawn(list, ctx);

        let mut tracker = TunnelTracker {
            tunnel_ids: vec![7, 9],
            contained: vec![third, first],
            cur_nemesis: 42,
            nemesis_timestamp: 99,
        };
        let (bytes, _) = save(&mut tracker, list);
        let mut without_nemesis = tracker.clone();
        without_nemesis.cur_nemesis = 0;
        without_nemesis.nemesis_timestamp = 0;
        let (without_nemesis_bytes, _) = save(&mut without_nemesis, list);
        assert_eq!(bytes, without_nemesis_bytes);
        // 1 version + 1 list version + 2 count + 8 tunnel IDs + 4 contain
        // count + 8 contain IDs + 4 tunnel count; no nemesis bytes.
        assert_eq!(bytes.len(), 28);

        let mut loaded = TunnelTracker {
            cur_nemesis: 42,
            nemesis_timestamp: 99,
            ..TunnelTracker::default()
        };
        let pending = load(&mut loaded, list, bytes).unwrap();
        tunnel_tracker_load_post_process(&mut loaded, pending, list).unwrap();
        assert_eq!(loaded.cur_nemesis, 42);
        assert_eq!(loaded.nemesis_timestamp, 99);
    });
}

#[test]
fn the_trailing_tunnel_count_is_written_and_duplicate_ids_are_kept() {
    with_game(|list, _ctx| {
        let mut tracker = TunnelTracker {
            tunnel_ids: vec![7, 9, 7],
            contained: Vec::new(),
            cur_nemesis: 0,
            nemesis_timestamp: 0,
        };
        let (bytes, saved) = save(&mut tracker, list);
        assert_eq!(saved.tunnel_count, 3);
        assert_eq!(
            bytes,
            [
                0x01, // outer xfer version 1
                0x01, // xferSTLObjectIDList version 1
                0x03, 0x00, // three tunnel IDs, duplicates kept
                0x07, 0x00, 0x00, 0x00, // 7
                0x09, 0x00, 0x00, 0x00, // 9
                0x07, 0x00, 0x00, 0x00, // 7 again
                0x00, 0x00, 0x00, 0x00, // no contained objects
                0x03, 0x00, 0x00, 0x00, // m_tunnelCount 3
            ]
        );
        assert_eq!(&bytes[20..24], &3u32.to_le_bytes());

        let mut loaded = TunnelTracker::default();
        let pending = load(&mut loaded, list, bytes).unwrap();
        assert_eq!(pending.tunnel_count, 3);
        assert_eq!(loaded.tunnel_ids, [7, 9, 7]);
        tunnel_tracker_load_post_process(&mut loaded, pending, list).unwrap();
        assert!(loaded.contained.is_empty());
    });
}
