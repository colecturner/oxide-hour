// Modified Rust implementation, 2026. GPL v3 or later with additional terms.
// See LICENSE.md.
//! The contents of map files: the parsers the original registers for each
//! chunk of a `.map` (see `iron_dunes_formats::chunk`).
pub mod height_map;
pub mod logical;
pub mod map_object;
pub mod polygon_trigger;
pub mod script;
#[rustfmt::skip]
pub mod script_templates;
pub mod sides;
pub mod skirmish_scripts;
pub mod terrain_logic;
