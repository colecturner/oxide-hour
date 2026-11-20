// Based on EA's MainMenu.cpp (the multiplayer drop-down), LanLobbyMenu.cpp,
// LanGameOptionsMenu.cpp, LANAPICallbacks.cpp and LANGameInfo.cpp
// (`LANDisplayGameList`), and the Menus/LanLobbyMenu.wnd and
// LanGameOptionsMenu.wnd layouts (Zero Hour 1.04).
// Copyright 2025 Electronic Arts Inc.; original (c) 2001-2003 Electronic Arts Inc.
// Modified Rust implementation, 2026. GPL v3 or later with additional terms.
// See LICENSE.md.
//! The LAN command-line options (`--lan-name`, `--lan-ip` and the rest),
//! and the machine's local address and login name that stand in for them.

use super::*;

/// The command line's LAN settings.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LanArgs {
    /// `--lan-name`: the lobby name, else the login name.
    pub name: Option<String>,
    /// `--lan-ip`: the local address (host order); 0 leaves it unset.
    pub ip: u32,
    /// `--lan-loopback`: bind `--lan-ip` and broadcast to 127.0.0.1..=8,
    /// for several lobbies on one machine.
    pub loopback: bool,
    /// `--lan-retail`: advertise no capabilities, so every game plays
    /// retail's exact network profile without rejoin.
    pub retail: bool,
    /// `--lan-no-broadcast` (a test knob): the lobby sends no broadcasts,
    /// as on a network that drops them; only direct connect then works.
    pub no_broadcast: bool,
}

pub(super) const NO_LAN_ARGS: LanArgs = LanArgs {
    name: None,
    ip: 0,
    loopback: false,
    retail: false,
    no_broadcast: false,
};

pub(super) static LAN_ARGS: Mutex<LanArgs> = Mutex::new(NO_LAN_ARGS);

pub(super) fn lan_args() -> LanArgs {
    LAN_ARGS.lock().map(|a| a.clone()).unwrap_or(NO_LAN_ARGS)
}

/// A `--lan-*` flag at `args[i]`: how many arguments it took, or `None`
/// when `args[i]` is not one.
pub fn parse_arg(args: &[String], i: usize) -> Result<Option<usize>, String> {
    let mut lan = LAN_ARGS.lock().map_err(|_| "LAN arguments poisoned")?;
    match args[i].as_str() {
        "--lan-loopback" => {
            lan.loopback = true;
            Ok(Some(1))
        }
        "--lan-retail" => {
            lan.retail = true;
            Ok(Some(1))
        }
        "--lan-no-broadcast" => {
            lan.no_broadcast = true;
            Ok(Some(1))
        }
        "--lan-name" => {
            let name = args.get(i + 1).ok_or("--lan-name takes a name")?;
            lan.name = Some(name.clone());
            Ok(Some(2))
        }
        "--lan-ip" => {
            let ip: std::net::Ipv4Addr = args
                .get(i + 1)
                .and_then(|v| v.parse().ok())
                .ok_or("--lan-ip takes an address A.B.C.D")?;
            lan.ip = u32::from(ip);
            Ok(Some(2))
        }
        _ => {
            drop(lan);
            lan_auto::parse_arg(args, i)
        }
    }
}

/// `timeGetTime`'s stand-in: milliseconds since the process's first call,
/// monotonic.
pub(super) fn now_ms() -> u32 {
    static START: OnceLock<Instant> = OnceLock::new();
    (START.get_or_init(Instant::now).elapsed().as_millis() as u32).wrapping_add(1)
}

/// The addresses a probe socket `connect`s to, in turn, to learn which
/// local address routes out (`connect` on UDP sends nothing).
pub(super) const PROBE_TARGETS: [&str; 3] = ["10.255.255.255:9", "8.8.8.8:80", "255.255.255.255:9"];

/// The local address a UDP socket bound to `0.0.0.0:0` takes when
/// connected to `target`.
pub(super) fn probe_local_ip(target: &str) -> Option<std::net::Ipv4Addr> {
    let socket = std::net::UdpSocket::bind(("0.0.0.0", 0)).ok()?;
    if target.starts_with("255.") {
        socket.set_broadcast(true).ok()?;
    }
    socket.connect(target).ok()?;
    match socket.local_addr().ok()?.ip() {
        std::net::IpAddr::V4(ip) => Some(ip),
        std::net::IpAddr::V6(_) => None,
    }
}

/// `IPEnumeration`'s pick when `--lan-ip` is not given: the first probe
/// whose address is neither loopback nor unspecified, else 127.0.0.1
/// (the `bool` says the fallback was taken).
pub(super) fn choose_local_ip(
    mut probe: impl FnMut(&str) -> Option<std::net::Ipv4Addr>,
) -> (std::net::Ipv4Addr, bool) {
    PROBE_TARGETS
        .iter()
        .filter_map(|target| probe(target))
        .find(|ip| !ip.is_loopback() && !ip.is_unspecified())
        .map_or((std::net::Ipv4Addr::LOCALHOST, true), |ip| (ip, false))
}

/// The local address `IPEnumeration` would pick first.
pub fn local_ip() -> std::net::Ipv4Addr {
    choose_local_ip(probe_local_ip).0
}

/// The login name: `$USER`, else `%USERNAME%`.
pub(super) fn login_name() -> String {
    std::env::var("USER")
        .or_else(|_| std::env::var("USERNAME"))
        .ok()
        .filter(|n| !n.trim().is_empty())
        .unwrap_or_else(|| "Player".to_owned())
}
