// Based on EA's INITerrain.cpp, TerrainTypes.cpp and TerrainTypes.h; see
// reference/game_data.json.
// Copyright 2025 Electronic Arts Inc.; original (c) 2001-2003 Electronic Arts Inc.
// Modified Rust implementation, 2026. GPL v3 or later with additional terms.
// See LICENSE.md.
//! `Terrain` blocks: the textures maps paint with.
use oxide_hour_formats::ini::{Ini, IniResult, SEPS};

/// `terrainTypeNames`, in `TerrainClass` order.
pub const TERRAIN_CLASS_NAMES: [&str; 38] = [
    "NONE",
    "DESERT_1",
    "DESERT_2",
    "DESERT_3",
    "EASTERN_EUROPE_1",
    "EASTERN_EUROPE_2",
    "EASTERN_EUROPE_3",
    "SWISS_1",
    "SWISS_2",
    "SWISS_3",
    "SNOW_1",
    "SNOW_2",
    "SNOW_3",
    "DIRT",
    "GRASS",
    "TRANSITION",
    "ROCK",
    "SAND",
    "CLIFF",
    "WOOD",
    "BLEND_EDGE",
    "DESERT_LIVE",
    "DESERT_DRY",
    "SAND_ACCENT",
    "BEACH_TROPICAL",
    "BEACH_PARK",
    "MOUNTAIN_RUGGED",
    "GRASS_COBBLESTONE",
    "GRASS_ACCENT",
    "RESIDENTIAL",
    "SNOW_RUGGED",
    "SNOW_FLAT",
    "FIELD",
    "ASPHALT",
    "CONCRETE",
    "CHINA",
    "ROCK_ACCENT",
    "URBAN",
];

/// `TerrainType`.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct TerrainType {
    pub name: Vec<u8>,
    pub texture: Vec<u8>,
    pub blend_edge_texture: bool,
    /// An index into [`TERRAIN_CLASS_NAMES`].
    pub class: usize,
    pub restrict_construction: bool,
}

/// `TerrainTypeCollection`, in definition order. (The original links each
/// new type at the head of its list; names are unique, so lookups agree.)
#[derive(Debug, Default)]
pub struct TerrainTypes {
    pub types: Vec<TerrainType>,
}

impl TerrainTypes {
    /// `findTerrain`: exact, case-sensitive names.
    pub fn find(&self, name: &[u8]) -> Option<&TerrainType> {
        self.types.iter().find(|terrain| terrain.name == name)
    }
}

fn texture(ini: &mut Ini<'_>, terrain: &mut TerrainType) -> IniResult<()> {
    terrain.texture = ini.ascii_string();
    Ok(())
}

fn blend_edges(ini: &mut Ini<'_>, terrain: &mut TerrainType) -> IniResult<()> {
    terrain.blend_edge_texture = ini.parse_bool()?;
    Ok(())
}

fn class(ini: &mut Ini<'_>, terrain: &mut TerrainType) -> IniResult<()> {
    terrain.class = ini.parse_index_list(&TERRAIN_CLASS_NAMES)?;
    Ok(())
}

fn restrict_construction(ini: &mut Ini<'_>, terrain: &mut TerrainType) -> IniResult<()> {
    terrain.restrict_construction = ini.parse_bool()?;
    Ok(())
}

/// `INI::parseTerrainDefinition`: a redefinition continues from the
/// existing type; a new type starts as a copy of `DefaultTerrain`.
pub fn parse_definition(ini: &mut Ini<'_>, store: &mut TerrainTypes) -> IniResult<()> {
    let name = ini.token(SEPS)?.to_vec();
    let index = match store.types.iter().position(|terrain| terrain.name == name) {
        Some(index) => index,
        None => {
            let mut terrain = store.find(b"DefaultTerrain").cloned().unwrap_or_default();
            terrain.name = name;
            store.types.push(terrain);
            store.types.len() - 1
        }
    };
    ini.init_from_ini(
        &mut store.types[index],
        &[
            (b"Texture", texture),
            (b"BlendEdges", blend_edges),
            (b"Class", class),
            (b"RestrictConstruction", restrict_construction),
        ],
    )
}
