// Based on EA's RadiusDecal.cpp and Shadow.h; see reference/game_data.json.
// Copyright 2025 Electronic Arts Inc.; original (c) 2001-2003 Electronic Arts Inc.
// Modified Rust implementation, 2026. GPL v3 or later with additional terms.
// See LICENSE.md.
//! `RadiusDecalTemplate`: the ground decals that mark areas, read as a
//! nested block.
use crate::color::{parse_color_int, Color};
use crate::fields::{parse_bit_string32, parse_duration_unsigned_int, LOGICFRAMES_PER_SECOND};
use iron_dunes_formats::ini::{Ini, IniResult};

/// `TheShadowNames`, one per bit of `ShadowType`.
pub const SHADOW_NAMES: [&str; 7] = [
    "SHADOW_DECAL",
    "SHADOW_VOLUME",
    "SHADOW_PROJECTION",
    "SHADOW_DYNAMIC_PROJECTION",
    "SHADOW_DIRECTIONAL_PROJECTION",
    "SHADOW_ALPHA_DECAL",
    "SHADOW_ADDITIVE_DECAL",
];

/// `SHADOW_ALPHA_DECAL`.
pub const SHADOW_ALPHA_DECAL: u32 = 0x20;

/// `RadiusDecalTemplate`.
#[derive(Debug, Clone, PartialEq)]
pub struct RadiusDecalTemplate {
    pub name: Vec<u8>,
    /// Bits named by [`SHADOW_NAMES`].
    pub shadow_type: u32,
    pub min_opacity: f32,
    pub max_opacity: f32,
    /// Frames.
    pub opacity_throb_time: u32,
    pub color: Color,
    pub only_visible_to_owning_player: bool,
}

impl Default for RadiusDecalTemplate {
    fn default() -> Self {
        Self {
            name: Vec::new(),
            shadow_type: SHADOW_ALPHA_DECAL,
            min_opacity: 1.0,
            max_opacity: 1.0,
            opacity_throb_time: LOGICFRAMES_PER_SECOND,
            color: 0,
            only_visible_to_owning_player: true,
        }
    }
}

fn texture(ini: &mut Ini<'_>, decal: &mut RadiusDecalTemplate) -> IniResult<()> {
    decal.name = ini.ascii_string();
    Ok(())
}

fn style(ini: &mut Ini<'_>, decal: &mut RadiusDecalTemplate) -> IniResult<()> {
    parse_bit_string32(ini, &SHADOW_NAMES, &mut decal.shadow_type)
}

field!(
    opacity_min,
    RadiusDecalTemplate,
    min_opacity,
    Ini::parse_percent_to_real
);
field!(
    opacity_max,
    RadiusDecalTemplate,
    max_opacity,
    Ini::parse_percent_to_real
);
field!(
    throb,
    RadiusDecalTemplate,
    opacity_throb_time,
    parse_duration_unsigned_int
);
field!(color, RadiusDecalTemplate, color, parse_color_int);
field!(
    owner_only,
    RadiusDecalTemplate,
    only_visible_to_owning_player,
    Ini::parse_bool
);

/// `RadiusDecalTemplate::parseRadiusDecalTemplate`: the field's line ends
/// there; the template's fields follow on their own lines up to `End`,
/// over whatever the template held.
pub fn parse(ini: &mut Ini<'_>, decal: &mut RadiusDecalTemplate) -> IniResult<()> {
    ini.init_from_ini(
        decal,
        &[
            (b"Texture", texture),
            (b"Style", style),
            (b"OpacityMin", opacity_min),
            (b"OpacityMax", opacity_max),
            (b"OpacityThrobTime", throb),
            (b"Color", color),
            (b"OnlyVisibleToOwningPlayer", owner_only),
        ],
    )
}
