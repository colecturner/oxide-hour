//! Lobby ports for same-machine LAN tests.
//!
//! The lobbies of one test share a port (they find each other by
//! broadcasting to it), so they cannot bind port 0. Each test file gets its
//! own block below 32768, clear of Linux's ephemeral range (32768-60999):
//! an outgoing socket elsewhere on the machine can then never hold a test's
//! port. Within its block a file's start depends on the process id, so two
//! runs of the same binary (debug and release, or two worktrees) seldom
//! meet, and a port some other socket already holds is skipped.

#![allow(dead_code)]

use std::net::{Ipv4Addr, UdpSocket};

/// A file's block of lobby ports: `[base, base + 2000)`.
pub const SPAN: u16 = 2000;

/// The port for `offset` (a test's own number within its file) in the block
/// starting at `base`. Offsets map to distinct ports `stride` apart.
pub fn pick(base: u16, offset: u16, stride: u16) -> u16 {
    assert!(
        base >= 1024 && base + SPAN <= 32768,
        "block {base} not below the ephemeral range"
    );
    let start = (std::process::id() % u32::from(SPAN)) as u16;
    for attempt in 0..64u16 {
        let port = base + (start + offset * stride + attempt * 211) % SPAN;
        if free(port) {
            return port;
        }
    }
    panic!("no free lobby port in {base}..{}", base + SPAN);
}

/// No socket holds `port` on any address: a wildcard bind succeeds only
/// then.
fn free(port: u16) -> bool {
    UdpSocket::bind((Ipv4Addr::UNSPECIFIED, port)).is_ok()
}
