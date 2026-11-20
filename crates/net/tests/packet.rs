//! Golden-byte tests for `NetPacket`. No retail capture is available, so
//! every expected byte string is derived by hand from `NetPacket.cpp`
//! (`add*Command`, `getCommandList`, `read*Message`) and noted inline.

use oxide_hour_net::command::{
    AckData, CommandIdGenerator, GameMessage, NetCommandBody, NetCommandMsg, NetCommandType,
    ReplayArgument, WrapperData,
};
use oxide_hour_net::command_list::{NetCommandList, NetCommandRef, NetCommandWrapperList};
use oxide_hour_net::packet::{
    buffer_size_needed_for_command, construct_net_command_msg_from_raw_data,
    fill_buffer_with_command, NetPacket, MAX_PACKET_SIZE,
};

fn command(body: NetCommandBody, player: u32, id: u16, frame: u32, relay: u8) -> NetCommandRef {
    let mut msg = NetCommandMsg::new(body);
    msg.player_id = player;
    msg.id = id;
    msg.execution_frame = frame;
    let mut command = NetCommandRef::new(msg.shared());
    command.relay = relay;
    command
}

fn utf16(text: &str) -> Vec<u16> {
    text.encode_utf16().collect()
}

fn parsed(packet: &NetPacket) -> Vec<NetCommandRef> {
    packet.get_command_list().iter().cloned().collect()
}

#[test]
fn game_commands_compress_repeated_fields() {
    let mut message = GameMessage::new(0x1234);
    message.arguments = vec![
        ReplayArgument::Integer(7),
        ReplayArgument::Integer(-1),
        ReplayArgument::Boolean(true),
    ];
    let body = NetCommandBody::GameCommand(message);
    let mut packet = NetPacket::new();
    assert!(packet.add_command(&command(body.clone(), 1, 5, 100, 2)));
    assert!(packet.add_command(&command(body.clone(), 1, 6, 100, 2)));
    assert!(packet.add_command(&command(body.clone(), 1, 8, 100, 2)));
    let payload: &[u8] = &[
        0x34, 0x12, 0, 0, // GameMessage::Type
        2, // two argument-type runs
        0, 2, // two integers
        2, 1, // one boolean
        7, 0, 0, 0, 0xFF, 0xFF, 0xFF, 0xFF, 1,
    ];
    let mut expected = vec![
        b'T', 4, // game command differs from the initial type 0
        b'F', 100, 0, 0, 0, // frame differs from 0
        b'R', 2, // relay differs from 0
        b'P', 1, // player differs from 0, which forces C
        b'C', 5, 0, b'D',
    ];
    expected.extend_from_slice(payload);
    // ID 6 follows 5 and nothing else changed: only the data.
    expected.push(b'D');
    expected.extend_from_slice(payload);
    // ID 8 does not follow 6.
    expected.extend_from_slice(&[b'C', 8, 0, b'D']);
    expected.extend_from_slice(payload);
    assert_eq!(packet.data(), &expected[..]);
    assert_eq!(packet.num_commands(), 3);

    let commands = parsed(&packet);
    let ids: Vec<u16> = commands.iter().map(|c| c.command.id).collect();
    assert_eq!(ids, vec![5, 6, 8]);
    for c in &commands {
        assert_eq!(c.command.execution_frame, 100);
        assert_eq!(c.command.player_id, 1);
        assert_eq!(c.relay, 2);
        let NetCommandBody::GameCommand(message) = &c.command.body else {
            panic!("not a game command");
        };
        assert_eq!(message.message_type, 0x1234);
        assert_eq!(message.player_index, -1);
        assert_eq!(
            message.arguments,
            vec![
                ReplayArgument::Integer(7),
                ReplayArgument::Integer(-1),
                ReplayArgument::Boolean(true)
            ]
        );
    }
}

#[test]
fn command_id_wrap_forces_a_c_field() {
    // m_lastCommandID + 1 is computed in int: 65535 + 1 != 0.
    let body = NetCommandBody::GameCommand(GameMessage::new(1));
    let mut packet = NetPacket::new();
    packet.add_command(&command(body.clone(), 0, 65535, 0, 0));
    packet.add_command(&command(body, 0, 0, 0, 0));
    let data: &[u8] = &[1, 0, 0, 0, 0];
    let mut expected = vec![b'T', 4, b'C', 0xFF, 0xFF, b'D'];
    expected.extend_from_slice(data);
    expected.extend_from_slice(&[b'C', 0, 0, b'D']);
    expected.extend_from_slice(data);
    assert_eq!(packet.data(), &expected[..]);
}

#[test]
fn consecutive_acks_repeat_with_z() {
    let ack = |command_id| {
        NetCommandBody::AckStage1(AckData {
            command_id,
            original_player_id: 2,
        })
    };
    let mut packet = NetPacket::new();
    for id in [10, 11, 12] {
        assert!(packet.add_command(&command(ack(id), 0, 0, 0, 0)));
    }
    // Ack stage 1 is type 1; player 0 and relay 0 match the initial state,
    // and acks never write F, R or C.
    assert_eq!(packet.data(), &[b'T', 1, b'D', 10, 0, 2, b'Z', b'Z']);
    let acked: Vec<u16> = parsed(&packet)
        .iter()
        .map(|c| c.command.body.ack().unwrap().command_id)
        .collect();
    assert_eq!(acked, vec![10, 11, 12]);
    // Acks carry no command ID, so the parser's ID stays at 1.
    assert!(parsed(&packet).iter().all(|c| c.command.id == 1));
}

#[test]
fn ack_both_needs_no_type_field() {
    // NETCOMMANDTYPE_ACKBOTH is 0, the packet's initial m_lastCommandType.
    let body = NetCommandBody::AckBoth(AckData {
        command_id: 0x1234,
        original_player_id: 2,
    });
    let mut packet = NetPacket::new();
    packet.add_command(&command(body.clone(), 1, 0, 0, 0));
    assert_eq!(packet.data(), &[b'P', 1, b'D', 0x34, 0x12, 2]);
    assert_eq!(parsed(&packet)[0].command.body, body);
}

#[test]
fn empty_frames_repeat_with_z() {
    let frame = |count| NetCommandBody::FrameInfo {
        command_count: count,
    };
    let mut packet = NetPacket::new();
    packet.add_command(&command(frame(3), 2, 20, 50, 0));
    packet.add_command(&command(frame(0), 2, 21, 51, 0));
    packet.add_command(&command(frame(0), 2, 22, 52, 0));
    // Not a repeat: it has commands. m_lastFrame is 52 after two repeats,
    // so F is written; ID 23 follows 22, so C is not.
    packet.add_command(&command(frame(1), 2, 23, 53, 0));
    assert_eq!(
        packet.data(),
        &[
            b'T', 3, b'F', 50, 0, 0, 0, b'P', 2, b'C', 20, 0, b'D', 3, 0, b'Z', b'Z', b'F', 53, 0,
            0, 0, b'D', 1, 0
        ]
    );
    let frames: Vec<(u32, u16, NetCommandBody)> = parsed(&packet)
        .into_iter()
        .map(|c| {
            (
                c.command.execution_frame,
                c.command.id,
                c.command.body.clone(),
            )
        })
        .collect();
    assert_eq!(
        frames,
        vec![
            (50, 20, frame(3)),
            (51, 21, frame(0)),
            (52, 22, frame(0)),
            (53, 23, frame(1))
        ]
    );
}

/// One command of each kind in a fresh packet, player 1, ID 7, frame 9,
/// relay 3. `h` builds the header retail writes from tags in the order
/// the matching `add*Command` writes them.
#[test]
fn every_kind_has_retail_field_order() {
    fn h(tags: &str, command_type: u8) -> Vec<u8> {
        let mut out = Vec::new();
        for tag in tags.bytes() {
            match tag {
                b'T' => out.extend_from_slice(&[b'T', command_type]),
                b'F' => out.extend_from_slice(&[b'F', 9, 0, 0, 0]),
                b'R' => out.extend_from_slice(&[b'R', 3]),
                b'P' => out.extend_from_slice(&[b'P', 1]),
                b'C' => out.extend_from_slice(&[b'C', 7, 0]),
                _ => unreachable!(),
            }
        }
        out.push(b'D');
        out
    }
    use NetCommandBody as B;
    let cases: Vec<(B, &str, u8, &[u8])> = vec![
        (B::FrameInfo { command_count: 2 }, "TFRPC", 3, &[2, 0]),
        (
            B::PlayerLeave {
                leaving_player_id: 4,
            },
            "TRFPC",
            5,
            &[4],
        ),
        (
            B::RunAheadMetrics {
                average_latency: 0.5,
                average_fps: 30,
            },
            "TRPC",
            6,
            &[0, 0, 0, 0x3F, 30, 0],
        ),
        (
            B::RunAhead {
                run_ahead: 25,
                frame_rate: 30,
            },
            "TRFPC",
            7,
            &[25, 0, 30],
        ),
        (
            B::DestroyPlayer { player_index: 3 },
            "TRFPC",
            8,
            &[3, 0, 0, 0],
        ),
        (B::KeepAlive, "TRP", 9, &[]),
        (
            B::DisconnectChat { text: utf16("hi") },
            "TRP",
            10,
            &[2, b'h', 0, b'i', 0],
        ),
        (
            B::Chat {
                text: utf16("hi"),
                player_mask: 5,
            },
            "TFRPC",
            11,
            &[2, b'h', 0, b'i', 0, 5, 0, 0, 0],
        ),
        (B::Progress { percentage: 50 }, "TRP", 14, &[50]),
        (B::LoadComplete, "TRPC", 15, &[]),
        (B::TimeoutStart, "TRPC", 16, &[]),
        (
            B::Wrapper(WrapperData {
                wrapped_command_id: 0x0102,
                chunk_number: 1,
                num_chunks: 2,
                total_data_length: 5,
                data_offset: 3,
                data: vec![0xAA, 0xBB],
            }),
            "TRPC",
            17,
            &[
                2, 1, 1, 0, 0, 0, 2, 0, 0, 0, 5, 0, 0, 0, 2, 0, 0, 0, 3, 0, 0, 0, 0xAA, 0xBB,
            ],
        ),
        (
            B::File {
                portable_filename: b"a.map".to_vec(),
                data: vec![1, 2],
            },
            "TRPC",
            18,
            &[b'a', b'.', b'm', b'a', b'p', 0, 2, 0, 0, 0, 1, 2],
        ),
        (
            B::FileAnnounce {
                portable_filename: b"m".to_vec(),
                file_id: 3,
                player_mask: 6,
            },
            "TRPC",
            19,
            &[b'm', 0, 3, 0, 6],
        ),
        (
            B::FileProgress {
                file_id: 3,
                progress: 42,
            },
            "TRPC",
            20,
            &[3, 0, 42, 0, 0, 0],
        ),
        (
            B::FrameResendRequest {
                frame_to_resend: 77,
            },
            "TFRPC",
            21,
            &[77, 0, 0, 0],
        ),
        (B::DisconnectKeepAlive, "TRP", 23, &[]),
        (
            B::DisconnectPlayer {
                disconnect_slot: 2,
                disconnect_frame: 300,
            },
            "TRPC",
            24,
            &[2, 0x2C, 1, 0, 0],
        ),
        (B::PacketRouterQuery, "TRP", 25, &[]),
        (B::PacketRouterAck, "TRP", 26, &[]),
        (
            B::DisconnectVote {
                slot: 1,
                vote_frame: 400,
            },
            "TRPC",
            27,
            &[1, 0x90, 1, 0, 0],
        ),
        (
            B::DisconnectFrame {
                disconnect_frame: 500,
            },
            "TFRPC",
            28,
            &[0xF4, 1, 0, 0],
        ),
        (
            B::DisconnectScreenOff { new_frame: 600 },
            "TFRPC",
            29,
            &[0x58, 2, 0, 0],
        ),
        (
            B::AckStage2(AckData {
                command_id: 0x0203,
                original_player_id: 4,
            }),
            "TP",
            2,
            &[3, 2, 4],
        ),
    ];
    for (body, tags, type_byte, payload) in cases {
        let command_type = body.command_type();
        assert_eq!(command_type.value(), i32::from(type_byte));
        let mut packet = NetPacket::new();
        assert!(packet.add_command(&command(body.clone(), 1, 7, 9, 3)));
        let mut expected = h(tags, type_byte);
        expected.extend_from_slice(payload);
        assert_eq!(packet.data(), &expected[..], "{command_type:?}");

        // Parse it back: fields a type does not carry come back as the
        // parser's defaults (frame 0, ID 1, relay 0).
        let back = parsed(&packet);
        assert_eq!(back.len(), 1, "{command_type:?}");
        let msg = &back[0].command;
        assert_eq!(msg.body, body, "{command_type:?}");
        assert_eq!(msg.player_id, 1);
        let has = |tag: char| tags.contains(tag);
        assert_eq!(
            msg.execution_frame,
            if has('F') { 9 } else { 0 },
            "{command_type:?}"
        );
        assert_eq!(msg.id, if has('C') { 7 } else { 1 }, "{command_type:?}");
        assert_eq!(
            back[0].relay,
            if has('R') { 3 } else { 0 },
            "{command_type:?}"
        );
    }
}

#[test]
fn unpacketized_types_are_accepted_silently() {
    let mut packet = NetPacket::new();
    assert!(packet.add_command(&command(NetCommandBody::DisconnectStart, 1, 1, 1, 1)));
    assert!(packet.is_empty());
    assert_eq!(packet.num_commands(), 0);
}

#[test]
fn packets_stop_at_max_packet_size() {
    let progress = NetCommandBody::FileProgress {
        file_id: 1,
        progress: 0,
    };
    let mut packet = NetPacket::new();
    // First: T R P C D + 6 = 16 bytes; then D + 6 = 7 bytes each.
    let mut added = 0;
    for id in 1..200u16 {
        if !packet.add_command(&command(progress.clone(), 1, id, 0, 3)) {
            break;
        }
        added += 1;
    }
    assert_eq!(added, 66);
    assert_eq!(packet.len(), 16 + 65 * 7);
    assert!(packet.len() <= MAX_PACKET_SIZE);
    // A keep-alive still fits: T + D = 3 bytes -> 474.
    assert!(packet.add_command(&command(NetCommandBody::KeepAlive, 1, 0, 0, 3)));
    assert_eq!(packet.len(), 474);
}

#[test]
fn zero_count_run_reads_later_arguments_with_the_first_type() {
    // readGameMessage: argsLeftForType starts at 0 for an empty first run,
    // goes negative and never advances, so the BOOL run is read as INT.
    let bytes = [b'T', 4, b'D', 9, 0, 0, 0, 2, 0, 0, 2, 1, 42, 0, 0, 0];
    let back = parsed(&NetPacket::from_bytes(&bytes));
    let NetCommandBody::GameCommand(message) = &back[0].command.body else {
        panic!();
    };
    assert_eq!(message.arguments, vec![ReplayArgument::Integer(42)]);
}

#[test]
fn received_commands_come_back_sorted() {
    // Frame info (type 3) sorts ahead of game commands (type 4) and players
    // in ascending order, regardless of packet order.
    let mut packet = NetPacket::new();
    packet.add_command(&command(
        NetCommandBody::GameCommand(GameMessage::new(1)),
        1,
        2,
        5,
        0,
    ));
    packet.add_command(&command(
        NetCommandBody::GameCommand(GameMessage::new(1)),
        0,
        9,
        5,
        0,
    ));
    packet.add_command(&command(
        NetCommandBody::FrameInfo { command_count: 1 },
        1,
        3,
        5,
        0,
    ));
    let order: Vec<(NetCommandType, u32, u16)> = parsed(&packet)
        .iter()
        .map(|c| (c.command.command_type(), c.command.player_id, c.command.id))
        .collect();
    assert_eq!(
        order,
        vec![
            (NetCommandType::FrameInfo, 1, 3),
            (NetCommandType::GameCommand, 0, 9),
            (NetCommandType::GameCommand, 1, 2)
        ]
    );
}

#[test]
fn fill_buffer_writes_every_field_and_round_trips() {
    let body = NetCommandBody::DisconnectFrame {
        disconnect_frame: 500,
    };
    let full = fill_buffer_with_command(&command(body.clone(), 1, 7, 9, 3));
    // FillBufferWithDisconnectFrameMessage writes T R P C, no F.
    assert_eq!(
        full,
        vec![b'T', 28, b'R', 3, b'P', 1, b'C', 7, 0, b'D', 0xF4, 1, 0, 0]
    );
    assert_eq!(
        buffer_size_needed_for_command(&command(body.clone(), 1, 7, 9, 3).command),
        14
    );
    let back = construct_net_command_msg_from_raw_data(&full).unwrap();
    assert_eq!(back.command.body, body);
    assert_eq!(back.command.id, 7);
    assert_eq!(back.command.execution_frame, 0);
    assert_eq!(back.relay, 3);
}

#[test]
fn big_commands_split_into_wrappers_and_reassemble() {
    let data: Vec<u8> = (0..1000u32).map(|i| i as u8).collect();
    let body = NetCommandBody::File {
        portable_filename: b"a.map".to_vec(),
        data: data.clone(),
    };
    let original = command(body.clone(), 1, 99, 9, 3);
    // Too big for one packet.
    assert!(!NetPacket::new().add_command(&original));
    // GetFileCommandSize: 15 + 5 + 1000.
    assert_eq!(buffer_size_needed_for_command(&original.command), 1020);

    let mut ids = CommandIdGenerator::new();
    let packets = NetPacket::construct_big_command_packet_list(&original, &mut ids);
    // 444 bytes per chunk (476 - GetWrapperCommandSize 32): 444 + 444 + 132.
    assert_eq!(packets.len(), 3);

    // The first packet, by hand: wrapper type 17, relay 0 (unwritten),
    // player 1, the first generated ID 64001 = 0xFA01, then the wrapper
    // data and the full-form File command's first 444 bytes.
    let first = packets[0].data();
    assert_eq!(
        &first[..30],
        &[
            b'T', 17, b'P', 1, b'C', 0x01, 0xFA, b'D', 99, 0, // wrapped ID
            0, 0, 0, 0, // chunk 0
            3, 0, 0, 0, // of 3
            0xFC, 3, 0, 0, // 1020 bytes in all
            0xBC, 1, 0, 0, // 444 in this chunk
            0, 0, 0, 0, // at offset 0
        ]
    );
    assert_eq!(
        &first[30..46],
        &[b'T', 18, b'R', 3, b'P', 1, b'C', 99, 0, b'D', b'a', b'.', b'm', b'a', b'p', 0]
    );
    assert_eq!(first.len(), 30 + 444);

    let mut wrappers = NetCommandWrapperList::new();
    let mut seen_ids = Vec::new();
    for (index, packet) in packets.iter().enumerate() {
        let list: NetCommandList = packet.get_command_list();
        assert_eq!(list.len(), 1);
        let wrapper = list.first().unwrap();
        seen_ids.push(wrapper.command.id);
        // Wrappers carry no F, so the frame is lost on the way.
        assert_eq!(wrapper.command.execution_frame, 0);
        wrappers.process_wrapper(&wrapper.command);
        if index == 1 {
            assert_eq!(wrappers.percent_complete(99), 66);
            assert!(wrappers.get_ready_commands().is_empty());
        }
    }
    assert_eq!(seen_ids, vec![64001, 64002, 64003]);
    assert_eq!(wrappers.percent_complete(99), 100);
    let ready = wrappers.get_ready_commands();
    assert_eq!(ready.len(), 1);
    let rebuilt = ready.first().unwrap();
    assert_eq!(rebuilt.command.body, body);
    assert_eq!(rebuilt.command.id, 99);
    assert_eq!(rebuilt.command.player_id, 1);
    assert_eq!(rebuilt.command.execution_frame, 0);
    assert_eq!(rebuilt.relay, 3);
    assert_eq!(wrappers.pending(), 0);
    assert_eq!(wrappers.percent_complete(99), 0);
}

#[test]
fn argument_count_wraps_at_256_like_retail() {
    // GameMessage::m_argCount is an UnsignedByte: 300 ObjectIDs plus one
    // Bool is 301 % 256 = 45 arguments, all ObjectIDs.
    let mut message = GameMessage::new(2);
    message.arguments = (0..300).map(ReplayArgument::ObjectId).collect();
    message.arguments.push(ReplayArgument::Boolean(true));
    let msg = NetCommandMsg::game_command(message.clone());
    let NetCommandBody::GameCommand(wrapped) = &msg.body else {
        panic!("not a game command");
    };
    assert_eq!(wrapped.arguments.len(), 45);
    // GetGameCommandSize: 15 + type 4 + numTypes 1 + one run 2 + 45 * 4.
    assert_eq!(
        buffer_size_needed_for_command(&msg),
        15 + 4 + 1 + 2 + 45 * 4
    );
    // A body built directly is truncated the same way on the wire.
    for body in [msg.body.clone(), NetCommandBody::GameCommand(message)] {
        let mut packet = NetPacket::new();
        assert!(packet.add_command(&command(body, 0, 1, 0, 0)));
        // T 4, no F/R/P (all 0), ID 1 follows the initial 0 so no C.
        let mut expected = vec![b'T', 4, b'D', 2, 0, 0, 0, 1, 3, 45];
        for id in 0..45i32 {
            expected.extend_from_slice(&id.to_le_bytes());
        }
        assert_eq!(packet.data(), &expected[..]);
    }
}
