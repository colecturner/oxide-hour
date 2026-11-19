//! A port of retail Zero Hour 1.04's network layer (`GameNetwork/`): the
//! UDP transport, the net commands and their packets, the per-frame command
//! exchange that keeps every peer's logic in lockstep, and the LAN lobby.
//!
//! The simulation is not here: a game loop asks [`network::Network`] whether
//! the next logic frame's commands are ready, hands it the local player's
//! commands, and takes back every player's commands for the frame in the
//! same order on every peer.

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
