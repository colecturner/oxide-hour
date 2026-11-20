// MessageStream.h, MessageStream.cpp and Recorder.cpp's command queue.
use oxide_hour_logic::command_list::{
    append_frame_commands, cull_bad_commands, CommandList, GameMessage, MessageArgument,
    ScheduledCommand, MSG_BEGIN_NETWORK_MESSAGES, MSG_CLEAR_GAME_DATA, MSG_DO_MOVETO, MSG_DO_STOP,
    MSG_END_NETWORK_MESSAGES, MSG_LOGIC_CRC, MSG_NEW_GAME, MSG_SET_REPLAY_CAMERA,
};
use std::collections::VecDeque;

fn kinds(list: &CommandList) -> Vec<i32> {
    list.iter().map(|message| message.kind).collect()
}

fn message(kind: i32, player: i32) -> GameMessage {
    GameMessage::new(kind, player)
}

#[test]
fn messages_append_at_the_tail_and_reset_empties_the_list() {
    let first = message(MSG_DO_MOVETO, 0);
    let second = message(MSG_DO_STOP, 1);
    let third = message(MSG_LOGIC_CRC, 2);
    let mut list = CommandList::default();
    list.append(first.clone());
    list.append(second.clone());
    list.append(third.clone());

    assert_eq!(
        list.iter().cloned().collect::<Vec<_>>(),
        vec![first.clone(), second.clone(), third.clone()]
    );
    assert!(list.contains_message_of_type(MSG_DO_MOVETO));
    assert!(list.contains_message_of_type(MSG_DO_STOP));
    assert!(!list.contains_message_of_type(MSG_CLEAR_GAME_DATA));

    list.reset();
    assert_eq!(list.iter().count(), 0);
    assert!(!list.contains_message_of_type(MSG_DO_MOVETO));
    assert_eq!(list.signature(), CommandList::default().signature());
}

#[test]
fn culling_keeps_the_logic_crc_and_the_markers() {
    let mut list = CommandList::default();
    for kind in [1068, 1095, 27, 1000, 1999] {
        list.append(message(kind, 0));
    }

    cull_bad_commands(&mut list);

    // 1068 (MSG_DO_MOVETO) is strictly inside the range and is not the CRC,
    // so it goes; 1095 (MSG_LOGIC_CRC) is exempt, and 27/1000/1999 are
    // outside the strict range.
    assert_eq!(kinds(&list), vec![1095, 27, 1000, 1999]);

    let mut camera = CommandList::default();
    camera.append(message(1092, 0)); // MSG_SET_REPLAY_CAMERA
    camera.append(message(1093, 0)); // MSG_SELF_DESTRUCT
    camera.append(message(1094, 0)); // MSG_CREATE_FORMATION
    cull_bad_commands(&mut camera);
    assert!(camera.is_empty());
}

#[test]
fn a_frame_appends_exactly_its_records_and_leaves_later_ones_queued() {
    let mut beacon = message(MSG_BEGIN_NETWORK_MESSAGES, 0);
    beacon.append_integer_argument(0x1234_5678);
    let mut crc = message(MSG_LOGIC_CRC, 1);
    crc.append_integer_argument(0xDEAD_BEEF_u32 as i32);
    let mut moveto = message(MSG_DO_MOVETO, 2);
    moveto.append_location_argument([5.0, 6.0, 0.0]);
    let stop = message(MSG_DO_STOP, 3);

    let mut commands = VecDeque::from(vec![
        ScheduledCommand::new(0, beacon),
        ScheduledCommand::new(0, crc),
        ScheduledCommand::new(0, moveto),
        ScheduledCommand::new(1, stop),
    ]);
    let mut list = CommandList::default();

    assert_eq!(append_frame_commands(&mut list, &mut commands, 0), Some(1));
    assert_eq!(kinds(&list), vec![1095, 1068]);
    assert_eq!(
        list.iter().next().unwrap().arguments,
        vec![MessageArgument::Integer(0xDEAD_BEEF_u32 as i32)]
    );
    assert_eq!(
        list.iter().nth(1).unwrap().arguments,
        vec![MessageArgument::Location([5.0, 6.0, 0.0])]
    );
    assert_eq!(commands.len(), 1);

    // A second call for the same frame has nothing left to take.
    assert_eq!(append_frame_commands(&mut list, &mut commands, 0), Some(1));
    assert_eq!(kinds(&list), vec![1095, 1068]);
    assert_eq!(commands.len(), 1);

    assert_eq!(append_frame_commands(&mut list, &mut commands, 1), None);
    assert_eq!(kinds(&list), vec![1095, 1068, 1074]);
    assert!(commands.is_empty());
}

#[test]
fn the_end_of_input_reports_no_frame_and_late_frames_are_not_replayed() {
    let mut commands = VecDeque::from(vec![ScheduledCommand::new(4, message(MSG_DO_MOVETO, 0))]);
    let mut list = CommandList::default();

    assert_eq!(append_frame_commands(&mut list, &mut commands, 3), Some(4));
    assert!(list.is_empty());
    assert_eq!(commands.len(), 1);

    commands.clear();
    assert_eq!(append_frame_commands(&mut list, &mut commands, 4), None);
    assert!(list.is_empty());

    // A frame before the current one is not caught up, so the record
    // stays queued for a caller that asks for its own frame.
    let mut commands = VecDeque::from(vec![ScheduledCommand::new(0, message(MSG_DO_STOP, 0))]);
    assert_eq!(append_frame_commands(&mut list, &mut commands, 2), Some(0));
    assert!(list.is_empty());
    assert_eq!(commands.len(), 1);
    assert_eq!(append_frame_commands(&mut list, &mut commands, 0), None);
    assert_eq!(kinds(&list), vec![MSG_DO_STOP]);
}

#[test]
fn signatures_compare_identical_streams_and_notice_every_field() {
    let first = {
        let mut message = message(MSG_DO_MOVETO, 0);
        message.append_location_argument([5.0, 6.0, 0.0]);
        message
    };
    let second = {
        let mut message = message(MSG_LOGIC_CRC, 1);
        message.append_integer_argument(0xDEAD_BEEF_u32 as i32);
        message
    };
    let stream = |first: GameMessage, second: GameMessage| {
        let mut list = CommandList::default();
        list.append(first);
        list.append(second);
        list.signature()
    };

    assert_eq!(
        stream(first.clone(), second.clone()),
        stream(first.clone(), second.clone())
    );

    let mut other_player = first.clone();
    other_player.player = 2;
    assert_ne!(
        stream(first.clone(), second.clone()),
        stream(other_player, second.clone())
    );

    let mut other_argument = first.clone();
    other_argument.arguments[0] = MessageArgument::Location([5.0, 7.0, 0.0]);
    assert_ne!(
        stream(first.clone(), second.clone()),
        stream(other_argument, second.clone())
    );

    let mut other_crc = second.clone();
    other_crc.arguments[0] = MessageArgument::Integer(0xDEAD_BEEE_u32 as i32);
    assert_ne!(stream(first.clone(), second), stream(first, other_crc));
}

#[test]
fn signatures_distinguish_boolean_values() {
    let signature = |value| {
        let mut list = CommandList::default();
        let mut message = GameMessage::new(MSG_NEW_GAME, 0);
        message.append_boolean_argument(value);
        list.append(message);
        list.signature()
    };

    assert_eq!(signature(false), signature(false));
    assert_ne!(signature(false), signature(true));
}

#[test]
fn the_message_numbers_match_the_pinned_enum() {
    // The pinned EA GeneralsMD header's network block begins at 1000
    // (MessageStream.h:486). Counting the enumerators from there gives
    // these values: the move is 1068, the stop 1074, the replay camera
    // 1092 and the logic CRC 1095 (MessageStream.h:565,571,589,592).
    assert_eq!(MSG_CLEAR_GAME_DATA, 27);
    assert_eq!(MSG_NEW_GAME, 28);
    assert_eq!(MSG_BEGIN_NETWORK_MESSAGES, 1000);
    assert_eq!(MSG_DO_MOVETO, 1068);
    assert_eq!(MSG_DO_STOP, 1074);
    assert_eq!(MSG_SET_REPLAY_CAMERA, 1092);
    assert_eq!(MSG_LOGIC_CRC, 1095);
    assert_eq!(MSG_END_NETWORK_MESSAGES, 1999);
}
