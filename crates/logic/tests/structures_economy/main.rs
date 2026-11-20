//! Structures and the economy: dozers, construction, bridges, upgrades,
//! docks, supply and production.
//!
//! Covers dozer construction and repair, placement, bridges, upgrades,
//! docks and refills, supply centers and trucks, production and selling.
//!
//! One test binary: each module below was its own test file, kept
//! unchanged.

mod armor_upgrade;
mod bridge_layer_entry;
mod build_assistant_no_builder_and_priority;
mod dock_delete_cancels;
mod dozer_bridge_repair;
mod dozer_closest_mine;
mod dozer_construct_at_position;
mod dozer_construct_line;
mod dozer_repair;
mod find_broken_bridge;
mod find_broken_bridge_retail_invalid_id;
mod model_condition_upgrade;
mod move_allies_bridge_layer;
mod placement;
mod player_sell_everything;
mod power_plant_upgrade_wake;
mod production_cancel_disallowed_unit;
mod refill_deposit;
mod refill_heal;
mod refill_horde;
mod refill_poison;
mod repair_dock;
mod replace_object_upgrade;
mod structure_completion_notify;
mod structure_on_delete;
mod supply_center_and_nearest_team;
mod supply_truck_template_order;
mod upgrade_effects;
mod w53_terrain_bridge;
mod w58_dispatch_economy;
mod w68_dock_ignore;
mod w71_object_count_under_construction;
mod w73c_tech_building_condition;
mod w83_dock_clear;
mod w94_busy_dozer_move_away;
mod w94_worker_cancel_missing_build_target;
mod wall_removal;
mod warehouse_crippling;
