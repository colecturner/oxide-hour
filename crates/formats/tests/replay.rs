use oxide_hour_formats::replay::{
    parse_replay, write_replay, ReplayArgument, ReplayCommand, ReplayFile, ReplaySystemTime,
    MAX_SLOTS,
};
use std::io::ErrorKind;

#[derive(Clone)]
struct HeaderSpec {
    start_time: i32,
    end_time: i32,
    frame_duration: u32,
    desync_game: bool,
    quit_early: bool,
    player_disconnections: [bool; MAX_SLOTS],
    replay_name: Vec<u16>,
    system_time: ReplaySystemTime,
    version_string: Vec<u16>,
    version_time_string: Vec<u16>,
    version_number: u32,
    exe_crc: u32,
    ini_crc: u32,
    game_options: Vec<u8>,
    local_player_index: String,
    difficulty: i32,
    original_game_mode: i32,
    rank_points: i32,
    max_fps: i32,
}

impl Default for HeaderSpec {
    fn default() -> Self {
        Self {
            start_time: 0,
            end_time: 0,
            frame_duration: 0,
            desync_game: false,
            quit_early: false,
            player_disconnections: [false; MAX_SLOTS],
            replay_name: "LastReplay".encode_utf16().collect(),
            system_time: ReplaySystemTime {
                year: 2026,
                month: 11,
                day_of_week: 5,
                day: 6,
                hour: 12,
                minute: 34,
                second: 56,
                milliseconds: 789,
            },
            version_string: "1.04".encode_utf16().collect(),
            version_time_string: "2026-11-06".encode_utf16().collect(),
            version_number: 0x0001_0004,
            exe_crc: 0xDEAD_BEEF,
            ini_crc: 0xFEAA_E3F3,
            game_options: b"US=1;M=00;SD=42;".to_vec(),
            local_player_index: "-1".to_string(),
            difficulty: 0,
            original_game_mode: 0,
            rank_points: 0,
            max_fps: 0,
        }
    }
}

fn encode_header(spec: &HeaderSpec) -> Vec<u8> {
    let mut bytes = b"GENREP".to_vec();
    bytes.extend_from_slice(&spec.start_time.to_le_bytes());
    bytes.extend_from_slice(&spec.end_time.to_le_bytes());
    bytes.extend_from_slice(&spec.frame_duration.to_le_bytes());
    bytes.push(u8::from(spec.desync_game));
    bytes.push(u8::from(spec.quit_early));
    for &disconnected in &spec.player_disconnections {
        bytes.push(u8::from(disconnected));
    }
    for &unit in &spec.replay_name {
        bytes.extend_from_slice(&unit.to_le_bytes());
    }
    bytes.extend_from_slice(&0u16.to_le_bytes());
    bytes.extend_from_slice(&spec.system_time.to_le_bytes());
    for &unit in &spec.version_string {
        bytes.extend_from_slice(&unit.to_le_bytes());
    }
    bytes.extend_from_slice(&0u16.to_le_bytes());
    for &unit in &spec.version_time_string {
        bytes.extend_from_slice(&unit.to_le_bytes());
    }
    bytes.extend_from_slice(&0u16.to_le_bytes());
    bytes.extend_from_slice(&spec.version_number.to_le_bytes());
    bytes.extend_from_slice(&spec.exe_crc.to_le_bytes());
    bytes.extend_from_slice(&spec.ini_crc.to_le_bytes());
    bytes.extend_from_slice(&spec.game_options);
    bytes.push(0);
    bytes.extend_from_slice(spec.local_player_index.as_bytes());
    bytes.push(0);
    bytes.extend_from_slice(&spec.difficulty.to_le_bytes());
    bytes.extend_from_slice(&spec.original_game_mode.to_le_bytes());
    bytes.extend_from_slice(&spec.rank_points.to_le_bytes());
    bytes.extend_from_slice(&spec.max_fps.to_le_bytes());
    bytes
}

#[derive(Clone, Copy)]
enum TestArgument {
    Integer(i32),
    Real(u32),
    Boolean(bool),
    ObjectId(i32),
    DrawableId(i32),
    TeamId(u32),
    Location(f32, f32, f32),
    Pixel(i32, i32),
    PixelRegion(i32, i32, i32, i32),
    Timestamp(u32),
    WideChar(u16),
}

impl TestArgument {
    fn data_type(self) -> u8 {
        match self {
            Self::Integer(_) => 0,
            Self::Real(_) => 1,
            Self::Boolean(_) => 2,
            Self::ObjectId(_) => 3,
            Self::DrawableId(_) => 4,
            Self::TeamId(_) => 5,
            Self::Location(..) => 6,
            Self::Pixel(..) => 7,
            Self::PixelRegion(..) => 8,
            Self::Timestamp(_) => 9,
            Self::WideChar(_) => 10,
        }
    }

    fn encode(self, bytes: &mut Vec<u8>) {
        match self {
            Self::Integer(value) | Self::ObjectId(value) | Self::DrawableId(value) => {
                bytes.extend_from_slice(&value.to_le_bytes());
            }
            Self::Real(bits) | Self::Timestamp(bits) => {
                bytes.extend_from_slice(&bits.to_le_bytes());
            }
            Self::Boolean(value) => bytes.push(u8::from(value)),
            Self::TeamId(value) => bytes.extend_from_slice(&value.to_le_bytes()),
            Self::Location(x, y, z) => {
                bytes.extend_from_slice(&x.to_le_bytes());
                bytes.extend_from_slice(&y.to_le_bytes());
                bytes.extend_from_slice(&z.to_le_bytes());
            }
            Self::Pixel(x, y) => {
                bytes.extend_from_slice(&x.to_le_bytes());
                bytes.extend_from_slice(&y.to_le_bytes());
            }
            Self::PixelRegion(lo_x, lo_y, hi_x, hi_y) => {
                bytes.extend_from_slice(&lo_x.to_le_bytes());
                bytes.extend_from_slice(&lo_y.to_le_bytes());
                bytes.extend_from_slice(&hi_x.to_le_bytes());
                bytes.extend_from_slice(&hi_y.to_le_bytes());
            }
            Self::WideChar(value) => bytes.extend_from_slice(&value.to_le_bytes()),
        }
    }
}

fn push_command(
    bytes: &mut Vec<u8>,
    frame: u32,
    message_type: i32,
    player_index: i32,
    arguments: &[TestArgument],
) {
    assert!(arguments.len() <= usize::from(u8::MAX));
    bytes.extend_from_slice(&frame.to_le_bytes());
    bytes.extend_from_slice(&message_type.to_le_bytes());
    bytes.extend_from_slice(&player_index.to_le_bytes());
    bytes.push(arguments.len() as u8);
    for argument in arguments {
        bytes.push(argument.data_type());
        bytes.push(1);
    }
    for argument in arguments {
        argument.encode(bytes);
    }
}

#[test]
fn header_fields_and_disconnects_use_the_pinned_eight_slot_layout() {
    // NetworkDefs.h has MAX_PLAYER = 7 and MAX_SLOTS = MAX_PLAYER + 1 = 8.
    // The header therefore has eight disconnect bytes, not nine.
    assert_eq!(MAX_SLOTS, 8);

    let mut spec = HeaderSpec {
        start_time: 0x1122_3344,
        end_time: 0x5566_7788,
        frame_duration: 1234,
        difficulty: 2,
        original_game_mode: 5,
        rank_points: 0x0102_0304,
        max_fps: 30,
        ..HeaderSpec::default()
    };
    spec.player_disconnections[0] = true;
    spec.player_disconnections[MAX_SLOTS - 1] = true;

    let bytes = encode_header(&spec);
    assert_eq!(&bytes[..6], b"GENREP");
    assert_eq!(&bytes[6..10], &0x1122_3344i32.to_le_bytes());
    assert_eq!(&bytes[10..14], &0x5566_7788i32.to_le_bytes());
    assert_eq!(&bytes[14..18], &1234u32.to_le_bytes());
    assert_eq!(bytes[18], 0);
    assert_eq!(bytes[19], 0);
    assert_eq!(bytes[20], 1);
    assert_eq!(&bytes[21..27], &[0; 6]);
    assert_eq!(bytes[27], 1);
    // The replay name starts immediately after the eighth disconnect byte.
    assert_eq!(&bytes[28..30], &(b'L' as u16).to_le_bytes());

    let file = parse_replay(&bytes).unwrap();
    assert_eq!(file.header.start_time, 0x1122_3344);
    assert_eq!(file.header.end_time, 0x5566_7788);
    assert_eq!(file.header.frame_duration, 1234);
    assert!(!file.header.desync_game);
    assert!(!file.header.quit_early);
    let mut expected = [false; MAX_SLOTS];
    expected[0] = true;
    expected[MAX_SLOTS - 1] = true;
    assert_eq!(file.header.player_disconnections, expected);
    assert_eq!(file.header.difficulty, 2);
    assert_eq!(file.header.original_game_mode, 5);
    assert_eq!(file.header.rank_points, 0x0102_0304);
    assert_eq!(file.header.max_fps, 30);
    assert!(file.commands.is_empty());
}

#[test]
fn header_strings_and_system_time_round_trip_as_utf16le() {
    let spec = HeaderSpec::default();
    let file = parse_replay(&encode_header(&spec)).unwrap();
    assert_eq!(
        file.header.replay_name,
        "LastReplay".encode_utf16().collect::<Vec<_>>()
    );
    assert_eq!(file.header.replay_name_text(), "LastReplay");
    assert_eq!(
        file.header.version_string,
        "1.04".encode_utf16().collect::<Vec<_>>()
    );
    assert_eq!(file.header.version_text(), "1.04");
    assert_eq!(
        file.header.version_time_string,
        "2026-11-06".encode_utf16().collect::<Vec<_>>()
    );
    assert_eq!(file.header.version_time_text(), "2026-11-06");
    assert_eq!(file.header.system_time.year, 2026);
    assert_eq!(file.header.system_time.month, 11);
    assert_eq!(file.header.system_time.day, 6);
    assert_eq!(file.header.system_time.day_of_week, 5);
    assert_eq!(file.header.system_time.hour, 12);
    assert_eq!(file.header.system_time.minute, 34);
    assert_eq!(file.header.system_time.second, 56);
    assert_eq!(file.header.system_time.milliseconds, 789);
    assert_eq!(file.header.time_val().day, 6);
    assert_eq!(file.header.version_number, 0x0001_0004);
    assert_eq!(file.header.exe_crc, 0xDEAD_BEEF);
    assert_eq!(file.header.ini_crc, 0xFEAA_E3F3);
}

#[test]
fn utf16_surrogate_pairs_are_preserved_as_raw_units() {
    let spec = HeaderSpec {
        replay_name: vec![0xD83D, 0xDE00, 0x0041],
        ..HeaderSpec::default()
    };
    let file = parse_replay(&encode_header(&spec)).unwrap();
    assert_eq!(file.header.replay_name, spec.replay_name);
    assert_eq!(file.header.replay_name_text(), "😀A");
}

#[test]
fn game_options_and_local_player_index_follow_atoi_and_slot_bounds() {
    let spec = HeaderSpec::default();
    let file = parse_replay(&encode_header(&spec)).unwrap();
    assert_eq!(file.header.game_options, b"US=1;M=00;SD=42;");
    assert_eq!(file.header.local_player_index, -1);

    for (text, expected) in [
        ("-1", -1),
        ("0", 0),
        ("7", 7),
        // atoi stops at the first non-digit; the rest is ignored.
        ("7junk", 7),
    ] {
        let spec = HeaderSpec {
            local_player_index: text.to_string(),
            ..HeaderSpec::default()
        };
        assert_eq!(
            parse_replay(&encode_header(&spec))
                .unwrap()
                .header
                .local_player_index,
            expected,
            "{text}"
        );
    }

    for text in ["8", "9", "-2", " 8"] {
        let spec = HeaderSpec {
            local_player_index: text.to_string(),
            ..HeaderSpec::default()
        };
        let error = parse_replay(&encode_header(&spec)).unwrap_err();
        assert_eq!(error.kind(), ErrorKind::InvalidData, "{text}");
    }
}

#[test]
fn all_eleven_argument_tags_round_trip_in_encoded_order() {
    let arguments = [
        TestArgument::Integer(0xDEAD_BEEF_u32 as i32),
        TestArgument::Real(0x3F80_0000),
        TestArgument::Boolean(true),
        TestArgument::ObjectId(42),
        TestArgument::DrawableId(43),
        TestArgument::TeamId(44),
        TestArgument::Location(10.5, -2.25, 0.0),
        TestArgument::Pixel(1, 2),
        TestArgument::PixelRegion(1, 2, 3, 4),
        TestArgument::Timestamp(123_456),
        TestArgument::WideChar(0x0041),
    ];
    let mut bytes = encode_header(&HeaderSpec::default());
    push_command(&mut bytes, 0, 1068, 2, &arguments);

    let file = parse_replay(&bytes).unwrap();
    assert_eq!(file.commands.len(), 1);
    let command = &file.commands[0];
    assert_eq!(command.frame, 0);
    assert_eq!(command.message_type, 1068);
    assert_eq!(command.player_index, 2);
    assert_eq!(
        command.argument_types,
        vec![
            (0, 1),
            (1, 1),
            (2, 1),
            (3, 1),
            (4, 1),
            (5, 1),
            (6, 1),
            (7, 1),
            (8, 1),
            (9, 1),
            (10, 1)
        ]
    );
    assert_eq!(
        command.arguments,
        vec![
            ReplayArgument::Integer(0xDEAD_BEEF_u32 as i32),
            ReplayArgument::Real(1.0),
            ReplayArgument::Boolean(true),
            ReplayArgument::ObjectId(42),
            ReplayArgument::DrawableId(43),
            ReplayArgument::TeamId(44),
            ReplayArgument::Location {
                x: 10.5,
                y: -2.25,
                z: 0.0,
            },
            ReplayArgument::Pixel { x: 1, y: 2 },
            ReplayArgument::PixelRegion {
                lo_x: 1,
                lo_y: 2,
                hi_x: 3,
                hi_y: 4,
            },
            ReplayArgument::Timestamp(123_456),
            ReplayArgument::WideChar(0x0041),
        ]
    );
    let ReplayArgument::Real(real) = command.arguments[1] else {
        panic!("second argument is not a real");
    };
    assert_eq!(real.to_bits(), 0x3F80_0000);
    let ReplayArgument::Location { x, y, z } = command.arguments[6] else {
        panic!("seventh argument is not a location");
    };
    assert_eq!((x, y, z), (10.5, -2.25, 0.0));
}

#[test]
fn argument_counts_expand_in_descriptor_order() {
    let mut bytes = encode_header(&HeaderSpec::default());
    bytes.extend_from_slice(&0u32.to_le_bytes());
    bytes.extend_from_slice(&1068i32.to_le_bytes());
    bytes.extend_from_slice(&1i32.to_le_bytes());
    bytes.push(2);
    bytes.push(0);
    bytes.push(2);
    bytes.push(1);
    bytes.push(1);
    bytes.extend_from_slice(&7i32.to_le_bytes());
    bytes.extend_from_slice(&8i32.to_le_bytes());
    bytes.extend_from_slice(&1.5f32.to_le_bytes());

    let file = parse_replay(&bytes).unwrap();
    assert_eq!(file.commands[0].argument_types, vec![(0, 2), (1, 1)]);
    assert_eq!(
        file.commands[0].arguments,
        vec![
            ReplayArgument::Integer(7),
            ReplayArgument::Integer(8),
            ReplayArgument::Real(1.5),
        ]
    );
}

#[test]
fn commands_keep_frame_type_player_order_and_marker_messages() {
    let mut bytes = encode_header(&HeaderSpec::default());
    push_command(&mut bytes, 0, 1000, 0, &[]);
    push_command(
        &mut bytes,
        1,
        1068,
        5,
        &[TestArgument::Location(1.5, 2.5, 3.5)],
    );
    push_command(&mut bytes, 2, 27, -1, &[]);

    let file = parse_replay(&bytes).unwrap();
    assert_eq!(file.commands.len(), 3);
    assert_eq!(file.commands[0].frame, 0);
    assert_eq!(file.commands[0].message_type, 1000);
    assert_eq!(file.commands[0].player_index, 0);
    assert!(file.commands[0].argument_types.is_empty());
    assert!(file.commands[0].arguments.is_empty());
    assert_eq!(file.commands[1].frame, 1);
    assert_eq!(file.commands[1].message_type, 1068);
    assert_eq!(file.commands[1].player_index, 5);
    assert_eq!(file.commands[1].argument_types, vec![(6, 1)]);
    assert_eq!(
        file.commands[1].arguments,
        vec![ReplayArgument::Location {
            x: 1.5,
            y: 2.5,
            z: 3.5,
        }]
    );
    assert_eq!(file.commands[2].frame, 2);
    assert_eq!(file.commands[2].message_type, 27);
    assert_eq!(file.commands[2].player_index, -1);
    assert!(file.commands[2].arguments.is_empty());
}

#[test]
fn bad_magic_truncated_header_and_truncated_argument_are_errors() {
    let error = parse_replay(b"GENRE!\0\0").unwrap_err();
    assert_eq!(error.kind(), ErrorKind::InvalidData);

    let error = parse_replay(b"GENREP").unwrap_err();
    assert_eq!(error.kind(), ErrorKind::UnexpectedEof);

    let mut truncated_header = encode_header(&HeaderSpec::default());
    truncated_header.pop();
    let error = parse_replay(&truncated_header).unwrap_err();
    assert_eq!(error.kind(), ErrorKind::UnexpectedEof);

    let mut truncated_argument = encode_header(&HeaderSpec::default());
    push_command(
        &mut truncated_argument,
        0,
        1068,
        0,
        &[TestArgument::Location(10.5, -2.25, 0.0)],
    );
    truncated_argument.truncate(truncated_argument.len() - 4);
    let error = parse_replay(&truncated_argument).unwrap_err();
    assert_eq!(error.kind(), ErrorKind::UnexpectedEof);
}

#[test]
fn unterminated_strings_are_bounded_instead_of_overrunning() {
    let mut utf16 = b"GENREP".to_vec();
    utf16.extend_from_slice(&[0; 4 + 4 + 4 + 1 + 1 + MAX_SLOTS]);
    for _ in 0..=1023 {
        utf16.extend_from_slice(&0x0041u16.to_le_bytes());
    }
    let error = parse_replay(&utf16).unwrap_err();
    assert_eq!(error.kind(), ErrorKind::InvalidData);

    let spec = HeaderSpec::default();
    let mut ascii = encode_header(&spec);
    let options_start = ascii
        .windows(spec.game_options.len())
        .position(|window| window == spec.game_options)
        .unwrap();
    ascii.truncate(options_start);
    ascii.extend(std::iter::repeat_n(b'A', 1024));
    let error = parse_replay(&ascii).unwrap_err();
    assert_eq!(error.kind(), ErrorKind::InvalidData);
}

#[test]
fn unknown_argument_types_are_rejected_without_reading_values() {
    let mut bytes = encode_header(&HeaderSpec::default());
    bytes.extend_from_slice(&0u32.to_le_bytes());
    bytes.extend_from_slice(&1068i32.to_le_bytes());
    bytes.extend_from_slice(&0i32.to_le_bytes());
    bytes.push(1);
    bytes.push(11);
    bytes.push(1);
    bytes.extend_from_slice(&0u32.to_le_bytes());

    let error = parse_replay(&bytes).unwrap_err();
    assert_eq!(error.kind(), ErrorKind::InvalidData);
}

#[test]
fn every_prefix_of_a_valid_file_is_handled_without_panicking() {
    let mut full = encode_header(&HeaderSpec::default());
    push_command(
        &mut full,
        0,
        1068,
        0,
        &[TestArgument::Location(10.5, -2.25, 0.0)],
    );
    for length in 0..=full.len() {
        let _ = parse_replay(&full[..length]);
    }
}

#[test]
fn write_replay_reproduces_the_parsed_bytes() {
    let arguments = [
        TestArgument::Integer(7),
        TestArgument::Real(0x3F80_0000),
        TestArgument::Boolean(true),
        TestArgument::ObjectId(42),
        TestArgument::DrawableId(43),
        TestArgument::TeamId(44),
        TestArgument::Location(10.5, -2.25, 0.0),
        TestArgument::Pixel(1, 2),
        TestArgument::PixelRegion(1, 2, 3, 4),
        TestArgument::Timestamp(123_456),
        TestArgument::WideChar(0x0041),
    ];
    let spec = HeaderSpec {
        local_player_index: "3".to_string(),
        frame_duration: 900,
        ..HeaderSpec::default()
    };
    let mut bytes = encode_header(&spec);
    push_command(&mut bytes, 31, 1068, 2, &arguments);
    push_command(&mut bytes, 900, 27, 2, &[]);
    let file = parse_replay(&bytes).unwrap();
    assert_eq!(write_replay(&file), bytes);
}

#[test]
fn write_replay_reproduces_every_retail_corpus_file() {
    let Some(root) = oxide_hour_core::env::var_os("OXIDE_HOUR_REPLAY_CORPUS") else {
        eprintln!("skipped: OXIDE_HOUR_REPLAY_CORPUS is not set");
        return;
    };
    let dir = std::path::Path::new(&root).join("Replays");
    let Ok(entries) = std::fs::read_dir(&dir) else {
        eprintln!("skipped: {} is missing", dir.display());
        return;
    };
    for entry in entries {
        let path = entry.unwrap().path();
        if path.extension().is_none_or(|e| e != "rep") {
            continue;
        }
        let bytes = std::fs::read(&path).unwrap();
        let file = parse_replay(&bytes).unwrap();
        assert!(write_replay(&file) == bytes, "{} differs", path.display());
    }
}

#[test]
fn replay_command_new_groups_runs_of_one_argument_type() {
    let command = ReplayCommand::new(
        5,
        1001,
        2,
        vec![
            ReplayArgument::Boolean(true),
            ReplayArgument::ObjectId(1),
            ReplayArgument::ObjectId(2),
            ReplayArgument::ObjectId(3),
            ReplayArgument::Boolean(false),
        ],
    );
    assert_eq!(command.argument_types, vec![(2, 1), (3, 3), (2, 1)]);
    let file = ReplayFile {
        header: parse_replay(&encode_header(&HeaderSpec::default()))
            .unwrap()
            .header,
        commands: vec![command.clone()],
    };
    let bytes = write_replay(&file);
    assert_eq!(parse_replay(&bytes).unwrap().commands, vec![command]);
}
