//! Saves, logic CRCs and game setup: what goes into a save or a logic CRC,
//! and how a new game is built from the map and its INI files.
//!
//! Covers xfer round trips, object/player/partition/pathfinder CRCs, replay
//! slots and sides, checkpoints, new-game setup, map.ini and map.str
//! overrides, template overrides and the ShockWave source.
//!
//! One test binary: each module below was its own test file, kept
//! unchanged.

mod altitude_cache;
mod checkpoint;
mod network_start_placement;
mod new_game;
mod object_crc;
mod object_slots_reclaim;
mod partition_crc;
mod partition_xfer;
mod pathfinder_crc;
mod player_crc;
mod player_reset;
mod shockwave_source;
mod team_xfer;
mod template_override_equivalence;
mod tunnel_tracker_xfer;
mod w57_battle_plan_crc;
mod w57_logic_crc;
mod w57_map_ini;
mod w57_replay_slots;
mod w58_replay_crc;
mod w59_crc_dump;
mod w59_map_ini_overrides;
mod w60_replay_sides;
mod w61_map_str;
mod w61_transform_crc;
