use super::*;
use crate::command::{PlayerLeaveCode, SharedCommand};
use crate::profile::{enhanced_run_ahead, ENHANCED_MIN_RUN_AHEAD};

#[test]
fn slot_translation_skips_the_local_player() {
    assert_eq!(translated_slot_position(0, 2), 0);
    assert_eq!(translated_slot_position(2, 2), -1);
    assert_eq!(translated_slot_position(5, 2), 4);
    assert_eq!(untranslated_slot_position(4, 2), 5);
    assert_eq!(untranslated_slot_position(-1, 2), 2);
}

#[test]
fn relay_bit_masks_shift_like_x86() {
    assert_eq!(bit(3), 0x08);
    assert_eq!(bit(NO_SLOT), 0);
}

fn game_info(humans: &[usize]) -> GameInfo {
    let mut info = GameInfo::default();
    for &slot in humans {
        info.slots[slot].state = oxide_hour_formats::game_info::SlotState::Player;
        info.slots[slot].name = "p".encode_utf16().collect();
        info.slots[slot].ip = 0x7f00_0001;
        info.slots[slot].port = 9000 + slot as u16;
    }
    info
}

#[test]
fn user_list_builds_the_fallback_plan_in_slot_order() {
    let mut cm = ConnectionManager::new(NetworkTiming::RETAIL);
    cm.core.parse_user_list(&game_info(&[0, 2, 5]), 2);
    assert_eq!(cm.core.local_player_id(), 2);
    assert_eq!(cm.core.packet_router_slot(), 0);
    assert_eq!(&cm.core.packet_router_fallback[..4], &[0, 2, 5, NO_SLOT]);
    assert!(cm.core.connections[0].is_some());
    assert!(cm.core.connections[2].is_none());
    assert!(cm.core.is_player_connected(5));
    assert_eq!(cm.core.get_num_players(), 3);

    // The router leaving hands routing to the next in the plan.
    assert_eq!(cm.core.disconnect_player(0), PlayerLeaveCode::PacketRouter);
    assert_eq!(cm.core.packet_router_slot(), 2);
    assert!(cm.core.is_packet_router());
    assert_eq!(&cm.core.packet_router_fallback[..3], &[2, 5, NO_SLOT]);
}

#[test]
fn run_ahead_from_latency_and_fps() {
    let mut cm = ConnectionManager::new(NetworkTiming::RETAIL);
    cm.core.parse_user_list(&game_info(&[0, 1]), 0);
    cm.set_clock(100, 50_000);
    cm.core.latency_averages[1] = 0.5;
    cm.core.fps_averages[1] = 20;
    // Router: latency 0.2 (initial history), fps 30.
    cm.core.update_run_ahead(30, 30, false, 130);
    let list = cm.core.frame_data[0]
        .as_ref()
        .unwrap()
        .frame_command_list(130);
    let node = list.and_then(|l| l.first()).expect("router keeps its copy");
    // ((0.5 + 0.2) / 2) * 20 = 7 (truncated) + 0 slack -> MIN_RUNAHEAD;
    // the router is not the slowest, so it gets the slow player's rate.
    assert_eq!(
        node.command.body,
        NetCommandBody::RunAhead {
            run_ahead: 10,
            frame_rate: 20
        }
    );
    // The slowest player's copy is queued for them with 10% more fps.
    let queued = cm.core.connections[1].as_ref().unwrap().queue();
    let to_slow = queued.first().unwrap();
    assert_eq!(
        to_slow.command.body,
        NetCommandBody::RunAhead {
            run_ahead: 10,
            frame_rate: 22
        }
    );
    assert_eq!(to_slow.command.id, node.command.id);
}

#[test]
fn the_enhanced_router_decides_each_second_and_raises_from_link_timing() {
    let run_aheads = |cm: &ConnectionManager, frame: u32| -> Vec<u16> {
        cm.core.frame_data[0]
            .as_ref()
            .unwrap()
            .frame_command_list(frame)
            .into_iter()
            .flat_map(|list| list.iter())
            .filter_map(|node| match node.command.body {
                NetCommandBody::RunAhead { run_ahead, .. } => Some(run_ahead),
                _ => None,
            })
            .collect()
    };
    let mut cm = ConnectionManager::new(NetworkTiming::RETAIL);
    cm.core.parse_user_list(&game_info(&[0, 1]), 0);
    cm.core.set_profile(NetProfile::Enhanced);
    let start = crate::profile::ENHANCED_START_RUN_AHEAD;
    // The first round: nothing timed in the game yet, so the start
    // run-ahead stands (an ack from the loading screen is no measure).
    cm.set_clock(0, 10_000);
    cm.core.update_run_ahead(start, 30, false, 20);
    assert_eq!(run_aheads(&cm, 20), vec![start as u16]);
    // Not a second later: no round.
    cm.set_clock(10, 10_900);
    cm.core.update_run_ahead(start, 30, false, 30);
    assert!(run_aheads(&cm, 30).is_empty());
    // A second later, with a 400 ms round trip timed on the link: up at
    // once, before any frame is timed (400 ms plus its 200 ms deviation
    // capped at 100: 1.0 s in `getLargestLatency`'s units).
    let link = cm.core.connections[1].as_mut().unwrap();
    let mut ids = CommandIdGenerator::new();
    let mut msg = NetCommandMsg::new(NetCommandBody::FrameInfo { command_count: 0 });
    msg.id = 7;
    msg.player_id = 0;
    msg.execution_frame = 20;
    link.send_net_command_msg(&msg.shared(), 0x02, &mut ids);
    let mut transport = crate::transport::Transport::new();
    transport
        .init(u32::from(std::net::Ipv4Addr::LOCALHOST), 0)
        .unwrap();
    link.do_send(&mut transport, 10_100);
    link.process_ack(7, 0, 10_500).unwrap();
    cm.set_clock(30, 11_001);
    cm.core.update_run_ahead(start, 30, false, 40);
    let (fps, _) = cm.core.get_minimum_fps();
    let expected = enhanced_run_ahead(1.0, fps.clamp(5, 30), ENHANCED_MIN_RUN_AHEAD, 64);
    assert!(expected > start + 1);
    assert_eq!(run_aheads(&cm, 40), vec![expected as u16]);
}

#[test]
fn a_rejoining_router_relays_what_the_dead_one_never_did() {
    let mut cm = ConnectionManager::new(NetworkTiming::RETAIL);
    cm.core.parse_user_list(&game_info(&[0, 1, 2]), 1);
    cm.core.set_profile(NetProfile::Enhanced);
    assert_eq!(cm.core.packet_router_slot(), 0);
    // Our count for frame 40 goes through the router, for slot 2.
    let mut msg = cm
        .core
        .local_msg(NetCommandBody::FrameInfo { command_count: 0 });
    msg.execution_frame = 40;
    let id = msg.id;
    cm.core.send_local_command(&msg.shared(), 0xff);
    let to_router = |cm: &ConnectionManager| {
        cm.core.connections[0]
            .as_ref()
            .unwrap()
            .queue()
            .iter()
            .find(|n| n.command.id == id && n.command.player_id == 1)
            .map(|n| n.relay)
    };
    assert_eq!(to_router(&cm), Some(!bit(1)));
    // The router dies before relaying it; its new process rejoins.
    cm.core.begin_rejoin(0, 38);
    assert_eq!(to_router(&cm), None);
    cm.core.finish_rejoin(0, 38, 40, 40);
    // The count goes to the new router again, still for slot 2.
    assert_eq!(to_router(&cm).map(|r| r & bit(2)), Some(bit(2)));
}

#[test]
fn a_rejoined_router_has_every_survivor_resend_what_died_with_the_old_one() {
    // Slot 2 survives a router (slot 0) kill but does not serve the
    // rejoin. Its count for frame 40, for slot 1, went to the router,
    // which acked it and died before relaying it.
    for profile in [NetProfile::Retail, NetProfile::Enhanced] {
        let mut survivor = ConnectionManager::new(NetworkTiming::RETAIL);
        survivor.core.parse_user_list(&game_info(&[0, 1, 2]), 2);
        survivor.core.set_profile(profile);
        let mut msg = survivor
            .core
            .local_msg(NetCommandBody::FrameInfo { command_count: 0 });
        msg.execution_frame = 40;
        let id = msg.id;
        survivor.core.send_local_command(&msg.shared(), 0xff);
        let to_router = |cm: &ConnectionManager| {
            cm.core.connections[0]
                .as_ref()
                .unwrap()
                .queue()
                .iter()
                .find(|n| n.command.id == id && n.command.player_id == 2)
                .map(|n| n.relay)
        };
        assert!(to_router(&survivor).is_some());
        survivor.core.connections[0]
            .as_mut()
            .unwrap()
            .process_ack(id, 2, 10_000);
        assert_eq!(to_router(&survivor), None);

        // The router's new process resumes and announces itself.
        let mut router = ConnectionManager::new(NetworkTiming::RETAIL);
        router.core.parse_user_list(&game_info(&[0, 1, 2]), 0);
        router.core.set_profile(profile);
        router.set_clock(38, 20_000);
        router.core.announce_rejoined_router();
        let announcements = |cm: &ConnectionManager, to: usize| -> Vec<SharedCommand> {
            cm.core.connections[to]
                .as_ref()
                .unwrap()
                .queue()
                .iter()
                .filter(|n| n.command.command_type() == NetCommandType::PacketRouterAck)
                .map(|n| n.command.clone())
                .collect()
        };
        router.core.do_router_announce();
        let sent = announcements(&router, 2);
        if profile == NetProfile::Retail {
            // Retail has no rejoin; nothing is announced.
            assert!(sent.is_empty());
            assert!(announcements(&router, 1).is_empty());
            continue;
        }
        assert_eq!(sent.len(), 1);
        assert_eq!(announcements(&router, 1).len(), 1);
        // Repeated on its interval, and no longer after its window.
        router.set_clock(38, 20_000 + ROUTER_ANNOUNCE_INTERVAL_MS - 1);
        router.core.do_router_announce();
        assert_eq!(announcements(&router, 2).len(), 1);
        router.set_clock(38, 20_000 + ROUTER_ANNOUNCE_INTERVAL_MS);
        router.core.do_router_announce();
        assert_eq!(announcements(&router, 2).len(), 2);
        router.set_clock(38, 20_000 + ROUTER_ANNOUNCE_MS);
        router.core.do_router_announce();
        router.set_clock(
            38,
            20_000 + ROUTER_ANNOUNCE_MS + ROUTER_ANNOUNCE_INTERVAL_MS,
        );
        router.core.do_router_announce();
        assert_eq!(announcements(&router, 2).len(), 2);

        // The survivor resends its count through the new router, and
        // its disconnect screen, off, stays off.
        assert!(survivor.disconnect.allowed_to_continue());
        let mut node = NetCommandRef::new(sent[0].clone());
        survivor.process_net_command(&mut node);
        assert_eq!(to_router(&survivor).map(|r| r & bit(1)), Some(bit(1)));
        assert!(survivor.disconnect.allowed_to_continue());
    }
}

#[test]
fn an_enhanced_router_passes_a_quit_on() {
    // Slot 2 quits after frame 150; slot 1 may not hear it straight.
    for (profile, passed) in [(NetProfile::Enhanced, 1), (NetProfile::Retail, 0)] {
        let mut router = ConnectionManager::new(NetworkTiming::RETAIL);
        router.core.parse_user_list(&game_info(&[0, 1, 2]), 0);
        router.core.set_profile(profile);
        router.set_clock(100, 10_000);
        let mut msg = NetCommandMsg::new(NetCommandBody::DisconnectPlayer {
            disconnect_slot: 2,
            disconnect_frame: 150,
        });
        msg.player_id = 2;
        msg.id = 900;
        let mut node = NetCommandRef::new(msg.shared());
        node.relay = bit(0);
        router.process_net_command(&mut node);
        let to_slot1 = router.core.connections[1]
            .as_ref()
            .unwrap()
            .queue()
            .iter()
            .filter(|n| {
                n.command.player_id == 2
                    && n.command.command_type() == NetCommandType::DisconnectPlayer
            })
            .count();
        assert_eq!(to_slot1, passed, "{profile:?}");
    }
}

/// Slot 2 of a mesh game of slots 0 (router), 1 and 2, at `now`.
fn mesh_peer(mesh: bool) -> ConnectionManager {
    let mut cm = ConnectionManager::new(NetworkTiming::RETAIL);
    cm.core.parse_user_list(&game_info(&[0, 1, 2]), 2);
    cm.core.set_profile(NetProfile::Enhanced);
    cm.core.set_mesh(mesh);
    cm.set_clock(10, 10_000);
    cm
}

fn queued(cm: &ConnectionManager, to: usize, id: u16) -> Option<u8> {
    cm.core.connections[to]
        .as_ref()
        .unwrap()
        .queue()
        .iter()
        .find(|n| n.command.id == id && n.command.player_id == 2)
        .map(|n| n.relay)
}

fn frame_info(cm: &mut ConnectionManager, frame: u32) -> SharedCommand {
    let mut msg = cm
        .core
        .local_msg(NetCommandBody::FrameInfo { command_count: 0 });
    msg.execution_frame = frame;
    msg.shared()
}

#[test]
fn the_mesh_sends_a_synchronised_command_straight_to_each_peer() {
    // The star: one copy to the router, relayed to slots 0 and 1, and
    // pending its stage-2 ack.
    let mut star = mesh_peer(false);
    let msg = frame_info(&mut star, 40);
    star.core.send_local_command(&msg, !bit(2));
    // (retail's mask: every slot but ours, the router skips the rest)
    assert_eq!(queued(&star, 0, msg.id), Some(!bit(2)));
    assert_eq!(queued(&star, 1, msg.id), None);
    assert!(star
        .core
        .pending_commands
        .find_message_by_id(msg.id, 2)
        .is_some());

    // The mesh: a copy to each, for that peer alone, and nothing
    // pending at the router.
    let mut mesh = mesh_peer(true);
    let msg = frame_info(&mut mesh, 40);
    mesh.core.send_local_command(&msg, !bit(2));
    assert_eq!(queued(&mesh, 0, msg.id), Some(bit(0)));
    assert_eq!(queued(&mesh, 1, msg.id), Some(bit(1)));
    assert!(mesh
        .core
        .pending_commands
        .find_message_by_id(msg.id, 2)
        .is_none());

    // Retail never plays the mesh.
    let mut retail = ConnectionManager::new(NetworkTiming::RETAIL);
    retail.core.parse_user_list(&game_info(&[0, 1, 2]), 2);
    retail.core.set_mesh(true);
    assert!(!retail.core.is_mesh());
}

/// Ages every copy queued to `slot` as first sent at `at`.
fn age_copies(cm: &mut ConnectionManager, slot: usize, at: i32) {
    for node in cm.core.connections[slot]
        .as_mut()
        .unwrap()
        .queue_mut()
        .iter_mut()
    {
        node.time_first_sent = at;
        node.time_last_sent = at;
    }
}

/// The hedge carriers waiting to go to the router (slot 0).
fn carriers(cm: &ConnectionManager, id: u16) -> Vec<u8> {
    cm.core.connections[0]
        .as_ref()
        .unwrap()
        .once_queue()
        .iter()
        .filter(|n| n.command.id == id)
        .map(|n| n.relay)
        .collect()
}

/// An ack of `msg` from `player`, arriving from `hop`.
fn ack_from(
    cm: &mut ConnectionManager,
    kind: NetCommandType,
    msg: &SharedCommand,
    player: u32,
    hop: u32,
) {
    let mut ack = NetCommandMsg::ack_for(kind, msg).unwrap();
    ack.player_id = player;
    cm.core.ack_hop = Some(hop);
    cm.core.process_ack(&ack);
    cm.core.ack_hop = None;
}

#[test]
fn an_overdue_direct_copy_is_hedged_through_the_router_and_stays_owed() {
    let mut cm = mesh_peer(true);
    let msg = frame_info(&mut cm, 40);
    cm.core.send_local_command(&msg, !bit(2));
    // Slot 1's copy went out just past its hedge wait (short of a dead
    // path) and is still unacked; the router's is acked.
    let after = cm.core.connections[1].as_ref().unwrap().hedge_after();
    age_copies(&mut cm, 1, 10_000 - after - 1);
    cm.core.connections[0]
        .as_mut()
        .unwrap()
        .process_ack(msg.id, 2, 10_000);
    cm.core.hedge_direct_commands();
    // A carrier for the router to pass to slot 1, sent once; nothing
    // pending, and slot 1 is not routed.
    assert_eq!(carriers(&cm, msg.id), vec![bit(1)]);
    assert!(cm
        .core
        .pending_commands
        .find_message_by_id(msg.id, 2)
        .is_none());
    assert_eq!(cm.core.mesh_routed, 0);
    // Hedged once: within the backoff, no second carrier.
    cm.core.hedge_direct_commands();
    assert_eq!(carriers(&cm, msg.id), vec![bit(1)]);
    // Past twice the wait, another.
    cm.set_clock(10, 10_000 + 2 * after as u32 + 1);
    cm.core.hedge_direct_commands();
    assert_eq!(carriers(&cm, msg.id), vec![bit(1), bit(1)]);

    // The router's own acks say nothing of slot 1: its copy stays owed.
    for kind in [
        NetCommandType::AckStage1,
        NetCommandType::AckStage2,
        NetCommandType::AckBoth,
    ] {
        ack_from(&mut cm, kind, &msg, 0, 0);
    }
    assert_eq!(queued(&cm, 1, msg.id), Some(bit(1)));
    // The router passes on slot 1's ack of its relayed copy: done,
    // and untimed.
    ack_from(&mut cm, NetCommandType::AckStage1, &msg, 1, 0);
    assert_eq!(queued(&cm, 1, msg.id), None);
    assert_eq!(cm.core.mesh_routed, 0);
}

#[test]
fn a_dead_peer_is_reached_through_the_router_until_a_probe_comes_back() {
    let mut cm = mesh_peer(true);
    let msg = frame_info(&mut cm, 40);
    cm.core.send_local_command(&msg, !bit(2));
    // Unacked for 10 s, and no direct ack from slot 1 ever.
    age_copies(&mut cm, 1, 0);
    cm.core.hedge_direct_commands();
    assert_eq!(cm.core.mesh_routed, bit(1));

    // The next command goes through the router's own copy to slot 1,
    // pending its stage 2, with a direct probe (none has gone out yet).
    cm.set_clock(11, 10_000 + MESH_PROBE_MS as u32);
    let next = frame_info(&mut cm, 41);
    cm.core.send_local_command(&next, !bit(2));
    assert_eq!(queued(&cm, 1, next.id), Some(bit(1)));
    assert_eq!(queued(&cm, 0, next.id), Some(bit(0) | bit(1)));
    assert!(cm
        .core
        .pending_commands
        .find_message_by_id(next.id, 2)
        .is_some());
    // Within the probe interval, no direct copy.
    let third = frame_info(&mut cm, 42);
    cm.core.send_local_command(&third, !bit(2));
    assert_eq!(queued(&cm, 1, third.id), None);
    assert_eq!(queued(&cm, 0, third.id), Some(bit(0) | bit(1)));

    // An ack slot 1 sends through the router does not end it.
    ack_from(&mut cm, NetCommandType::AckStage1, &msg, 1, 0);
    assert_eq!(cm.core.mesh_routed, bit(1));
    // Slot 1 acks the probe straight: the direct path is back.
    ack_from(&mut cm, NetCommandType::AckStage1, &next, 1, 1);
    assert_eq!(cm.core.mesh_routed, 0);
    let fourth = frame_info(&mut cm, 43);
    cm.core.send_local_command(&fourth, !bit(2));
    assert_eq!(queued(&cm, 1, fourth.id), Some(bit(1)));
    assert_eq!(queued(&cm, 0, fourth.id), Some(bit(0)));
}

#[test]
fn a_peer_reached_only_through_the_router_is_routed() {
    // A one-way block: slot 1 never gets our direct copies, so every
    // one is hedged and cleared by the router passing slot 1's ack on,
    // and none is ever left unacked for long.
    let mut cm = mesh_peer(true);
    let dead =
        ConnectionCore::mesh_dead_after(cm.core.connections[1].as_ref().unwrap().hedge_after());
    let mut at = 10_000u32;
    let mut frame = 40;
    while cm.core.mesh_routed == 0 && at < 10_000 + 2 * dead as u32 + 200 {
        cm.set_clock(frame, at);
        let msg = frame_info(&mut cm, frame + 10);
        cm.core.send_local_command(&msg, !bit(2));
        ack_from(&mut cm, NetCommandType::AckStage1, &msg, 0, 0);
        ack_from(&mut cm, NetCommandType::AckStage1, &msg, 1, 0);
        assert_eq!(queued(&cm, 1, msg.id), None);
        at += 100;
        frame += 3;
    }
    assert_eq!(cm.core.mesh_routed, bit(1));
    assert!(at > 10_000 + dead as u32, "routed after {} ms", at - 10_000);
}

#[test]
fn a_leave_goes_both_ways_at_once() {
    let mut cm = mesh_peer(true);
    let mut leave = cm.core.local_msg(NetCommandBody::PlayerLeave {
        leaving_player_id: 2,
    });
    leave.execution_frame = 50;
    let leave = leave.shared();
    cm.core.send_local_command(&leave, !bit(2));
    assert_eq!(queued(&cm, 1, leave.id), Some(bit(1)));
    assert_eq!(queued(&cm, 0, leave.id), Some(bit(0) | bit(1)));
    assert!(cm
        .core
        .pending_commands
        .find_message_by_id(leave.id, 2)
        .is_some());
}

/// The invariant behind the mesh's acks: a sender (slot 3) drops its
/// direct copy to a player only once that player has the command. The
/// router (slot 0) holds three copies of it (the direct one, for it
/// alone, and two hedges, for slot 1 and for slots 1 and 2), and acks
/// name only the command and its sender, so no ack of the router's,
/// in any order, doubled or lost, may clear a copy owed to slot 1 or 2.
#[test]
fn a_direct_copy_is_cleared_only_by_an_ack_naming_its_player() {
    let kinds = [
        NetCommandType::AckStage1,
        NetCommandType::AckStage2,
        NetCommandType::AckBoth,
    ];
    let orders: [[usize; 3]; 6] = [
        [0, 1, 2],
        [0, 2, 1],
        [1, 0, 2],
        [1, 2, 0],
        [2, 0, 1],
        [2, 1, 0],
    ];
    let owed = |cm: &ConnectionManager, slot: usize, id: u16| {
        cm.core.connections[slot]
            .as_ref()
            .unwrap()
            .queue()
            .iter()
            .any(|n| n.command.id == id && n.command.player_id == 3)
    };
    for order in orders {
        for copies in 1..=3 {
            let mut cm = ConnectionManager::new(NetworkTiming::RETAIL);
            cm.core.parse_user_list(&game_info(&[0, 1, 2, 3]), 3);
            cm.core.set_profile(NetProfile::Enhanced);
            cm.core.set_mesh(true);
            cm.set_clock(10, 10_000);
            let msg = {
                let mut msg = cm
                    .core
                    .local_msg(NetCommandBody::FrameInfo { command_count: 0 });
                msg.execution_frame = 40;
                msg.shared()
            };
            cm.core.send_local_command(&msg, !bit(3));
            for slot in [1, 2] {
                let after = cm.core.connections[slot].as_ref().unwrap().hedge_after();
                age_copies(&mut cm, slot, 10_000 - after - 1);
            }
            cm.core.hedge_direct_commands();
            assert_eq!(carriers(&cm, msg.id), vec![bit(1) | bit(2)]);
            // Every ack the router could send for its copies (one per
            // copy, `copies` times over, some doubled).
            for _ in 0..copies {
                for &k in &order {
                    ack_from(&mut cm, kinds[k], &msg, 0, 0);
                }
                ack_from(&mut cm, kinds[order[0]], &msg, 0, 0);
            }
            assert!(owed(&cm, 1, msg.id), "{order:?} x{copies}");
            assert!(owed(&cm, 2, msg.id), "{order:?} x{copies}");
            // Slot 1's own ack clears only slot 1's copy.
            ack_from(&mut cm, NetCommandType::AckBoth, &msg, 1, 1);
            assert!(!owed(&cm, 1, msg.id));
            assert!(owed(&cm, 2, msg.id));
            // The router passing on slot 2's ack clears slot 2's; a
            // second is harmless.
            ack_from(&mut cm, NetCommandType::AckStage1, &msg, 2, 0);
            ack_from(&mut cm, NetCommandType::AckStage1, &msg, 2, 0);
            assert!(!owed(&cm, 2, msg.id));
        }
    }
}

#[test]
fn the_mesh_router_passes_each_players_ack_on_to_the_sender() {
    for mesh in [true, false] {
        let mut router = ConnectionManager::new(NetworkTiming::RETAIL);
        router.core.parse_user_list(&game_info(&[0, 1, 2]), 0);
        router.core.set_profile(NetProfile::Enhanced);
        router.core.set_mesh(mesh);
        router.set_clock(10, 10_000);
        let mut msg = NetCommandMsg::new(NetCommandBody::FrameInfo { command_count: 0 });
        msg.execution_frame = 40;
        msg.id = 77;
        msg.player_id = 2;
        let msg = msg.shared();
        // Slot 2's hedge carrier, for slot 1: relayed.
        let mut node = NetCommandRef::new(msg.clone());
        node.relay = bit(1);
        router.relay_one(&mut node, Some(2));
        // Slot 1 acks the relayed copy.
        let mut ack = NetCommandMsg::ack_for(NetCommandType::AckBoth, &msg).unwrap();
        ack.player_id = 1;
        let mut ack = NetCommandRef::new(ack.shared());
        router.relay_one(&mut ack, Some(1));
        let passed: Vec<(NetCommandType, u32)> = router.core.connections[2]
            .as_ref()
            .unwrap()
            .queue()
            .iter()
            .filter(|n| n.command.command_type() == NetCommandType::AckStage1)
            .map(|n| (n.command.command_type(), n.command.player_id))
            .collect();
        if mesh {
            assert!(
                passed.contains(&(NetCommandType::AckStage1, 1)),
                "{passed:?}"
            );
        } else {
            assert!(!passed.iter().any(|&(_, p)| p == 1), "{passed:?}");
        }
    }
}

#[test]
fn the_router_acks_a_direct_copy_at_stage_1_only() {
    // A direct copy names the router alone; an AckBoth for it would
    // read at the sender as the stage 2 of the router's routed copy.
    for (mesh, expected) in [
        (true, NetCommandType::AckStage1),
        (false, NetCommandType::AckBoth),
    ] {
        let mut router = ConnectionManager::new(NetworkTiming::RETAIL);
        router.core.parse_user_list(&game_info(&[0, 1, 2]), 0);
        router.core.set_profile(NetProfile::Enhanced);
        router.core.set_mesh(mesh);
        router.set_clock(10, 10_000);
        let mut msg = NetCommandMsg::new(NetCommandBody::FrameInfo { command_count: 0 });
        msg.execution_frame = 40;
        msg.id = 77;
        msg.player_id = 2;
        let mut node = NetCommandRef::new(msg.shared());
        node.relay = bit(0);
        router.relay_one(&mut node, Some(2));
        let acks: Vec<NetCommandType> = router.core.connections[2]
            .as_ref()
            .unwrap()
            .queue()
            .iter()
            .map(|n| n.command.command_type())
            .filter(|t| matches!(t, NetCommandType::AckStage1 | NetCommandType::AckBoth))
            .collect();
        assert_eq!(acks, vec![expected], "mesh {mesh}");
    }
}

#[test]
fn a_copy_resent_on_its_timeout_or_hedged_is_not_timed_but_a_ride_along_is() {
    for (rto_resent, hedges, timed) in [(true, 0, false), (false, 1, false), (false, 0, true)] {
        let mut cm = mesh_peer(true);
        cm.set_clock(100, 10_000);
        let msg = frame_info(&mut cm, 120);
        cm.core
            .frame_metrics
            .do_per_frame_metrics(120, 10_000, 30.0);
        cm.core.send_local_command(&msg, !bit(2));
        for node in cm.core.connections[1]
            .as_mut()
            .unwrap()
            .queue_mut()
            .iter_mut()
        {
            node.time_first_sent = 10_000;
            // A second send 30 ms on: a ride-along unless flagged.
            node.time_last_sent = 10_030;
            node.rto_resent = rto_resent;
            node.hedges = hedges;
        }
        cm.set_clock(100, 10_300);
        ack_from(&mut cm, NetCommandType::AckStage1, &msg, 1, 1);
        assert_eq!(
            cm.core.frame_metrics.has_enhanced_sample(),
            timed,
            "rto_resent {rto_resent} hedges {hedges}"
        );
    }
}

#[test]
fn an_enhanced_router_relays_a_frame_it_is_past_to_a_player_behind() {
    // The rejoined router (slot 0) resumes at 2008, the frame its
    // server (slot 1) was on; slot 2 is still on 2007. Slot 1's resent
    // count for 2007 reaches the router, for slots 0 and 2.
    for profile in [NetProfile::Retail, NetProfile::Enhanced] {
        let mut router = ConnectionManager::new(NetworkTiming::RETAIL);
        router.core.parse_user_list(&game_info(&[0, 1, 2]), 0);
        router.core.set_profile(profile);
        router.set_clock(2008, 20_000);
        let mut msg = NetCommandMsg::new(NetCommandBody::FrameInfo { command_count: 0 });
        msg.execution_frame = 2007;
        msg.id = 555;
        msg.player_id = 1;
        let mut node = NetCommandRef::new(msg.shared());
        node.relay = bit(0) | bit(2);
        assert!(router.process_net_command(&mut node));
        let to_slot2 = router.core.connections[2]
            .as_ref()
            .unwrap()
            .queue()
            .iter()
            .filter(|n| n.command.id == 555 && n.command.player_id == 1)
            .count();
        // Retail drops it as out of date; Enhanced passes it on to slot
        // 2 and tracks it for the stage-2 ack to slot 1.
        let enhanced = profile == NetProfile::Enhanced;
        assert_eq!(to_slot2, usize::from(enhanced), "{profile:?}");
        assert_eq!(
            router
                .core
                .relayed_commands
                .find_message_by_id(555, 1)
                .is_some(),
            enhanced,
            "{profile:?}"
        );
        // Never into the router's own frame data for 2007 + 256.
        let data = router.core.frame_data[1].as_ref().unwrap();
        assert_eq!(data.frame_command_count(2007), u32::MAX, "{profile:?}");
    }
}

#[test]
fn a_copy_sent_straight_is_acked_to_the_player_who_sent_it() {
    // Slot 2 sends slot 1 its copy of the router's (slot 0's) count for
    // frame 40, as when it resends a frame to whoever is behind.
    let mut sender = ConnectionManager::new(NetworkTiming::RETAIL);
    sender.core.parse_user_list(&game_info(&[0, 1, 2]), 2);
    sender.core.set_profile(NetProfile::Enhanced);
    let mut msg = NetCommandMsg::new(NetCommandBody::FrameInfo { command_count: 0 });
    msg.execution_frame = 40;
    msg.id = 777;
    msg.player_id = 0;
    sender.core.send_local_command_direct(&msg.shared(), bit(1));
    let queued = |cm: &ConnectionManager, to: usize| {
        cm.core.connections[to]
            .as_ref()
            .unwrap()
            .queue()
            .iter()
            .filter(|n| n.command.command_type() == NetCommandType::FrameInfo)
            .count()
    };
    assert_eq!(queued(&sender, 1), 1);
    let copy = sender.core.connections[1]
        .as_ref()
        .unwrap()
        .queue()
        .iter()
        .next()
        .unwrap()
        .clone();

    let acks = |cm: &ConnectionManager, to: usize| -> Vec<NetCommandMsg> {
        cm.core.connections[to]
            .as_ref()
            .unwrap()
            .queue()
            .iter()
            .filter(|n| {
                matches!(
                    n.command.command_type(),
                    NetCommandType::AckStage1 | NetCommandType::AckStage2 | NetCommandType::AckBoth
                )
            })
            .map(|n| (*n.command).clone())
            .collect()
    };
    for (profile, to_sender, to_router) in
        [(NetProfile::Retail, 0, 1), (NetProfile::Enhanced, 1, 0)]
    {
        let mut receiver = ConnectionManager::new(NetworkTiming::RETAIL);
        receiver.core.parse_user_list(&game_info(&[0, 1, 2]), 1);
        receiver.core.set_profile(profile);
        receiver.core.ack_command(&copy, Some(2));
        assert_eq!(acks(&receiver, 2).len(), to_sender, "{profile:?}");
        assert_eq!(acks(&receiver, 0).len(), to_router, "{profile:?}");
        if profile == NetProfile::Enhanced {
            // The ack takes the copy out of the sender's queue.
            let ack = acks(&receiver, 2).remove(0);
            assert_eq!(ack.command_type(), NetCommandType::AckStage1);
            sender.core.process_ack(&ack);
            assert_eq!(queued(&sender, 1), 0);
        }
    }
}

#[test]
fn a_rejoiner_never_serves_frames_from_before_its_rejoin_point() {
    // Slot 1 rejoined at frame 200 and is now at 210; slot 2, behind at
    // frame 190, asks for the frames it lacks (a resend request, or
    // the disconnect screen's frame exchange).
    let mut rejoiner = ConnectionManager::new(NetworkTiming::RETAIL);
    rejoiner.core.parse_user_list(&game_info(&[0, 1, 2]), 1);
    rejoiner.core.set_profile(NetProfile::Enhanced);
    rejoiner.core.reinit_frame_data();
    rejoiner.core.set_rejoined_from(200);
    rejoiner.core.logic_frame = 210;
    let queued = |cm: &ConnectionManager| -> Vec<u32> {
        cm.core.connections[2]
            .as_ref()
            .unwrap()
            .queue()
            .iter()
            .map(|node| node.command.execution_frame)
            .collect()
    };
    rejoiner.core.send_frame_data_to_player(2, 190);
    let frames = queued(&rejoiner);
    // Frame infos for slots 0 and 1 of frames 200..210 only: frames
    // 190..199 would go out as empty, and slot 2 would run them so.
    assert_eq!(frames.len(), 2 * 10, "{frames:?}");
    assert!(
        frames.iter().all(|&f| (200..210).contains(&f)),
        "{frames:?}"
    );
}

#[test]
fn a_rejoiner_acks_what_it_missed_to_the_survivor_who_served_it() {
    // Slot 2 serves slot 1's rejoin; slot 0 is the router. Slot 2 sends
    // slot 1 the router's count for frame 40 and its own.
    let mut survivor = ConnectionManager::new(NetworkTiming::RETAIL);
    survivor.core.parse_user_list(&game_info(&[0, 1, 2]), 2);
    survivor.core.set_profile(NetProfile::Enhanced);
    survivor
        .core
        .frame_data_mut(0)
        .unwrap()
        .set_frame_command_count(40, 0);
    survivor.core.begin_rejoin(1, 40);
    survivor.core.finish_rejoin(1, 40, 40, 40);
    let to_rejoiner = |cm: &ConnectionManager| -> Vec<NetCommandRef> {
        cm.core.connections[1]
            .as_ref()
            .unwrap()
            .queue()
            .iter()
            .cloned()
            .collect()
    };
    let copies = to_rejoiner(&survivor);
    assert_eq!(copies.len(), 2);

    // Each copy the rejoiner acks goes back to slot 2, which stops
    // resending it. (Retail's acks went to the router, so slot 2 resent
    // them until the game ended, and the rejoiner queued an ack for
    // every resend.)
    let mut rejoiner = ConnectionManager::new(NetworkTiming::RETAIL);
    rejoiner.core.parse_user_list(&game_info(&[0, 1, 2]), 1);
    rejoiner.core.set_profile(NetProfile::Enhanced);
    for copy in &copies {
        rejoiner.core.ack_command(copy, Some(2));
    }
    assert!(rejoiner.core.connections[0]
        .as_ref()
        .unwrap()
        .queue()
        .iter()
        .next()
        .is_none());
    let acks: Vec<NetCommandRef> = rejoiner.core.connections[2]
        .as_ref()
        .unwrap()
        .queue()
        .iter()
        .cloned()
        .collect();
    assert_eq!(acks.len(), 2);
    for ack in &acks {
        survivor.core.process_ack(&ack.command);
    }
    assert!(to_rejoiner(&survivor).is_empty());
}

#[test]
fn the_enhanced_disconnect_screen_comes_sooner() {
    let mut cm = ConnectionManager::new(NetworkTiming::RETAIL);
    assert_eq!(cm.core.disconnect_time(), 5000);
    assert_eq!(cm.core.disconnect_screen_notify_time(), 15000);
    cm.core.set_profile(NetProfile::Enhanced);
    assert_eq!(cm.core.disconnect_time(), 2500);
    assert_eq!(cm.core.disconnect_screen_notify_time(), 3000);
}
