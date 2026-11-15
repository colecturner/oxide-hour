//! The network profile negotiation in the LAN lobby: the joiner advertises
//! its capabilities in the spare bytes of `MSG_REQUEST_JOIN`, the host
//! announces what every human shares in `MSG_GAME_START`, and both start
//! the same profile. A peer advertising nothing (as a retail peer, whose
//! spare bytes never carry the marker) makes the game exactly retail.

use iron_dunes_net::lan::api::{LanApi, LanConfig, LanEvent, LanGameStart, LanPreferences};
use iron_dunes_net::lan::game_info::{MapCache, MapMetaData};
use iron_dunes_net::profile::{Capabilities, NetProfile};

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

/// A condition on both lobbies and their events.
type Done = dyn Fn(&[LanApi; 2], &[Vec<LanEvent>; 2]) -> bool;

fn game_start(events: &[LanEvent]) -> Option<LanGameStart> {
    events.iter().find_map(|event| match event {
        LanEvent::GameStart(start) => Some(start.as_ref().clone()),
        _ => None,
    })
}

/// Host and joiner on loopback addresses `hosts`, with the given
/// advertised capabilities, up to the game start.
fn start_game(hosts: [u8; 2], caps: [Capabilities; 2], port: u16) -> [LanGameStart; 2] {
    let mut apis = [lobby(hosts[0], "Ann", port), lobby(hosts[1], "Bob", port)];
    let mut events: [Vec<LanEvent>; 2] = Default::default();
    let mut now = 1000u32;
    for (api, cap) in apis.iter_mut().zip(caps) {
        api.set_capabilities(cap);
        api.open_lobby(now).expect("bind loopback lobby");
    }
    let step = |apis: &mut [LanApi; 2], events: &mut [Vec<LanEvent>; 2], now: &mut u32| {
        *now += 250;
        for (api, out) in apis.iter_mut().zip(events.iter_mut()) {
            out.extend(api.update(*now));
        }
        std::thread::sleep(std::time::Duration::from_millis(2));
    };
    let until = |what: &str,
                 apis: &mut [LanApi; 2],
                 events: &mut [Vec<LanEvent>; 2],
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
    apis[1].request_locations();
    until("game list", &mut apis, &mut events, &mut now, &|a, _| {
        a[1].games().count() == 1
    });
    let id = apis[1].games().next().unwrap().0;
    apis[1].request_game_join(Some(id), 0, now);
    until("join", &mut apis, &mut events, &mut now, &|a, _| {
        a[0].my_game().is_some_and(|g| g.slot(1).is_human())
            && a[1]
                .my_game()
                .is_some_and(|g| g.slot(1).is_human() && g.local_slot_num() == 1)
    });
    apis[1].request_accept();
    until("accept", &mut apis, &mut events, &mut now, &|a, _| {
        a[0].my_game().is_some_and(|g| g.slot(1).is_accepted)
    });
    apis[0].start_pressed(now);
    until("start", &mut apis, &mut events, &mut now, &|_, e| {
        game_start(&e[0]).is_some() && game_start(&e[1]).is_some()
    });
    [
        game_start(&events[0]).unwrap(),
        game_start(&events[1]).unwrap(),
    ]
}

fn port(offset: u16) -> u16 {
    30000 + (std::process::id() % 15000) as u16 + offset * 7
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
