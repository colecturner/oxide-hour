//! Damage and death: body modules, die modules, slow deaths, toppling and
//! collapsing structures.
//!
//! Covers body damage callbacks, die modules, slow death, structure topple
//! and collapse, radius damage, subdual, firespread and craters.
//!
//! One test binary: each module below was its own test file, kept
//! unchanged.

mod body_damage_callbacks;
mod body_damage_state_callbacks;
mod bunker_buster_die;
mod cost_modifier_die;
mod create_object_die_transfer;
mod dam_die;
mod destroy;
mod die_dispatch;
mod directional_radius_damage;
mod firespread;
mod height_die_payloads;
mod radius_damage_bridge_layer;
mod rebuild_hole;
mod reconstruction_death;
mod slaved_stinger_subdual;
mod slow_death_begin;
mod slow_death_deselects;
mod status_damage_helper;
mod stealth_damage;
mod structure_collapse;
mod structure_topple_die;
mod structure_topple_falling;
mod subdual_disabled;
mod tech_building_die;
mod terrain_crater;
mod upgrade_die;
mod w53_body_slowdeath;
