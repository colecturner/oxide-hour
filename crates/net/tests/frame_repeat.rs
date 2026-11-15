//! The `Z` frame-repeat hole behind the 160 s stall of the 4-human soaks.
//!
//! Retail's `NetPacket::isFrameRepeat` folds an empty frame info into a
//! one-byte `Z` when it is for the frame after the previous frame info,
//! with the next ID and the same relay, but never compares the player;
//! `getCommandList` then gives the `Z` command the previous command's
//! player. A packet router relays every player's frame infos to each
//! peer, and the peers' ID generators advance about one ID a frame, so
//! player 2's empty frame info for frame N and player 3's for N+1 can
//! carry consecutive IDs. The receiver then books player 3's info as
//! player 2's count 0 for N+1, player 2's real commands for N+1 exceed
//! it, and `FrameData::allCommandsReady` asks for a resend player 2
//! cannot answer: the game waits out the disconnect screen.
//!
//! These tests send the two frame infos through a [`Connection`] over
//! loopback UDP and decode what arrives.

use iron_dunes_net::command::{CommandIdGenerator, NetCommandBody, NetCommandMsg};
use iron_dunes_net::connection::{Connection, User};
use iron_dunes_net::packet::NetPacket;
use iron_dunes_net::transport::Transport;

const LOCALHOST: u32 = 0x7f00_0001;

fn frame_info(player: u32, frame: u32, id: u16) -> NetCommandMsg {
    let mut msg = NetCommandMsg::new(NetCommandBody::FrameInfo { command_count: 0 });
    msg.player_id = player;
    msg.execution_frame = frame;
    msg.id = id;
    msg
}

/// Sends player 2's empty frame info for 3399 (ID 1933) and player 3's
/// for 3400 (ID 1934) to one peer, as a router relays them, and returns
/// the (player, frame, count) of every frame info that peer decodes.
fn relay_two_frame_infos(enhanced: bool) -> (Vec<(u32, u32, u16)>, Vec<u8>) {
    let mut receiver = Transport::new();
    receiver.init(LOCALHOST, 0).expect("bind loopback");
    let port = receiver.local_port().expect("bound port");
    let mut sender = Transport::new();
    sender.init(LOCALHOST, 0).expect("bind loopback");

    let mut connection = Connection::new();
    connection.set_user(User::new(Vec::new(), LOCALHOST, port));
    connection.set_enhanced(enhanced);
    let mut ids = CommandIdGenerator::default();
    for msg in [frame_info(2, 3399, 1933), frame_info(3, 3400, 1934)] {
        connection.send_net_command_msg(&msg.shared(), 0, &mut ids);
    }
    assert_eq!(connection.do_send(&mut sender, 10_000), 1);
    sender.do_send();

    let mut messages = Vec::new();
    for _ in 0..200 {
        receiver.do_recv();
        messages.extend(receiver.take_incoming());
        if !messages.is_empty() {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
    assert_eq!(messages.len(), 1, "one packet arrives");
    let packet = NetPacket::from_transport(&messages[0]);
    let decoded = packet
        .get_command_list()
        .iter()
        .map(|node| {
            let msg = node.command();
            let NetCommandBody::FrameInfo { command_count } = msg.body else {
                panic!("only frame infos were sent");
            };
            (msg.player_id, msg.execution_frame, command_count)
        })
        .collect();
    (decoded, packet.data().to_vec())
}

/// Enhanced: each frame info keeps its own player.
#[test]
fn enhanced_relayed_frame_infos_keep_their_player() {
    let (decoded, _) = relay_two_frame_infos(true);
    assert_eq!(decoded, vec![(2, 3399, 0), (3, 3400, 0)]);
}

/// Retail keeps its bytes: the second frame info goes out as `Z` and is
/// read back as player 2's, the hole the enhanced profile closes.
#[test]
fn retail_folds_another_players_frame_info_into_a_repeat() {
    let (decoded, data) = relay_two_frame_infos(false);
    assert_eq!(data.last(), Some(&b'Z'));
    assert_eq!(decoded, vec![(2, 3399, 0), (2, 3400, 0)]);
}
