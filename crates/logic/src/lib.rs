// Copyright 2025 Electronic Arts Inc.; original (c) 2001-2003 Electronic Arts Inc.
// Modified Rust implementation, 2026. GPL v3 or later with additional terms.
// See LICENSE.md.
//! Game logic state: so far the players and teams a new game creates from
//! a map's sides, and the objects it makes from the map's objects.

/// `game_logic::is_kind_of(template, "NAME")` with the name's bit found at
/// compile time: the same first-place search of `KIND_OF_NAMES`, and an
/// unknown name is no kind, as the lookup at run time gives.
macro_rules! kind_of {
    ($template:expr, $name:literal) => {
        $crate::game_logic::has_kind_of_bit($template, {
            const BIT: Option<u32> = $crate::game_logic::kind_of_bit($name);
            BIT
        })
    };
}

/// `death::status_bit("NAME")` found at compile time (an unknown name, which
/// panics at run time, does not compile).
macro_rules! status_bit {
    ($name:literal) => {{
        const BIT: u128 = $crate::death::status_bit_const($name);
        BIT
    }};
}

/// `locomotor::surface("NAME")` found at compile time.
macro_rules! surface {
    ($name:literal) => {{
        const BIT: u32 = $crate::locomotor::surface_const($name);
        BIT
    }};
}

pub mod academy;
pub mod ai;
pub mod ai_crc;
pub mod ai_player;
pub mod ai_team;
pub mod art;
pub mod battle_plan;
pub mod body;
pub mod bonefx;
pub mod bridge;
pub mod build_assistant;
pub mod capture;
pub mod checkpoint;
pub mod client;
pub mod client_action;
pub mod collide;
pub mod command_button;
pub mod command_list;
pub mod contain;
pub mod countermeasures;
pub mod death;
pub mod demo_trap;
pub mod deposit;
pub mod destroy;
pub mod dict;
pub mod dispatch;
pub mod dock;
pub mod energy;
pub mod firespread;
pub mod firing_tracker;
pub mod flammable;
pub mod flight_deck;
pub mod frame;
pub mod frame_profile;
mod frame_updates;
pub mod fx_events;
pub mod game_logic;
pub mod game_logic_xfer;
pub mod heal;
pub mod horde;
pub mod id_lookup;
pub mod kaiju;
mod leaflet;
pub mod locomotor;
pub mod logic_crc;
pub mod map_ini;
pub mod minefield;
pub mod module;
pub mod module_xfer;
pub mod network_start;
pub mod object;
pub mod object_slots;
pub mod object_xfer;
pub mod ocl;
pub mod parachute;
pub mod parking_place;
pub mod particle_uplink;
pub mod partition;
pub mod partition_solver;
pub mod pathfind;
pub mod physics;
pub mod player;
pub mod player_xfer;
pub mod poison;
pub mod production;
pub mod projectile;
pub mod prone;
pub mod propaganda;
pub mod properties;
pub mod railroad;
pub mod rebuild_hole;
pub mod reinforce;
pub mod replay_slots;
pub mod replay_start;
pub mod score_keeper;
pub mod script_actions;
pub mod script_conditions;
pub mod script_engine;
pub mod script_xfer;
pub mod sell;
pub mod shroud_range;
pub mod slow_death;
pub mod snapshot;
pub mod spawn;
pub mod special_ability;
pub mod special_power;
pub mod spectre;
pub mod status_damage;
pub mod stealth;
pub mod sticky_bomb;
pub mod structure_topple;
mod sx;
pub mod team;
pub mod tensile;
pub mod terrain;
pub mod topple;
pub mod trace;
pub mod update;
pub mod upgrade;
pub mod wave_guide;
pub mod weapon;
pub mod world_xfer;
