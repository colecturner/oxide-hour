//! Direct connect (`NetworkDirectConnect.cpp`) where broadcast does not
//! work: neither lobby has a broadcast address, so the joiner never hears
//! the host's announcements. The host creates a direct-connect game
//! (`HostDirectConnectGame`: `RequestGameCreate(localIP, TRUE)`), the
//! joiner asks the host's address for it (`RequestGameJoinDirectConnect`:
//! `MSG_REQUEST_GAME_INFO` by unicast), joins from the unicast
//! `MSG_GAME_ANNOUNCE`, accepts, and both start the same game. Every
//! message after that goes by unicast to the game's players.

mod ports;

use iron_dunes_net::lan::api::{LanApi, LanConfig, LanEvent, LanGameStart, LanPreferences};
use iron_dunes_net::lan::game_info::{MapCache, MapMetaData};
use iron_dunes_net::lan::message::ReturnType;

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
        // Broadcast is blocked: no "broadcast" reaches anyone.
        broadcast_addrs: Vec::new(),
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

fn game_start(events: &[LanEvent]) -> Option<LanGameStart> {
    events.iter().find_map(|event| match event {
        LanEvent::GameStart(start) => Some(start.as_ref().clone()),
        _ => None,
    })
}

type Done = dyn Fn(&[LanApi; 2], &[Vec<LanEvent>; 2]) -> bool;

fn until(
    what: &str,
    apis: &mut [LanApi; 2],
    events: &mut [Vec<LanEvent>; 2],
    now: &mut u32,
    done: &Done,
) {
    for _ in 0..400 {
        if done(apis, events) {
            return;
        }
        *now += 250;
        for (api, out) in apis.iter_mut().zip(events.iter_mut()) {
            out.extend(api.update(*now));
        }
        std::thread::sleep(std::time::Duration::from_millis(2));
    }
    panic!("timed out waiting for {what}");
}

fn port(offset: u16) -> u16 {
    ports::pick(18000, offset, 101)
}

#[test]
fn a_joiner_without_broadcast_joins_by_address_and_starts() {
    let (host_ip, join_ip) = (61, 62);
    let port = port(0);
    let mut apis = [lobby(host_ip, "Ann", port), lobby(join_ip, "Bob", port)];
    let mut events: [Vec<LanEvent>; 2] = Default::default();
    let mut now = 1000u32;
    for api in &mut apis {
        api.open_lobby(now).expect("bind loopback lobby");
    }
    // `NetworkDirectConnectInit`: both leave the lobby.
    for api in &mut apis {
        api.request_lobby_leave(true);
    }
    let ip = std::net::Ipv4Addr::from(loopback(host_ip)).to_string();
    let name: Vec<u16> = ip.encode_utf16().collect();
    apis[0].request_game_create(&name, true, now);
    until(
        "the host's game",
        &mut apis,
        &mut events,
        &mut now,
        &|a, _| a[0].my_game().is_some(),
    );
    // Without broadcast, the joiner's lobby never lists the game.
    assert_eq!(apis[1].games().count(), 0);
    assert!(apis[0].my_game().unwrap().is_direct_connect);

    apis[1].request_game_join_direct_connect(loopback(host_ip), now);
    until("join", &mut apis, &mut events, &mut now, &|a, _| {
        a[0].my_game().is_some_and(|g| g.slot(1).is_human())
            && a[1]
                .my_game()
                .is_some_and(|g| g.slot(1).is_human() && g.local_slot_num() == 1)
    });
    assert!(events[1].contains(&LanEvent::GameJoin {
        result: ReturnType::Ok
    }));
    assert!(apis[1].my_game().unwrap().is_direct_connect);

    apis[1].request_accept();
    until("accept", &mut apis, &mut events, &mut now, &|a, _| {
        a[0].my_game().is_some_and(|g| g.slot(1).is_accepted)
    });
    apis[0].start_pressed(now);
    until("start", &mut apis, &mut events, &mut now, &|_, e| {
        game_start(&e[0]).is_some() && game_start(&e[1]).is_some()
    });
    let (host, joiner) = (
        game_start(&events[0]).unwrap(),
        game_start(&events[1]).unwrap(),
    );
    assert_eq!(host.game, joiner.game);
    assert_eq!(host.seed, joiner.seed);
    assert_eq!((host.local_slot, joiner.local_slot), (0, 1));
    assert_eq!(host.game.slots[0].ip, loopback(host_ip));
    assert_eq!(host.game.slots[1].ip, loopback(join_ip));
}

#[test]
fn a_direct_join_to_nobody_times_out() {
    let port = port(1);
    let mut apis = [lobby(63, "Cid", port), lobby(64, "Dee", port)];
    let mut events: [Vec<LanEvent>; 2] = Default::default();
    let mut now = 1000u32;
    for api in &mut apis {
        api.open_lobby(now).expect("bind loopback lobby");
    }
    // Nobody hosts at .65.
    apis[1].request_game_join_direct_connect(loopback(65), now);
    until("timeout", &mut apis, &mut events, &mut now, &|_, e| {
        e[1].iter()
            .any(|ev| matches!(ev, LanEvent::GameJoin { result } if *result != ReturnType::Ok))
    });
}
