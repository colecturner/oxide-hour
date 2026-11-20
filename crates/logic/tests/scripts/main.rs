//! Map scripts and campaigns: script actions and conditions, teams, victory
//! rules and the campaign and General's Challenge setup.
//!
//! Covers script actions and conditions, team lifecycle, reinforcements,
//! victory conditions, campaign start and conditions, challenge aliases and
//! the headless campaign gate.
//!
//! One test binary: each module below was its own test file, kept
//! unchanged.

mod campaign_conditions;
mod campaign_headless_gate;
mod campaign_start;
mod challenge_locked_general_start;
mod challenge_relationships;
mod challenge_team_ownership;
mod frame_victory_no_buildings;
mod reinforce_container;
mod reinforcement_join_team;
mod script_actions_skirmish_wiring;
mod script_actions_water_defeat_repair;
mod script_challenge_aliases;
mod script_command_button_nearest;
mod script_direct_actions;
mod script_enable;
mod script_exit_actions;
mod script_free_container_slots;
mod script_move_nearest;
mod script_reveal_permanent;
mod script_side_player_mapping;
mod script_supply_source_attacked;
mod script_team_priority_capture;
mod script_team_status_actions;
mod solo_difficulty_bonus;
mod team_death_script;
mod team_destroyed_threshold;
mod team_evacuate;
mod team_garrison_internet_center;
mod team_lifecycle;
mod team_stop_idles_slaves;
mod victory_game_mode;
mod victory_no_units_and_single_alliance;
mod w53_script_actions;
mod w57_ai_groups;
mod w74_group_membership;
mod w83_ai_follow_temp_group;
