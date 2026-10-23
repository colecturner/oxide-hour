// Based on EA's WorldHeightMap.cpp and .h, MapReaderWriterInfo.h and
// TileData.h; see reference/map.json.
// Copyright 2025 Electronic Arts Inc.; original (c) 2001-2003 Electronic Arts Inc.
// Modified Rust implementation, 2026. GPL v3 or later with additional terms.
// See LICENSE.md.
//! `WorldHeightMap`'s chunks: `HeightMapData`, `BlendTileData`,
//! `GlobalLighting` and `WorldInfo`.
//!
//! The original reads the counts of texture classes, blend tiles and cliff
//! infos into fixed arrays without checking them; a count past an array is
//! an error here. Where it leaves memory uninitialized, the port zeroes it.
use iron_dunes_core::dict::{Dict, DictValue};
use iron_dunes_core::name_key::NameKeyGenerator;
use iron_dunes_formats::chunk::{ChunkInfo, ChunkInput};
use std::io;

/// `K_HEIGHT_MAP_VERSION_1`: cells were half as wide; the data is
/// resampled.
pub const K_HEIGHT_MAP_VERSION_1: u16 = 1;
/// `K_HEIGHT_MAP_VERSION_3`: adds the border size.
pub const K_HEIGHT_MAP_VERSION_3: u16 = 3;
/// `K_HEIGHT_MAP_VERSION_4`: adds the boundaries.
pub const K_HEIGHT_MAP_VERSION_4: u16 = 4;
pub const K_BLEND_TILE_VERSION_1: u16 = 1;
/// Adds long diagonal blends.
pub const K_BLEND_TILE_VERSION_3: u16 = 3;
/// Adds custom edge blends.
pub const K_BLEND_TILE_VERSION_4: u16 = 4;
/// Adds custom cliff texture coordinates.
pub const K_BLEND_TILE_VERSION_5: u16 = 5;
/// Adds the extra blend layer.
pub const K_BLEND_TILE_VERSION_6: u16 = 6;
/// Adds painted cliff flags, saved with rows one byte short.
pub const K_BLEND_TILE_VERSION_7: u16 = 7;
/// Adds two object lights.
pub const K_LIGHTING_VERSION_2: u16 = 2;
/// Adds two terrain lights.
pub const K_LIGHTING_VERSION_3: u16 = 3;

/// `NUM_TEXTURE_CLASSES`.
pub const NUM_TEXTURE_CLASSES: usize = 256;
/// `NUM_BLEND_TILES`.
pub const NUM_BLEND_TILES: usize = 16192;
/// `NUM_CLIFF_INFO`.
pub const NUM_CLIFF_INFO: usize = 32384;
/// `FLAG_VAL`: ends each blend tile.
pub const FLAG_VAL: i32 = 0x7ADA_0000;
/// `FLIPPED_MASK`: the bit of `inverted` that forces a flip.
pub const FLIPPED_MASK: u8 = 0x2;
/// `MAP_XY_FACTOR / 16`: height units to world units.
pub const MAP_HEIGHT_SCALE: f32 = 10.0 / 16.0;
/// `PATHFIND_CLIFF_SLOPE_LIMIT_F`: the height range over a cell that makes
/// it a cliff.
pub const PATHFIND_CLIFF_SLOPE_LIMIT_F: f32 = 9.8;
/// `MAX_GLOBAL_LIGHTS`.
pub const MAX_GLOBAL_LIGHTS: usize = 3;

fn invalid(message: impl Into<String>) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, message.into())
}

/// A count read from the file, as a length; negative is an error.
fn count(value: i32, what: &str) -> io::Result<usize> {
    usize::try_from(value).map_err(|_| invalid(format!("{what} of {value}")))
}

/// `TXTextureClass`, as read. The original then loads the class's tiles
/// from its terrain texture; textures are not ported.
#[derive(Debug, Clone, PartialEq)]
pub struct TextureClass {
    /// -1 when read.
    pub global_texture_class: i32,
    pub first_tile: i32,
    pub num_tiles: i32,
    pub width: i32,
    /// A terrain type name.
    pub name: Vec<u8>,
}

/// `TBlendTileInfo`.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct BlendTileInfo {
    pub blend_ndx: i32,
    pub horiz: u8,
    pub vert: u8,
    pub right_diagonal: u8,
    pub left_diagonal: u8,
    pub inverted: u8,
    pub long_diagonal: u8,
    /// -1 (alpha) before version 4.
    pub custom_blend_edge_class: i32,
}

/// `TCliffInfo`.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct CliffInfo {
    /// Read as an int, stored in a short.
    pub tile_index: i16,
    /// `u0, v0` to `u3, v3`.
    pub uv: [f32; 8],
    pub flip: bool,
    pub mutant: bool,
}

/// `GlobalData::TerrainLighting`.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct TerrainLighting {
    /// Red, green, blue.
    pub ambient: [f32; 3],
    pub diffuse: [f32; 3],
    pub light_pos: [f32; 3],
}

/// What `ParseLightingDataChunk` resets each light to before reading.
const INIT_LIGHT: TerrainLighting = TerrainLighting {
    ambient: [0.0; 3],
    diffuse: [0.0; 3],
    light_pos: [0.0, 0.0, -1.0],
};

/// The `GlobalLighting` chunk: what it writes into `TheGlobalData`.
#[derive(Debug, Clone, PartialEq)]
pub struct GlobalLighting {
    /// `TimeOfDay`, unchecked.
    pub time_of_day: i32,
    /// By time of day (morning first), then light.
    pub terrain_lighting: [[TerrainLighting; MAX_GLOBAL_LIGHTS]; 4],
    pub terrain_objects_lighting: [[TerrainLighting; MAX_GLOBAL_LIGHTS]; 4],
    /// Present when the chunk has data left after the lights; the shadow
    /// manager is given it.
    pub shadow_color: Option<u32>,
}

/// `WorldHeightMap`'s map data, as the chunks leave it.
#[derive(Debug, Clone, PartialEq)]
pub struct WorldHeightMap {
    pub width: i32,
    pub height: i32,
    pub border_size: i32,
    /// `m_boundaries`: playable areas, `(x, y)` sizes.
    pub boundaries: Vec<(i32, i32)>,
    /// `m_dataSize` heights, row by row.
    pub data: Vec<u8>,
    pub tile_ndxes: Vec<i16>,
    pub blend_tile_ndxes: Vec<i16>,
    pub extra_blend_tile_ndxes: Vec<i16>,
    pub cliff_info_ndxes: Vec<i16>,
    /// Bytes per row of `cell_cliff_state`.
    pub flip_state_width: i32,
    /// One bit per cell, low bit first.
    pub cell_cliff_state: Vec<u8>,
    pub num_bitmap_tiles: i32,
    pub num_blended_tiles: i32,
    pub num_cliff_info: i32,
    pub texture_classes: Vec<TextureClass>,
    pub num_edge_tiles: i32,
    pub edge_texture_classes: Vec<TextureClass>,
    /// Indexed by blend tile; tile 0 is not read.
    pub blended_tiles: Vec<BlendTileInfo>,
    /// Indexed by cliff info; info 0 is not read.
    pub cliff_info: Vec<CliffInfo>,
    pub lighting: Option<GlobalLighting>,
    /// `GlobalData::m_use3WayTerrainBlends` (default 1): when 0, the extra
    /// blend layer and the forced flips of blend tiles are cleared as read.
    pub use_3way_terrain_blends: i32,
}

impl Default for WorldHeightMap {
    /// The constructor's values.
    fn default() -> Self {
        Self {
            width: 0,
            height: 0,
            border_size: 0,
            boundaries: Vec::new(),
            data: Vec::new(),
            tile_ndxes: Vec::new(),
            blend_tile_ndxes: Vec::new(),
            extra_blend_tile_ndxes: Vec::new(),
            cliff_info_ndxes: Vec::new(),
            flip_state_width: 0,
            cell_cliff_state: Vec::new(),
            num_bitmap_tiles: 0,
            num_blended_tiles: 1,
            num_cliff_info: 1,
            texture_classes: Vec::new(),
            num_edge_tiles: 0,
            edge_texture_classes: Vec::new(),
            blended_tiles: vec![BlendTileInfo::default()],
            cliff_info: vec![CliffInfo::default()],
            lighting: None,
            use_3way_terrain_blends: 1,
        }
    }
}

impl WorldHeightMap {
    /// The constructor without `logicalDataOnly`: reads the terrain chunks
    /// (`HeightMapData`, `BlendTileData`, `GlobalLighting`), then replaces
    /// out-of-range blend and cliff indexes with 0. A file the chunk reader
    /// rejects, or one with heights but no blend tiles (which crashes the
    /// original), is an error.
    pub fn load(data: &[u8], use_3way_terrain_blends: i32) -> io::Result<Self> {
        let mut map = Self {
            use_3way_terrain_blends,
            ..Self::default()
        };
        let mut file = ChunkInput::new(data)?;
        file.register_parser(b"HeightMapData", b"", parse_height_map_data_chunk);
        file.register_parser(b"BlendTileData", b"", parse_blend_tile_data_chunk);
        file.register_parser(b"GlobalLighting", b"", parse_lighting_data_chunk);
        if !file.parse(&mut map)? {
            return Err(invalid("not a chunk file"));
        }
        // "Patch bad maps."
        let size = map.data_size();
        if map.cliff_info_ndxes.len() < size {
            return Err(invalid("heights without blend tiles"));
        }
        let fix = |ndxes: &mut [i16], limit: i32| {
            for ndx in &mut ndxes[..size] {
                if *ndx < 0 || i32::from(*ndx) >= limit {
                    *ndx = 0;
                }
            }
        };
        fix(&mut map.cliff_info_ndxes, map.num_cliff_info);
        fix(&mut map.blend_tile_ndxes, map.num_blended_tiles);
        fix(&mut map.extra_blend_tile_ndxes, map.num_blended_tiles);
        Ok(map)
    }

    /// `m_dataSize`.
    pub fn data_size(&self) -> usize {
        self.data.len()
    }

    /// `getHeight`: 0 outside the data.
    pub fn get_height(&self, x: i32, y: i32) -> u8 {
        let ndx = y.wrapping_mul(self.width).wrapping_add(x);
        usize::try_from(ndx)
            .ok()
            .and_then(|ndx| self.data.get(ndx))
            .copied()
            .unwrap_or(0)
    }

    fn cliff_byte(&self, x: i32, y: i32) -> Option<usize> {
        if x < 0 || y < 0 || y >= self.height || x >= self.width || self.cell_cliff_state.is_empty()
        {
            return None;
        }
        usize::try_from(y * self.flip_state_width + (x >> 3)).ok()
    }

    /// `getCliffState`.
    pub fn get_cliff_state(&self, x: i32, y: i32) -> bool {
        self.cliff_byte(x, y)
            .and_then(|ndx| self.cell_cliff_state.get(ndx))
            .is_some_and(|&byte| byte & (1 << (x & 7)) != 0)
    }

    /// `setCliffState`.
    fn set_cliff_state(&mut self, x: i32, y: i32, state: bool) {
        let Some(byte) = self
            .cliff_byte(x, y)
            .and_then(|ndx| self.cell_cliff_state.get_mut(ndx))
        else {
            return;
        };
        let mask = 1 << (x & 7);
        if state {
            *byte |= mask;
        } else {
            *byte &= !mask;
        }
    }

    /// `initCliffFlagsFromHeights`: a cell is a cliff when its corners'
    /// heights span more than [`PATHFIND_CLIFF_SLOPE_LIMIT_F`].
    fn init_cliff_flags_from_heights(&mut self) {
        for x in 0..self.width - 1 {
            for y in 0..self.height - 1 {
                let heights = [(x, y), (x + 1, y), (x, y + 1), (x + 1, y + 1)]
                    .map(|(x, y)| f32::from(self.get_height(x, y)) * MAP_HEIGHT_SCALE);
                let min = heights
                    .into_iter()
                    .fold(heights[0], |a, b| if a > b { b } else { a });
                let max = heights
                    .into_iter()
                    .fold(heights[0], |a, b| if a < b { b } else { a });
                self.set_cliff_state(x, y, max - min > PATHFIND_CLIFF_SLOPE_LIMIT_F);
            }
        }
    }

    /// `ParseHeightMapData` and, with `size_only`, `ParseSizeOnly`. They
    /// differ only for version 1, whose heights are resampled in place:
    /// `ParseSizeOnly` then halves the width and height, while
    /// `ParseHeightMapData` keeps them.
    pub(crate) fn parse_height_map_data<U>(
        &mut self,
        file: &mut ChunkInput<'_, U>,
        version: u16,
        size_only: bool,
    ) -> io::Result<()> {
        self.width = file.read_int()?;
        self.height = file.read_int()?;
        self.border_size = if version >= K_HEIGHT_MAP_VERSION_3 {
            file.read_int()?
        } else {
            0
        };
        self.boundaries.clear();
        if version >= K_HEIGHT_MAP_VERSION_4 {
            let borders = count(file.read_int()?, "boundary count")?;
            for _ in 0..borders {
                let x = file.read_int()?;
                self.boundaries.push((x, file.read_int()?));
            }
        } else {
            self.boundaries.push((
                self.width - 2 * self.border_size,
                self.height - 2 * self.border_size,
            ));
        }
        let data_size = file.read_int()?;
        if data_size <= 0 || data_size != self.width.wrapping_mul(self.height) {
            return Err(invalid(format!(
                "{data_size} heights for {}x{}",
                self.width, self.height
            )));
        }
        self.data = file.read_array_of_bytes(data_size as usize)?.to_vec();
        if version == K_HEIGHT_MAP_VERSION_1 {
            let (width, height) = ((self.width + 1) / 2, (self.height + 1) / 2);
            for i in 0..height {
                for j in 0..width {
                    self.data[(i * width + j) as usize] =
                        self.data[(2 * i * self.width + 2 * j) as usize];
                }
            }
            if size_only {
                (self.width, self.height) = (width, height);
            }
        }
        Ok(())
    }

    /// `readArrayOfBytes` into shorts.
    fn read_shorts<U>(file: &mut ChunkInput<'_, U>, len: usize) -> io::Result<Vec<i16>> {
        let bytes = file.read_array_of_bytes(len * 2)?;
        Ok(bytes
            .as_chunks::<2>()
            .0
            .iter()
            .map(|&pair| i16::from_le_bytes(pair))
            .collect())
    }

    fn read_texture_class<U>(
        file: &mut ChunkInput<'_, U>,
        legacy: bool,
    ) -> io::Result<TextureClass> {
        let first_tile = file.read_int()?;
        let num_tiles = file.read_int()?;
        let width = file.read_int()?;
        if legacy {
            // Formerly `isGDF`.
            file.read_int()?;
        }
        Ok(TextureClass {
            global_texture_class: -1,
            first_tile,
            num_tiles,
            width,
            name: file.read_ascii_string()?,
        })
    }

    /// `ParseBlendTileData`.
    fn parse_blend_tile_data<U>(
        &mut self,
        file: &mut ChunkInput<'_, U>,
        version: u16,
    ) -> io::Result<()> {
        let len = file.read_int()?;
        let size = self.data_size();
        if usize::try_from(len) != Ok(size) {
            return Err(invalid(format!("{len} blend tiles for {size} heights")));
        }
        self.flip_state_width = (self.width + 7) / 8;
        let flags = count(self.flip_state_width * self.height, "cliff flag size")?;
        self.cell_cliff_state = vec![0; flags];
        self.tile_ndxes = Self::read_shorts(file, size)?;
        self.blend_tile_ndxes = Self::read_shorts(file, size)?;
        self.extra_blend_tile_ndxes = if version >= K_BLEND_TILE_VERSION_6 {
            let extra = Self::read_shorts(file, size)?;
            if self.use_3way_terrain_blends == 0 {
                vec![0; size]
            } else {
                extra
            }
        } else {
            vec![0; size]
        };
        self.cliff_info_ndxes = if version >= K_BLEND_TILE_VERSION_5 {
            Self::read_shorts(file, size)?
        } else {
            vec![0; size]
        };
        if version >= K_BLEND_TILE_VERSION_7 {
            let (rows, stride) = (
                count(self.height, "height")?,
                self.flip_state_width as usize,
            );
            if version == K_BLEND_TILE_VERSION_7 {
                // The rows were saved (width + 1) / 8 bytes wide.
                let saved = count((self.width + 1) / 8, "cliff flag width")?;
                let data = file.read_array_of_bytes(rows * saved)?;
                for row in 0..rows {
                    self.cell_cliff_state[row * stride..row * stride + saved]
                        .copy_from_slice(&data[row * saved..(row + 1) * saved]);
                }
            } else {
                let data = file.read_array_of_bytes(rows * stride)?;
                self.cell_cliff_state.copy_from_slice(data);
            }
        } else {
            self.init_cliff_flags_from_heights();
        }
        self.num_bitmap_tiles = file.read_int()?;
        self.num_blended_tiles = file.read_int()?;
        self.num_cliff_info = if version >= K_BLEND_TILE_VERSION_5 {
            file.read_int()?
        } else {
            1
        };
        let blended = count(self.num_blended_tiles.max(1), "blend tile count")?;
        let cliffs = count(self.num_cliff_info.max(1), "cliff info count")?;
        if blended > NUM_BLEND_TILES || cliffs > NUM_CLIFF_INFO {
            return Err(invalid(format!(
                "{blended} blend tiles and {cliffs} cliff infos"
            )));
        }
        let classes = file.read_int()?;
        if classes > NUM_TEXTURE_CLASSES as i32 {
            return Err(invalid(format!("{classes} texture classes")));
        }
        self.texture_classes.clear();
        for _ in 0..classes {
            self.texture_classes
                .push(Self::read_texture_class(file, true)?);
        }
        self.num_edge_tiles = 0;
        self.edge_texture_classes.clear();
        if version >= K_BLEND_TILE_VERSION_4 {
            self.num_edge_tiles = file.read_int()?;
            let classes = file.read_int()?;
            if classes > NUM_TEXTURE_CLASSES as i32 {
                return Err(invalid(format!("{classes} edge texture classes")));
            }
            for _ in 0..classes {
                self.edge_texture_classes
                    .push(Self::read_texture_class(file, false)?);
            }
        }
        self.blended_tiles.truncate(1);
        for _ in 1..blended {
            let mut tile = BlendTileInfo {
                blend_ndx: file.read_int()?,
                horiz: file.read_byte()? as u8,
                vert: file.read_byte()? as u8,
                right_diagonal: file.read_byte()? as u8,
                left_diagonal: file.read_byte()? as u8,
                inverted: file.read_byte()? as u8,
                ..BlendTileInfo::default()
            };
            if self.use_3way_terrain_blends == 0 {
                tile.inverted &= !FLIPPED_MASK;
            }
            if version >= K_BLEND_TILE_VERSION_3 {
                tile.long_diagonal = file.read_byte()? as u8;
            }
            tile.custom_blend_edge_class = if version >= K_BLEND_TILE_VERSION_4 {
                file.read_int()?
            } else {
                -1
            };
            let flag = file.read_int()?;
            if flag != FLAG_VAL {
                return Err(invalid(format!("blend tile ends with {flag:#x}")));
            }
            self.blended_tiles.push(tile);
        }
        self.cliff_info.truncate(1);
        if version >= K_BLEND_TILE_VERSION_5 {
            for _ in 1..cliffs {
                let tile_index = file.read_int()? as i16;
                let mut uv = [0.0; 8];
                for value in &mut uv {
                    *value = file.read_real()?;
                }
                self.cliff_info.push(CliffInfo {
                    tile_index,
                    uv,
                    flip: file.read_byte()? != 0,
                    mutant: file.read_byte()? != 0,
                });
            }
        }
        if version == K_BLEND_TILE_VERSION_1 {
            let (width, height) = ((self.width + 1) / 2, (self.height + 1) / 2);
            for i in 0..height {
                for j in 0..width {
                    let to = (i * width + j) as usize;
                    self.tile_ndxes[to] = self.tile_ndxes[(2 * i * self.width + 2 * j) as usize];
                    self.blend_tile_ndxes[to] = 0;
                    self.extra_blend_tile_ndxes[to] = 0;
                    self.cliff_info_ndxes[to] = 0;
                }
            }
            self.num_blended_tiles = 1;
            self.num_cliff_info = 1;
            (self.width, self.height) = (width, height);
            // `m_dataSize` shrinks; the arrays keep their old length.
            self.data.truncate((width * height) as usize);
        }
        Ok(())
    }
}

fn parse_height_map_data_chunk(
    file: &mut ChunkInput<'_, WorldHeightMap>,
    info: &ChunkInfo,
    map: &mut WorldHeightMap,
) -> io::Result<bool> {
    map.parse_height_map_data(file, info.version, false)?;
    Ok(true)
}

/// `ParseSizeOnlyInChunk`, for passes that read only the logical data.
pub fn parse_size_only<U>(
    file: &mut ChunkInput<'_, U>,
    info: &ChunkInfo,
    map: &mut WorldHeightMap,
) -> io::Result<bool> {
    map.parse_height_map_data(file, info.version, true)?;
    Ok(true)
}

fn parse_blend_tile_data_chunk(
    file: &mut ChunkInput<'_, WorldHeightMap>,
    info: &ChunkInfo,
    map: &mut WorldHeightMap,
) -> io::Result<bool> {
    map.parse_blend_tile_data(file, info.version)?;
    Ok(true)
}

fn read_light<U>(file: &mut ChunkInput<'_, U>, light: &mut TerrainLighting) -> io::Result<()> {
    for value in light
        .ambient
        .iter_mut()
        .chain(&mut light.diffuse)
        .chain(&mut light.light_pos)
    {
        *value = file.read_real()?;
    }
    Ok(())
}

/// `ParseLightingDataChunk`: every light starts as the original's
/// placeholder (black, pointing down); the first terrain and object light
/// of each time of day are read, then the extra object lights from version
/// 2 and the extra terrain lights from version 3.
pub fn parse_lighting<U>(file: &mut ChunkInput<'_, U>, version: u16) -> io::Result<GlobalLighting> {
    let mut lighting = GlobalLighting {
        time_of_day: file.read_int()?,
        terrain_lighting: [[INIT_LIGHT; MAX_GLOBAL_LIGHTS]; 4],
        terrain_objects_lighting: [[INIT_LIGHT; MAX_GLOBAL_LIGHTS]; 4],
        shadow_color: None,
    };
    for time in 0..4 {
        read_light(file, &mut lighting.terrain_lighting[time][0])?;
        read_light(file, &mut lighting.terrain_objects_lighting[time][0])?;
        if version >= K_LIGHTING_VERSION_2 {
            for light in &mut lighting.terrain_objects_lighting[time][1..] {
                read_light(file, light)?;
            }
        }
        if version >= K_LIGHTING_VERSION_3 {
            for light in &mut lighting.terrain_lighting[time][1..] {
                read_light(file, light)?;
            }
        }
    }
    if !file.at_end_of_chunk() {
        lighting.shadow_color = Some(file.read_int()? as u32);
    }
    Ok(lighting)
}

fn parse_lighting_data_chunk(
    file: &mut ChunkInput<'_, WorldHeightMap>,
    info: &ChunkInfo,
    map: &mut WorldHeightMap,
) -> io::Result<bool> {
    map.lighting = Some(parse_lighting(file, info.version)?);
    Ok(true)
}

/// The `WorldInfo` chunk: the map's world dictionary.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct WorldInfo {
    pub dict: Dict,
    /// The dictionary's `weather` int, which replaces
    /// `GlobalData::m_weather`.
    pub weather: Option<i32>,
}

/// `ParseWorldDictDataChunk`. Looking up `weather` keys the name if
/// nothing has yet (`TheKey_weather` is keyed on first use).
pub fn parse_world_info<U>(
    file: &mut ChunkInput<'_, U>,
    name_keys: &mut NameKeyGenerator,
) -> io::Result<WorldInfo> {
    let dict = file.read_dict(name_keys)?;
    let weather = match dict.get(name_keys.name_to_key(b"weather")) {
        Some(&DictValue::Int(weather)) => Some(weather),
        _ => None,
    };
    Ok(WorldInfo { dict, weather })
}
