//! Movement: pathfinding, locomotors, physics, formations and the x87 exact
//! math they depend on.
//!
//! Covers pathfinding, locomotors, physics, formations, partition order,
//! facing and turning and x87 trigonometry.
//!
//! One test binary: each module below was its own test file, kept
//! unchanged.

mod climb_turn_bits;
mod climber_locomotor;
mod dynamic_geometry_firestorm;
mod enter_fogged_goal;
mod fogged_building;
mod ground_path_bridge_exit_width;
mod guard_enter;
mod inactive_body_healing;
mod locomotor_z_behaviors;
mod move_patch;
mod moving_remaining_stops;
mod partition_contact_removed;
mod patch_path_start_cell;
mod pathfind_aircraft_goal;
mod pathfind_bridge_entry;
mod pathfind_logical_extent;
mod physics_hive_crush;
mod physics_tilted_moving;
mod w53_float_wave;
mod w53_moving_stops;
mod w55_partition_order;
mod w59_formation;
mod w63_path_trig;
mod w63_shroud_startup;
mod w64_physics_constructor_wake;
mod w64_x87_movement;
mod w65_static_rotation_and_ground;
mod w66_pivot_amount;
mod w66_static_alignment;
mod w67_atan2_rounding;
mod w67_towards_angle;
mod w73c_move_away_start_cell;
mod w79_x87_trig;
mod w81_path_bits;
mod w86_busy_wakes_ai;
mod wander_backtrack;
mod water_locomotor;
mod wb_quick_path_clears_locomotor_goal;
mod worker_player_path;
