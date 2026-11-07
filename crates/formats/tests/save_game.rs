//! Save-game container framing and the pre-logic identity blocks. Expected
//! bytes follow the retail Win32 little-endian layout from
//! `reference/checkouts/ea/GeneralsMD/Code/GameEngine/Source/Common/System/
//! SaveGame/GameState.cpp`, `GameStateMap.cpp` and
//! `Source/GameNetwork/GameInfo.cpp`; the Money block follows `Money.cpp`.
use iron_dunes_core::xfer::{Snapshot, Xfer, XferLoad, XferSave};
use iron_dunes_formats::save_game::*;
use std::cell::Cell;
use std::io::{self, Cursor};
use std::rc::Rc;

fn save_with(write: impl FnOnce(&mut XferSave<Cursor<Vec<u8>>>) -> io::Result<()>) -> Vec<u8> {
    let mut xfer = XferSave::new(Cursor::new(Vec::new()));
    write(&mut xfer).unwrap();
    xfer.into_inner().into_inner()
}

fn ascii(value: &[u8]) -> Vec<u8> {
    let mut bytes = vec![value.len() as u8];
    bytes.extend_from_slice(value);
    bytes
}

fn block_names(data: &[u8]) -> Vec<Vec<u8>> {
    let mut names = Vec::new();
    let mut position = 0;
    loop {
        let length = usize::from(data[position]);
        position += 1;
        let name = data[position..position + length].to_vec();
        position += length;
        let is_eof = name.as_slice() == SAVE_FILE_EOF;
        names.push(name);
        if is_eof {
            break;
        }
        let size = i32::from_le_bytes(data[position..position + 4].try_into().unwrap());
        position += 4 + size as usize;
    }
    names
}

struct Word(Rc<Cell<u32>>);

impl Snapshot for Word {
    fn xfer(&mut self, xfer: &mut dyn Xfer) -> io::Result<()> {
        let mut value = self.0.get();
        xfer.xfer_u32(&mut value)?;
        self.0.set(value);
        Ok(())
    }
}

struct NestedWord(Rc<Cell<u32>>);

impl Snapshot for NestedWord {
    fn xfer(&mut self, xfer: &mut dyn Xfer) -> io::Result<()> {
        xfer.begin_block()?;
        let mut value = self.0.get();
        xfer.xfer_u32(&mut value)?;
        self.0.set(value);
        xfer.end_block()
    }
}

fn default_game_state() -> GameState {
    GameState::new(MapDirectories::default())
}

#[test]
fn container_framing_writes_named_blocks_sizes_and_eof() {
    let mut game_state = default_game_state();
    game_state.add_snapshot_block(
        b"CHUNK_Test",
        Box::new(Word(Rc::new(Cell::new(0x1122_3344)))),
    );
    game_state.add_snapshot_block(
        b"CHUNK_Second",
        Box::new(Word(Rc::new(Cell::new(0xAABB_CCDD)))),
    );

    let bytes = game_state.write_save_data().unwrap();

    let mut expected = ascii(b"CHUNK_Test");
    expected.extend_from_slice(&4i32.to_le_bytes());
    expected.extend_from_slice(&0x1122_3344u32.to_le_bytes());
    expected.extend_from_slice(&ascii(b"CHUNK_Second"));
    expected.extend_from_slice(&4i32.to_le_bytes());
    expected.extend_from_slice(&0xAABB_CCDDu32.to_le_bytes());
    expected.extend_from_slice(&ascii(b"SG_EOF"));
    assert_eq!(bytes, expected);

    // The size starts after the ten-byte token, and it counts only the
    // four-byte payload, not the size field itself.
    let size_at = 1 + b"CHUNK_Test".len();
    assert_eq!(&bytes[size_at..size_at + 4], &4i32.to_le_bytes());
    assert_eq!(
        bytes[size_at + 4..size_at + 8],
        0x1122_3344u32.to_le_bytes()
    );
}

#[test]
fn nested_block_backpatches_its_payload_size() {
    let mut game_state = default_game_state();
    game_state.add_snapshot_block(
        b"CHUNK_Nested",
        Box::new(NestedWord(Rc::new(Cell::new(0x1122_3344)))),
    );

    let bytes = game_state.write_save_data().unwrap();

    let mut expected = ascii(b"CHUNK_Nested");
    expected.extend_from_slice(&8i32.to_le_bytes()); // inner block plus value
    expected.extend_from_slice(&4i32.to_le_bytes()); // inner payload
    expected.extend_from_slice(&0x1122_3344u32.to_le_bytes());
    expected.extend_from_slice(&ascii(b"SG_EOF"));
    assert_eq!(bytes, expected);
}

#[test]
fn game_state_header_version_2_has_the_exact_retail_bytes() {
    let mut info = SaveGameInfo {
        date: SaveDate {
            year: 2026,
            month: 11,
            day: 6,
            day_of_week: 5,
            hour: 12,
            minute: 34,
            second: 56,
            milliseconds: 789,
        },
        campaign_side: b"America".to_vec(),
        mission_number: -1,
        description: "Test".encode_utf16().collect(),
        map_label: b"Tournament Desert".to_vec(),
        save_file_type: SAVE_FILE_TYPE_NORMAL,
        ..SaveGameInfo::default()
    };
    info.mission_map_name.clear();

    let mut game_state = default_game_state();
    game_state.save_game_info = info.clone();
    let bytes = save_with(|xfer| game_state.xfer(xfer));

    let mut expected = vec![0x02];
    expected.extend_from_slice(&0i32.to_le_bytes()); // saveFileType normal
    expected.push(0); // empty missionMapName
    expected.extend_from_slice(&2026u16.to_le_bytes()); // year
    expected.extend_from_slice(&11u16.to_le_bytes()); // month
    expected.extend_from_slice(&6u16.to_le_bytes()); // day
    expected.extend_from_slice(&5u16.to_le_bytes()); // day of week
    expected.extend_from_slice(&12u16.to_le_bytes()); // hour
    expected.extend_from_slice(&34u16.to_le_bytes()); // minute
    expected.extend_from_slice(&56u16.to_le_bytes()); // second
    expected.extend_from_slice(&789u16.to_le_bytes()); // milliseconds
    expected.push(4); // "Test"
    expected.extend_from_slice(&[b'T', 0, b'e', 0, b's', 0, b't', 0]);
    expected.push(0x11); // "Tournament Desert"
    expected.extend_from_slice(b"Tournament Desert");
    expected.push(7); // "America"
    expected.extend_from_slice(b"America");
    expected.extend_from_slice(&(-1i32).to_le_bytes());
    assert_eq!(expected.len(), 61);
    assert_eq!(bytes, expected);

    let mut loaded = default_game_state();
    let mut xfer = XferLoad::new(Cursor::new(bytes));
    loaded.xfer(&mut xfer).unwrap();
    assert_eq!(loaded.save_game_info, info);
}

#[test]
fn portable_map_paths_follow_the_windows_rules() {
    let directories = MapDirectories {
        save_directory: b"C:\\Users\\Cole\\UserData\\Save\\".to_vec(),
        map_directory: b"C:\\Games\\Generals\\Maps".to_vec(),
        user_map_directory: b"C:\\Users\\Cole\\UserData\\Maps".to_vec(),
    };
    let game_state = GameState::new(directories);

    assert_eq!(
        game_state.real_map_path_to_portable_map_path(b"C:\\Games\\Generals\\Maps\\Foo\\Foo.map"),
        b"maps\\foo\\foo.map"
    );
    assert_eq!(
        game_state
            .real_map_path_to_portable_map_path(b"C:\\Users\\Cole\\UserData\\Save\\00000000.map"),
        b"save\\00000000.map"
    );
    assert_eq!(
        game_state
            .real_map_path_to_portable_map_path(b"C:\\Users\\Cole\\UserData\\Maps\\Bar\\Bar.map"),
        b"userdata\\maps\\bar\\bar.map"
    );
    assert_eq!(
        game_state.real_map_path_to_portable_map_path(b"C:\\Other\\Foo.MAP"),
        b"c:\\other\\foo.map"
    );

    assert_eq!(
        GameState::get_map_leaf_name(b"C:\\Games\\Generals\\Maps\\Foo\\Foo.map"),
        b"Foo.map"
    );
    assert_eq!(
        GameState::get_map_leaf_and_dir_name(b"maps\\foo\\foo.map"),
        b"foo\\foo.map"
    );
    assert_eq!(
        GameState::get_map_leaf_and_dir_name(b"save\\foo.map"),
        b"save\\foo.map"
    );
    assert_eq!(GameState::get_map_leaf_and_dir_name(b"foo.map"), b"foo.map");

    let portable = b"maps\\foo\\foo.map".to_vec();
    let real = game_state.portable_map_path_to_real_map_path(&portable);
    assert_eq!(real, b"c:\\games\\generals\\maps\\foo\\foo.map");
    assert_eq!(
        game_state.real_map_path_to_portable_map_path(&real),
        portable
    );
}

#[test]
fn game_state_map_mode_zero_round_trips_and_backpatches_map_size() {
    let mut map = GameStateMap::new(MapDirectories::default(), 0);
    map.save_game_map_name = b"save\\00000000.map".to_vec();
    map.pristine_map_name = b"maps\\foo\\foo.map".to_vec();
    map.game_mode = GAME_SINGLE_PLAYER;
    map.embedded_map = vec![1, 2, 3];
    map.high_object_id = 42;
    map.high_drawable_id = 7;

    let bytes = save_with(|xfer| map.xfer(xfer));

    let mut expected = vec![0x02]; // version
    expected.push(0x11);
    expected.extend_from_slice(b"save\\00000000.map");
    expected.push(0x10);
    expected.extend_from_slice(b"maps\\foo\\foo.map");
    expected.extend_from_slice(&0i32.to_le_bytes()); // game mode 0
    expected.extend_from_slice(&3i32.to_le_bytes()); // embedded map block size
    expected.extend_from_slice(&[1, 2, 3]);
    expected.extend_from_slice(&42u32.to_le_bytes()); // 2A
    expected.extend_from_slice(&7u32.to_le_bytes()); // 07
    assert_eq!(bytes, expected);

    let mut loaded = GameStateMap::new(MapDirectories::default(), 0);
    let mut xfer = XferLoad::new(Cursor::new(bytes));
    loaded.xfer(&mut xfer).unwrap();
    assert_eq!(loaded.save_game_map_name, map.save_game_map_name);
    assert_eq!(loaded.pristine_map_name, map.pristine_map_name);
    assert_eq!(loaded.game_mode, GAME_SINGLE_PLAYER);
    assert_eq!(loaded.embedded_map, vec![1, 2, 3]);
    assert_eq!(loaded.high_object_id, 42);
    assert_eq!(loaded.high_drawable_id, 7);
    assert!(loaded.skirmish_game_info.is_none());
}

#[test]
fn game_state_map_skirmish_mode_writes_the_skirmish_snapshot() {
    let mut map = GameStateMap::new(MapDirectories::default(), 10_000);
    map.game_mode = GAME_SKIRMISH;

    let bytes = save_with(|xfer| map.xfer(xfer));

    // version, two empty names, game mode, empty map block, two ID counters.
    assert_eq!(bytes[0], 2);
    assert_eq!(&bytes[1..3], &[0, 0]);
    assert_eq!(&bytes[3..7], &GAME_SKIRMISH.to_le_bytes());
    assert_eq!(&bytes[7..11], &0i32.to_le_bytes());
    assert_eq!(&bytes[11..15], &0u32.to_le_bytes());
    assert_eq!(&bytes[15..19], &0u32.to_le_bytes());
    assert_eq!(bytes[19], 4); // SkirmishGameInfo version

    let mut loaded = GameStateMap::new(MapDirectories::default(), 0);
    let mut xfer = XferLoad::new(Cursor::new(bytes));
    loaded.xfer(&mut xfer).unwrap();
    let skirmish = loaded.skirmish_game_info.expect("skirmish record");
    assert_eq!(skirmish.starting_cash, Money::new(10_000));
    assert_eq!(skirmish.superweapon_restriction, 0);
}

fn sample_skirmish() -> (SkirmishGameInfo, Vec<u8>) {
    let mut info = SkirmishGameInfo::new(MapDirectories::default(), 0);
    info.preorder_mask = 0x0102_0304;
    info.crc_interval = 30;
    info.in_game = true;
    info.in_progress = true;
    info.surrendered = false;
    info.game_id = 0x0A0B_0C0D;
    info.slots = std::array::from_fn(|index| SkirmishSlot {
        state: index as i32 + 1,
        name: format!("Player {index}").encode_utf16().collect(),
        accepted: index % 2 == 0,
        muted: index % 3 == 0,
        color: 0x100 + index as i32,
        start_pos: index as i32,
        player_template: 10 + index as i32,
        team_number: (index / 2) as i32,
        original_color: 0x200 + index as i32,
        original_start_pos: 20 + index as i32,
        original_player_template: 30 + index as i32,
    });
    info.local_ip = 0x0100_007F;
    info.map_name = b"maps\\foo\\foo.map".to_vec();
    info.map_crc = 0x1122_3344;
    info.map_size = 0x1000;
    info.map_mask = 3;
    info.seed = 0x1234_5678;
    info.superweapon_restriction = 1;
    info.starting_cash = Money::new(10_000);

    let bytes = save_with(|xfer| info.xfer(xfer));
    (info, bytes)
}

#[test]
fn skirmish_game_info_version_4_round_trips() {
    let (info, bytes) = sample_skirmish();

    assert_eq!(bytes[0], 4);
    assert_eq!(&bytes[16..20], &8i32.to_le_bytes()); // MAX_SLOTS
    assert_eq!(&bytes[461..465], &0x1234_5678i32.to_le_bytes()); // m_seed
    assert_eq!(&bytes[467..472], &[0x01, 0x10, 0x27, 0x00, 0x00]); // Money

    let mut loaded = SkirmishGameInfo::new(MapDirectories::default(), 0);
    let mut xfer = XferLoad::new(Cursor::new(bytes));
    loaded.xfer(&mut xfer).unwrap();
    assert_eq!(loaded.preorder_mask, info.preorder_mask);
    assert_eq!(loaded.crc_interval, info.crc_interval);
    assert_eq!(loaded.in_game, info.in_game);
    assert_eq!(loaded.in_progress, info.in_progress);
    assert_eq!(loaded.surrendered, info.surrendered);
    assert_eq!(loaded.game_id, info.game_id);
    assert_eq!(loaded.slots, info.slots);
    assert_eq!(loaded.local_ip, info.local_ip);
    assert_eq!(loaded.map_name, info.map_name);
    assert_eq!(loaded.map_crc, info.map_crc);
    assert_eq!(loaded.map_size, info.map_size);
    assert_eq!(loaded.map_mask, info.map_mask);
    assert_eq!(loaded.seed, info.seed);
    assert_eq!(loaded.superweapon_restriction, info.superweapon_restriction);
    assert_eq!(loaded.starting_cash, info.starting_cash);
}

#[test]
fn skirmish_version_three_consumes_obsolete_bool_and_old_versions_default() {
    let (info, version_4) = sample_skirmish();

    // Version 3 has a bool after the restriction and before the Money block.
    // The restriction starts at 465, so the obsolete bool goes at 467.
    let mut version_3 = version_4.clone();
    version_3[0] = 3;
    version_3.insert(467, 1);
    let mut loaded = SkirmishGameInfo::new(MapDirectories::default(), 0);
    let mut xfer = XferLoad::new(Cursor::new(version_3));
    loaded.xfer(&mut xfer).unwrap();
    assert_eq!(loaded.superweapon_restriction, 1);
    assert_eq!(loaded.starting_cash, Money::new(10_000));
    assert_eq!(loaded.seed, info.seed);
    assert_eq!(loaded.slots, info.slots);

    // Version 2 ends after m_seed. The supplied default fills both fields.
    let mut version_2 = version_4[..465].to_vec();
    version_2[0] = 2;
    let mut loaded = SkirmishGameInfo::new(MapDirectories::default(), 7_500);
    let mut xfer = XferLoad::new(Cursor::new(version_2));
    loaded.xfer(&mut xfer).unwrap();
    assert_eq!(loaded.superweapon_restriction, 0);
    assert_eq!(loaded.starting_cash, Money::new(7_500));
    assert_eq!(loaded.seed, info.seed);
    assert_eq!(loaded.slots, info.slots);
}

#[test]
fn unknown_blocks_are_skipped_and_known_blocks_are_dispatched() {
    let value = Rc::new(Cell::new(0));
    let mut game_state = default_game_state();
    game_state.add_snapshot_block(b"CHUNK_Test", Box::new(Word(value.clone())));

    let mut data = ascii(b"CHUNK_Unknown");
    data.extend_from_slice(&5i32.to_le_bytes());
    data.extend_from_slice(&[0xAA, 0xBB, 0xCC, 0xDD, 0xEE]);
    data.extend_from_slice(&ascii(b"CHUNK_Test"));
    data.extend_from_slice(&4i32.to_le_bytes());
    data.extend_from_slice(&0x1122_3344u32.to_le_bytes());
    data.extend_from_slice(&ascii(b"SG_EOF"));

    read_save_game(&data, &mut game_state).unwrap();
    assert_eq!(value.get(), 0x1122_3344);
}

#[test]
fn truncated_block_sizes_and_payloads_report_unexpected_eof() {
    let mut game_state = default_game_state();
    game_state.add_snapshot_block(b"CHUNK_Test", Box::new(Word(Rc::new(Cell::new(0)))));

    let mut missing_size = ascii(b"CHUNK_Test");
    missing_size.extend_from_slice(&[0, 0]);
    assert_eq!(
        read_save_game(&missing_size, &mut game_state)
            .unwrap_err()
            .kind(),
        io::ErrorKind::UnexpectedEof
    );

    let mut short_payload = ascii(b"CHUNK_Test");
    short_payload.extend_from_slice(&4i32.to_le_bytes());
    short_payload.extend_from_slice(&[1, 2]);
    assert_eq!(
        read_save_game(&short_payload, &mut game_state)
            .unwrap_err()
            .kind(),
        io::ErrorKind::UnexpectedEof
    );

    let mut short_unknown = ascii(b"CHUNK_Unknown");
    short_unknown.extend_from_slice(&5i32.to_le_bytes());
    short_unknown.extend_from_slice(&[1, 2]);
    assert_eq!(
        read_save_game(&short_unknown, &mut game_state)
            .unwrap_err()
            .kind(),
        io::ErrorKind::UnexpectedEof
    );
}

fn state_with_blocks() -> GameState {
    let mut game_state = GameState::with_game_state_block(MapDirectories::default());
    game_state.add_snapshot_block(CAMPAIGN_BLOCK_STRING, Box::new(Word(Rc::new(Cell::new(1)))));
    game_state.add_snapshot_block(b"CHUNK_Other", Box::new(Word(Rc::new(Cell::new(2)))));
    game_state
}

#[test]
fn mission_save_keeps_only_game_state_and_campaign_blocks() {
    let mut mission = state_with_blocks();
    mission.save_game_info.save_file_type = SAVE_FILE_TYPE_MISSION;
    let mission_bytes = mission.write_save_data().unwrap();
    assert_eq!(
        block_names(&mission_bytes),
        vec![
            GAME_STATE_BLOCK_STRING.to_vec(),
            CAMPAIGN_BLOCK_STRING.to_vec(),
            SAVE_FILE_EOF.to_vec(),
        ]
    );

    let mut normal = state_with_blocks();
    normal.save_game_info.save_file_type = SAVE_FILE_TYPE_NORMAL;
    let normal_bytes = normal.write_save_data().unwrap();
    assert_eq!(
        block_names(&normal_bytes),
        vec![
            GAME_STATE_BLOCK_STRING.to_vec(),
            CAMPAIGN_BLOCK_STRING.to_vec(),
            b"CHUNK_Other".to_vec(),
            SAVE_FILE_EOF.to_vec(),
        ]
    );
}
