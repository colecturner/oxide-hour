use super::*;
use iron_dunes_formats::game_info::{GameSlot, SlotState};

#[test]
fn a_finished_game_names_its_replay_and_desync_report() {
    assert!(last_game_lines(None, None, None).is_empty());
    let lines = last_game_lines(
        Some(std::path::Path::new("/r/LastReplay.rep")),
        None,
        Some(std::path::Path::new("/r/desync.txt")),
    );
    assert_eq!(
        lines[0],
        ("Replay saved: /r/LastReplay.rep".to_owned(), SYSTEM_COLOUR)
    );
    assert_eq!(
        lines[1],
        ("Desync report: /r/desync.txt".to_owned(), ERROR_COLOUR)
    );
}

#[test]
fn lobby_names_are_cleaned_as_gem_update_text_does() {
    assert_eq!(sanitize_lobby_name("  Ann"), "Ann");
    // Trailing blanks stay in the box (`RequestSetName` trims them).
    assert_eq!(sanitize_lobby_name("Ann "), "Ann ");
    assert_eq!(sanitize_lobby_name("abcdefghijklmnop"), "abcdefghijkl");
    // One each of `,`, `:` and `;`, in that order, from the end.
    assert_eq!(sanitize_lobby_name("Ann;"), "Ann");
    assert_eq!(sanitize_lobby_name("Ann,:;"), "Ann,:");
    assert_eq!(sanitize_lobby_name("Ann;:,"), "Ann");
    assert_eq!(sanitize_lobby_name("Ann;:"), "Ann");
    assert_eq!(sanitize_lobby_name("Ann:;"), "Ann:");
    assert_eq!(sanitize_lobby_name("Ann,,"), "Ann,");
    // The cut comes first: the 12th character is then checked.
    assert_eq!(sanitize_lobby_name("abcdefghijk;xyz"), "abcdefghijk");
    assert_eq!(sanitize_lobby_name("   "), "");
    assert_eq!(sanitize_lobby_name("Zoë"), "Zoë");
}

#[test]
fn the_name_box_takes_twelve_characters() {
    let mut entry = ChatEntry::with_max_len(LAN_PLAYER_NAME_LENGTH);
    entry.type_text("ThirteenChars");
    assert_eq!(entry.text(), "ThirteenChar");
    entry.set_text("Bob");
    assert_eq!(entry.text(), "Bob");
    // The chat's entry keeps the chat length.
    let mut chat = ChatEntry::default();
    chat.type_text(&"x".repeat(LAN_MAX_CHAT_LENGTH + 5));
    assert_eq!(chat.text().len(), LAN_MAX_CHAT_LENGTH);
}

#[test]
fn names_round_trip_through_quoted_printable() {
    // `UnicodeStringToQuotedPrintable` writes both bytes of each unit.
    assert_eq!(unicode_to_quoted_printable("Bob"), "B_00o_00b_00");
    assert_eq!(unicode_to_quoted_printable("A b"), "A_00_20_00b_00");
    for name in ["Bob", "A b", "x,y:z;", "Zoë", "名前"] {
        let encoded = unicode_to_quoted_printable(name);
        assert_eq!(quoted_printable_to_unicode(&encoded), name, "{encoded}");
    }
    // Retail's decoder also reads a value without the high bytes.
    assert_eq!(quoted_printable_to_unicode("B"), "B");
}

#[test]
fn a_refused_join_names_the_checksum() {
    let build = join_checksum_text(true, false);
    let content = join_checksum_text(false, true);
    assert!(build.starts_with("Build mismatch"), "{build}");
    assert!(content.starts_with("Content mismatch"), "{content}");
    assert!(join_checksum_text(true, true).contains("Build and content"));
}

#[test]
fn game_rows_bracket_games_in_progress() {
    let mut game = LanGameInfo::new(0x7F00_0001, 0, GameInfoConfig::default());
    let slot = GameSlot {
        state: SlotState::Player,
        name: "Ann".encode_utf16().collect(),
        ..GameSlot::default()
    };
    game.set_game_slot(0, slot);
    assert_eq!(game_row(&game), ("Ann".to_owned(), WHITE));
    game.set_game_in_progress(true);
    assert_eq!(game_row(&game), ("[Ann]".to_owned(), IN_PROGRESS_COLOUR));
}

#[test]
fn player_rows_keep_the_lobby_order() {
    let players = ["Bo", "Al"].map(|n| LanPlayer {
        name: n.encode_utf16().collect(),
        ..LanPlayer::default()
    });
    let rows: Vec<String> = player_rows(&players).into_iter().map(|r| r.0).collect();
    assert_eq!(rows, ["Bo", "Al"]);
}

#[test]
fn lan_flags_parse() {
    let args: Vec<String> = ["--lan-ip", "127.0.0.2", "--lan-loopback", "--lan-name", "B"]
        .map(String::from)
        .to_vec();
    assert_eq!(parse_arg(&args, 0), Ok(Some(2)));
    assert_eq!(parse_arg(&args, 2), Ok(Some(1)));
    assert_eq!(parse_arg(&args, 3), Ok(Some(2)));
    assert_eq!(parse_arg(&args, 1), Ok(None));
    let lan = lan_args();
    assert_eq!(lan.ip, 0x7F00_0002);
    assert!(lan.loopback);
    assert_eq!(lan.name.as_deref(), Some("B"));
    assert!(parse_arg(&["--lan-ip".to_owned(), "nope".to_owned()], 0).is_err());
}

#[test]
fn the_local_address_is_the_first_routable_probe() {
    use std::net::Ipv4Addr;
    let lan = Ipv4Addr::new(192, 168, 1, 20);
    let (ip, fallback) = choose_local_ip(|t| match t {
        "10.255.255.255:9" => Some(Ipv4Addr::UNSPECIFIED),
        "8.8.8.8:80" => Some(lan),
        _ => Some(Ipv4Addr::new(10, 0, 0, 9)),
    });
    assert_eq!((ip, fallback), (lan, false));
    let (ip, fallback) =
        choose_local_ip(|t| (t == "255.255.255.255:9").then_some(Ipv4Addr::LOCALHOST));
    assert_eq!((ip, fallback), (Ipv4Addr::LOCALHOST, true));
    assert_eq!(choose_local_ip(|_| None), (Ipv4Addr::LOCALHOST, true));
}

fn ch(c: &str) -> Key {
    Key::Character(c.into())
}

#[test]
fn the_chat_entry_types_erases_and_sends_a_trimmed_line() {
    let mut entry = ChatEntry::default();
    for c in [" ", "g", "l"] {
        let key = if c == " " {
            Key::Named(NamedKey::Space)
        } else {
            ch(c)
        };
        assert_eq!(entry_key(&mut entry, &key, Some(c)), EntryKey::Edited);
    }
    entry_key(&mut entry, &ch("x"), Some("x"));
    entry_key(&mut entry, &Key::Named(NamedKey::Backspace), None);
    // Shift's text wins over the key's character; control text is no
    // text.
    entry_key(&mut entry, &ch("!"), Some("!\r"));
    assert_eq!(entry.text(), " gl!");
    assert_eq!(entry.shown(), " gl!_");
    assert_eq!(
        entry_key(&mut entry, &Key::Named(NamedKey::Enter), None),
        EntryKey::Done
    );
    assert_eq!(
        entry.take_line(),
        Some("gl!".encode_utf16().collect::<Vec<_>>())
    );
    assert_eq!(entry.text(), "");
    entry.type_text("   ");
    assert_eq!(entry.take_line(), None, "a blank line is not sent");
    assert_eq!(
        entry_key(&mut entry, &Key::Named(NamedKey::Escape), None),
        EntryKey::Cancel
    );
    assert_eq!(
        entry_key(&mut entry, &Key::Named(NamedKey::F1), None),
        EntryKey::Ignored
    );
}

#[test]
fn the_chat_entry_stops_at_the_message_length() {
    let mut entry = ChatEntry::default();
    entry.type_text(&"a".repeat(LAN_MAX_CHAT_LENGTH + 20));
    assert_eq!(entry.text().len(), LAN_MAX_CHAT_LENGTH);
    // A surrogate pair that would not fit is left out whole.
    let mut entry = ChatEntry::default();
    entry.type_text(&"a".repeat(LAN_MAX_CHAT_LENGTH - 1));
    entry.type_text("\u{1F600}");
    assert_eq!(entry.text().encode_utf16().count(), LAN_MAX_CHAT_LENGTH - 1);
}

#[test]
fn chat_lines_follow_the_chat_type() {
    assert_eq!(chat_line("Ann", "hi", ChatType::Normal), "[Ann] hi");
    assert_eq!(chat_line("Ann", "waves", ChatType::Emote), "Ann waves");
    assert_eq!(chat_line("SYSTEM", "note", ChatType::System), "note");
}

#[test]
fn the_game_chat_opens_takes_every_key_and_queues_the_line() {
    let mut chat = GameChat::new();
    let enter = Key::Named(NamedKey::Enter);
    assert!(!chat.key(&enter, None, true), "no LAN game, no chat");
    chat.active = true;
    assert!(
        !chat.key(&ch("a"), Some("a"), true),
        "a hotkey while closed"
    );
    assert!(chat.key(&enter, None, true));
    assert!(chat.typing.is_some());
    // Released keys are the chat's too, so no hotkey fires.
    assert!(chat.key(&ch("a"), Some("a"), false));
    for c in ["h", "i"] {
        assert!(chat.key(&ch(c), Some(c), true));
    }
    assert!(chat.key(&enter, None, true));
    assert!(chat.typing.is_none());
    assert_eq!(
        chat.outgoing,
        [("hi".encode_utf16().collect(), ChatScope::Everyone)]
    );
    // Backspace opens it to allies; Escape drops the line.
    let backspace = Key::Named(NamedKey::Backspace);
    assert!(chat.key(&backspace, None, true));
    assert_eq!(chat.typing.as_ref().map(|t| t.1), Some(ChatScope::Allies));
    assert!(chat.key(&ch("x"), Some("x"), true));
    assert!(chat.key(&Key::Named(NamedKey::Escape), None, true));
    assert!(chat.typing.is_none());
    assert_eq!(chat.outgoing.len(), 1);
    // An empty line sends nothing.
    assert!(chat.key(&enter, None, true));
    assert!(chat.key(&enter, None, true));
    assert_eq!(chat.outgoing.len(), 1);
}

#[test]
fn the_game_chat_keeps_its_last_lines() {
    let mut chat = GameChat::new();
    let now = Instant::now();
    for k in 0..GAME_CHAT_LINES + 2 {
        chat.add_line(format!("line {k}"), [1.0; 4], now);
    }
    assert_eq!(chat.lines.len(), GAME_CHAT_LINES);
    assert_eq!(chat.lines[0].0, "line 2");
}

#[test]
fn the_retail_flag_parses() {
    assert_eq!(parse_arg(&["--lan-retail".to_owned()], 0), Ok(Some(1)));
    assert!(lan_args().retail);
    LAN_ARGS.lock().unwrap().retail = false;
}

#[test]
fn the_profile_line_names_profile_and_rejoin() {
    assert_eq!(
        profile_text(Capabilities::LOCAL),
        "Network profile: Enhanced (rejoin on)."
    );
    assert_eq!(
        profile_text(Capabilities::default()),
        "Network profile: Retail (no rejoin)."
    );
}

#[test]
fn the_net_status_shows_disconnects_and_rejoins() {
    use iron_dunes_net::connection_manager::NetEvent;
    use iron_dunes_tools::lan_game::two_player_lan_game;
    let game = two_player_lan_game(b"maps\\x\\x.map", 1, [1, 2], 8088);
    let start = LanGameStart {
        game,
        options: Vec::new(),
        local_slot: 0,
        local_ip: 1,
        local_port: 8088,
        seed: 1,
        capabilities: Capabilities::LOCAL,
        net_profile: iron_dunes_net::profile::NetProfile::Enhanced,
    };
    let mut s = NetStatus::for_game(&start);
    assert_eq!(s.banner(), None);
    assert_eq!(s.event(&NetEvent::DisconnectScreenOn), None);
    assert_eq!(
        s.banner().as_deref(),
        Some("Peer2 disconnected - waiting (reconnecting...)")
    );
    let line = s.event(&NetEvent::RejoinStarted { slot: 1, frame: 99 });
    assert_eq!(line.as_deref(), Some("Peer2 is rejoining at frame 99..."));
    assert_eq!(
        s.banner().as_deref(),
        Some("Peer2 is reconnecting - catching up...")
    );
    let line = s.event(&NetEvent::PlayerRejoined { slot: 1 });
    assert_eq!(line.as_deref(), Some("Peer2 rejoined"));
    assert_eq!(s.banner(), None);
    s.event(&NetEvent::DisconnectScreenOn);
    s.event(&NetEvent::DisconnectScreenOff);
    assert_eq!(s.banner(), None, "the screen went off");
    let line = s.event(&NetEvent::RejoinFailed { slot: 1 });
    assert_eq!(line.as_deref(), Some("Rejoin failed for Peer2"));
    let line = s.event(&NetEvent::RejoinedGame { frame: 7 });
    assert_eq!(line.as_deref(), Some("Rejoined the game at frame 7"));
    assert_eq!(NetStatus::new().banner(), None, "no game");
}

#[test]
fn texts_take_their_arguments() {
    assert_eq!(format_text("%ls left", Some("Ann"), None), "Ann left");
    assert_eq!(format_text("in %d s", None, Some(3)), "in 3 s");
}
