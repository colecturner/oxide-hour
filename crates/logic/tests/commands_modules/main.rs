//! Commands and modules: command buttons, command dispatch, model
//! conditions, art, players and spawn and slave modules.
//!
//! Covers command buttons and the command list, command dispatch, model
//! conditions and animation bones, player state, spawn and slaved updates
//! and sleepy modules.
//!
//! One test binary: each module below was its own test file, kept
//! unchanged.

mod art;
mod art_animation_bones;
mod command_button_hunt;
mod command_button_types;
mod command_button_validity;
mod command_list;
mod dispatch_heal_guard_forcemove;
mod frame_update_dispatch;
mod mob_self_task;
mod model_condition;
mod player_move_clip;
mod player_presence_and_kill;
mod slaved_update;
mod sleepy_current_module;
mod spawn_reclaim_orphans;
mod spawn_remaining_stops;
mod spawn_stealth_grant;
mod w53_command_button;
mod w58_dispatch_orders;
mod w58_dispatch_selection;
mod w60_select_command_center;
mod w62_idle_offsets;
