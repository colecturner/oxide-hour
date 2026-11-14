//! LAN lobby tests: the game-options serializer against real replay headers
//! and full lobby sessions between in-process `LanApi`s over loopback.

use std::path::{Path, PathBuf};

use iron_dunes_formats::game_info::{parse_ascii_string_to_game_info, SlotState};
use iron_dunes_formats::replay::parse_replay;
use iron_dunes_net::lan::api::{
    LanApi, LanConfig, LanEvent, LanGameStart, LanMenu, LanPreferences, SystemMessage,
};
use iron_dunes_net::lan::game_info::{game_info_to_ascii_string, MapCache, MapMetaData};
use iron_dunes_net::lan::message::ReturnType;

fn corpus_dir() -> Option<PathBuf> {
    let dir = std::env::var_os("IRON_DUNES_REPLAY_CORPUS")
        .map(PathBuf::from)
        .unwrap_or_else(|| {
            PathBuf::from(
                "/var/home/cole/Documents/Projects/iron-dunes/reference/checkouts/\
                 GeneralsReplays-src/GeneralsZH/1.04/Replays",
            )
        });
    dir.is_dir().then_some(dir)
}

fn replay_files(dir: &Path) -> Vec<PathBuf> {
    let mut files: Vec<PathBuf> = std::fs::read_dir(dir)
        .expect("replay corpus")
        .filter_map(Result::ok)
        .map(|entry| entry.path())
        .filter(|path| {
            path.extension()
                .is_some_and(|extension| extension.eq_ignore_ascii_case("rep"))
        })
        .collect();
    files.sort();
    files
}

/// Rewrites every human slot's IP field the way retail's `%X` prints it.
/// Some corpus replays were written by a client that zero-pads the IP
/// (`00000001`); retail's `GameInfoToAsciiString` never does.
fn retail_ip_spelling(options: &[u8]) -> Vec<u8> {
    let text = String::from_utf8_lossy(options).into_owned();
    let Some(start) = text.find(";S=") else {
        return options.to_vec();
    };
    let (head, slots) = text.split_at(start + 3);
    let mut out = head.to_owned();
    for (index, slot) in slots.split(':').enumerate() {
        if index > 0 {
            out.push(':');
        }
        if slot.starts_with('H') {
            let mut fields: Vec<String> = slot.split(',').map(str::to_owned).collect();
            if fields.len() > 1 {
                let value = u32::from_str_radix(&fields[1], 16).unwrap_or(0);
                fields[1] = format!("{value:X}");
            }
            out.push_str(&fields.join(","));
        } else {
            out.push_str(slot);
        }
    }
    out.into_bytes()
}

#[test]
fn replay_game_options_round_trip() {
    let Some(dir) = corpus_dir() else {
        eprintln!("skipped: replay corpus is absent");
        return;
    };
    let files = replay_files(&dir);
    assert!(!files.is_empty());
    let mut exact = 0;
    for path in &files {
        let data = std::fs::read(path).expect("replay");
        let replay = parse_replay(&data).expect("replay header");
        let options = &replay.header.game_options;
        let parsed = parse_ascii_string_to_game_info(options)
            .unwrap_or_else(|| panic!("{} options do not parse", path.display()));
        let text = game_info_to_ascii_string(&parsed);
        if text == *options {
            exact += 1;
        }
        assert_eq!(
            String::from_utf8_lossy(&text),
            String::from_utf8_lossy(&retail_ip_spelling(options)),
            "{}",
            path.display()
        );
    }
    eprintln!(
        "{exact} of {} replay option strings are byte-identical",
        files.len()
    );
    // Every replay but the two with zero-padded IPs is byte-identical.
    assert!(exact + 2 >= files.len(), "{exact} of {}", files.len());
}

const MAP: &[u8] = b"maps\\tournament desert\\tournament desert.map";

struct TestCache;

impl MapCache for TestCache {
    fn find_map(&self, map: &[u8]) -> Option<MapMetaData> {
        map.eq_ignore_ascii_case(MAP).then_some(MapMetaData {
            crc: 0x1234_5678,
            file_size: 98765,
            num_players: 4,
            is_official: true,
            contents_mask: 7,
        })
    }
}

fn loopback(last: u8) -> u32 {
    u32::from_be_bytes([127, 0, 0, last])
}

/// A lobby port per test so tests can run in parallel with each other and
/// with a real game on 8086.
fn test_port(offset: u16) -> u16 {
    20000 + (std::process::id() % 20000) as u16 + offset * 7
}

fn lobby(last: u8, name: &str, port: u16) -> LanApi {
    lobby_with_crcs(last, name, port, 0xE0E0_0001, 0x1101_0001)
}

fn lobby_with_crcs(last: u8, name: &str, port: u16, exe_crc: u32, ini_crc: u32) -> LanApi {
    let config = LanConfig {
        local_ip: loopback(last),
        lobby_port: port,
        // Several lobbies share the port on one machine, so each binds its
        // own loopback address instead of INADDR_ANY.
        bind_ip: None,
        exe_crc,
        ini_crc,
        broadcast_addrs: (1..=8).map(loopback).collect(),
        user_name: format!("user{last}").into_bytes(),
        host_name: format!("host{last}").into_bytes(),
        prefs: LanPreferences {
            user_name: name.encode_utf16().collect(),
            map: MAP.to_vec(),
            ..LanPreferences::default()
        },
        ..LanConfig::default()
    };
    LanApi::new(config, Some(Box::new(TestCache)))
}

struct Session {
    apis: Vec<LanApi>,
    events: Vec<Vec<LanEvent>>,
    now: u32,
}

impl Session {
    fn new(apis: Vec<LanApi>) -> Self {
        let count = apis.len();
        let mut session = Self {
            apis,
            events: vec![Vec::new(); count],
            now: 1000,
        };
        for (index, api) in session.apis.iter_mut().enumerate() {
            api.open_lobby(session.now).expect("bind loopback lobby");
            session.events[index].extend(api.take_events());
        }
        session
    }

    /// One 250 ms frame for every lobby.
    fn step(&mut self) {
        self.now += 250;
        for (index, api) in self.apis.iter_mut().enumerate() {
            let events = api.update(self.now);
            self.events[index].extend(events);
        }
        std::thread::sleep(std::time::Duration::from_millis(2));
    }

    fn run_until(&mut self, what: &str, mut done: impl FnMut(&Self) -> bool) {
        for steps in 0..400 {
            if done(self) {
                eprintln!("{what}: {steps} frames");
                return;
            }
            self.step();
        }
        panic!("timed out waiting for {what}");
    }

    fn drain(&mut self, index: usize) -> Vec<LanEvent> {
        self.apis[index].take_events();
        std::mem::take(&mut self.events[index])
    }
}

fn game_start(events: &[LanEvent]) -> Option<&LanGameStart> {
    events.iter().find_map(|event| match event {
        LanEvent::GameStart(start) => Some(start.as_ref()),
        _ => None,
    })
}

#[test]
fn two_lobbies_host_join_accept_and_start() {
    let port = test_port(0);
    let mut session = Session::new(vec![lobby(1, "Ann", port), lobby(2, "Bob", port)]);

    // Both lobbies see both players.
    session.run_until("lobby players", |s| {
        s.apis.iter().all(|api| api.lobby_players().len() == 2)
    });

    // Ann hosts; Bob's lobby learns of the game.
    let now = session.now;
    session.apis[0].request_game_create(&[], false, now);
    assert_eq!(session.apis[0].menu(), LanMenu::GameOptions);
    session.apis[1].request_locations();
    session.run_until("game list", |s| s.apis[1].games().count() == 1);
    let (id, listed) = session.apis[1].games().next().unwrap();
    assert_eq!(listed.ip(0), loopback(1));
    assert_eq!(listed.info.map, MAP);

    // Bob joins.
    let now = session.now;
    session.apis[1].request_game_join(Some(id), 0, now);
    session.run_until("join", |s| {
        s.apis[1].my_game().is_some() && s.apis[1].menu() == LanMenu::GameOptions
    });
    assert!(session.drain(1).contains(&LanEvent::GameJoin {
        result: ReturnType::Ok
    }));
    session.run_until("host sees joiner", |s| {
        s.apis[0]
            .my_game()
            .is_some_and(|g| g.slot(1).is_human() && g.ip(1) == loopback(2))
    });
    // Slots beyond the map's four players are closed by adjustSlotsForMap.
    let host_game = session.apis[0].my_game().unwrap();
    assert_eq!(host_game.slot(2).state, SlotState::Open);
    assert_eq!(host_game.slot(4).state, SlotState::Closed);
    session.run_until("joiner's User= request", |s| {
        s.apis[0]
            .my_game()
            .is_some_and(|g| g.lan_slots[1].login == "user2".encode_utf16().collect::<Vec<_>>())
    });

    // Bob accepts; Ann starts once she has seen it.
    session.run_until("joiner synced", |s| {
        s.apis[1]
            .my_game()
            .is_some_and(|g| g.slot(1).is_human() && g.local_slot_num() == 1)
    });
    session.apis[1].request_accept();
    session.run_until("accept", |s| {
        s.apis[0].my_game().is_some_and(|g| g.slot(1).is_accepted)
    });
    let now = session.now;
    session.apis[0].start_pressed(now);
    session.run_until("game start", |s| {
        game_start(&s.events[0]).is_some() && game_start(&s.events[1]).is_some()
    });

    let host = game_start(&session.events[0]).unwrap().clone();
    let joiner = game_start(&session.events[1]).unwrap().clone();
    assert_eq!(host.game, joiner.game, "both peers start the same game");
    assert_eq!(host.options, joiner.options);
    assert_eq!(host.seed, joiner.seed);
    assert_eq!((host.local_slot, joiner.local_slot), (0, 1));
    assert_eq!((host.local_ip, joiner.local_ip), (loopback(1), loopback(2)));
    assert_eq!(host.local_port, 8088);
    let slots = &host.game.slots;
    assert_eq!((slots[0].ip, slots[0].port), (loopback(1), 8088));
    assert_eq!((slots[1].ip, slots[1].port), (loopback(2), 8088));
    assert_eq!(slots[0].name_text(), "Ann");
    assert_eq!(slots[1].name_text(), "Bob");
    assert!(slots[2..]
        .iter()
        .all(|slot| slot.state == SlotState::Closed));
    assert_eq!(host.game.map_crc, 0x1234_5678);
    assert_eq!(host.game.map_size, 98765);
    assert_eq!(host.game.map_contents_mask, 7);
    // The options string is what retail writes into the replay header.
    assert_eq!(
        parse_ascii_string_to_game_info(&host.options).as_ref(),
        Some(&host.game)
    );
}

#[test]
fn duplicate_name_is_denied_and_host_leave_clears_lists() {
    let port = test_port(1);
    let mut session = Session::new(vec![
        lobby(1, "Ann", port),
        lobby(2, "Bob", port),
        lobby(3, "Bob", port),
    ]);
    let now = session.now;
    session.apis[0].request_game_create(&[], false, now);
    session.apis[1].request_locations();
    session.apis[2].request_locations();
    session.run_until("game lists", |s| {
        s.apis[1].games().count() == 1 && s.apis[2].games().count() == 1
    });

    let id = session.apis[1].games().next().unwrap().0;
    let now = session.now;
    session.apis[1].request_game_join(Some(id), 0, now);
    session.run_until("first Bob joins", |s| s.apis[1].my_game().is_some());

    session.drain(2);
    let id = session.apis[2].games().next().unwrap().0;
    let now = session.now;
    session.apis[2].request_game_join(Some(id), 0, now);
    session.run_until("second Bob denied", |s| {
        s.events[2].contains(&LanEvent::GameJoin {
            result: ReturnType::DuplicateName,
        })
    });
    assert!(session.apis[2].my_game().is_none());

    // The host leaves: the joiner is popped to the lobby and the lobby
    // drops the game on the leave broadcast.
    let now = session.now;
    session.apis[0].request_game_leave(now);
    session.run_until("joiner back in lobby", |s| {
        s.apis[1].my_game().is_none() && s.apis[1].menu() == LanMenu::Lobby
    });
    assert!(session.events[1].contains(&LanEvent::HostLeave));
    session.run_until("game gone", |s| s.apis[2].games().count() == 0);
}

#[test]
fn silent_games_expire_after_two_resend_periods() {
    let port = test_port(2);
    let mut session = Session::new(vec![lobby(1, "Ann", port), lobby(2, "Bob", port)]);
    let now = session.now;
    session.apis[0].request_game_create(&[], false, now);
    session.apis[1].request_locations();
    session.run_until("game list", |s| s.apis[1].games().count() == 1);
    let heard = session.apis[1].games().next().unwrap().1.last_heard;

    // Ann's machine goes silent (no more updates, no leave message).
    let _ann = session.apis.remove(0);
    session.events.remove(0);
    session.run_until("game expired", |s| s.apis[0].games().count() == 0);
    // `lastHeard + s_resendDelta*2 < now`, checked every 200+ ms frame.
    assert!(session.now > heard + 20_000);
    assert!(session.now <= heard + 20_000 + 250);
    assert!(session.events[0].contains(&LanEvent::GameList));
}

#[test]
fn checksum_mismatch_denies_the_join_and_nothing_starts() {
    let port = test_port(3);
    let mut session = Session::new(vec![
        lobby(1, "Ann", port),
        lobby_with_crcs(2, "Bob", port, 0xE0E0_0001, 0xBAD0_0002),
    ]);
    let now = session.now;
    session.apis[0].request_game_create(&[], false, now);
    session.apis[1].request_locations();
    session.run_until("game list", |s| s.apis[1].games().count() == 1);

    let id = session.apis[1].games().next().unwrap().0;
    let now = session.now;
    session.apis[1].request_game_join(Some(id), 0, now);
    session.run_until("join refused", |s| {
        s.events[1].contains(&LanEvent::GameJoin {
            result: ReturnType::CrcMismatch,
        })
    });
    // Let any stray traffic settle, then check nobody joined or started.
    for _ in 0..8 {
        session.step();
    }
    assert!(session.apis[1].my_game().is_none());
    assert_eq!(session.apis[1].menu(), LanMenu::Lobby);
    let host_game = session.apis[0].my_game().unwrap();
    assert!((1..8).all(|slot| !host_game.slot(slot).is_human()));
    assert!(session
        .events
        .iter()
        .all(|events| game_start(events).is_none()));
}

#[test]
fn start_refuses_a_slot_without_matching_checksums() {
    let port = test_port(4);
    let mut session = Session::new(vec![lobby(1, "Ann", port), lobby(2, "Bob", port)]);
    let now = session.now;
    session.apis[0].request_game_create(&[], false, now);
    session.apis[1].request_locations();
    session.run_until("game list", |s| s.apis[1].games().count() == 1);
    let id = session.apis[1].games().next().unwrap().0;
    let now = session.now;
    session.apis[1].request_game_join(Some(id), 0, now);
    session.run_until("host sees joiner", |s| {
        s.apis[0].my_game().is_some_and(|g| g.slot(1).is_human())
    });
    assert!(session.apis[0].my_game().unwrap().lan_slots[1].crcs_match);
    session.run_until("joiner synced", |s| {
        s.apis[1].my_game().is_some_and(|g| g.local_slot_num() == 1)
    });
    session.apis[1].request_accept();
    session.run_until("accept", |s| {
        s.apis[0].my_game().is_some_and(|g| g.slot(1).is_accepted)
    });

    // A slot whose checksums were never confirmed blocks the start.
    session.apis[0].my_game_mut().unwrap().lan_slots[1].crcs_match = false;
    let now = session.now;
    session.apis[0].start_pressed(now);
    for _ in 0..8 {
        session.step();
    }
    assert!(
        session.events[0].contains(&LanEvent::System(SystemMessage::ChecksumMismatch {
            name: "Bob".encode_utf16().collect(),
        }))
    );
    assert!(session
        .events
        .iter()
        .all(|events| game_start(events).is_none()));
}
