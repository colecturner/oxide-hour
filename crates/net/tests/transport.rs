//! Loopback tests for `Transport`: two sockets on one machine exchange
//! packets through the real UDP stack.

use std::net::Ipv4Addr;
use std::time::{Duration, Instant};

use oxide_hour_net::transport::{Transport, TransportMessage, MAX_PACKET_SIZE};

fn loopback(last: u8) -> u32 {
    u32::from(Ipv4Addr::new(127, 0, 0, last))
}

/// Pumps `receiver` until it has `count` messages or a second passes.
fn receive(receiver: &mut Transport, count: usize) -> Vec<TransportMessage> {
    let start = Instant::now();
    let mut got = Vec::new();
    while got.len() < count && start.elapsed() < Duration::from_secs(1) {
        receiver.update();
        got.extend(receiver.take_incoming());
        std::thread::sleep(Duration::from_millis(1));
    }
    got
}

#[test]
fn two_transports_exchange_packets_on_127_0_0_1() {
    let mut a = Transport::new();
    let mut b = Transport::new();
    a.init(loopback(1), 0).unwrap();
    b.init(loopback(1), 0).unwrap();
    let a_port = a.local_port().unwrap();
    let b_port = b.local_port().unwrap();
    assert_ne!(a_port, b_port);

    assert!(a.queue_send(loopback(1), b_port, b"first"));
    assert!(a.queue_send(loopback(1), b_port, &[7; MAX_PACKET_SIZE]));
    assert!(!a.queue_send(loopback(1), b_port, &[7; MAX_PACKET_SIZE + 1]));
    assert!(!a.queue_send(loopback(1), b_port, &[]));
    assert!(a.update());
    assert_eq!(a.pending_sends(), 0);

    let got = receive(&mut b, 2);
    assert_eq!(got.len(), 2);
    assert_eq!(got[0].data, b"first");
    assert_eq!(got[0].addr, loopback(1));
    assert_eq!(got[0].port, a_port);
    assert_eq!(got[1].data, vec![7; MAX_PACKET_SIZE]);

    // Stats count the six header bytes.
    let (in_packets, in_bytes, ..) = b.current_statistics();
    assert_eq!(in_packets, 2);
    assert_eq!(in_bytes, (5 + 6 + MAX_PACKET_SIZE + 6) as u32);

    // And back the other way.
    assert!(b.queue_send(loopback(1), a_port, b"reply"));
    b.update();
    let got = receive(&mut a, 1);
    assert_eq!(got[0].data, b"reply");
    assert_eq!(got[0].port, b_port);
}

#[test]
fn foreign_datagrams_are_counted_unknown() {
    let mut b = Transport::new();
    b.init(loopback(1), 0).unwrap();
    let port = b.local_port().unwrap();
    let raw = std::net::UdpSocket::bind("127.0.0.1:0").unwrap();
    raw.send_to(b"not a generals packet", ("127.0.0.1", port))
        .unwrap();
    let start = Instant::now();
    while b.current_statistics().4 == 0 && start.elapsed() < Duration::from_secs(1) {
        b.update();
        std::thread::sleep(Duration::from_millis(1));
    }
    assert!(b.take_incoming().is_empty());
    let (.., unknown_packets, unknown_bytes) = b.current_statistics();
    assert_eq!(unknown_packets, 1);
    assert_eq!(unknown_bytes, 21);
}

#[test]
fn distinct_loopback_addresses_share_one_port() {
    // Linux routes all of 127/8 to lo; other systems may not, so skip there.
    let mut a = Transport::new();
    if a.init(loopback(2), 0).is_err() {
        return;
    }
    let port = a.local_port().unwrap();
    let mut b = Transport::new();
    if b.init(loopback(3), port).is_err() {
        return;
    }
    assert_eq!(b.local_port(), Some(port));
    assert!(a.queue_send(loopback(3), port, b"same port"));
    a.update();
    let got = receive(&mut b, 1);
    assert_eq!(got.len(), 1);
    assert_eq!(got[0].addr, loopback(2));
    assert_eq!(got[0].port, port);
}

#[test]
fn rebinding_a_taken_address_fails() {
    let mut a = Transport::new();
    a.init(loopback(1), 0).unwrap();
    let port = a.local_port().unwrap();
    let mut b = Transport::new();
    assert!(b.init(loopback(1), port).is_err());
    assert_eq!(b.local_port(), None);
}
