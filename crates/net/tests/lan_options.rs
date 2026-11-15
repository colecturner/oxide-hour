//! LAN game options beyond the join: the host's map select, slot states
//! (computers, closing, kicking) and lobby chat, between in-process
//! `LanApi`s over loopback.

use iron_dunes_formats::game_info::SlotState;
use iron_dunes_net::lan::api::{LanApi, LanConfig, LanEvent, LanMenu, LanPreferences};
use iron_dunes_net::lan::game_info::{MapCache, MapMetaData};
use iron_dunes_net::lan::message::ChatType;

const DESERT: &[u8] = b"maps\\tournament desert\\tournament desert.map";
const ISLAND: &[u8] = b"maps\\tournament island\\tournament island.map";

/// Two known maps: a four-player one and a three-player one.
struct TestCache;

impl MapCache for TestCache {
    fn find_map(&self, map: &[u8]) -> Option<MapMetaData> {
        if map.eq_ignore_ascii_case(DESERT) {
            Some(MapMetaData {
                crc: 0x1234_5678,
                file_size: 98765,
                num_players: 4,
                is_official: true,
                contents_mask: 7,
            })
        } else if map.eq_ignore_ascii_case(ISLAND) {
            Some(MapMetaData {
                crc: 0x0BAD_F00D,
                file_size: 4321,
                num_players: 3,
                is_official: true,
                contents_mask: 3,
            })
        } else {
            None
        }
    }
}

fn loopback(last: u8) -> u32 {
    u32::from_be_bytes([127, 0, 0, last])
}

/// A lobby port per test, apart from `tests/lan.rs`'s.
fn test_port(offset: u16) -> u16 {
    21000 + (std::process::id() % 19000) as u16 + offset * 11
}

fn lobby(last: u8, name: &str, port: u16) -> LanApi {
    let config = LanConfig {
        local_ip: loopback(last),
        lobby_port: port,
        bind_ip: None,
        exe_crc: 0xE0E0_0001,
        ini_crc: 0x1101_0001,
        broadcast_addrs: (1..=8).map(loopback).collect(),
        user_name: format!("user{last}").into_bytes(),
        host_name: format!("host{last}").into_bytes(),
        prefs: LanPreferences {
            user_name: name.encode_utf16().collect(),
            map: DESERT.to_vec(),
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

    fn step(&mut self) {
        self.now += 250;
        for (index, api) in self.apis.iter_mut().enumerate() {
            let events = api.update(self.now);
            self.events[index].extend(events);
            self.events[index].extend(api.take_events());
        }
        std::thread::sleep(std::time::Duration::from_millis(2));
    }

    fn run_until(&mut self, what: &str, mut done: impl FnMut(&Self) -> bool) {
        for _ in 0..400 {
            if done(self) {
                return;
            }
            self.step();
        }
        panic!("timed out waiting for {what}");
    }

    /// Ann hosts and Bob joins slot 1.
    fn hosted_and_joined(port: u16) -> Self {
        let mut s = Self::new(vec![lobby(1, "Ann", port), lobby(2, "Bob", port)]);
        s.run_until("lobby players", |s| {
            s.apis.iter().all(|api| api.lobby_players().len() == 2)
        });
        let now = s.now;
        s.apis[0].request_game_create(&[], false, now);
        s.apis[1].request_locations();
        s.run_until("game list", |s| s.apis[1].games().count() == 1);
        let id = s.apis[1].games().next().unwrap().0;
        let now = s.now;
        s.apis[1].request_game_join(Some(id), 0, now);
        s.run_until("join", |s| {
            s.apis[1].menu() == LanMenu::GameOptions
                && s.apis[1].my_game().is_some_and(|g| g.local_slot_num() == 1)
                && s.apis[0].my_game().is_some_and(|g| g.slot(1).is_human())
        });
        s
    }
}

#[test]
fn the_hosts_map_choice_reaches_the_joiner() {
    let mut s = Session::hosted_and_joined(test_port(0));
    let now = s.now;
    s.apis[1].request_accept();
    s.run_until("accept", |s| {
        s.apis[0].my_game().is_some_and(|g| g.slot(1).is_accepted)
    });
    s.apis[0].select_start_position(0, 2, now);
    s.apis[0].select_map(ISLAND, now);
    let host = s.apis[0].my_game().unwrap();
    assert_eq!(host.info.map, ISLAND);
    assert_eq!((host.info.map_crc, host.info.map_size), (0x0BAD_F00D, 4321));
    assert_eq!(host.info.map_contents_mask, 3);
    // Three seats: slot 2 stays open, slot 3 closes; nobody keeps a spot
    // or an acceptance but the host... whose acceptance goes too.
    assert_eq!(host.slot(2).state, SlotState::Open);
    assert_eq!(host.slot(3).state, SlotState::Closed);
    assert!((0..8).all(|i| host.slot(i).start_pos == -1));
    assert!(!host.slot(1).is_accepted);
    s.run_until("joiner sees the map", |s| {
        s.apis[1].my_game().is_some_and(|g| g.info.map == ISLAND)
    });
    let joiner = s.apis[1].my_game().unwrap();
    assert_eq!(joiner.info.map_crc, 0x0BAD_F00D);
    assert!(joiner.slot(1).has_map, "the joiner's cache has the map");
    assert_eq!(joiner.slot(3).state, SlotState::Closed);
    // The joiner's has-map report reaches the host.
    s.run_until("has-map", |s| {
        s.events[0]
            .iter()
            .any(|e| matches!(e, LanEvent::HasMap { has_map: true, .. }))
    });
}

#[test]
fn the_host_adds_and_removes_a_computer() {
    let mut s = Session::hosted_and_joined(test_port(1));
    let now = s.now;
    s.apis[0].select_slot_state(2, SlotState::BrutalAi, now);
    s.apis[0].select_player_template(2, 2, now);
    s.apis[0].select_color(2, 3, now);
    s.apis[0].select_team(2, 1, now);
    s.apis[0].select_start_position(2, 1, now);
    s.run_until("joiner sees the computer", |s| {
        s.apis[1].my_game().is_some_and(|g| {
            let slot = g.slot(2);
            slot.state == SlotState::BrutalAi
                && slot.player_template == 2
                && slot.color == 3
                && slot.team_number == 1
                && slot.start_pos == 1
        })
    });
    // Only the host edits a computer; a joiner's request is ignored.
    let now = s.now;
    s.apis[1].select_slot_state(3, SlotState::EasyAi, now);
    assert_eq!(
        s.apis[1].my_game().unwrap().slot(3).state,
        SlotState::Open,
        "a joiner has no slot combo"
    );
    // Accept and start: the computer is in the started game.
    s.apis[1].request_accept();
    s.run_until("accept", |s| {
        s.apis[0].my_game().is_some_and(|g| g.slot(1).is_accepted)
    });
    let now = s.now;
    s.apis[0].start_pressed(now);
    s.run_until("start", |s| {
        s.events.iter().all(|events| {
            events
                .iter()
                .any(|event| matches!(event, LanEvent::GameStart(_)))
        })
    });
    let starts: Vec<_> = s
        .events
        .iter()
        .map(|events| {
            events
                .iter()
                .find_map(|event| match event {
                    LanEvent::GameStart(start) => Some(start.clone()),
                    _ => None,
                })
                .unwrap()
        })
        .collect();
    assert_eq!(starts[0].game, starts[1].game);
    assert_eq!(starts[0].game.slots[2].state, SlotState::BrutalAi);
    assert_eq!(starts[0].game.slots[3].state, SlotState::Closed);
}

#[test]
fn the_host_can_close_a_humans_slot() {
    let mut s = Session::hosted_and_joined(test_port(2));
    let now = s.now;
    s.apis[0].select_slot_state(1, SlotState::Closed, now);
    assert_eq!(
        s.apis[0].my_game().unwrap().slot(1).state,
        SlotState::Closed
    );
    assert!(s.apis[0]
        .take_events()
        .iter()
        .chain(&s.events[0])
        .any(|e| matches!(e, LanEvent::PlayerLeave { .. })));
    s.run_until("joiner booted", |s| s.apis[1].menu() == LanMenu::Lobby);
}

#[test]
fn game_options_chat_reaches_the_other_player() {
    let mut s = Session::hosted_and_joined(test_port(3));
    let text: Vec<u16> = "gl hf".encode_utf16().collect();
    s.apis[1].request_chat(&text, ChatType::Normal);
    // The sender echoes its own line at once.
    assert!(s.apis[1].take_events().iter().any(|e| matches!(
        e,
        LanEvent::Chat { message, .. } if *message == text
    )));
    s.run_until("chat", |s| {
        s.events[0].iter().any(|e| {
            matches!(e, LanEvent::Chat { name, message, chat_type: ChatType::Normal, .. }
                if *message == text && String::from_utf16_lossy(name) == "Bob")
        })
    });
}
