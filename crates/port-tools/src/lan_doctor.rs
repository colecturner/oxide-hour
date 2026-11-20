//! The LAN doctor (not in retail): a self-check of what a LAN game needs
//! from this machine, for the friend-LAN case where two players see no
//! game in each other's lobby.
//!
//! It reports, in order:
//! - the IPv4 interfaces: on Linux from `/proc/net/fib_trie` (the local
//!   addresses) and `/proc/net/route` (each on-link subnet, its interface
//!   and mask); on Windows from `ipconfig` (the lines naming an IPv4 address
//!   and the dotted mask after it, so a localised `ipconfig` still parses);
//!   elsewhere only the routed address. Std only, so no `getifaddrs`: an
//!   interface without an on-link route has no mask or broadcast here;
//! - the address the lobby advertises (the caller's, or the one a UDP
//!   socket takes when connected outwards, the lobby's own choice);
//! - whether UDP 8086 (lobby) and 8088 (game) can be bound, which catches
//!   another viewer or game holding them;
//! - a broadcast probe: a datagram to 255.255.255.255:8086 and to each
//!   subnet broadcast from a socket on 8086, and whether our own copy comes
//!   back (the OS sends broadcasts), then a short lobby
//!   ([`LanApi`] named [`DOCTOR_NAME`], which asks for locations at once
//!   as the lobby does) listing every other lobby player and game heard;
//! - a firewall hint for this OS.
//!
//! The probes need the lobby port free; [`DoctorOptions::lobby_open`] (the
//! viewer's lobby holds it) skips them and the caller adds what its lobby
//! has heard.

use std::fmt;
use std::io;
use std::net::{Ipv4Addr, UdpSocket};
use std::time::{Duration, Instant};

use oxide_hour_net::lan::api::{LanApi, LanConfig, LanPreferences, LOBBY_PORT};
use oxide_hour_net::transport::NETWORK_BASE_PORT_NUMBER;

/// The doctor's lobby name while it listens.
pub const DOCTOR_NAME: &str = "LANDoctor";

/// What the probe datagram carries, so our own copy is told apart.
// A wire name, kept from Iron Dunes for 1.0.0 compatibility: lan-doctor answers 1.0.0 probes.
const PROBE_MAGIC: &[u8] = b"IronDunesLanDoctor";

/// The knobs of [`run`].
#[derive(Debug, Clone)]
pub struct DoctorOptions {
    pub lobby_port: u16,
    pub game_port: u16,
    /// How long the lobby probe listens.
    pub listen: Duration,
    /// The lobby is open in this process (it holds the lobby port): skip
    /// the bind of that port and the probes.
    pub lobby_open: bool,
    /// The address the lobby advertises, if the caller knows it.
    pub advertised: Option<Ipv4Addr>,
}

impl Default for DoctorOptions {
    fn default() -> Self {
        Self {
            lobby_port: LOBBY_PORT,
            game_port: NETWORK_BASE_PORT_NUMBER,
            listen: Duration::from_secs(3),
            lobby_open: false,
            advertised: None,
        }
    }
}

/// How a finding reads.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Level {
    Ok,
    Info,
    Warn,
    Fail,
}

impl fmt::Display for Level {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Level::Ok => "ok",
            Level::Info => "info",
            Level::Warn => "warn",
            Level::Fail => "FAIL",
        })
    }
}

/// One line of the report.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Finding {
    pub level: Level,
    pub text: String,
}

/// An IPv4 interface address.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Interface {
    /// The interface or adapter name, when known.
    pub name: String,
    pub addr: Ipv4Addr,
    pub netmask: Option<Ipv4Addr>,
}

impl Interface {
    /// The subnet's broadcast address.
    pub fn broadcast(&self) -> Option<Ipv4Addr> {
        let mask = u32::from(self.netmask?);
        (mask != 0 && mask != u32::MAX).then(|| Ipv4Addr::from(u32::from(self.addr) | !mask))
    }
}

/// [`run`]'s result.
#[derive(Debug, Clone, Default)]
pub struct Report {
    pub findings: Vec<Finding>,
    pub interfaces: Vec<Interface>,
    pub advertised: Option<Ipv4Addr>,
    /// Other lobbies heard by the probe: (address, what).
    pub peers: Vec<(Ipv4Addr, String)>,
}

impl Report {
    fn push(&mut self, level: Level, text: impl Into<String>) {
        self.findings.push(Finding {
            level,
            text: text.into(),
        });
    }

    /// The report as lines, `[level] text`.
    pub fn lines(&self) -> Vec<String> {
        self.findings
            .iter()
            .map(|f| format!("[{}] {}", f.level, f.text))
            .collect()
    }
}

/// The address a UDP socket takes when connected towards `target` (no
/// datagram is sent).
pub fn route_ip(target: &str) -> Option<Ipv4Addr> {
    let socket = UdpSocket::bind(("0.0.0.0", 0)).ok()?;
    if target.starts_with("255.") {
        socket.set_broadcast(true).ok()?;
    }
    socket.connect(target).ok()?;
    match socket.local_addr().ok()?.ip() {
        std::net::IpAddr::V4(ip) => Some(ip),
        std::net::IpAddr::V6(_) => None,
    }
}

/// The address the lobby picks by default: the first outward route's
/// address that is neither loopback nor unspecified.
pub fn default_lobby_ip() -> Option<Ipv4Addr> {
    ["10.255.255.255:9", "8.8.8.8:80", "255.255.255.255:9"]
        .iter()
        .filter_map(|t| route_ip(t))
        .find(|ip| !ip.is_loopback() && !ip.is_unspecified())
}

/// This machine's IPv4 interface addresses, loopback aside.
pub fn interfaces() -> Vec<Interface> {
    let mut found = if cfg!(windows) {
        std::process::Command::new("ipconfig")
            .output()
            .map(|out| parse_ipconfig(&String::from_utf8_lossy(&out.stdout)))
            .unwrap_or_default()
    } else {
        match (
            std::fs::read_to_string("/proc/net/fib_trie"),
            std::fs::read_to_string("/proc/net/route"),
        ) {
            (Ok(trie), Ok(route)) => parse_proc(&trie, &route),
            _ => Vec::new(),
        }
    };
    if found.is_empty() {
        if let Some(addr) = default_lobby_ip() {
            found.push(Interface {
                name: "(routed)".to_owned(),
                addr,
                netmask: None,
            });
        }
    }
    found
}

/// `/proc/net/fib_trie`'s local host addresses, matched to
/// `/proc/net/route`'s on-link subnets for the interface and mask.
pub fn parse_proc(fib_trie: &str, route: &str) -> Vec<Interface> {
    // (interface, network, mask) of each on-link route (gateway 0).
    // Each field is the network-order address read as a little-endian
    // word and printed in hex.
    let hex = |s: &str| {
        u32::from_str_radix(s, 16)
            .ok()
            .map(|v| u32::from_be_bytes(v.to_le_bytes()))
    };
    let subnets: Vec<(String, u32, u32)> = route
        .lines()
        .skip(1)
        .filter_map(|line| {
            let f: Vec<&str> = line.split_whitespace().collect();
            let (dest, gateway, mask) = (hex(f.get(1)?)?, hex(f.get(2)?)?, hex(f.get(7)?)?);
            (gateway == 0 && mask != 0).then(|| (f[0].to_owned(), dest, mask))
        })
        .collect();
    let mut out: Vec<Interface> = Vec::new();
    let mut last: Option<Ipv4Addr> = None;
    for line in fib_trie.lines() {
        let line = line.trim();
        if let Some(addr) = line
            .strip_prefix("|-- ")
            .or_else(|| line.strip_prefix("+-- "))
        {
            last = addr.split('/').next().and_then(|a| a.parse().ok());
            continue;
        }
        if line.starts_with("/32 host LOCAL") {
            let Some(addr) = last else { continue };
            if addr.is_loopback() || out.iter().any(|i| i.addr == addr) {
                continue;
            }
            let bits = u32::from(addr);
            let subnet = subnets
                .iter()
                .filter(|(_, net, mask)| bits & mask == *net)
                .max_by_key(|(_, _, mask)| mask.count_ones());
            out.push(Interface {
                name: subnet.map_or_else(|| "?".to_owned(), |s| s.0.clone()),
                addr,
                netmask: subnet.map(|s| Ipv4Addr::from(s.2)),
            });
        }
    }
    out
}

/// `ipconfig`'s adapters: each line naming `IPv4` gives an address, the
/// next dotted quad starting `255.` its mask (wine's `ipconfig` prints
/// none); an unindented line names the adapter.
pub fn parse_ipconfig(text: &str) -> Vec<Interface> {
    let quad = |line: &str| -> Option<Ipv4Addr> {
        let value = line.rsplit_once(':')?.1.trim();
        let value = value.split('(').next()?.trim();
        value.parse().ok()
    };
    let mut out: Vec<Interface> = Vec::new();
    let mut adapter = String::new();
    let mut want_mask = false;
    for line in text.lines() {
        let trimmed = line.trim_end();
        // Windows ends the adapter line with `:`; wine's `ipconfig` does not.
        if !trimmed.is_empty() && !line.starts_with([' ', '\t']) {
            adapter = trimmed.trim_end_matches(':').to_owned();
            want_mask = false;
            continue;
        }
        if trimmed.contains("IPv4") {
            if let Some(addr) = quad(trimmed).filter(|a| !a.is_loopback()) {
                out.push(Interface {
                    name: adapter.clone(),
                    addr,
                    netmask: None,
                });
                want_mask = true;
            }
            continue;
        }
        if want_mask {
            if let Some(mask) = quad(trimmed).filter(|m| m.octets()[0] == 255) {
                if let Some(last) = out.last_mut() {
                    last.netmask = Some(mask);
                }
                want_mask = false;
            }
        }
    }
    out
}

/// Whether `port` binds on every address; the error when it does not.
fn bind_check(port: u16) -> io::Result<()> {
    UdpSocket::bind(("0.0.0.0", port)).map(drop)
}

fn bind_line(report: &mut Report, what: &str, port: u16) {
    match bind_check(port) {
        Ok(()) => report.push(Level::Ok, format!("UDP {port} ({what}) is free")),
        Err(e) if e.kind() == io::ErrorKind::AddrInUse => report.push(
            Level::Fail,
            format!(
                "UDP {port} ({what}) is in use: another Oxide Hour viewer, the game, or \
                 another program holds it; close it first"
            ),
        ),
        Err(e) => report.push(
            Level::Fail,
            format!("UDP {port} ({what}) cannot be bound: {e}"),
        ),
    }
}

/// The broadcast targets: the limited broadcast and each subnet's.
fn broadcast_targets(interfaces: &[Interface]) -> Vec<Ipv4Addr> {
    let mut out = vec![Ipv4Addr::BROADCAST];
    for b in interfaces.iter().filter_map(Interface::broadcast) {
        if !out.contains(&b) {
            out.push(b);
        }
    }
    out
}

/// Our own probe datagram, sent to each target from the lobby port: which
/// came back.
fn own_probe(port: u16, targets: &[Ipv4Addr]) -> io::Result<Vec<Ipv4Addr>> {
    let socket = UdpSocket::bind(("0.0.0.0", port))?;
    socket.set_broadcast(true)?;
    socket.set_read_timeout(Some(Duration::from_millis(100)))?;
    let nonce = std::process::id().to_le_bytes();
    let mut sent = Vec::new();
    for (k, target) in targets.iter().enumerate() {
        let mut probe = PROBE_MAGIC.to_vec();
        probe.extend_from_slice(&nonce);
        probe.push(k as u8);
        if socket.send_to(&probe, (*target, port)).is_ok() {
            sent.push(*target);
        }
    }
    let mut back = Vec::new();
    let deadline = Instant::now() + Duration::from_millis(600);
    let mut buf = [0u8; 2048];
    while Instant::now() < deadline {
        let Ok((n, _)) = socket.recv_from(&mut buf) else {
            continue;
        };
        let body = &buf[..n];
        if body.len() == PROBE_MAGIC.len() + 5
            && body.starts_with(PROBE_MAGIC)
            && body[PROBE_MAGIC.len()..PROBE_MAGIC.len() + 4] == nonce
        {
            if let Some(t) = sent.get(usize::from(body[n - 1])) {
                if !back.contains(t) {
                    back.push(*t);
                }
            }
        }
    }
    Ok(back)
}

/// A short lobby on `port`: every other lobby player and game it hears.
fn lobby_probe(
    port: u16,
    local: Ipv4Addr,
    targets: &[Ipv4Addr],
    listen: Duration,
) -> io::Result<Vec<(Ipv4Addr, String)>> {
    let config = LanConfig {
        local_ip: u32::from(local),
        lobby_port: port,
        broadcast_addrs: targets.iter().map(|&t| u32::from(t)).collect(),
        user_name: b"doctor".to_vec(),
        host_name: b"doctor".to_vec(),
        // A doctor never joins: its checksums do not matter.
        check_crcs: false,
        prefs: LanPreferences {
            user_name: DOCTOR_NAME.encode_utf16().collect(),
            ..LanPreferences::default()
        },
        ..LanConfig::default()
    };
    let mut api = LanApi::new(config, None);
    let start = Instant::now();
    let now = || start.elapsed().as_millis() as u32 + 1;
    api.open_lobby(now())?;
    while start.elapsed() < listen {
        api.update(now());
        std::thread::sleep(Duration::from_millis(20));
    }
    let mut peers = Vec::new();
    for p in api.lobby_players() {
        if p.ip != u32::from(local) {
            peers.push((
                Ipv4Addr::from(p.ip),
                format!("lobby player {}", String::from_utf16_lossy(&p.name)),
            ));
        }
    }
    for (_, g) in api.games() {
        let host = g.ip(0);
        if host != u32::from(local) {
            peers.push((
                Ipv4Addr::from(host),
                format!(
                    "game hosted by {}",
                    String::from_utf16_lossy(g.player_name(0))
                ),
            ));
        }
    }
    api.reset();
    Ok(peers)
}

/// Is `program` on the `PATH`?
fn on_path(program: &str) -> bool {
    std::env::var_os("PATH")
        .is_some_and(|path| std::env::split_paths(&path).any(|dir| dir.join(program).is_file()))
}

/// What to open in this OS's firewall (the viewer's lobby repeats it when
/// it hears nobody).
pub fn firewall_hint(lobby_port: u16, game_port: u16) -> Vec<String> {
    let mut out = vec![format!(
        "Both machines must accept incoming UDP {lobby_port} (the lobby) and UDP \
         {game_port} (the game)"
    )];
    if cfg!(windows) {
        out.push(format!(
            "Windows Defender Firewall may ask the first time whether to allow \
             oxide-hour-viewer: allow it on Private networks (and set this network to \
             Private). If it never asked or you said no, in an administrator prompt: netsh \
             advfirewall firewall add rule name=\"Oxide Hour LAN\" dir=in action=allow \
             protocol=UDP localport={lobby_port},{game_port}"
        ));
    } else if cfg!(target_os = "linux") {
        let mut any = false;
        if on_path("firewall-cmd") {
            any = true;
            out.push(format!(
                "firewalld: sudo firewall-cmd --add-port={lobby_port}/udp \
                 --add-port={game_port}/udp (add --permanent to keep it)"
            ));
        }
        if on_path("ufw") {
            any = true;
            out.push(format!(
                "ufw: sudo ufw allow {lobby_port}/udp && sudo ufw allow {game_port}/udp"
            ));
        }
        if !any {
            out.push(
                "No firewalld or ufw found: open those ports in this machine's firewall, if \
                 it has one"
                    .to_owned(),
            );
        }
    }
    out.push(
        "Wi-Fi \"client isolation\" or a guest network also blocks LAN games; if broadcast \
         stays blocked, use Direct Connect: the host presses Host there, the joiner types \
         the host's address and presses Join"
            .to_owned(),
    );
    out
}

/// Runs the checks.
pub fn run(options: &DoctorOptions) -> Report {
    let mut report = Report::default();
    let interfaces = interfaces();
    if interfaces.is_empty() {
        report.push(Level::Fail, "no IPv4 interface found besides loopback");
    }
    for i in &interfaces {
        let mask = i.netmask.map_or("?".to_owned(), |m| m.to_string());
        let broadcast = i.broadcast().map_or("?".to_owned(), |b| b.to_string());
        report.push(
            Level::Info,
            format!(
                "interface {}: {} mask {mask} broadcast {broadcast}",
                i.name, i.addr
            ),
        );
    }
    let advertised = options.advertised.or_else(default_lobby_ip);
    match advertised {
        Some(ip) if interfaces.iter().any(|i| i.addr == ip) || interfaces.is_empty() => {
            report.push(Level::Ok, format!("the lobby advertises {ip}"));
        }
        Some(ip) if ip.is_loopback() => report.push(
            Level::Warn,
            format!("the lobby advertises {ip}: other machines cannot reach it; pass --lan-ip"),
        ),
        Some(ip) => report.push(
            Level::Warn,
            format!(
                "the lobby advertises {ip}, which is not among the interfaces above; pass \
                 --lan-ip with the LAN address"
            ),
        ),
        None => report.push(
            Level::Fail,
            "no outward address found: is the network up? pass --lan-ip",
        ),
    }
    if interfaces.len() > 1 {
        report.push(
            Level::Info,
            "several interfaces: the other player must be on the advertised one's network \
             (a VPN or virtual adapter may be chosen instead; pass --lan-ip to pick)",
        );
    }
    report.advertised = advertised;

    if options.lobby_open {
        report.push(
            Level::Info,
            format!("UDP {} (lobby) is held by this lobby", options.lobby_port),
        );
    } else {
        bind_line(&mut report, "lobby", options.lobby_port);
    }
    bind_line(&mut report, "game", options.game_port);

    let targets = broadcast_targets(&interfaces);
    if !options.lobby_open {
        match own_probe(options.lobby_port, &targets) {
            Ok(back) if back.is_empty() => report.push(
                Level::Warn,
                "our own broadcast probe did not come back: this machine may not send \
                 broadcasts on the LAN",
            ),
            Ok(back) => {
                let list: Vec<String> = back.iter().map(Ipv4Addr::to_string).collect();
                report.push(
                    Level::Ok,
                    format!(
                        "broadcasts leave this machine (probe back from {})",
                        list.join(", ")
                    ),
                );
            }
            Err(e) => report.push(Level::Warn, format!("broadcast probe failed: {e}")),
        }
        if let Some(local) = advertised {
            match lobby_probe(options.lobby_port, local, &targets, options.listen) {
                Ok(peers) if peers.is_empty() => report.push(
                    Level::Warn,
                    format!(
                        "no other Oxide Hour or Zero Hour lobby answered within {:.0} s; if \
                         one is open on the LAN, broadcast between the machines is blocked \
                         (firewall, Wi-Fi isolation or another subnet)",
                        options.listen.as_secs_f64()
                    ),
                ),
                Ok(peers) => {
                    for (ip, what) in &peers {
                        report.push(Level::Ok, format!("heard {what} at {ip}"));
                    }
                    report.peers = peers;
                }
                Err(e) => report.push(Level::Warn, format!("lobby probe failed: {e}")),
            }
        }
    }
    for line in firewall_hint(options.lobby_port, options.game_port) {
        report.push(Level::Info, line);
    }
    report.interfaces = interfaces;
    report
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn proc_files_give_addresses_and_masks() {
        let route =
            "Iface\tDestination\tGateway \tFlags\tRefCnt\tUse\tMetric\tMask\t\tMTU\tWindow\tIRTT\n\
                     wlp16s0\t00000000\t0101A8C0\t0003\t0\t0\t600\t00000000\t0\t0\t0\n\
                     wlp16s0\t0001A8C0\t00000000\t0001\t0\t0\t600\t00FFFFFF\t0\t0\t0\n";
        let trie = "Main:\n  +-- 0.0.0.0/0 3 0 5\n     |-- 0.0.0.0\n        /0 universe UNICAST\n\
                    \x20    +-- 127.0.0.0/8 2 0 2\n        |-- 127.0.0.1\n           /32 host LOCAL\n\
                    \x20    |-- 192.168.1.23\n        /32 host LOCAL\n\
                    \x20    |-- 192.168.1.255\n        /32 link BROADCAST\n";
        let found = parse_proc(trie, route);
        assert_eq!(
            found,
            [Interface {
                name: "wlp16s0".to_owned(),
                addr: Ipv4Addr::new(192, 168, 1, 23),
                netmask: Some(Ipv4Addr::new(255, 255, 255, 0)),
            }]
        );
        assert_eq!(found[0].broadcast(), Some(Ipv4Addr::new(192, 168, 1, 255)));
    }

    #[test]
    fn ipconfig_gives_addresses_and_masks() {
        let text = "\r\nWindows IP Configuration\r\n\r\n\r\nEthernet adapter Ethernet:\r\n\r\n\
                    \x20  Connection-specific DNS Suffix  . : lan\r\n\
                    \x20  IPv4 Address. . . . . . . . . . . : 10.0.0.7(Preferred)\r\n\
                    \x20  Subnet Mask . . . . . . . . . . . : 255.255.0.0\r\n\
                    \x20  Default Gateway . . . . . . . . . : 10.0.0.1\r\n";
        let found = parse_ipconfig(text);
        assert_eq!(found.len(), 1);
        assert_eq!(found[0].name, "Ethernet adapter Ethernet");
        assert_eq!(found[0].addr, Ipv4Addr::new(10, 0, 0, 7));
        assert_eq!(found[0].broadcast(), Some(Ipv4Addr::new(10, 0, 255, 255)));
        // Wine's: no `:` after the adapter, no mask.
        let wine = "Ethernet adapter wlp16s0\r\n\r\n\
                    \x20   IPv6 address. . . . . . . . . . . : fe80::a067%4\r\n\
                    \x20   IPv4 address. . . . . . . . . . . : 192.168.1.15\r\n\
                    \x20   Default gateway . . . . . . . . . : fe80::e2c2\r\n\
                    \x20                                       192.168.1.1\r\n\r\n\
                    Ethernet adapter lo\r\n\r\n\
                    \x20   IPv4 address. . . . . . . . . . . : 127.0.0.1\r\n";
        let found = parse_ipconfig(wine);
        assert_eq!(
            found,
            [Interface {
                name: "Ethernet adapter wlp16s0".to_owned(),
                addr: Ipv4Addr::new(192, 168, 1, 15),
                netmask: None,
            }]
        );
    }

    #[test]
    fn the_hint_names_both_ports() {
        let hint = firewall_hint(8086, 8088).join("\n");
        assert!(
            hint.contains("UDP 8086 (the lobby) and UDP 8088 (the game)"),
            "{hint}"
        );
        if cfg!(windows) {
            assert!(hint.contains("Private networks"), "{hint}");
        }
    }
}
