//! `Pathfinder::crc`: the pathfinder fields `GameLogic::getCRC` snapshots,
//! in the original's order, through `XferCRC`. The wall loop keeps retail
//! 1.04's aliasing quirk (`&m_wallPieces[MAX_WALL_PIECES]` is
//! `m_numWallPieces`); the queue is written from the port's FIFO with head
//! 0 and tail its length. See `crates/logic/src/pathfind.rs`.

use oxide_hour_formats::ini::XferCrc;
use oxide_hour_logic::pathfind::{PathfindCell, Pathfinder};

fn crc(pathfinder: &Pathfinder) -> u32 {
    pathfinder.crc(&mut XferCrc::new())
}

#[test]
fn an_empty_pathfinder_has_a_zero_crc() {
    assert_eq!(crc(&Pathfinder::default()), 0x0000_0000);
}

#[test]
fn the_queue_is_serialized_in_order_and_zero_padded_to_512_entries() {
    let seven = Pathfinder {
        queue: vec![7],
        ..Pathfinder::default()
    };
    assert_eq!(crc(&seven), 0x0000_0078);

    let eight = Pathfinder {
        queue: vec![8],
        ..Pathfinder::default()
    };
    assert_eq!(crc(&eight), 0x0000_0088);
    assert_ne!(crc(&seven), crc(&eight));

    // Head and tail follow the order, so swapping the requests changes the
    // digest.
    let forward = Pathfinder {
        queue: vec![7, 8],
        ..Pathfinder::default()
    };
    let backward = Pathfinder {
        queue: vec![8, 7],
        ..Pathfinder::default()
    };
    assert_ne!(crc(&forward), crc(&backward));
}

#[test]
fn retail_wall_crc_adds_the_count_128_times_not_the_wall_entries() {
    let pathfinder = Pathfinder {
        wall_pieces: vec![9],
        wall_height: 5.0,
        cumulative_cells_allocated: 3,
        ..Pathfinder::default()
    };

    // The original xfers `&m_wallPieces[MAX_WALL_PIECES]`, which is the
    // adjacent `m_numWallPieces`, in each of the 128 loop iterations. The
    // community tree documents the same retail-compatible behaviour. The
    // intended-array reading would give 0x80400119, but that is not what
    // retail 1.04 hashes.
    assert_eq!(crc(&pathfinder), 0x7040_0107);

    // Only the wall count enters the wall loop; the piece IDs do not.
    let mut other_piece = pathfinder.clone();
    other_piece.wall_pieces = vec![10];
    assert_eq!(crc(&other_piece), crc(&pathfinder));

    // Two pieces hash a different count.
    let mut two_pieces = pathfinder.clone();
    two_pieces.wall_pieces = vec![9, 10];
    assert_eq!(crc(&two_pieces), 0x7040_010b);
}

#[test]
fn extent_flags_and_ignored_obstacle_are_in_the_original_order() {
    let extent = Pathfinder {
        extent_hi: [3, 4],
        ..Pathfinder::default()
    };
    assert_eq!(crc(&extent), 0x1400_0000);

    let ready = Pathfinder {
        map_ready: true,
        ..Pathfinder::default()
    };
    assert_eq!(crc(&ready), 0x0001_0000);

    let tunneling = Pathfinder {
        is_tunneling: true,
        ..Pathfinder::default()
    };
    assert_eq!(crc(&tunneling), 0x8000_0000);

    let ignored = Pathfinder {
        ignore_obstacle: 7,
        ..Pathfinder::default()
    };
    assert_eq!(crc(&ignored), 0x0000_00e0);
}

#[test]
fn equal_state_has_equal_crc_and_unsnapshotted_state_is_ignored() {
    let pathfinder = Pathfinder {
        extent_hi: [2, 3],
        map_ready: true,
        queue: vec![4, 5],
        ignore_obstacle: 6,
        wall_pieces: vec![7],
        wall_height: 8.0,
        cumulative_cells_allocated: 9,
        ..Pathfinder::default()
    };

    assert_eq!(crc(&pathfinder), crc(&pathfinder.clone()));

    let mut unsnapshotted = pathfinder.clone();
    unsnapshotted.cells = vec![PathfindCell::default()];
    unsnapshotted.infos_in_use = 1;
    unsnapshotted.unknown = Some("not in the original CRC".to_owned());
    unsnapshotted.logical_extent = [[1, 2], [3, 4]];
    unsnapshotted.open_list = Some(5);
    unsnapshotted.closed_list = Some(6);
    unsnapshotted.move_allies_depth = 7;
    unsnapshotted.start_alias = Some((8, [9, 10]));
    assert_eq!(crc(&unsnapshotted), crc(&pathfinder));
}
