//! The UDP transport, retail `Transport.cpp` over `udp.cpp`.
//!
//! A packet on the wire is a [`TransportMessageHeader`] (CRC then magic,
//! packed, little-endian as x86 lays them out) followed by up to
//! [`MAX_PACKET_SIZE`] payload bytes, all passed through retail's word-XOR
//! "encryption". Outgoing packets wait in a fixed table of [`MAX_MESSAGES`]
//! slots until [`Transport::update`] sends them; incoming packets that pass
//! the CRC and magic check land in a second table that the caller drains
//! with [`Transport::take_incoming`].
//!
//! Addresses are IPv4 `u32`s in host order (`ntohl` of `sin_addr`), ports
//! are host-order `u16`s, as retail keeps them.
//!
//! Deviations from retail:
//! - the debug-only latency and packet-loss simulation
//!   (`m_delayedInBuffer`, `m_useLatency`, `m_usePacketLoss`) is not ported;
//! - `timeGetTime` is replaced by milliseconds since [`Transport::new`],
//!   which only drives the statistics window;
//! - Winsock start-up has no equivalent.

use std::io;
use std::net::{Ipv4Addr, SocketAddr, SocketAddrV4, UdpSocket};
use std::time::{Duration, Instant};

use crate::crc::Crc;

/// `MAX_PACKET_SIZE`: the largest payload `Transport::queueSend` accepts.
/// Retail sizes it as 512 minus 36 bytes of UDP and IP headers; the six
/// transport-header bytes come on top, so a full datagram is 482 bytes.
pub const MAX_PACKET_SIZE: usize = 476;
/// `MAX_MESSAGE_LEN`: the receive buffer size (header included, as
/// `Transport::doRecv` reads at most this many bytes into a
/// `TransportMessage`).
pub const MAX_MESSAGE_LEN: usize = 1024;
/// `MAX_MESSAGES`: slots in each of the in and out tables.
pub const MAX_MESSAGES: usize = 128;
/// `MAX_TRANSPORT_STATISTICS_SECONDS`.
pub const MAX_TRANSPORT_STATISTICS_SECONDS: usize = 30;
/// `GENERALS_MAGIC_NUMBER`.
pub const GENERALS_MAGIC_NUMBER: u16 = 0xF00D;
/// `sizeof(TransportMessageHeader)` (packed: `UnsignedInt crc`,
/// `UnsignedShort magic`).
pub const TRANSPORT_HEADER_SIZE: usize = 6;
/// `NETWORK_BASE_PORT_NUMBER`: the default game port.
pub const NETWORK_BASE_PORT_NUMBER: u16 = 8088;

/// `TransportMessageHeader`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TransportMessageHeader {
    pub crc: u32,
    pub magic: u16,
}

/// One received packet's payload and its sender (`TransportMessage` minus
/// the header, which has already been checked).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TransportMessage {
    pub data: Vec<u8>,
    /// Sender IPv4 address in host order.
    pub addr: u32,
    /// Sender port in host order.
    pub port: u16,
}

/// `encryptBuf`: XORs each whole little-endian word with a mask that starts
/// at `0xFADE` and grows by `0x321`, then stores it byte-swapped (`htonl`).
/// Trailing bytes past the last whole word stay in the clear, as in retail.
pub fn encrypt_buf(buf: &mut [u8]) {
    let mut mask: u32 = 0x0000_FADE;
    for word in buf.as_chunks_mut::<4>().0 {
        let value = u32::from_le_bytes([word[0], word[1], word[2], word[3]]) ^ mask;
        word.copy_from_slice(&value.swap_bytes().to_le_bytes());
        mask = mask.wrapping_add(0x0000_0321);
    }
}

/// `decryptBuf`: the inverse of [`encrypt_buf`].
pub fn decrypt_buf(buf: &mut [u8]) {
    let mut mask: u32 = 0x0000_FADE;
    for word in buf.as_chunks_mut::<4>().0 {
        let value = u32::from_le_bytes([word[0], word[1], word[2], word[3]]).swap_bytes() ^ mask;
        word.copy_from_slice(&value.to_le_bytes());
        mask = mask.wrapping_add(0x0000_0321);
    }
}

/// The CRC `Transport::queueSend` and `Transport::isGeneralsPacket` compute:
/// over the magic number and the payload (`length + sizeof(header) -
/// sizeof(UnsignedInt)` bytes from `&header.magic`).
fn packet_crc(magic_and_data: &[u8]) -> u32 {
    let mut crc = Crc::new();
    crc.compute(magic_and_data);
    crc.get()
}

/// Builds the wire bytes `Transport::queueSend` would send for `data`:
/// header, payload, CRC, encryption. Returns `None` when retail would refuse
/// the payload (`len < 1 || len > MAX_PACKET_SIZE`).
pub fn encode_packet(data: &[u8]) -> Option<Vec<u8>> {
    if data.is_empty() || data.len() > MAX_PACKET_SIZE {
        return None;
    }
    let mut buf = Vec::with_capacity(TRANSPORT_HEADER_SIZE + data.len());
    buf.extend_from_slice(&[0; 4]);
    buf.extend_from_slice(&GENERALS_MAGIC_NUMBER.to_le_bytes());
    buf.extend_from_slice(data);
    let crc = packet_crc(&buf[4..]);
    buf[..4].copy_from_slice(&crc.to_le_bytes());
    encrypt_buf(&mut buf);
    Some(buf)
}

/// The receive half of `Transport::doRecv` for one datagram: decrypts `buf`
/// in place and returns the payload when `isGeneralsPacket` accepts it.
pub fn decode_packet(buf: &mut [u8]) -> Option<&[u8]> {
    decrypt_buf(buf);
    if buf.len() <= TRANSPORT_HEADER_SIZE || !is_generals_packet(buf) {
        return None;
    }
    Some(&buf[TRANSPORT_HEADER_SIZE..])
}

/// `Transport::isGeneralsPacket` on a decrypted packet (header included).
fn is_generals_packet(buf: &[u8]) -> bool {
    let length = buf.len() as isize - TRANSPORT_HEADER_SIZE as isize;
    if length < 0 || length > MAX_MESSAGE_LEN as isize {
        return false;
    }
    let header = TransportMessageHeader {
        crc: u32::from_le_bytes([buf[0], buf[1], buf[2], buf[3]]),
        magic: u16::from_le_bytes([buf[4], buf[5]]),
    };
    if packet_crc(&buf[4..]) != header.crc {
        return false;
    }
    header.magic == GENERALS_MAGIC_NUMBER
}

/// A queued outgoing packet, already encrypted.
#[derive(Debug, Clone)]
struct OutMessage {
    /// Header and payload as they go on the wire.
    wire: Vec<u8>,
    addr: u32,
    port: u16,
}

/// `Transport`.
#[derive(Debug)]
pub struct Transport {
    /// `m_outBuffer`: `None` is a slot with `length == 0`.
    out_buffer: Vec<Option<OutMessage>>,
    /// `m_inBuffer`.
    in_buffer: Vec<Option<TransportMessage>>,
    /// `m_port`: the port passed to the last successful `init`.
    pub port: u16,
    /// `m_udpsock`.
    socket: Option<UdpSocket>,
    incoming_bytes: [u32; MAX_TRANSPORT_STATISTICS_SECONDS],
    unknown_bytes: [u32; MAX_TRANSPORT_STATISTICS_SECONDS],
    outgoing_bytes: [u32; MAX_TRANSPORT_STATISTICS_SECONDS],
    incoming_packets: [u32; MAX_TRANSPORT_STATISTICS_SECONDS],
    unknown_packets: [u32; MAX_TRANSPORT_STATISTICS_SECONDS],
    outgoing_packets: [u32; MAX_TRANSPORT_STATISTICS_SECONDS],
    statistics_slot: usize,
    last_second: u32,
    epoch: Instant,
    /// Not in retail: every counter since construction ([`Transport::totals`]).
    totals: TransportTotals,
}

/// Not in retail: a transport's packets and bytes since it was made, for
/// soak measurements. Bytes are whole datagrams as sent or received.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct TransportTotals {
    pub incoming_packets: u64,
    pub incoming_bytes: u64,
    pub outgoing_packets: u64,
    pub outgoing_bytes: u64,
}

impl Default for Transport {
    fn default() -> Self {
        Self::new()
    }
}

impl Transport {
    /// `Transport::Transport`: no socket yet.
    pub fn new() -> Self {
        Self {
            out_buffer: vec![None; MAX_MESSAGES],
            in_buffer: vec![None; MAX_MESSAGES],
            port: 0,
            socket: None,
            incoming_bytes: [0; MAX_TRANSPORT_STATISTICS_SECONDS],
            unknown_bytes: [0; MAX_TRANSPORT_STATISTICS_SECONDS],
            outgoing_bytes: [0; MAX_TRANSPORT_STATISTICS_SECONDS],
            incoming_packets: [0; MAX_TRANSPORT_STATISTICS_SECONDS],
            unknown_packets: [0; MAX_TRANSPORT_STATISTICS_SECONDS],
            outgoing_packets: [0; MAX_TRANSPORT_STATISTICS_SECONDS],
            statistics_slot: 0,
            last_second: 0,
            epoch: Instant::now(),
            totals: TransportTotals::default(),
        }
    }

    /// `timeGetTime` stand-in: wrapping milliseconds since construction.
    fn now_ms(&self) -> u32 {
        self.epoch.elapsed().as_millis() as u32
    }

    /// `Transport::init(UnsignedInt ip, UnsignedShort port)`: binds a
    /// non-blocking UDP socket to exactly `ip:port` (`ip` 0 is
    /// `INADDR_ANY`, port 0 picks one), retrying for up to a second as
    /// retail does, then clears both tables and the statistics.
    pub fn init(&mut self, ip: u32, port: u16) -> io::Result<()> {
        self.socket = None;
        let addr = SocketAddrV4::new(Ipv4Addr::from(ip), port);
        let start = Instant::now();
        let socket = loop {
            match UdpSocket::bind(addr) {
                Ok(socket) => break socket,
                Err(error) => {
                    if start.elapsed() >= Duration::from_millis(1000) {
                        return Err(error);
                    }
                    std::thread::sleep(Duration::from_millis(10));
                }
            }
        };
        // `UDP::Bind` only prints a warning when this fails.
        let _ = socket.set_nonblocking(true);
        self.socket = Some(socket);

        self.out_buffer.fill(None);
        self.in_buffer.fill(None);
        self.incoming_bytes = [0; MAX_TRANSPORT_STATISTICS_SECONDS];
        self.outgoing_bytes = [0; MAX_TRANSPORT_STATISTICS_SECONDS];
        self.unknown_bytes = [0; MAX_TRANSPORT_STATISTICS_SECONDS];
        self.incoming_packets = [0; MAX_TRANSPORT_STATISTICS_SECONDS];
        self.outgoing_packets = [0; MAX_TRANSPORT_STATISTICS_SECONDS];
        self.unknown_packets = [0; MAX_TRANSPORT_STATISTICS_SECONDS];
        self.statistics_slot = 0;
        self.last_second = self.now_ms();
        self.port = port;
        Ok(())
    }

    /// `Transport::reset`: closes the socket. Retail leaves the tables as
    /// they are until the next `init`.
    pub fn reset(&mut self) {
        self.socket = None;
    }

    /// `Transport::allowBroadcasts` (`SO_BROADCAST`). Retail's LAN lobby
    /// turns this on after `init`; the game transport leaves it off.
    pub fn allow_broadcasts(&mut self, allow: bool) -> bool {
        match &self.socket {
            Some(socket) => socket.set_broadcast(allow).is_ok(),
            None => false,
        }
    }

    /// The bound socket's local port, or `None` without a socket.
    pub fn local_port(&self) -> Option<u16> {
        self.socket
            .as_ref()
            .and_then(|socket| socket.local_addr().ok())
            .map(|addr| addr.port())
    }

    /// Whether `init` has bound a socket (`m_udpsock != NULL`).
    pub fn is_initialized(&self) -> bool {
        self.socket.is_some()
    }

    /// `Transport::update`: `doRecv` then `doSend`.
    ///
    /// Retail returns FALSE only when a half fails and `UDP::GetStatus` is
    /// `ADDRNOTAVAIL` (-7). On Windows `GetStatus` passes unmapped WSA codes
    /// through unchanged, so `WSAEADDRNOTAVAIL` (10049) never equals -7 and
    /// retail's `update` always returns TRUE. This keeps that result.
    pub fn update(&mut self) -> bool {
        let _ = self.do_recv();
        let _ = self.do_send();
        true
    }

    /// `Transport::doSend`: rolls the statistics window every second, then
    /// sends every queued slot in index order. A slot whose write fails
    /// stays queued for the next call, and the call returns false.
    pub fn do_send(&mut self) -> bool {
        let Some(socket) = &self.socket else {
            return false;
        };
        let mut retval = true;

        let now = self.now_ms();
        if self.last_second.wrapping_add(1000) < now {
            self.last_second = now;
            self.statistics_slot = (self.statistics_slot + 1) % MAX_TRANSPORT_STATISTICS_SECONDS;
            let slot = self.statistics_slot;
            self.outgoing_packets[slot] = 0;
            self.outgoing_bytes[slot] = 0;
            self.incoming_packets[slot] = 0;
            self.incoming_bytes[slot] = 0;
            self.unknown_packets[slot] = 0;
            self.unknown_bytes[slot] = 0;
        }

        for entry in &mut self.out_buffer {
            let Some(message) = entry else {
                continue;
            };
            // `UDP::Write` refuses address 0 or port 0 without sending.
            let sent = if message.addr == 0 || message.port == 0 {
                0
            } else {
                let to = SocketAddrV4::new(Ipv4Addr::from(message.addr), message.port);
                socket.send_to(&message.wire, to).unwrap_or(0)
            };
            if sent > 0 {
                let slot = self.statistics_slot;
                self.outgoing_packets[slot] = self.outgoing_packets[slot].wrapping_add(1);
                self.outgoing_bytes[slot] =
                    self.outgoing_bytes[slot].wrapping_add(message.wire.len() as u32);
                self.totals.outgoing_packets += 1;
                self.totals.outgoing_bytes += message.wire.len() as u64;
                *entry = None;
            } else {
                retval = false;
            }
        }
        retval
    }

    /// `Transport::doRecv`: reads every waiting datagram (at most
    /// [`MAX_MESSAGE_LEN`] bytes each), decrypts and checks it, and stores
    /// accepted payloads in the first free in-table slot. With every slot
    /// full the packet is lost, as in retail. Returns false after a socket
    /// error other than would-block.
    pub fn do_recv(&mut self) -> bool {
        let Some(socket) = &self.socket else {
            return false;
        };
        let mut buf = [0u8; MAX_MESSAGE_LEN];
        let mut retval = true;
        loop {
            let (len, from) = match socket.recv_from(&mut buf) {
                Ok((len, from)) => (len, from),
                Err(error) if error.kind() == io::ErrorKind::WouldBlock => break,
                Err(error) if error.kind() == io::ErrorKind::Interrupted => continue,
                Err(_) => {
                    retval = false;
                    break;
                }
            };
            // `recvfrom` returning 0 ends retail's loop too.
            if len == 0 {
                break;
            }
            let slot = self.statistics_slot;
            let packet = &mut buf[..len];
            let Some(payload) = decode_packet(packet) else {
                self.unknown_packets[slot] = self.unknown_packets[slot].wrapping_add(1);
                self.unknown_bytes[slot] = self.unknown_bytes[slot].wrapping_add(len as u32);
                continue;
            };
            self.incoming_packets[slot] = self.incoming_packets[slot].wrapping_add(1);
            self.incoming_bytes[slot] = self.incoming_bytes[slot].wrapping_add(len as u32);
            self.totals.incoming_packets += 1;
            self.totals.incoming_bytes += len as u64;

            let (addr, port) = match from {
                SocketAddr::V4(v4) => (u32::from(*v4.ip()), v4.port()),
                SocketAddr::V6(v6) => (
                    v6.ip().to_ipv4_mapped().map(u32::from).unwrap_or(0),
                    v6.port(),
                ),
            };
            if let Some(free) = self.in_buffer.iter_mut().find(|entry| entry.is_none()) {
                *free = Some(TransportMessage {
                    data: payload.to_vec(),
                    addr,
                    port,
                });
            }
        }
        retval
    }

    /// `Transport::queueSend`: copies `data` into the first free out slot
    /// with the magic number and CRC, encrypted. False when `data` is empty,
    /// longer than [`MAX_PACKET_SIZE`], or every slot is taken.
    pub fn queue_send(&mut self, addr: u32, port: u16, data: &[u8]) -> bool {
        if data.is_empty() || data.len() > MAX_PACKET_SIZE {
            return false;
        }
        let Some(free) = self.out_buffer.iter_mut().find(|entry| entry.is_none()) else {
            return false;
        };
        let Some(wire) = encode_packet(data) else {
            return false;
        };
        *free = Some(OutMessage { wire, addr, port });
        true
    }

    /// Drains the in table in slot order, the order retail's consumers
    /// (`ConnectionManager::doRelay`, `LANAPI::update`) walk `m_inBuffer`
    /// and clear each `length`.
    pub fn take_incoming(&mut self) -> Vec<TransportMessage> {
        self.in_buffer
            .iter_mut()
            .filter_map(|entry| entry.take())
            .collect()
    }

    /// Number of packets still waiting in the out table.
    pub fn pending_sends(&self) -> usize {
        self.out_buffer
            .iter()
            .filter(|entry| entry.is_some())
            .count()
    }

    /// The shared average of `Transport::get*PerSecond`: sums every slot but
    /// the current one in `Real` and divides by 29.
    fn per_second(&self, values: &[u32; MAX_TRANSPORT_STATISTICS_SECONDS]) -> f32 {
        let mut val: f32 = 0.0;
        for (i, &value) in values.iter().enumerate() {
            if i != self.statistics_slot {
                val += value as f32;
            }
        }
        val / (MAX_TRANSPORT_STATISTICS_SECONDS as f32 - 1.0)
    }

    /// `Transport::getIncomingBytesPerSecond`.
    pub fn incoming_bytes_per_second(&self) -> f32 {
        self.per_second(&self.incoming_bytes)
    }

    /// `Transport::getIncomingPacketsPerSecond`.
    pub fn incoming_packets_per_second(&self) -> f32 {
        self.per_second(&self.incoming_packets)
    }

    /// `Transport::getOutgoingBytesPerSecond`.
    pub fn outgoing_bytes_per_second(&self) -> f32 {
        self.per_second(&self.outgoing_bytes)
    }

    /// `Transport::getOutgoingPacketsPerSecond`.
    pub fn outgoing_packets_per_second(&self) -> f32 {
        self.per_second(&self.outgoing_packets)
    }

    /// `Transport::getUnknownBytesPerSecond`.
    pub fn unknown_bytes_per_second(&self) -> f32 {
        self.per_second(&self.unknown_bytes)
    }

    /// `Transport::getUnknownPacketsPerSecond`.
    pub fn unknown_packets_per_second(&self) -> f32 {
        self.per_second(&self.unknown_packets)
    }

    /// Not in retail: every packet and byte since construction.
    pub fn totals(&self) -> TransportTotals {
        self.totals
    }

    /// The current statistics second's raw counters, `(incoming packets,
    /// incoming bytes, outgoing packets, outgoing bytes, unknown packets,
    /// unknown bytes)`, for tests and diagnostics.
    pub fn current_statistics(&self) -> (u32, u32, u32, u32, u32, u32) {
        let slot = self.statistics_slot;
        (
            self.incoming_packets[slot],
            self.incoming_bytes[slot],
            self.outgoing_packets[slot],
            self.outgoing_bytes[slot],
            self.unknown_packets[slot],
            self.unknown_bytes[slot],
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn encryption_round_trips_and_leaves_tail_bytes() {
        let original: Vec<u8> = (0u8..11).collect();
        let mut buf = original.clone();
        encrypt_buf(&mut buf);
        assert_eq!(&buf[8..], &original[8..]);
        // First word: LE 0x03020100 ^ 0xFADE = 0x0302FBDE, stored as BE.
        assert_eq!(&buf[..4], &[0x03, 0x02, 0xFB, 0xDE]);
        // Second word: LE 0x07060504 ^ (0xFADE + 0x321 = 0xFDFF) = 0x0706F8FB.
        assert_eq!(&buf[4..8], &[0x07, 0x06, 0xF8, 0xFB]);
        decrypt_buf(&mut buf);
        assert_eq!(buf, original);
    }

    #[test]
    fn encode_packet_golden_bytes() {
        // Derived by hand from Transport::queueSend: CRC over 0D F0 41 is
        // ((0x0D*2 + 0xF0)*2 + 0x41) = 0x255; header 0x00000255 LE, magic 0D F0.
        let wire = encode_packet(b"A").unwrap();
        let mut plain = wire.clone();
        decrypt_buf(&mut plain);
        assert_eq!(plain, vec![0x55, 0x02, 0x00, 0x00, 0x0D, 0xF0, 0x41]);
        // Word 0: 0x00000255 ^ 0xFADE = 0x0000F88B -> BE bytes; tail clear.
        assert_eq!(wire, vec![0x00, 0x00, 0xF8, 0x8B, 0x0D, 0xF0, 0x41]);
        let mut wire = wire;
        assert_eq!(decode_packet(&mut wire), Some(&b"A"[..]));
    }

    #[test]
    fn rejects_bad_sizes_and_crcs() {
        assert!(encode_packet(&[]).is_none());
        assert!(encode_packet(&[0; MAX_PACKET_SIZE + 1]).is_none());
        assert!(encode_packet(&[0; MAX_PACKET_SIZE]).is_some());
        let mut wire = encode_packet(b"hello").unwrap();
        let last = wire.len() - 1;
        wire[last] ^= 1;
        assert_eq!(decode_packet(&mut wire), None);
        let mut short = vec![0u8; TRANSPORT_HEADER_SIZE];
        assert_eq!(decode_packet(&mut short), None);
    }
}
