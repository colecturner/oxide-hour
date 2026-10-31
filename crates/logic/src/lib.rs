// Copyright 2025 Electronic Arts Inc.; original (c) 2001-2003 Electronic Arts Inc.
// Modified Rust implementation, 2026. GPL v3 or later with additional terms.
// See LICENSE.md.
//! Game logic state: so far the players and teams a new game creates from
//! a map's sides, and the objects it makes from the map's objects.
pub mod ai;
pub mod ai_player;
pub mod art;
pub mod battle_plan;
pub mod body;
pub mod bonefx;
pub mod build_assistant;
pub mod checkpoint;
pub mod collide;
pub mod contain;
pub mod death;
pub mod demo_trap;
pub mod deposit;
pub mod destroy;
pub mod dict;
pub mod flight_deck;
pub mod frame;
pub mod game_logic;
pub mod heal;
pub mod horde;
pub mod locomotor;
pub mod minefield;
pub mod module;
pub mod object;
pub mod ocl;
pub mod partition;
pub mod pathfind;
pub mod physics;
pub mod player;
pub mod production;
pub mod propaganda;
pub mod properties;
pub mod railroad;
pub mod shroud_range;
pub mod spawn;
pub mod special_power;
pub mod stealth;
pub mod team;
pub mod terrain;
pub mod topple;
pub mod update;
pub mod upgrade;
pub mod weapon;
