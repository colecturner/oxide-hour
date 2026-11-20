//! Containers: transports, garrisons, tunnels, Overlords and the other
//! contain modules, and the riders inside them.
//!
//! Covers garrison entry, exit and fire points, transports, tunnels, heal
//! containers, hijackers, trains, Overlord and Helix riders and stealthed
//! riders.
//!
//! One test binary: each module below was its own test file, kept
//! unchanged.

mod assault_transport_deploy;
mod assault_transport_follow_path;
mod contain_on_collide_ejects_others;
mod contain_passengers_fire_exits;
mod container_capture;
mod container_rider_upkeep;
mod death_open_contain_mob_nexus;
mod garrison_clear;
mod garrison_damage_exit;
mod garrison_damage_fire_points;
mod garrison_exit;
mod garrison_initial_roster;
mod garrison_position_fire_point;
mod group_attack_riders;
mod heal_contain;
mod heal_pad_capture_ejection;
mod hijack_unmanned;
mod hijacker_eject;
mod hive_structure_container_riders;
mod missile_garrison_hit_kill;
mod mood_spawner_garrison;
mod overlord_turret_riders;
mod portable_structure_riders;
mod railroad_collision;
mod railroad_end_and_disembark;
mod rappel_rubble_bridge_layer;
mod spawn_prone_contain_exit;
mod stealth_garrison_recalc;
mod stealth_open_container_riders;
mod stealth_riders;
mod train_disembark;
mod transport_door_redeploy;
mod transport_weapon_status_redeploy;
mod tunnel_entry_relook;
mod tunnel_guard_attack_range;
mod w53_contain_stops;
mod w53_spawn_prone;
mod w56_overlord_bunker;
