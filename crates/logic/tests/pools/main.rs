//! Module pool tests: each module kind is created, updated and deleted
//! through the object module pools the way retail allocates them.
//!
//! Covers bone FX, bridges, command buttons, docks, OCLs, physics,
//! production, projectiles, reinforcements, script actions and conditions,
//! shroud range, spawn, sticky bombs, toppling and upgrades.
//!
//! One test binary: each module below was its own test file, kept
//! unchanged.

mod pool_bonefx;
mod pool_bridge;
mod pool_command_button;
mod pool_dock;
mod pool_ocl;
mod pool_physics;
mod pool_production;
mod pool_projectile;
mod pool_reinforce;
mod pool_script_actions;
mod pool_script_conditions;
mod pool_shroud_range;
mod pool_spawn;
mod pool_sticky_bomb;
mod pool_topple;
mod pool_upgrade;
