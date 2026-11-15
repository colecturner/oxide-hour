//! `RequestSetName` in the lobby: a renamed player announces itself
//! (`MSG_LOBBY_ANNOUNCE`) and the other lobby's player list shows the new
//! name in place of the old one; our own list shows it at once.

use iron_dunes_net::lan::api::{LanApi, LanConfig, LanEvent, LanPreferences};

fn loopback(last: u8) -> u32 {
    u32::from_be_bytes([127, 0, 0, last])
}

fn lobby(last: u8, name: &str, port: u16) -> LanApi {
    let config = LanConfig {
        local_ip: loopback(last),
        lobby_port: port,
        bind_ip: None,
        broadcast_addrs: (50..=60).map(loopback).collect(),
        user_name: format!("user{last}").into_bytes(),
        host_name: format!("host{last}").into_bytes(),
        prefs: LanPreferences {
            user_name: name.encode_utf16().collect(),
            ..LanPreferences::default()
        },
        ..LanConfig::default()
    };
    LanApi::new(config, None)
}

fn names(api: &LanApi) -> Vec<String> {
    let mut names: Vec<String> = api
        .lobby_players()
        .iter()
        .map(|p| String::from_utf16_lossy(&p.name))
        .collect();
    names.sort();
    names
}

fn port() -> u16 {
    41000 + (std::process::id() % 9000) as u16
}

#[test]
fn a_new_name_reaches_the_other_lobby() {
    let port = port();
    let mut apis = [lobby(51, "Ann", port), lobby(52, "Bob", port)];
    let mut now = 1000u32;
    for api in &mut apis {
        api.open_lobby(now).expect("bind loopback lobby");
    }
    let mut events: Vec<LanEvent> = Vec::new();
    let mut step = |apis: &mut [LanApi; 2], now: &mut u32| {
        *now += 250;
        apis[0].update(*now);
        events.extend(apis[1].update(*now));
        std::thread::sleep(std::time::Duration::from_millis(2));
    };
    for _ in 0..400 {
        if names(&apis[0]) == ["Ann", "Bob"] && names(&apis[1]) == ["Ann", "Bob"] {
            break;
        }
        step(&mut apis, &mut now);
    }
    assert_eq!(names(&apis[0]), ["Ann", "Bob"]);
    assert_eq!(names(&apis[1]), ["Ann", "Bob"]);

    // `RequestSetName` trims, as retail's lobby takes the name.
    let new_name: Vec<u16> = " Annie ".encode_utf16().collect();
    apis[0].request_set_name(&new_name, now);
    assert_eq!(
        apis[0].my_name(),
        "Annie".encode_utf16().collect::<Vec<_>>()
    );
    assert_eq!(names(&apis[0]), ["Annie", "Bob"]);
    for _ in 0..400 {
        if names(&apis[1]) == ["Annie", "Bob"] {
            break;
        }
        step(&mut apis, &mut now);
    }
    assert_eq!(names(&apis[1]), ["Annie", "Bob"]);
    assert!(events.contains(&LanEvent::PlayerList));
}
