//! The shroud state `GameLogic::startNewGame` leaves before frame 0, and the
//! oracle trace's per-row partition digests.
//!
//! `startNewGame` reveals the map permanently for `ReplayObserver` and then,
//! for every occupied slot, permanently for an observer template or (with
//! `UseShroud = No`) once for an ordinary player
//! (`reference/ea-GameLogic.cpp:1727-1756`).
//! A one-time reveal leaves the passive shroud at `(0, 0)`; a permanent
//! reveal leaves a looker on every cell at `(-1, 0)`.
//!
//! The debug rows are the retail oracle build's
//! `PartitionManager cells <first>-<last>: %8.8X` lines: one fresh `XferCRC`
//! over each run of `m_cellCountX` consecutive cells, exactly the bytes
//! `PartitionCell::crc` transfers.

use oxide_hour_data::global_data::GlobalData;
use oxide_hour_formats::ini::XferCrc;
use oxide_hour_logic::logic_crc::CrcDebug;
use oxide_hour_logic::partition::{PartitionManager, ShroudLevel};
use oxide_hour_logic::player::MAX_PLAYER_COUNT;

const SHROUDED: ShroudLevel = ShroudLevel {
    current: 1,
    active: 0,
};
const FOGGED: ShroudLevel = ShroudLevel {
    current: 0,
    active: 0,
};
const CLEAR: ShroudLevel = ShroudLevel {
    current: -1,
    active: 0,
};

/// `GlobalData::default`'s zero cell size is clamped to one, and the unit
/// extent's ceiling makes a 2x2 grid.
fn manager() -> PartitionManager {
    let mut manager = PartitionManager::default();
    manager.init(&GlobalData::default(), None);
    manager
}

#[test]
fn every_player_starts_with_passive_shroud() {
    let manager = manager();
    assert_eq!(manager.cell_count, [2, 2]);
    for cell in &manager.cells {
        assert_eq!(cell.shroud, [SHROUDED; MAX_PLAYER_COUNT]);
    }
}

#[test]
fn a_one_time_map_reveal_leaves_fog() {
    let mut manager = manager();
    manager.reveal_map_for_player(3);
    for cell in &manager.cells {
        assert_eq!(cell.shroud[3], FOGGED);
        // Players who were not revealed keep their passive shroud.
        assert_eq!(cell.shroud[2], SHROUDED);
    }
}

#[test]
fn a_permanent_map_reveal_leaves_a_looker_on_every_cell() {
    let mut manager = manager();
    manager.reveal_map_for_player_permanently(3);
    for cell in &manager.cells {
        assert_eq!(cell.shroud[3], CLEAR);
    }
    // `undoRevealMapForPlayerPermanently` removes the permanent looker and
    // leaves the cells fogged, as retail does.
    manager.undo_reveal_map_for_player_permanently(3, MAX_PLAYER_COUNT);
    for cell in &manager.cells {
        assert_eq!(cell.shroud[3], FOGGED);
    }
}

#[test]
fn shrouding_the_map_after_a_one_time_reveal_restores_passive_shroud() {
    let mut manager = manager();
    manager.reveal_map_for_player(3);
    manager.shroud_map_for_player(3, MAX_PLAYER_COUNT);
    for cell in &manager.cells {
        assert_eq!(cell.shroud[3], SHROUDED);
    }
}

#[test]
fn partition_rows_use_a_fresh_crc_for_each_run_of_cells() {
    let manager = manager();
    let [count_x, count_y] = manager.cell_count;
    assert_eq!((count_x, count_y), (2, 2));

    let mut plain = XferCrc::new();
    manager.crc(&mut plain);
    let mut crc = XferCrc::new();
    let mut debug = CrcDebug::new(100);
    debug.partition_cells = true;
    manager.crc_with_debug(&mut crc, Some(&mut debug));

    // The debug rows do not change the running partition digest.
    assert_eq!(plain.crc(), crc.crc());
    assert_eq!(debug.lines.len(), count_y as usize);
    for (y, line) in debug.lines.iter().enumerate() {
        let first = y as i32 * count_x;
        let mut row = XferCrc::new();
        for x in 0..count_x {
            manager.cells[(first + x) as usize].crc(x as i16, y as i16, &mut row);
        }
        assert_eq!(
            *line,
            format!(
                "PartitionManager cells {first}-{}: {:08X}",
                first + count_x - 1,
                row.crc()
            )
        );
    }
}

#[test]
fn partition_rows_zero_pad_short_crcs() {
    let mut manager = manager();
    manager.cell_count = [1, 2];
    manager.cells.truncate(2);
    let mut debug = CrcDebug::new(100);
    debug.partition_cells = true;
    manager.crc_with_debug(&mut XferCrc::new(), Some(&mut debug));
    // The second cell's coordinate makes the row digest
    // 0x000400FC (the same bytes as `partition_crc`'s `at_y` case);
    // `%8.8X` would print it zero-padded, not space-padded.
    assert_eq!(
        debug.lines,
        vec![
            "PartitionManager cells 0-0: FF0300FC".to_string(),
            "PartitionManager cells 1-1: 000400FC".to_string(),
        ]
    );
}

#[test]
fn partition_rows_are_off_for_other_debug_sinks() {
    let manager = manager();
    let mut crc = XferCrc::new();
    let mut debug = CrcDebug::new(100);
    manager.crc_with_debug(&mut crc, Some(&mut debug));
    assert!(debug.lines.is_empty());
}
