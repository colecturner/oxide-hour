// PartitionManager.cpp's PartitionCell::crc and PartitionManager::crc.
use oxide_hour_data::global_data::GlobalData;
use oxide_hour_formats::ini::XferCrc;
use oxide_hour_logic::partition::{PartitionCell, PartitionManager, ShroudLevel};
use oxide_hour_logic::player::MAX_PLAYER_COUNT;

const DEFAULT_CRC: u32 = 0xFF03_00FC;
const SHROUDED: ShroudLevel = ShroudLevel {
    current: 1,
    active: 0,
};
const CLEAR: ShroudLevel = ShroudLevel {
    current: 0,
    active: 0,
};

fn crc(manager: &PartitionManager) -> u32 {
    let mut crc = XferCrc::new();
    manager.crc(&mut crc);
    crc.crc()
}

fn default_manager() -> PartitionManager {
    let mut manager = PartitionManager::default();
    manager.init(&GlobalData::default(), None);
    manager
}

/// A 1x1 grid: a cell size above the unit-square extent avoids the
/// ceiling's extra cell.
fn one_cell_manager() -> PartitionManager {
    let global = GlobalData {
        partition_cell_size: 1000.0,
        ..GlobalData::default()
    };
    let mut manager = PartitionManager::default();
    manager.init(&global, None);
    manager
}

fn shroud_cell(level: ShroudLevel) -> PartitionCell {
    PartitionCell {
        cois: Vec::new(),
        lo_z: 0.0,
        hi_z: 0.0,
        shroud: [level; MAX_PLAYER_COUNT],
        threat: [0; MAX_PLAYER_COUNT],
        cash: [0; MAX_PLAYER_COUNT],
    }
}

fn clear_cell() -> PartitionCell {
    shroud_cell(CLEAR)
}

/// The default manager's one cell, plus a cleared cell to its right.
fn two_cell_manager() -> PartitionManager {
    let mut manager = one_cell_manager();
    manager.cell_count = [2, 1];
    manager.cells.push(clear_cell());
    manager
}

#[test]
fn one_cell_crc_matches_retail() {
    let manager = one_cell_manager();
    assert_eq!(manager.cells.len(), 1);
    assert!(manager.cells[0]
        .shroud
        .iter()
        .all(|level| *level == SHROUDED));
    assert_eq!(crc(&manager), DEFAULT_CRC);
}

#[test]
fn default_manager_has_the_ceiling_cells() {
    // REAL_TO_INT_CEIL adds ALMOST_ONE, so the unit-square extent at cell
    // size 1 makes a 2x2 grid, not 1x1 (ea-BaseType.h:222-228).
    let manager = default_manager();
    assert_eq!(manager.cell_count, [2, 2]);
    assert_eq!(manager.cells.len(), 4);
    assert_eq!(crc(&manager), 0xA333_03CC);
}

#[test]
fn two_cells_serialize_the_second_shroud_and_its_coordinates() {
    let manager = two_cell_manager();
    assert_eq!(manager.cells.len(), 2);
    assert!(manager.cells[1].shroud.iter().all(|level| *level == CLEAR));
    // The original calls xferUser once for the 64-byte shroud block, then
    // once each for the two-byte cell x and y (ea-PartitionManager.cpp:1505-1512).
    assert_eq!(crc(&manager), 0x02F0_FF0F);
}

#[test]
fn every_players_shroud_is_serialized() {
    let mut manager = one_cell_manager();
    manager.cells[0].shroud[MAX_PLAYER_COUNT - 1].active = 1;
    assert_eq!(crc(&manager), 0xFF07_00FC);
}

#[test]
fn swapping_the_cells_shroud_changes_the_crc() {
    let mut manager = two_cell_manager();
    let first = manager.cells[0].shroud;
    let second = manager.cells[1].shroud;
    manager.cells[0].shroud = second;
    manager.cells[1].shroud = first;
    assert_eq!(crc(&manager), 0x0104_00FC);
}

#[test]
fn four_cells_follow_the_x_major_order() {
    let mut manager = one_cell_manager();
    manager.cell_count = [2, 2];
    manager.cells.push(clear_cell());
    manager.cells.push(shroud_cell(SHROUDED));
    manager.cells.push(clear_cell());
    // (0,0) and (0,1) are shroud; (1,0) and (1,1) are clear. Assigning
    // the coordinates in y-major order would give 0x14F00610 instead.
    assert_eq!(crc(&manager), 0x24F0_0210);
}

#[test]
fn the_same_cells_in_another_grid_shape_change_the_crc() {
    let mut manager = two_cell_manager();
    manager.cell_count = [1, 2];
    // In the x-major layout the cleared cell is now at (0, 1).
    assert_eq!(crc(&manager), 0x01F0_FF0F);
}

#[test]
fn a_cells_x_and_y_are_both_serialized() {
    let manager = one_cell_manager();
    let mut at_origin = XferCrc::new();
    manager.cells[0].crc(0, 0, &mut at_origin);
    let mut at_x = XferCrc::new();
    manager.cells[0].crc(1, 0, &mut at_x);
    let mut at_y = XferCrc::new();
    manager.cells[0].crc(0, 1, &mut at_y);
    assert_eq!(at_origin.crc(), DEFAULT_CRC);
    assert_eq!(at_x.crc(), 0x0104_00FC);
    assert_eq!(at_y.crc(), 0x0004_00FC);
}

#[test]
fn threats_cash_cois_and_terrain_are_not_serialized() {
    let mut manager = one_cell_manager();
    let expected = crc(&manager);
    let cell = &mut manager.cells[0];
    cell.threat = [0xDEAD_BEEF; MAX_PLAYER_COUNT];
    cell.cash = [0x1234_5678; MAX_PLAYER_COUNT];
    cell.cois = vec![3, 4, 5];
    cell.lo_z = -10.0;
    cell.hi_z = 20.0;
    manager.modules = vec![9];
    manager.dirty = vec![8];
    assert_eq!(crc(&manager), expected);
}

#[test]
fn empty_manager_crc_is_zero() {
    assert_eq!(crc(&PartitionManager::default()), 0);
}
