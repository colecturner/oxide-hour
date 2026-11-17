//! The LAN lobby tells builds apart: `lan_checksums`' `exe_crc` names the
//! simulation's source (`build.rs`'s source hash), and a joiner whose build
//! differs is refused with `CrcMismatch` even when its INI CRC matches. The
//! host's deny carries its checksums, so the joiner learns which differed.

#[path = "../../net/tests/ports/mod.rs"]
mod ports;

use iron_dunes_net::crc::crc_of;
use iron_dunes_net::lan::api::{LanApi, LanConfig, LanEvent, LanPreferences, SystemMessage};
use iron_dunes_net::lan::game_info::{MapCache, MapMetaData};
use iron_dunes_net::lan::message::ReturnType;
use iron_dunes_tools::lan_game::{build_identity, sim_identity, SIM_PROTOCOL_VERSION};

const MAP: &[u8] = b"maps\\tournament desert\\tournament desert.map";
const INI_CRC: u32 = 0x1101_0001;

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

fn lobby(last: u8, port: u16, (exe_crc, ini_crc): (u32, u32)) -> LanApi {
    let config = LanConfig {
        local_ip: loopback(last),
        lobby_port: port,
        bind_ip: None,
        exe_crc,
        ini_crc,
        broadcast_addrs: (1..=8).map(loopback).collect(),
        user_name: format!("user{last}").into_bytes(),
        host_name: format!("host{last}").into_bytes(),
        prefs: LanPreferences {
            user_name: format!("P{last}").encode_utf16().collect(),
            map: MAP.to_vec(),
            ..LanPreferences::default()
        },
        ..LanConfig::default()
    };
    LanApi::new(config, Some(Box::new(TestCache)))
}

/// Ann hosts with `host` checksums, Bob joins with `join`: Bob's join
/// result and the events up to and including it.
fn join_result(port: u16, host: (u32, u32), join: (u32, u32)) -> (ReturnType, Vec<LanEvent>) {
    let mut apis = [lobby(1, port, host), lobby(2, port, join)];
    let mut now = 1000;
    for api in &mut apis {
        api.open_lobby(now).expect("bind loopback lobby");
    }
    let mut events: Vec<LanEvent> = Vec::new();
    let step = |apis: &mut [LanApi; 2], now: &mut u32, events: &mut Vec<LanEvent>| {
        *now += 250;
        apis[0].update(*now);
        events.extend(apis[1].update(*now));
        std::thread::sleep(std::time::Duration::from_millis(2));
    };
    apis[0].request_game_create(&[], false, now);
    apis[1].request_locations();
    for _ in 0..400 {
        if apis[1].games().count() == 1 {
            break;
        }
        step(&mut apis, &mut now, &mut events);
    }
    let id = apis[1].games().next().expect("game listed").0;
    apis[1].request_game_join(Some(id), 0, now);
    for _ in 0..400 {
        if let Some(result) = events.iter().find_map(|e| match e {
            LanEvent::GameJoin { result } => Some(*result),
            _ => None,
        }) {
            return (result, events);
        }
        step(&mut apis, &mut now, &mut events);
    }
    panic!("no join result");
}

fn test_port(offset: u16) -> u16 {
    ports::pick(22000, offset, 7)
}

fn mismatch_of(events: &[LanEvent]) -> Option<(bool, bool)> {
    events.iter().find_map(|e| match e {
        LanEvent::System(SystemMessage::JoinChecksumMismatch { build, content }) => {
            Some((*build, *content))
        }
        _ => None,
    })
}

#[test]
fn build_identity_names_a_commit_and_the_sim_source() {
    let identity = build_identity();
    eprintln!("build identity: {identity}");
    let fields: Vec<&str> = identity.split(' ').collect();
    assert_eq!(fields.len(), 5, "{identity}");
    let commit = fields[2];
    // Built from a git checkout, build.rs names HEAD (40 hex digits).
    if commit != "unknown" {
        assert!(commit.len() >= 40, "{commit}");
        assert!(
            commit[..40].bytes().all(|b| b.is_ascii_hexdigit()),
            "{commit}"
        );
    }
    assert_eq!(fields[3], format!("sim{SIM_PROTOCOL_VERSION}"));
    // The source hash, which git does not decide.
    let source = fields[4].strip_prefix("simsrc-").expect("source hash");
    assert_eq!(source.len(), 16, "{source}");
    assert!(source.bytes().all(|b| b.is_ascii_hexdigit()), "{source}");
    // The compared identity is the shown one without the commit.
    assert_eq!(
        sim_identity(),
        format!(
            "iron-dunes {} sim{} {}",
            env!("CARGO_PKG_VERSION"),
            SIM_PROTOCOL_VERSION,
            fields[4]
        )
    );
}

#[test]
fn the_identity_is_stable_across_calls() {
    assert_eq!(build_identity(), build_identity());
    assert_eq!(sim_identity(), sim_identity());
    assert_eq!(
        crc_of(sim_identity().as_bytes()),
        crc_of(sim_identity().as_bytes())
    );
}

#[test]
fn a_different_build_is_refused_and_the_same_build_joins() {
    let ours = crc_of(sim_identity().as_bytes());
    let other = crc_of(
        format!(
            "iron-dunes {} sim{} simsrc-0000000000000000",
            env!("CARGO_PKG_VERSION"),
            SIM_PROTOCOL_VERSION
        )
        .as_bytes(),
    );
    assert_ne!(ours, other);
    let (result, events) = join_result(test_port(0), (ours, INI_CRC), (other, INI_CRC));
    assert_eq!(result, ReturnType::CrcMismatch);
    // The deny names the build, not the content; its event comes in the
    // same update as the join result.
    assert_eq!(mismatch_of(&events), Some((true, false)));
    let (result, events) = join_result(test_port(1), (ours, INI_CRC), (ours, INI_CRC));
    assert_eq!(result, ReturnType::Ok);
    assert_eq!(mismatch_of(&events), None);
}

#[test]
fn different_content_is_refused_as_content() {
    let ours = crc_of(sim_identity().as_bytes());
    let (result, events) = join_result(test_port(3), (ours, INI_CRC), (ours, INI_CRC ^ 1));
    assert_eq!(result, ReturnType::CrcMismatch);
    assert_eq!(mismatch_of(&events), Some((false, true)));
    let (result, events) = join_result(test_port(4), (ours, INI_CRC), (ours ^ 1, INI_CRC ^ 1));
    assert_eq!(result, ReturnType::CrcMismatch);
    assert_eq!(mismatch_of(&events), Some((true, true)));
}
