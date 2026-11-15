//! Mid-game rejoin: a player whose process died (or who relaunched after a
//! network loss) comes back into the same game. Not in retail.
//!
//! ## Design
//!
//! - **The survivor holds the game.** When a peer stops sending, retail's
//!   `DisconnectManager` freezes everyone on the frame whose commands are
//!   missing, shows the disconnect screen, and only drops the player after
//!   `NetworkPlayerTimeoutTime` (60 s). That frozen frame is the rejoin
//!   point. A peer whose network merely drops for less than that needs
//!   nothing new: its process still holds the game and retail's resends
//!   carry on once the link is back.
//! - **The rejoiner asks over TCP** on the survivor's game address (the
//!   game port's UDP stays pure retail traffic): a [`RejoinRequest`] with
//!   the game id (the lobby's seed), its slot and its build checksums
//!   (`exe_crc`, `ini_crc`, as the lobby's join request carries them).
//! - **The survivor answers** with [`RejoinAccept`]: the rejoin point
//!   ([`RejoinPoint`]: the frozen frame, its run-ahead and frame rate),
//!   every command executed before it (frame by frame, from frame 0), and
//!   the execution frames of the logic CRCs in flight past it. At the same
//!   time ([`Network::begin_rejoin`](crate::network::Network::begin_rejoin))
//!   it forgets whatever the dead process had sent for the frozen frame
//!   and later, so nobody can execute those frames until the new process
//!   supplies them.
//! - **The rejoiner re-simulates** frames 0 to the rejoin point from the
//!   log as fast as it can, without the network, then enters lockstep at
//!   the rejoin point ([`Network::resume_at`](crate::network::Network::resume_at)),
//!   resends the CRCs in flight (their values are its own re-simulated
//!   ones, their frames the ones the survivor listed, which are the frames
//!   the dead process used, because every peer derives execution frames
//!   from the same run-ahead history), and sends [`RejoinMessage::Ready`].
//! - **The survivor resends** its commands and counts from the rejoin
//!   frame on ([`Network::finish_rejoin`](crate::network::Network::finish_rejoin)),
//!   and both continue. Orders the dead process had issued for frames past
//!   the rejoin point are lost, as its player would expect.
//!
//! While a rejoin is in progress the survivor keeps the rejoiner's
//! disconnect timeout from running out, so re-simulating a long game does
//! not get it kicked.
//!
//! Limits: one rejoin at a time; the command log is every executed
//! command, so it grows with the game (a few hundred kilobytes for an hour
//! of play); with more than two humans the survivor that answers must be
//! the one the rejoiner reaches first.
//!
//! ## Wire
//!
//! Every message is a little-endian `u32` length, then that many bytes:
//! the magic `IDRJ`, a `u16` version, a `u8` kind, then the body.

use std::io::{self, Read, Write};
use std::net::{Ipv4Addr, SocketAddr, SocketAddrV4, TcpListener, TcpStream};
use std::time::Duration;

use iron_dunes_formats::replay::ReplayArgument;

use crate::command::GameMessage;
use crate::network::RejoinPoint;

/// The first bytes of every rejoin message.
pub const REJOIN_MAGIC: [u8; 4] = *b"IDRJ";
/// The protocol version.
pub const REJOIN_VERSION: u16 = 1;
/// The largest message accepted (a long game's command log fits).
pub const MAX_REJOIN_MESSAGE: usize = 64 << 20;

/// What a returning player asks for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RejoinRequest {
    /// The game's id: the lobby's seed.
    pub game_id: i32,
    /// The slot the player had.
    pub slot: u8,
    pub exe_crc: u32,
    pub ini_crc: u32,
}

/// Everything a rejoiner needs to catch up.
#[derive(Debug, Clone, PartialEq)]
pub struct RejoinAccept {
    pub point: RejoinPoint,
    /// Every command executed before `point.frame`, in execution order:
    /// (frame, message with its player index).
    pub log: Vec<(u32, GameMessage)>,
    /// `(crc_frame, execution_frame)` for each logic CRC computed on
    /// `crc_frame` whose message executes on or after `point.frame`.
    pub crc_sends: Vec<(u32, u32)>,
}

/// Why a rejoin was refused.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(u8)]
pub enum RejoinDeny {
    /// Not this game.
    WrongGame = 1,
    /// The build checksums differ.
    CrcMismatch = 2,
    /// The slot is not a player who can rejoin (or one is already
    /// rejoining).
    BadSlot = 3,
    /// Something else.
    Other = 4,
}

impl RejoinDeny {
    fn from_u8(value: u8) -> Self {
        match value {
            1 => Self::WrongGame,
            2 => Self::CrcMismatch,
            3 => Self::BadSlot,
            _ => Self::Other,
        }
    }
}

/// A rejoin protocol message.
#[derive(Debug, Clone, PartialEq)]
pub enum RejoinMessage {
    Request(RejoinRequest),
    Accept(RejoinAccept),
    Deny(RejoinDeny),
    /// The rejoiner has caught up and is in lockstep.
    Ready,
}

const KIND_REQUEST: u8 = 1;
const KIND_ACCEPT: u8 = 2;
const KIND_DENY: u8 = 3;
const KIND_READY: u8 = 4;

fn put_u32(out: &mut Vec<u8>, value: u32) {
    out.extend_from_slice(&value.to_le_bytes());
}

fn put_argument(out: &mut Vec<u8>, argument: &ReplayArgument) {
    let words: Vec<u32> = match *argument {
        ReplayArgument::Integer(v) => vec![0, v as u32],
        ReplayArgument::Real(v) => vec![1, v.to_bits()],
        ReplayArgument::Boolean(v) => vec![2, u32::from(v)],
        ReplayArgument::ObjectId(v) => vec![3, v as u32],
        ReplayArgument::DrawableId(v) => vec![4, v as u32],
        ReplayArgument::TeamId(v) => vec![5, v],
        ReplayArgument::Location { x, y, z } => vec![6, x.to_bits(), y.to_bits(), z.to_bits()],
        ReplayArgument::Pixel { x, y } => vec![7, x as u32, y as u32],
        ReplayArgument::PixelRegion {
            lo_x,
            lo_y,
            hi_x,
            hi_y,
        } => vec![8, lo_x as u32, lo_y as u32, hi_x as u32, hi_y as u32],
        ReplayArgument::Timestamp(v) => vec![9, v],
        ReplayArgument::WideChar(v) => vec![10, u32::from(v)],
    };
    out.push(words[0] as u8);
    for word in &words[1..] {
        put_u32(out, *word);
    }
}

struct Cursor<'a> {
    data: &'a [u8],
    at: usize,
}

impl<'a> Cursor<'a> {
    fn bytes(&mut self, n: usize) -> io::Result<&'a [u8]> {
        let end = self.at.checked_add(n).filter(|&e| e <= self.data.len());
        let end = end.ok_or_else(|| invalid("truncated rejoin message"))?;
        let out = &self.data[self.at..end];
        self.at = end;
        Ok(out)
    }
    fn u8(&mut self) -> io::Result<u8> {
        Ok(self.bytes(1)?[0])
    }
    fn u16(&mut self) -> io::Result<u16> {
        let b = self.bytes(2)?;
        Ok(u16::from_le_bytes([b[0], b[1]]))
    }
    fn u32(&mut self) -> io::Result<u32> {
        let b = self.bytes(4)?;
        Ok(u32::from_le_bytes([b[0], b[1], b[2], b[3]]))
    }
    fn i32(&mut self) -> io::Result<i32> {
        Ok(self.u32()? as i32)
    }
    fn f32(&mut self) -> io::Result<f32> {
        Ok(f32::from_bits(self.u32()?))
    }
    fn argument(&mut self) -> io::Result<ReplayArgument> {
        Ok(match self.u8()? {
            0 => ReplayArgument::Integer(self.i32()?),
            1 => ReplayArgument::Real(self.f32()?),
            2 => ReplayArgument::Boolean(self.u32()? != 0),
            3 => ReplayArgument::ObjectId(self.i32()?),
            4 => ReplayArgument::DrawableId(self.i32()?),
            5 => ReplayArgument::TeamId(self.u32()?),
            6 => ReplayArgument::Location {
                x: self.f32()?,
                y: self.f32()?,
                z: self.f32()?,
            },
            7 => ReplayArgument::Pixel {
                x: self.i32()?,
                y: self.i32()?,
            },
            8 => ReplayArgument::PixelRegion {
                lo_x: self.i32()?,
                lo_y: self.i32()?,
                hi_x: self.i32()?,
                hi_y: self.i32()?,
            },
            9 => ReplayArgument::Timestamp(self.u32()?),
            10 => ReplayArgument::WideChar(self.u32()? as u16),
            other => return Err(invalid(&format!("bad argument tag {other}"))),
        })
    }
}

fn invalid(message: &str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, message.to_owned())
}

impl RejoinMessage {
    /// The payload (without the length prefix).
    pub fn encode(&self) -> Vec<u8> {
        let mut out = Vec::new();
        out.extend_from_slice(&REJOIN_MAGIC);
        out.extend_from_slice(&REJOIN_VERSION.to_le_bytes());
        match self {
            RejoinMessage::Request(r) => {
                out.push(KIND_REQUEST);
                put_u32(&mut out, r.game_id as u32);
                out.push(r.slot);
                put_u32(&mut out, r.exe_crc);
                put_u32(&mut out, r.ini_crc);
            }
            RejoinMessage::Accept(a) => {
                out.push(KIND_ACCEPT);
                put_u32(&mut out, a.point.frame);
                put_u32(&mut out, a.point.run_ahead);
                put_u32(&mut out, a.point.frame_rate);
                put_u32(&mut out, a.crc_sends.len() as u32);
                for &(crc_frame, exec) in &a.crc_sends {
                    put_u32(&mut out, crc_frame);
                    put_u32(&mut out, exec);
                }
                put_u32(&mut out, a.log.len() as u32);
                for (frame, message) in &a.log {
                    put_u32(&mut out, *frame);
                    put_u32(&mut out, message.message_type as u32);
                    put_u32(&mut out, message.player_index as u32);
                    put_u32(&mut out, message.arguments.len() as u32);
                    for argument in &message.arguments {
                        put_argument(&mut out, argument);
                    }
                }
            }
            RejoinMessage::Deny(reason) => {
                out.push(KIND_DENY);
                out.push(*reason as u8);
            }
            RejoinMessage::Ready => out.push(KIND_READY),
        }
        out
    }

    /// Parses a payload.
    pub fn decode(data: &[u8]) -> io::Result<RejoinMessage> {
        let mut c = Cursor { data, at: 0 };
        if c.bytes(4)? != REJOIN_MAGIC {
            return Err(invalid("not a rejoin message"));
        }
        if c.u16()? != REJOIN_VERSION {
            return Err(invalid("rejoin protocol version differs"));
        }
        Ok(match c.u8()? {
            KIND_REQUEST => RejoinMessage::Request(RejoinRequest {
                game_id: c.i32()?,
                slot: c.u8()?,
                exe_crc: c.u32()?,
                ini_crc: c.u32()?,
            }),
            KIND_ACCEPT => {
                let point = RejoinPoint {
                    frame: c.u32()?,
                    run_ahead: c.u32()?,
                    frame_rate: c.u32()?,
                };
                let count = c.u32()? as usize;
                let mut crc_sends = Vec::with_capacity(count.min(1024));
                for _ in 0..count {
                    crc_sends.push((c.u32()?, c.u32()?));
                }
                let count = c.u32()? as usize;
                let mut log = Vec::with_capacity(count.min(1 << 16));
                for _ in 0..count {
                    let frame = c.u32()?;
                    let mut message = GameMessage::new(c.i32()?);
                    message.player_index = c.i32()?;
                    let args = c.u32()? as usize;
                    for _ in 0..args {
                        message.arguments.push(c.argument()?);
                    }
                    log.push((frame, message));
                }
                RejoinMessage::Accept(RejoinAccept {
                    point,
                    log,
                    crc_sends,
                })
            }
            KIND_DENY => RejoinMessage::Deny(RejoinDeny::from_u8(c.u8()?)),
            KIND_READY => RejoinMessage::Ready,
            other => return Err(invalid(&format!("bad rejoin message kind {other}"))),
        })
    }
}

fn write_message(stream: &mut TcpStream, message: &RejoinMessage) -> io::Result<()> {
    let payload = message.encode();
    let mut framed = Vec::with_capacity(payload.len() + 4);
    framed.extend_from_slice(&(payload.len() as u32).to_le_bytes());
    framed.extend_from_slice(&payload);
    stream.write_all(&framed)?;
    stream.flush()
}

/// Takes one complete message off the front of `buf`, if there is one.
fn take_message(buf: &mut Vec<u8>) -> io::Result<Option<RejoinMessage>> {
    if buf.len() < 4 {
        return Ok(None);
    }
    let len = u32::from_le_bytes([buf[0], buf[1], buf[2], buf[3]]) as usize;
    if len > MAX_REJOIN_MESSAGE {
        return Err(invalid("rejoin message too long"));
    }
    if buf.len() < 4 + len {
        return Ok(None);
    }
    let message = RejoinMessage::decode(&buf[4..4 + len]);
    buf.drain(..4 + len);
    message.map(Some)
}

fn socket(ip: u32, port: u16) -> SocketAddr {
    SocketAddr::V4(SocketAddrV4::new(Ipv4Addr::from(ip), port))
}

/// The rejoiner's side: a blocking client.
pub struct RejoinClient {
    stream: TcpStream,
    buf: Vec<u8>,
}

impl RejoinClient {
    /// Connects to a survivor's game address.
    pub fn connect(ip: u32, port: u16, timeout: Duration) -> io::Result<RejoinClient> {
        let stream = TcpStream::connect_timeout(&socket(ip, port), timeout)?;
        stream.set_nodelay(true)?;
        Ok(RejoinClient {
            stream,
            buf: Vec::new(),
        })
    }

    /// Sends the request and waits up to `timeout` for the answer.
    pub fn request(
        &mut self,
        request: RejoinRequest,
        timeout: Duration,
    ) -> io::Result<Result<RejoinAccept, RejoinDeny>> {
        write_message(&mut self.stream, &RejoinMessage::Request(request))?;
        self.stream.set_read_timeout(Some(timeout))?;
        loop {
            if let Some(message) = take_message(&mut self.buf)? {
                return match message {
                    RejoinMessage::Accept(accept) => Ok(Ok(accept)),
                    RejoinMessage::Deny(reason) => Ok(Err(reason)),
                    _ => Err(invalid("unexpected rejoin answer")),
                };
            }
            let mut chunk = [0u8; 64 * 1024];
            let n = self.stream.read(&mut chunk)?;
            if n == 0 {
                return Err(io::Error::new(
                    io::ErrorKind::UnexpectedEof,
                    "the survivor closed the rejoin connection",
                ));
            }
            self.buf.extend_from_slice(&chunk[..n]);
        }
    }

    /// Tells the survivor we are in lockstep.
    pub fn ready(&mut self) -> io::Result<()> {
        write_message(&mut self.stream, &RejoinMessage::Ready)
    }
}

/// What a [`RejoinServer`] heard.
#[derive(Debug, Clone, PartialEq)]
pub enum RejoinServerEvent {
    /// A rejoin request on session `session`; answer with
    /// [`RejoinServer::accept`] or [`RejoinServer::deny`].
    Request {
        session: u32,
        request: RejoinRequest,
    },
    /// The session's rejoiner is in lockstep.
    Ready { session: u32 },
    /// The session closed (or broke) before it was ready.
    Closed { session: u32 },
}

struct Session {
    id: u32,
    stream: TcpStream,
    buf: Vec<u8>,
}

/// The survivor's side: a non-blocking listener the game loop polls.
pub struct RejoinServer {
    listener: TcpListener,
    sessions: Vec<Session>,
    next_id: u32,
}

impl RejoinServer {
    /// Listens on the game address (TCP; the UDP game socket is separate).
    pub fn bind(ip: u32, port: u16) -> io::Result<RejoinServer> {
        let listener = TcpListener::bind(socket(ip, port))?;
        listener.set_nonblocking(true)?;
        Ok(RejoinServer {
            listener,
            sessions: Vec::new(),
            next_id: 1,
        })
    }

    /// The bound port.
    pub fn local_port(&self) -> io::Result<u16> {
        Ok(self.listener.local_addr()?.port())
    }

    /// Accepts connections and reads what arrived, without blocking.
    pub fn poll(&mut self) -> Vec<RejoinServerEvent> {
        let mut events = Vec::new();
        while let Ok((stream, _)) = self.listener.accept() {
            if stream.set_nonblocking(true).is_ok() {
                let _ = stream.set_nodelay(true);
                self.sessions.push(Session {
                    id: self.next_id,
                    stream,
                    buf: Vec::new(),
                });
                self.next_id += 1;
            }
        }
        let mut index = 0;
        while index < self.sessions.len() {
            let session = &mut self.sessions[index];
            let mut closed = false;
            let mut chunk = [0u8; 4096];
            loop {
                match session.stream.read(&mut chunk) {
                    Ok(0) => {
                        closed = true;
                        break;
                    }
                    Ok(n) => session.buf.extend_from_slice(&chunk[..n]),
                    Err(e) if e.kind() == io::ErrorKind::WouldBlock => break,
                    Err(e) if e.kind() == io::ErrorKind::Interrupted => {}
                    Err(_) => {
                        closed = true;
                        break;
                    }
                }
            }
            loop {
                match take_message(&mut session.buf) {
                    Ok(Some(RejoinMessage::Request(request))) => {
                        events.push(RejoinServerEvent::Request {
                            session: session.id,
                            request,
                        });
                    }
                    Ok(Some(RejoinMessage::Ready)) => {
                        events.push(RejoinServerEvent::Ready {
                            session: session.id,
                        });
                    }
                    Ok(Some(_)) | Err(_) => {
                        closed = true;
                        break;
                    }
                    Ok(None) => break,
                }
            }
            if closed {
                events.push(RejoinServerEvent::Closed {
                    session: session.id,
                });
                self.sessions.remove(index);
            } else {
                index += 1;
            }
        }
        events
    }

    fn send(&mut self, session: u32, message: &RejoinMessage) -> io::Result<()> {
        let Some(s) = self.sessions.iter_mut().find(|s| s.id == session) else {
            return Err(io::Error::new(io::ErrorKind::NotFound, "no such session"));
        };
        // A large log: write it blocking, then go back to polling.
        s.stream.set_nonblocking(false)?;
        let result = write_message(&mut s.stream, message);
        s.stream.set_nonblocking(true)?;
        result
    }

    /// Answers a request with the catch-up state.
    pub fn accept(&mut self, session: u32, accept: RejoinAccept) -> io::Result<()> {
        self.send(session, &RejoinMessage::Accept(accept))
    }

    /// Refuses a request and closes the session.
    pub fn deny(&mut self, session: u32, reason: RejoinDeny) -> io::Result<()> {
        let result = self.send(session, &RejoinMessage::Deny(reason));
        self.sessions.retain(|s| s.id != session);
        result
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn messages_round_trip() {
        let mut order = GameMessage::new(1049);
        order.player_index = 3;
        order.arguments = vec![
            ReplayArgument::Integer(-5),
            ReplayArgument::Real(1.5),
            ReplayArgument::Boolean(true),
            ReplayArgument::ObjectId(77),
            ReplayArgument::DrawableId(78),
            ReplayArgument::TeamId(9),
            ReplayArgument::Location {
                x: 1.0,
                y: -2.0,
                z: 3.25,
            },
            ReplayArgument::Pixel { x: 4, y: 5 },
            ReplayArgument::PixelRegion {
                lo_x: 1,
                lo_y: 2,
                hi_x: 3,
                hi_y: 4,
            },
            ReplayArgument::Timestamp(123),
            ReplayArgument::WideChar(0x263a),
        ];
        let messages = [
            RejoinMessage::Request(RejoinRequest {
                game_id: -7,
                slot: 1,
                exe_crc: 0xdead_beef,
                ini_crc: 42,
            }),
            RejoinMessage::Accept(RejoinAccept {
                point: RejoinPoint {
                    frame: 1500,
                    run_ahead: 10,
                    frame_rate: 30,
                },
                log: vec![(3, order.clone()), (1499, GameMessage::new(1095))],
                crc_sends: vec![(1400, 1511)],
            }),
            RejoinMessage::Deny(RejoinDeny::CrcMismatch),
            RejoinMessage::Ready,
        ];
        for message in messages {
            let mut framed = (message.encode().len() as u32).to_le_bytes().to_vec();
            framed.extend(message.encode());
            framed.extend_from_slice(&[1, 2]);
            assert_eq!(take_message(&mut framed).unwrap(), Some(message));
            assert_eq!(framed, vec![1, 2]);
        }
    }

    #[test]
    fn client_and_server_talk_over_loopback() {
        let mut server = RejoinServer::bind(0x7f00_0001, 0).unwrap();
        let port = server.local_port().unwrap();
        let handle = std::thread::spawn(move || {
            let mut client =
                RejoinClient::connect(0x7f00_0001, port, Duration::from_secs(5)).unwrap();
            let request = RejoinRequest {
                game_id: 1,
                slot: 1,
                exe_crc: 2,
                ini_crc: 3,
            };
            let answer = client.request(request, Duration::from_secs(5)).unwrap();
            client.ready().unwrap();
            answer
        });
        let mut session = None;
        let mut ready = false;
        for _ in 0..5000 {
            for event in server.poll() {
                match event {
                    RejoinServerEvent::Request {
                        session: s,
                        request,
                    } => {
                        assert_eq!(request.slot, 1);
                        let log = (0..2000)
                            .map(|f| (f, GameMessage::new(1001)))
                            .collect::<Vec<_>>();
                        server
                            .accept(
                                s,
                                RejoinAccept {
                                    point: RejoinPoint {
                                        frame: 2000,
                                        run_ahead: 12,
                                        frame_rate: 30,
                                    },
                                    log,
                                    crc_sends: Vec::new(),
                                },
                            )
                            .unwrap();
                        session = Some(s);
                    }
                    RejoinServerEvent::Ready { session: s } => {
                        assert_eq!(Some(s), session);
                        ready = true;
                    }
                    RejoinServerEvent::Closed { .. } => {}
                }
            }
            if ready {
                break;
            }
            std::thread::sleep(Duration::from_millis(1));
        }
        assert!(ready);
        let accept = handle.join().unwrap().expect("accepted");
        assert_eq!(accept.point.frame, 2000);
        assert_eq!(accept.log.len(), 2000);
    }
}
