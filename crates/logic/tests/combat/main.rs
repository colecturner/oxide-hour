//! Combat: weapons, attacking, turrets, projectiles, mood targeting and
//! stealth detection.
//!
//! Covers weapons and weapon sets, attack and chase states, attack paths,
//! turrets, projectiles, mood and idle targeting, stealth and detection,
//! retaliation and collisions.
//!
//! One test binary: each module below was its own test file, kept
//! unchanged.

mod attached_turret_launch_position;
mod attack_bridge_victim_view;
mod attack_locked_weapon_reload;
mod attack_move_transferred_victim;
mod attack_path_flag_destroy_path;
mod attack_path_gone_victim;
mod attack_position;
mod attack_position_path;
mod bridge_attack;
mod chase_attack_position;
mod chase_attack_position_path;
mod chase_missile_approach;
mod collide_fireweapon_fake_building;
mod collide_hijack_default_team;
mod command_button_attack_objects_position;
mod continue_range;
mod continuous_fire_model_conditions;
mod deploy_attack_follow;
mod deploy_style_position_attack;
mod disguised_targets;
mod fire_weapon_button_at_position;
mod fire_weapon_collide;
mod fire_weapon_update_shared_reload;
mod mood_current_weapon_range;
mod mood_out_of_ammo;
mod mood_passive;
mod mood_secondary_line_of_sight;
mod position_attack_line_of_sight;
mod position_shot_launch_bone;
mod projectile_collisions;
mod projectile_path_precise_z;
mod smart_bomb_homing;
mod squish_collide_defector_and_tnt;
mod stealth_detector_cells;
mod stealth_last_module_detected;
mod stealth_reveal_to_all_relook;
mod stealth_rider_delay;
mod turret_aiming_weapon_choice;
mod turret_attack_move_aim;
mod turret_position_aim;
mod upgrade_object_creation_and_weapon_bonus;
mod w53_projectile_physics;
mod w53_weapon_misc;
mod w58_retaliation;
mod w58_weapon_bonus_change;
mod w60_weapon_init;
mod w63_dozer_weapon;
mod w67_idle_attacks;
mod w74_attack_move_state;
mod w82_infantry_collision;
mod w84_attack_path_fallback;
mod w85_attack_path_keeps_moving;
mod wave072a_attack_idle_redraw;
mod weapon;
mod weapon_deploy_module_projectile;
mod weapon_preferred_against_all_bits;
mod weapon_remaining_stops;
mod weapon_scatter;
mod weapon_set_upgrade_rebuild;
