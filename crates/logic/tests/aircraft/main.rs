//! Aircraft: jets, airfields and flight decks, Chinooks, Helixes, combat
//! drops and parachutes.
//!
//! Covers jet docking and runways, flight deck orders, parking places,
//! Chinook transport and supply, Helix payloads, combat drops and parachute
//! landing.
//!
//! One test binary: each module below was its own test file, kept
//! unchanged.

mod aircraft_path_combat_drop_ignore;
mod airfield_production_exit;
mod chinook_airfield_healing;
mod chinook_collision_idle;
mod chinook_evacuate;
mod chinook_exit_wanting;
mod chinook_idle_rider;
mod chinook_passenger_attack;
mod chinook_pending_evac;
mod combat_drop_airfield;
mod combat_drop_default_container;
mod combat_drop_fallback;
mod combat_drop_player_target;
mod face_jet_chinook;
mod flight_deck_orders;
mod flight_deck_pending;
mod flight_deck_promotion;
mod flight_deck_reserve_builds_info;
mod flight_deck_runway_reservation_api;
mod flight_deck_runway_rows;
mod flight_deck_taxi;
mod guard_airfield_entry;
mod helix_napalm_bomb;
mod helix_payload_and_bike_riders;
mod helix_portable_structure;
mod jet_docking;
mod jet_flight_deck_runway_states;
mod jet_pending_waypoint;
mod jet_slow_death;
mod jet_sneaky_targeting_offset;
mod moving_attack_move_airfield;
mod parachute;
mod parachute_adjusts_destination;
mod parachute_landing;
mod parachute_rider_bridge_layer;
mod parking_exit_accessors;
mod parking_place_spawn_exit;
mod supply_chinook_containment;
mod w53_face_jet;
mod weapon_airfield_projectile;
