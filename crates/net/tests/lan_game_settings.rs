//! The LAN game options' game settings between in-process `LanApi`s over
//! loopback: the host's starting cash and superweapon limit
//! (`handleStartingCashSelection`, `handleLimitSuperweaponsClick`) and a
//! joiner who becomes an observer (`handlePlayerTemplateSelection` with
//! `PLAYERTEMPLATE_OBSERVER`), through to the started game.

use iron_dunes_formats::game_info::{SlotState, PLAYERTEMPLATE_OBSERVER};
use iron_dunes_net::lan::api::{
    LanApi, LanConfig, LanEvent, LanGameStart, LanMenu, LanPreferences,
};
use iron_dunes_net::lan::game_info::{MapCache, MapMetaData};

const DESERT: &[u8] = b"maps\\tournament desert\\tournament desert.map";

/// One four-player map.
struct TestCache;

impl MapCache for TestCache {
    fn find_map(&self, map: &[u8]) -> Option<MapMetaData> {
        map.eq_ignore_ascii_case(DESERT).then_some(MapMetaData {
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

/// A lobby port per test, apart from the other LAN test files'.
fn test_port(offset: u16) -> u16 {
    40000 + (std::process::id() % 19000) as u16 + offset * 13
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

    /// Ann hosts; each other lobby joins in turn.
    fn hosted(port: u16, names: &[&str]) -> Self {
        let apis = names
            .iter()
            .enumerate()
            .map(|(i, name)| lobby(i as u8 + 1, name, port))
            .collect();
        let mut s = Self::new(apis);
        let n = names.len();
        s.run_until("lobby players", |s| {
            s.apis.iter().all(|api| api.lobby_players().len() == n)
        });
        let now = s.now;
        s.apis[0].request_game_create(&[], false, now);
        for joiner in 1..n {
            s.apis[joiner].request_locations();
            s.run_until("game list", |s| s.apis[joiner].games().count() == 1);
            let id = s.apis[joiner].games().next().unwrap().0;
            let now = s.now;
            s.apis[joiner].request_game_join(Some(id), 0, now);
            s.run_until("join", |s| {
                s.apis[joiner].menu() == LanMenu::GameOptions
                    && s.apis[joiner]
                        .my_game()
                        .is_some_and(|g| g.local_slot_num() == joiner as i32)
                    && s.apis[0]
                        .my_game()
                        .is_some_and(|g| g.slot(joiner).is_human())
            });
        }
        s
    }

    /// Every joiner accepts, the host starts, and each lobby's start.
    fn accept_and_start(&mut self) -> Vec<LanGameStart> {
        let n = self.apis.len();
        for joiner in 1..n {
            self.apis[joiner].request_accept();
        }
        self.run_until("accept", |s| {
            s.apis[0]
                .my_game()
                .is_some_and(|g| (1..n).all(|i| g.slot(i).is_accepted))
        });
        let now = self.now;
        self.apis[0].start_pressed(now);
        self.run_until("start", |s| {
            s.events
                .iter()
                .all(|events| events.iter().any(|e| matches!(e, LanEvent::GameStart(_))))
        });
        self.events
            .iter()
            .map(|events| {
                events
                    .iter()
                    .find_map(|event| match event {
                        LanEvent::GameStart(start) => Some((**start).clone()),
                        _ => None,
                    })
                    .unwrap()
            })
            .collect()
    }
}

#[test]
fn the_hosts_cash_and_superweapon_limit_reach_the_joiner_and_the_game() {
    let mut s = Session::hosted(test_port(0), &["Ann", "Bob"]);
    s.apis[1].request_accept();
    s.run_until("accept", |s| {
        s.apis[0].my_game().is_some_and(|g| g.slot(1).is_accepted)
    });
    let now = s.now;
    s.apis[0].select_starting_cash(50000, now);
    // A new amount withdraws every acceptance.
    assert!(!s.apis[0].my_game().unwrap().slot(1).is_accepted);
    s.apis[0].select_superweapon_restriction(true, now);
    let host = s.apis[0].my_game().unwrap();
    assert_eq!(host.info.starting_cash, 50000);
    assert_eq!(host.info.superweapon_restriction, 1);
    s.run_until("joiner sees the settings", |s| {
        s.apis[1]
            .my_game()
            .is_some_and(|g| g.info.starting_cash == 50000 && g.info.superweapon_restriction == 1)
    });
    let starts = s.accept_and_start();
    for start in &starts {
        assert_eq!(start.game.starting_cash, 50000);
        assert_eq!(start.game.superweapon_restriction, 1);
    }
    assert_eq!(starts[0].game, starts[1].game);
    // The replay header's options carry both (`SC=`, `SR=`).
    let options = String::from_utf8_lossy(&starts[1].options).into_owned();
    assert!(options.contains(";SR=1;"), "{options}");
    assert!(options.contains(";SC=50000;"), "{options}");
}

#[test]
fn unchecking_the_limit_clears_it() {
    let mut s = Session::hosted(test_port(1), &["Ann", "Bob"]);
    let now = s.now;
    s.apis[0].select_superweapon_restriction(true, now);
    s.run_until("limit on", |s| {
        s.apis[1]
            .my_game()
            .is_some_and(|g| g.info.superweapon_restriction == 1)
    });
    let now = s.now;
    s.apis[0].select_superweapon_restriction(false, now);
    s.run_until("limit off", |s| {
        s.apis[1]
            .my_game()
            .is_some_and(|g| g.info.superweapon_restriction == 0)
    });
}

#[test]
fn a_joiner_becomes_an_observer_and_starts_as_one() {
    let mut s = Session::hosted(test_port(2), &["Ann", "Bob", "Cid"]);
    let now = s.now;
    // `handlePlayerTemplateSelection`'s combo resets come first: the
    // shell picks colour and team "random" before the template.
    s.apis[2].select_color(2, -1, now);
    s.apis[2].select_team(2, -1, now);
    s.apis[2].select_player_template(2, PLAYERTEMPLATE_OBSERVER, now);
    s.run_until("host sees the observer", |s| {
        s.apis[0]
            .my_game()
            .is_some_and(|g| g.slot(2).player_template == PLAYERTEMPLATE_OBSERVER)
    });
    s.run_until("everyone sees the observer", |s| {
        s.apis.iter().all(|api| {
            api.my_game().is_some_and(|g| {
                let slot = g.slot(2);
                slot.player_template == PLAYERTEMPLATE_OBSERVER
                    && slot.start_pos == -1
                    && slot.color == -1
                    && slot.team_number == -1
            })
        })
    });
    // An observer cannot take a start spot.
    let now = s.now;
    s.apis[2].select_start_position(2, 1, now);
    s.run_until("a few updates", |s| s.now > now + 2000);
    assert_eq!(s.apis[0].my_game().unwrap().slot(2).start_pos, -1);
    assert_eq!(
        s.apis[0].my_game().unwrap().num_non_observer_players(),
        2,
        "a 1v1 and an observer"
    );
    let starts = s.accept_and_start();
    for (i, start) in starts.iter().enumerate() {
        assert_eq!(start.local_slot, i as i32);
        assert_eq!(start.game, starts[0].game);
        let observer = &start.game.slots[2];
        assert_eq!(observer.state, SlotState::Player);
        assert_eq!(observer.player_template, PLAYERTEMPLATE_OBSERVER);
        assert_eq!(observer.start_pos, -1);
    }
}
