//! The network profile negotiation in the LAN lobby: the joiner advertises
//! its capabilities in the spare bytes of `MSG_REQUEST_JOIN`, the host
//! announces what every human shares in `MSG_GAME_START`, and both start
//! the same profile. A peer advertising nothing (as a retail peer, whose
//! spare bytes never carry the marker) makes the game exactly retail.

mod ports;

use iron_dunes_net::lan::api::{LanApi, LanConfig, LanEvent, LanGameStart, LanPreferences};
use iron_dunes_net::lan::game_info::{MapCache, MapMetaData};
use iron_dunes_net::profile::{Capabilities, NetProfile, CAP_MESH};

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

fn lobby(last: u8, name: &str, port: u16) -> LanApi {
    let config = LanConfig {
        local_ip: loopback(last),
        lobby_port: port,
        bind_ip: None,
        exe_crc: 1,
        ini_crc: 2,
        broadcast_addrs: (30..=40).map(loopback).collect(),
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

/// A condition on the lobbies and their events.
type Done = dyn Fn(&[LanApi], &[Vec<LanEvent>]) -> bool;

fn game_start(events: &[LanEvent]) -> Option<LanGameStart> {
    events.iter().find_map(|event| match event {
        LanEvent::GameStart(start) => Some(start.as_ref().clone()),
        _ => None,
    })
}

/// Host and joiner on loopback addresses `hosts`, with the given
/// advertised capabilities, up to the game start.
fn start_game(hosts: [u8; 2], caps: [Capabilities; 2], port: u16) -> [LanGameStart; 2] {
    let starts = start_lobbies(&hosts, &caps, port);
    [starts[0].clone(), starts[1].clone()]
}

/// A host (`hosts[0]`) and joiners on loopback addresses `hosts`, each
/// advertising `caps[i]`, up to the game start: every joiner joins and
/// accepts, then the host starts with no profile chosen by hand.
fn start_lobbies(hosts: &[u8], caps: &[Capabilities], port: u16) -> Vec<LanGameStart> {
    const NAMES: [&str; 4] = ["Ann", "Bob", "Cat", "Dan"];
    let n = hosts.len();
    let mut apis: Vec<LanApi> = (0..n).map(|i| lobby(hosts[i], NAMES[i], port)).collect();
    let mut events: Vec<Vec<LanEvent>> = vec![Vec::new(); n];
    let mut now = 1000u32;
    for (api, cap) in apis.iter_mut().zip(caps) {
        api.set_capabilities(*cap);
        api.open_lobby(now).expect("bind loopback lobby");
    }
    let step = |apis: &mut [LanApi], events: &mut [Vec<LanEvent>], now: &mut u32| {
        *now += 250;
        for (api, out) in apis.iter_mut().zip(events.iter_mut()) {
            out.extend(api.update(*now));
        }
        std::thread::sleep(std::time::Duration::from_millis(2));
    };
    let until = |what: &str,
                 apis: &mut [LanApi],
                 events: &mut [Vec<LanEvent>],
                 now: &mut u32,
                 done: &Done| {
        for _ in 0..400 {
            if done(apis, events) {
                return;
            }
            step(apis, events, now);
        }
        panic!("timed out waiting for {what}");
    };
    apis[0].request_game_create(&[], false, now);
    for joiner in 1..n {
        apis[joiner].request_locations();
        until(
            "game list",
            &mut apis,
            &mut events,
            &mut now,
            &move |a, _| a[joiner].games().count() == 1,
        );
        let id = apis[joiner].games().next().unwrap().0;
        apis[joiner].request_game_join(Some(id), 0, now);
        until("join", &mut apis, &mut events, &mut now, &move |a, _| {
            a[0].my_game().is_some_and(|g| g.slot(joiner).is_human())
                && a[joiner].my_game().is_some_and(|g| {
                    g.slot(joiner).is_human() && g.local_slot_num() == joiner as i32
                })
        });
    }
    // A join clears every accept (as retail's slot-list change does), so
    // everyone accepts once all have joined.
    for api in apis.iter_mut().skip(1) {
        api.request_accept();
    }
    until("accept", &mut apis, &mut events, &mut now, &move |a, _| {
        a[0].my_game()
            .is_some_and(|g| (1..n).all(|s| g.slot(s).is_accepted))
    });
    apis[0].start_pressed(now);
    until("start", &mut apis, &mut events, &mut now, &|_, e| {
        e.iter().all(|e| game_start(e).is_some())
    });
    events.iter().map(|e| game_start(e).unwrap()).collect()
}

fn port(offset: u16) -> u16 {
    ports::pick(16000, offset, 7)
}

#[test]
fn two_port_peers_negotiate_the_enhanced_profile() {
    let [host, joiner] = start_game([31, 32], [Capabilities::LOCAL; 2], port(0));
    for start in [&host, &joiner] {
        assert_eq!(start.net_profile, NetProfile::Enhanced);
        assert_eq!(start.capabilities, Capabilities::LOCAL);
    }
    assert_eq!(host.game, joiner.game);
}

#[test]
fn a_peer_without_capabilities_makes_the_game_retail() {
    for caps in [
        [Capabilities::LOCAL, Capabilities::default()],
        [Capabilities::default(), Capabilities::LOCAL],
    ] {
        let offset = if caps[0] == Capabilities::LOCAL { 1 } else { 2 };
        let hosts = [33 + 2 * offset as u8, 34 + 2 * offset as u8];
        let [host, joiner] = start_game(hosts, caps, port(offset));
        for start in [&host, &joiner] {
            assert_eq!(start.net_profile, NetProfile::Retail, "{caps:?}");
            assert_eq!(start.capabilities, Capabilities::default());
        }
    }
}

#[test]
fn three_port_peers_start_enhanced_with_no_flags() {
    let starts = start_lobbies(&[31, 32, 33], &[Capabilities::LOCAL; 3], port(3));
    for start in &starts {
        assert_eq!(start.net_profile, NetProfile::Enhanced);
        assert_eq!(start.capabilities, Capabilities::LOCAL);
        assert_eq!(start.game, starts[0].game);
    }
    let slots: Vec<i32> = starts.iter().map(|s| s.local_slot).collect();
    assert_eq!(slots, [0, 1, 2]);
}

#[test]
fn one_retail_peer_among_three_makes_the_game_retail() {
    // The retail-like peer is the last joiner: the host must take every
    // human's block, not only the first joiner's.
    let caps = [
        Capabilities::LOCAL,
        Capabilities::LOCAL,
        Capabilities::default(),
    ];
    let starts = start_lobbies(&[34, 35, 36], &caps, port(4));
    for start in &starts {
        assert_eq!(start.net_profile, NetProfile::Retail);
        assert_eq!(start.capabilities, Capabilities::default());
    }
}

#[test]
fn the_game_plays_only_what_every_peer_shares() {
    // An older Iron Dunes build without the mesh still plays Enhanced; the
    // mesh bit drops out for everyone.
    let older = Capabilities(Capabilities::LOCAL.0 & !CAP_MESH);
    let caps = [Capabilities::LOCAL, older, Capabilities::LOCAL];
    let starts = start_lobbies(&[37, 38, 39], &caps, port(5));
    for start in &starts {
        assert_eq!(start.net_profile, NetProfile::Enhanced);
        assert_eq!(start.capabilities, older);
        assert!(!start.capabilities.has(CAP_MESH));
    }
}

/// A retail 1.04 joiner: its `MSG_REQUEST_JOIN` carries retail's own build
/// and content checksums and no capability block, as the retail exe sends
/// (the bytes this sends raw, through the same transport framing).
#[test]
fn a_port_host_takes_a_retail_joiner_and_starts_retail() {
    use iron_dunes_net::lan::message::{Accept, GameToJoin, LanMessage, LanMessageType};
    use iron_dunes_net::transport::Transport;

    let port = port(6);
    let host_ip = loopback(41);
    let retail_ip = loopback(42);
    let mut host = lobby(41, "Ann", port);
    let mut events = Vec::new();
    let mut now = 1000u32;
    host.open_lobby(now).expect("bind loopback lobby");
    host.request_game_create(&[], false, now);
    let mut retail = Transport::new();
    retail.init(retail_ip, port).expect("bind the retail peer");

    let retail_message = |kind| {
        let mut msg = LanMessage::new(kind);
        for (i, c) in "Retail".encode_utf16().enumerate() {
            msg.name[i] = c;
        }
        msg
    };
    let mut join = retail_message(LanMessageType::RequestJoin);
    join.set_game_to_join(&GameToJoin {
        game_ip: host_ip,
        // Retail 1.04's checksums, never the port's.
        exe_crc: 0xDA2B_4B18,
        ini_crc: 0xFEAA_E3F3,
        serial: [0; 23],
    });
    retail.queue_send(host_ip, port, &join.to_bytes());
    let mut step = |host: &mut LanApi, retail: &mut Transport, now: &mut u32| {
        *now += 250;
        retail.update();
        retail.take_incoming();
        events.extend(host.update(*now));
        std::thread::sleep(std::time::Duration::from_millis(2));
        events.clone()
    };
    for _ in 0..400 {
        if host.my_game().is_some_and(|g| g.slot(1).is_human()) {
            break;
        }
        step(&mut host, &mut retail, &mut now);
    }
    let game = host.my_game().expect("hosting");
    assert!(game.slot(1).is_human(), "the retail joiner was refused");
    assert!(game.lan_slots[1].crcs_match);
    assert_eq!(game.lan_slots[1].capabilities, 0);

    let mut accept = retail_message(LanMessageType::SetAccept);
    let mut game_name = [0u16; 17];
    for (i, c) in "Ann".encode_utf16().enumerate() {
        game_name[i] = c;
    }
    accept.set_accept(&Accept {
        game_name,
        is_accepted: true,
    });
    retail.queue_send(host_ip, port, &accept.to_bytes());
    for _ in 0..400 {
        if host.my_game().is_some_and(|g| g.slot(1).is_accepted) {
            break;
        }
        step(&mut host, &mut retail, &mut now);
    }
    assert!(host.my_game().unwrap().slot(1).is_accepted);
    host.start_pressed(now);
    let mut start = None;
    for _ in 0..400 {
        let seen = step(&mut host, &mut retail, &mut now);
        start = game_start(&seen);
        if start.is_some() {
            break;
        }
    }
    let start = start.expect("the host starts with its retail joiner");
    assert_eq!(start.net_profile, NetProfile::Retail);
    assert_eq!(start.capabilities, Capabilities::default());
}
