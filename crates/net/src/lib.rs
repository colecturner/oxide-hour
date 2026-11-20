//! A port of retail Zero Hour 1.04's network layer (`GameNetwork/`): the
//! UDP transport, the net commands and their packets, the per-frame command
//! exchange that keeps every peer's logic in lockstep, and the LAN lobby.
//!
//! The simulation is not here: a game loop asks [`network::Network`] whether
//! the next logic frame's commands are ready, hands it the local player's
//! commands, and takes back every player's commands for the frame in the
//! same order on every peer.
//!
//! # Layers, bottom up
//!
//! | Layer | Modules | Retail files |
//! |---|---|---|
//! | UDP datagrams, checksum and XOR "encryption" | [`transport`], [`crc`] | `Transport.cpp`, `udp.cpp`, `Common/crc.h` |
//! | Net commands and their packets | [`command`], [`command_list`], [`packet`] | `NetCommandMsg.cpp`, `NetCommandRef.cpp`, `NetCommandList.cpp`, `NetCommandWrapperList.cpp`, `NetPacket.cpp`, `NetworkDefs.h`, `NetworkUtil.cpp` |
//! | One remote player: outgoing queue, resends, latency | [`connection`] | `Connection.cpp`, `User.cpp` |
//! | Lockstep: per-frame command counts, run-ahead, routing, disconnects | [`frame_data`], [`frame_metrics`], [`connection_manager`] | `FrameData.cpp`, `FrameDataManager.cpp`, `FrameMetrics.cpp`, `ConnectionManager.cpp`, `DisconnectManager.cpp` |
//! | The facade a game loop drives each frame | [`network`] | `Network.cpp` |
//! | The LAN lobby, up to the start of a game | [`lan`] | `LANAPI.cpp`, `LANAPIhandlers.cpp`, `LANAPICallbacks.cpp`, `GameInfo.cpp`, `LANGameInfo.cpp`, the LAN menus |
//!
//! A game starts in the lobby: [`lan::api::LanApi`] finds and joins games
//! and, when the host starts, reports a [`lan::api::LanGameStart`] holding
//! the game info. The caller builds a [`network::Network`] from it, which
//! creates the [`connection_manager::ConnectionManager`] and one
//! [`connection::Connection`] per remote player over a shared
//! [`transport::Transport`].
//!
//! # Port additions (not in retail)
//!
//! Retail peers and the port interoperate on [`profile::NetProfile::Retail`],
//! which keeps retail's packets and timers byte for byte. Between port peers
//! the lobby agrees on [`profile::NetProfile::Enhanced`], which keeps the
//! same commands and execution frames (so the logic is unchanged) and adds:
//!
//! - [`profile`]: the profile and the capability flags peers advertise;
//! - the mesh, faster disconnect timeouts and run-ahead tuning, inside
//!   [`connection_manager`];
//! - [`recovery`]: copying the host's state to the others after a desync;
//! - [`rejoin`] and [`rejoin_cut`]: a player whose process died comes back
//!   into the same game;
//! - [`stats`]: a read-only snapshot for an in-game network overlay;
//! - [`link_sim`]: a simulated bad link for impairment tests.

pub mod command;
pub mod command_list;
pub mod connection;
pub mod connection_manager;
pub mod crc;
pub mod frame_data;
pub mod frame_metrics;
pub mod lan;
pub mod link_sim;
pub mod network;
pub mod packet;
pub mod profile;
pub mod recovery;
pub mod rejoin;
pub mod rejoin_cut;
pub mod stats;
pub mod transport;
