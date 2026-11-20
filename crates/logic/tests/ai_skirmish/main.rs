//! The AI: skirmish AI players, their build lists and attack waves, and the
//! AI module commands units receive.
//!
//! Covers AIPlayer and AISkirmishPlayer, build lists, line builds, supply
//! counting, skirmish script actions and conditions, base defense placement
//! and the setup-only skirmish map runs (`skirmish_headless_gate` stays its
//! own test binary for `tools/skirmish_matrix.sh`).
//!
//! One test binary: each module below was its own test file, kept
//! unchanged.

mod ai_build_list_unit;
mod ai_linebuild;
mod ai_locomotor_assault_cases;
mod ai_module_commands;
mod ai_partition_filters;
mod ai_player;
mod ai_player_dozer_bridge;
mod ai_skirmish_enemy;
mod ai_supply_recount;
mod ai_team_generic_scripts;
mod ai_temporary_attack_move;
mod base_defense_placement;
mod skirmish_action_dispatch;
mod skirmish_ai_state_and_stub_modules;
mod skirmish_approach_path_actions;
mod skirmish_attack_wave_launch;
mod skirmish_build_list_adopt_adjust;
mod skirmish_build_process;
mod skirmish_check_bridges;
mod skirmish_fire_special_power;
mod skirmish_gate_maps;
mod skirmish_power_plant_priority;
mod skirmish_script_conditions;
mod skirmish_supply_capture_conditions;
mod skirmish_team_owner;
mod skirmish_wait_command_button;
mod w79c_base_defense_rounding;
