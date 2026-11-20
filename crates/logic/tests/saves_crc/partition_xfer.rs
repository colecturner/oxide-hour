// PartitionManager.cpp's PartitionCell::xfer, PartitionManager::xfer and
// SightingInfo::xfer: the version-1/2 save block and its round trip.
use oxide_hour_core::xfer::{XferLoad, XferSave};
use oxide_hour_data::global_data::GlobalData;
use oxide_hour_logic::partition::{PartitionManager, ShroudLevel, SightingInfo};
use oxide_hour_logic::player::MAX_PLAYER_COUNT;
use std::io::{self, Cursor};

const SHROUDED: ShroudLevel = ShroudLevel {
    current: 1,
    active: 0,
};

fn one_cell_manager() -> PartitionManager {
    let mut manager = PartitionManager::default();
    manager.init(&GlobalData::default(), None);
    assert_eq!(manager.cell_size, 1.0);
    // `GlobalData::default` leaves `PartitionCellSize` zero, which `init`
    // raises to 1.0. On the unit-square extent the original's ceiling then
    // makes 2x2 (as partition_crc.rs checks), so keep the one cell the
    // 78-byte block below describes.
    manager.cell_count = [1, 1];
    manager.cells.truncate(1);
    manager
}

fn two_cell_manager() -> PartitionManager {
    let mut manager = one_cell_manager();
    manager.cell_count = [2, 1];
    manager.cells.push(manager.cells[0].clone());
    manager
}

fn save(manager: &mut PartitionManager) -> Vec<u8> {
    let mut xfer = XferSave::new(Cursor::new(Vec::new()));
    xfer.xfer_snapshot(manager).unwrap();
    xfer.into_inner().into_inner()
}

fn load(bytes: &[u8], manager: &mut PartitionManager) -> io::Result<()> {
    let mut xfer = XferLoad::new(Cursor::new(bytes));
    xfer.xfer_snapshot(manager)
}

#[test]
fn one_cell_manager_saves_the_exact_78_byte_block() {
    let manager = one_cell_manager();
    assert!(manager.cells[0]
        .shroud
        .iter()
        .all(|&level| level == SHROUDED));
    let mut expected = vec![
        0x02, // version 2
        0x00, 0x00, 0x80, 0x3F, // cell size 1.0
        0x01, 0x00, 0x00, 0x00, // total cell count 1
        0x01, // cell version 1
    ];
    for _ in 0..MAX_PLAYER_COUNT {
        expected.extend_from_slice(&[0x01, 0x00, 0x00, 0x00]);
    }
    expected.extend_from_slice(&[0x00, 0x00, 0x00, 0x00]); // empty queue
    assert_eq!(expected.len(), 78);

    let mut manager = manager;
    let bytes = save(&mut manager);
    assert_eq!(bytes, expected);
}

#[test]
fn two_cells_follow_the_x_major_allocation_order() {
    let mut manager = two_cell_manager();
    let second = ShroudLevel {
        current: -2,
        active: 7,
    };
    for (player, level) in manager.cells[1].shroud.iter_mut().enumerate() {
        *level = if player == 5 {
            second
        } else {
            ShroudLevel {
                current: 0,
                active: 0,
            }
        };
    }

    let mut expected = vec![
        0x02, // version 2
        0x00, 0x00, 0x80, 0x3F, // cell size 1.0
        0x02, 0x00, 0x00, 0x00, // total cell count 2
        0x01, // cell 0 version 1
    ];
    for _ in 0..MAX_PLAYER_COUNT {
        expected.extend_from_slice(&[0x01, 0x00, 0x00, 0x00]);
    }
    expected.push(0x01); // cell 1 version 1
    for player in 0..MAX_PLAYER_COUNT {
        if player == 5 {
            expected.extend_from_slice(&[0xFE, 0xFF, 0x07, 0x00]);
        } else {
            expected.extend_from_slice(&[0x00, 0x00, 0x00, 0x00]);
        }
    }
    expected.extend_from_slice(&[0x00, 0x00, 0x00, 0x00]); // empty queue

    let bytes = save(&mut manager);
    assert_eq!(bytes, expected);
    assert_eq!(bytes.len(), 1 + 4 + 4 + 65 + 65 + 4);
    assert_eq!(&bytes[10..74], &[0x01, 0x00, 0x00, 0x00].repeat(16)[..]);
    assert_eq!(&bytes[10 + 65..10 + 65 + 5 * 4], &[0x00; 5 * 4][..]);
    assert_eq!(
        &bytes[10 + 65 + 5 * 4..10 + 65 + 6 * 4],
        &[0xFE, 0xFF, 0x07, 0x00]
    );
}

#[test]
fn the_pending_undo_queue_writes_a_count_then_23_byte_sightings() {
    let mut manager = one_cell_manager();
    let sighting = SightingInfo {
        location: [1.0, 2.0, 3.0],
        how_far: 4.5,
        for_whom: 0x8001,
        data: 0xDEAD_BEEF,
    };
    manager.pending_undo_shroud_reveals.push_back(sighting);
    manager.pending_undo_shroud_reveals.push_back(sighting);

    let bytes = save(&mut manager);
    let entry = [
        0x01, // version 1
        0x00, 0x00, 0x80, 0x3F, // x = 1.0
        0x00, 0x00, 0x00, 0x40, // y = 2.0
        0x00, 0x00, 0x40, 0x40, // z = 3.0
        0x00, 0x00, 0x90, 0x40, // how far = 4.5
        0x01, 0x80, // for whom = 0x8001
        0xEF, 0xBE, 0xAD, 0xDE, // data = 0xDEADBEEF
    ];
    assert_eq!(entry.len(), 23);
    assert_eq!(&bytes[74..78], &[0x02, 0x00, 0x00, 0x00]);
    assert_eq!(&bytes[78..101], &entry);
    assert_eq!(&bytes[101..124], &entry);
    assert_eq!(bytes.len(), 78 + 2 * 23);
}

#[test]
fn load_restores_every_shroud_level_and_the_queue_in_order() {
    let mut manager = two_cell_manager();
    for (cell_index, cell) in manager.cells.iter_mut().enumerate() {
        for (player, level) in cell.shroud.iter_mut().enumerate() {
            let index = (cell_index * MAX_PLAYER_COUNT + player) as i16;
            level.current = index - 20;
            level.active = index + 3;
        }
    }
    let queued = [
        SightingInfo {
            location: [1.5, -2.25, 3.75],
            how_far: 12.5,
            for_whom: 0x8001,
            data: 0xDEAD_BEEF,
        },
        SightingInfo {
            location: [-4.0, 5.5, 0.0],
            how_far: 0.25,
            for_whom: 0x0002,
            data: 7,
        },
    ];
    manager
        .pending_undo_shroud_reveals
        .extend(queued.iter().copied());
    manager.updated_since_last_reset = true;
    let expected_shroud: Vec<[ShroudLevel; MAX_PLAYER_COUNT]> =
        manager.cells.iter().map(|cell| cell.shroud).collect();

    let bytes = save(&mut manager);
    // Saving must not rotate or otherwise change the queue.
    assert_eq!(
        manager
            .pending_undo_shroud_reveals
            .iter()
            .copied()
            .collect::<Vec<_>>(),
        queued
    );

    let mut loaded = two_cell_manager();
    loaded.updated_since_last_reset = true;
    // A load replaces whatever the queue held, as the original allocates
    // fresh entries from the file.
    loaded
        .pending_undo_shroud_reveals
        .push_back(SightingInfo::default());
    load(&bytes, &mut loaded).unwrap();

    let loaded_shroud: Vec<[ShroudLevel; MAX_PLAYER_COUNT]> =
        loaded.cells.iter().map(|cell| cell.shroud).collect();
    assert_eq!(loaded_shroud, expected_shroud);
    assert_eq!(
        loaded
            .pending_undo_shroud_reveals
            .iter()
            .copied()
            .collect::<Vec<_>>(),
        queued
    );
    assert!(!loaded.updated_since_last_reset);
}

#[test]
fn mismatched_cell_size_and_cell_count_are_errors() {
    let mut manager = one_cell_manager();
    let bytes = save(&mut manager);

    let mut wrong_size = one_cell_manager();
    wrong_size.cell_size = 2.0;
    let error = load(&bytes, &mut wrong_size).unwrap_err();
    assert_eq!(error.kind(), io::ErrorKind::InvalidData);

    let mut two_cells = two_cell_manager();
    let bytes = save(&mut two_cells);
    let mut one_cell = one_cell_manager();
    let error = load(&bytes, &mut one_cell).unwrap_err();
    assert_eq!(error.kind(), io::ErrorKind::InvalidData);
    assert_eq!(one_cell.cells.len(), 1);
}

#[test]
fn version_one_has_no_queue_count_and_leaves_the_queue_empty() {
    let mut bytes = vec![
        0x01, // version 1
        0x00, 0x00, 0x80, 0x3F, // cell size 1.0
        0x01, 0x00, 0x00, 0x00, // total cell count 1
        0x01, // cell version 1
    ];
    for player in 0..MAX_PLAYER_COUNT {
        if player == 2 {
            bytes.extend_from_slice(&(-1i16).to_le_bytes());
            bytes.extend_from_slice(&5i16.to_le_bytes());
        } else {
            bytes.extend_from_slice(&[0x00, 0x00, 0x00, 0x00]);
        }
    }
    assert_eq!(bytes.len(), 74);

    let mut manager = one_cell_manager();
    manager.updated_since_last_reset = true;
    manager.pending_undo_shroud_reveals.push_back(SightingInfo {
        how_far: 9.0,
        ..SightingInfo::default()
    });
    load(&bytes, &mut manager).unwrap();

    assert!(manager.pending_undo_shroud_reveals.is_empty());
    assert_eq!(
        manager.cells[0].shroud[2],
        ShroudLevel {
            current: -1,
            active: 5,
        }
    );
    assert_eq!(
        manager.cells[0].shroud[0],
        ShroudLevel {
            current: 0,
            active: 0,
        }
    );
    assert!(!manager.updated_since_last_reset);
}
