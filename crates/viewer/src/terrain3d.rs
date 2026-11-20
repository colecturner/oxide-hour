//! The 3D terrain's CPU side: the map's tiles packed into the terrain
//! texture, and one quad per height-map cell with its base tile, its blend
//! tile and the blend's corner alphas, the way `WorldHeightMap` and
//! `HeightMapRenderObjClass` build them.
//!
//! Ported: `readTexClass` / `countTiles` / `readTiles` (each texture class's
//! Targa cut into 64-pixel tiles in file row order),
//! `updateTileTexturePositions`' packing of the classes into the 2048-wide
//! terrain texture and `TerrainTextureClass::update`'s A1R5G5B5 texels, the
//! classes' wrapped 4-pixel borders, the box-filtered `MIP_LEVELS_3` and
//! the `SetLOD` of the texture reduction; `getUVForNdx`'s tile quadrants,
//! `getUVForTileIndex`'s cliff coordinates (`m_cliffInfo`) and its old
//! stretched-cliff adjustment, `getAlphaUVData`'s blend tile and corner
//! alphas with its triangle flip, the vertex positions
//! (`ADJUST_FROM_INDEX_TO_REAL`, the display height times
//! `MAP_HEIGHT_SCALE`), the per-vertex normal from the neighbouring heights
//! and `doTheLight`'s ambient plus diffuse lighting from the map's terrain
//! lights; the cloud (`TSCloudMed.tga`) and light map (`TSNoiseUrb.tga`)
//! textures `ST_TERRAIN_BASE_NOISE12` multiplies in. Not drawn: the extra
//! (three-way) blend layer and custom blend edges.

use oxide_hour_formats::texture::decode_tga;
use oxide_hour_formats::vfs::FileSystem;
use oxide_hour_map::height_map::{WorldHeightMap, FLIPPED_MASK, MAP_HEIGHT_SCALE};
use oxide_hour_viewer::MAP_XY_FACTOR;

/// `TILE_PIXEL_EXTENT`.
pub const TILE: usize = 64;
/// `TEXTURE_WIDTH`: the terrain texture's width in texels.
pub const TEXTURE_WIDTH: usize = 2048;
/// `TILE_OFFSET`: the border texels between two classes.
const TILE_OFFSET: usize = 8;
/// `TerrainTextureClass(height)`'s `MIP_LEVELS_3`.
const MIP_LEVELS: usize = 3;
/// `m_textureReductionFactor`: `GameLOD.ini`'s `TextureReductionFactor`
/// of the high `StaticGameLOD` the retail screenshots run at (the low
/// level's 1 would halve the texture); `update` gives it to `SetLOD`.
pub const TEXTURE_REDUCTION: usize = 0;
/// `INVERTED_MASK`.
const INVERTED_MASK: u8 = 0x1;
/// `TERRAIN_TGA_DIR_PATH`.
const TERRAIN_DIR: &[u8] = b"Art\\Terrain\\";
/// A missing tile's index.
pub const NO_TILE: u32 = u32::MAX;

/// A texture class's tiles and its place in the terrain texture.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct Class {
    pub first_tile: i32,
    pub num_tiles: i32,
    /// Tiles across (and down).
    pub width: i32,
    /// `positionInTexture`: the texel of its first tile's low-x, low-v
    /// corner, 0 when it found no room.
    pub position: [i32; 2],
}

/// The map's source tiles, `TILE * TILE` RGBA8 each, row 0 the first file
/// row read (the world's low-y edge of the tile), and where
/// `updateTileTexturePositions` puts them in the terrain texture.
#[derive(Debug, Clone, Default)]
pub struct Tiles {
    pub tiles: Vec<Option<Vec<u8>>>,
    pub classes: Vec<Class>,
    /// Each tile's `m_tileLocationInTexture` (0 when not placed).
    pub positions: Vec<[i32; 2]>,
    /// `m_terrainTexHeight`: the texture's height, a power of two.
    pub texture_height: usize,
    /// `CloudMapTerrainTextureClass`'s clouds, none at night.
    pub cloud: Option<NoiseTexture>,
    /// `LightMapTerrainTextureClass`'s noise.
    pub light_map: Option<NoiseTexture>,
}

/// A cloud or light map texture: its levels, top-down RGBA8, each half the
/// last.
#[derive(Debug, Clone, Default)]
pub struct NoiseTexture {
    pub width: usize,
    pub height: usize,
    pub levels: Vec<Vec<u8>>,
}

/// `TIME_OF_DAY_NIGHT`.
const TIME_OF_DAY_NIGHT: i32 = 4;

impl NoiseTexture {
    /// A texture under `Art\Textures\`, its `.dds` before its `.tga`.
    fn load(fs: &mut FileSystem, stem: &[u8]) -> Option<Self> {
        for ext in [&b".dds"[..], b".tga"] {
            let mut path = b"Art\\Textures\\".to_vec();
            path.extend_from_slice(stem);
            path.extend_from_slice(ext);
            let mut bytes = Vec::new();
            if !matches!(fs.copy(&path, &mut bytes), Ok(Some(_))) {
                continue;
            }
            let Ok(image) = oxide_hour_formats::texture::decode(&bytes) else {
                continue;
            };
            let image = image.into_top_down();
            let (width, height) = (image.width, image.height);
            return Some(Self {
                width,
                height,
                levels: crate::models::mip_levels(width as u32, height as u32, image.pixels),
            });
        }
        None
    }
}

/// `countTiles` without a half-tile pointer: whole 64-pixel tiles of a
/// 24- or 32-bit true-colour Targa, as a square count of at most 100.
fn count_tiles(width: usize, height: usize) -> usize {
    let (w, h) = (width / TILE, height / TILE);
    if w > 10 || h > 10 {
        return 0;
    }
    (1..=10)
        .rev()
        .find(|n| w >= *n && h >= *n)
        .map_or(0, |n| n * n)
}

impl Tiles {
    /// Each texture class's tiles, read as `readTexClass` does: the
    /// class's `TerrainType` texture under `Art\Terrain\`, cut into
    /// `width * width` tiles from `firstTile` when the file holds at least
    /// the class's `numTiles`; then placed as `getTerrainTexture` places
    /// them.
    pub fn load(
        map: &WorldHeightMap,
        types: Option<&oxide_hour_data::terrain::TerrainTypes>,
        fs: &mut FileSystem,
    ) -> Self {
        let count = usize::try_from(map.num_bitmap_tiles).unwrap_or(0);
        let mut tiles: Vec<Option<Vec<u8>>> = vec![None; count];
        for class in &map.texture_classes {
            let Some(terrain) = types.and_then(|t| t.find(&class.name)) else {
                continue;
            };
            let mut path = TERRAIN_DIR.to_vec();
            path.extend_from_slice(&terrain.texture);
            let mut bytes = Vec::new();
            if !matches!(fs.copy(&path, &mut bytes), Ok(Some(_))) {
                eprintln!("terrain: {} has no file", String::from_utf8_lossy(&path));
                continue;
            }
            let Ok(image) = decode_tga(&bytes) else {
                eprintln!("terrain: {} did not decode", String::from_utf8_lossy(&path));
                continue;
            };
            let available = count_tiles(image.width, image.height);
            let wanted = usize::try_from(class.num_tiles).unwrap_or(0);
            if available < wanted || wanted == 0 {
                continue;
            }
            let rows = (1..=10).rev().find(|n| n * n <= wanted).unwrap_or(1);
            if image.width / TILE < rows && image.height / TILE < rows {
                continue;
            }
            let first = usize::try_from(class.first_tile).unwrap_or(0);
            for tile in 0..rows * rows {
                let (tx, ty) = (tile % rows, tile / rows);
                let mut data = vec![0u8; TILE * TILE * 4];
                for y in 0..TILE {
                    let row = ty * TILE + y;
                    if row >= image.height {
                        continue;
                    }
                    for x in 0..TILE {
                        let column = tx * TILE + x;
                        if column >= image.width {
                            continue;
                        }
                        data[(y * TILE + x) * 4..][..4].copy_from_slice(&image.pixel(column, row));
                    }
                }
                if let Some(slot) = tiles.get_mut(first + tile) {
                    *slot = Some(data);
                }
            }
        }
        let classes = map
            .texture_classes
            .iter()
            .map(|c| Class {
                first_tile: c.first_tile,
                num_tiles: c.num_tiles,
                width: c.width,
                position: [0, 0],
            })
            .collect();
        let mut placed = Self::placed(tiles, classes);
        let night = map
            .lighting
            .as_ref()
            .is_some_and(|l| l.time_of_day == TIME_OF_DAY_NIGHT);
        if !night {
            placed.cloud = NoiseTexture::load(fs, b"TSCloudMed");
        }
        placed.light_map = NoiseTexture::load(fs, b"TSNoiseUrb");
        placed
    }

    /// The tiles placed by `updateTileTexturePositions`: the classes from
    /// the widest down, each in the first open square found by checking
    /// only each grid row's first open cell, `TILE_OFFSET / 2` texels in;
    /// a class's tile row `j` goes `width - 1 - j` tiles down.
    pub fn placed(tiles: Vec<Option<Vec<u8>>>, mut classes: Vec<Class>) -> Self {
        const PER_ROW: usize = TEXTURE_WIDTH / (TILE + TILE_OFFSET);
        let mut open = [[true; PER_ROW]; PER_ROW];
        let mut positions = vec![[0i32; 2]; tiles.len()];
        let mut max_height = 0usize;
        for tile_width in (1..=PER_ROW).rev() {
            for class in &mut classes {
                if usize::try_from(class.width).ok() != Some(tile_width) {
                    continue;
                }
                let width = tile_width;
                let mut found = None;
                'rows: for row in 0..PER_ROW + 1 - width {
                    for column in 0..PER_ROW + 1 - width {
                        if open[row][column] {
                            let free =
                                (0..width).all(|i| (0..width).all(|j| open[row + j][column + i]));
                            if free {
                                found = Some((row, column));
                                break 'rows;
                            }
                            break;
                        }
                    }
                }
                let Some((row, column)) = found else {
                    class.position = [0, 0];
                    continue;
                };
                let x_origin = TILE_OFFSET / 2 + column * (TILE + TILE_OFFSET);
                let y_origin = TILE_OFFSET / 2 + row * (TILE + TILE_OFFSET);
                class.position = [x_origin as i32, y_origin as i32];
                max_height = max_height.max(y_origin + width * TILE + TILE_OFFSET / 2);
                for i in 0..width {
                    for j in 0..width {
                        open[row + j][column + i] = false;
                        let Ok(ndx) = usize::try_from(class.first_tile + (i + j * width) as i32)
                        else {
                            continue;
                        };
                        if let (Some(Some(_)), Some(at)) = (tiles.get(ndx), positions.get_mut(ndx))
                        {
                            *at = [
                                (x_origin + i * TILE) as i32,
                                (y_origin + (width - j - 1) * TILE) as i32,
                            ];
                        }
                    }
                }
            }
        }
        Self {
            tiles,
            classes,
            positions,
            texture_height: max_height.max(1).next_power_of_two(),
            cloud: None,
            light_map: None,
        }
    }

    /// The terrain texture as `TerrainTextureClass::update` fills it: each
    /// placed tile's rows upside down (the texture's v runs against the
    /// world's y) as A1R5G5B5, each class's 4-texel border wrapped from its
    /// far side, then `D3DXFilterTexture`'s box-filtered levels; the levels
    /// from `SetLOD(TEXTURE_REDUCTION)` on, expanded to RGBA8.
    pub fn atlas(&self) -> Atlas {
        let (width, height) = (TEXTURE_WIDTH, self.texture_height);
        // 5-bit channels; alpha is always set.
        let mut texels = vec![[0u8; 3]; width * height];
        for (tile, at) in self.tiles.iter().zip(&self.positions) {
            let Some(tile) = tile else { continue };
            if at[0] <= 0 {
                continue;
            }
            let (x0, y0) = (at[0] as usize, at[1] as usize);
            for j in 0..TILE {
                let source = &tile[(TILE - 1 - j) * TILE * 4..][..TILE * 4];
                for i in 0..TILE {
                    let p = &source[i * 4..][..3];
                    texels[(y0 + j) * width + x0 + i] = [p[0] >> 3, p[1] >> 3, p[2] >> 3];
                }
            }
        }
        for class in &self.classes {
            if class.position[0] <= 0 {
                continue;
            }
            let (ox, oy) = (class.position[0] as usize, class.position[1] as usize);
            let w = class.width.max(0) as usize * TILE;
            for j in 0..w {
                let row = (oy + j) * width + ox;
                for k in 0..4 {
                    texels[row - 4 + k] = texels[row + w - 4 + k];
                    texels[row + w + k] = texels[row + k];
                }
            }
            for j in 0..4 {
                let before = oy - j - 1;
                let after = oy + j;
                for k in 0..w + 8 {
                    let x = ox - 4 + k;
                    texels[before * width + x] = texels[(before + w) * width + x];
                    texels[(after + w) * width + x] = texels[after * width + x];
                }
            }
        }
        let mut levels = vec![(width, height, texels)];
        while levels.len() < MIP_LEVELS {
            let (w, h, last) = levels.last().unwrap();
            let (w2, h2) = ((w / 2).max(1), (h / 2).max(1));
            let mut next = vec![[0u8; 3]; w2 * h2];
            for y in 0..h2 {
                for x in 0..w2 {
                    let at = |dx: usize, dy: usize| {
                        last[((2 * y + dy).min(h - 1)) * w + (2 * x + dx).min(w - 1)]
                    };
                    for c in 0..3 {
                        let sum: u32 = [at(0, 0), at(1, 0), at(0, 1), at(1, 1)]
                            .iter()
                            .map(|t| u32::from(t[c]))
                            .sum();
                        next[y * w2 + x][c] = ((sum + 2) / 4) as u8;
                    }
                }
            }
            levels.push((w2, h2, next));
        }
        let expand = |c: u8| (c << 3) | (c >> 2);
        Atlas {
            cloud: self.cloud.clone(),
            light_map: self.light_map.clone(),
            levels: levels
                .into_iter()
                .skip(TEXTURE_REDUCTION)
                .map(|(w, h, texels)| {
                    let rgba = texels
                        .iter()
                        .flat_map(|t| [expand(t[0]), expand(t[1]), expand(t[2]), 255])
                        .collect();
                    (w, h, rgba)
                })
                .collect(),
        }
    }

    /// `getUVForNdx` for a quarter tile: `(minU, minV, maxU, maxV)` of
    /// tile `ndx >> 2`'s quadrant, its right half when bit 0 is set and its
    /// upper (high-y, low-v) half when bit 1 is; zero for a missing tile.
    fn uv_for_ndx(&self, ndx: i16) -> [f32; 4] {
        let base = (ndx >> 2) as usize;
        if !matches!(self.tiles.get(base), Some(Some(_))) {
            return [0.0; 4];
        }
        let pos = self.positions[base];
        let height = self.texture_height as f32;
        let (mut nu, mut nv) = (pos[0] as f32, pos[1] as f32);
        let (mut xu, mut xv) = (nu + TILE as f32, nv + TILE as f32);
        nu /= TEXTURE_WIDTH as f32;
        nv /= height;
        xu /= TEXTURE_WIDTH as f32;
        xv /= height;
        let (mid_x, mid_y) = ((nu + xu) / 2.0, (nv + xv) / 2.0);
        if ndx & 2 != 0 {
            xv = mid_y;
        } else {
            nv = mid_y;
        }
        if ndx & 1 != 0 {
            nu = mid_x;
        } else {
            xu = mid_x;
        }
        [nu, nv, xu, xv]
    }

    /// The texture class holding tile `base`.
    fn class_of(&self, base: i32) -> Option<&Class> {
        self.classes
            .iter()
            .find(|c| base >= c.first_tile && base < c.first_tile + c.num_tiles)
    }
}

/// The terrain texture's levels, each `(width, height, RGBA8)`.
pub struct Atlas {
    pub levels: Vec<(usize, usize, Vec<u8>)>,
    pub cloud: Option<NoiseTexture>,
    pub light_map: Option<NoiseTexture>,
}

/// One terrain vertex.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Vertex {
    pub position: [f32; 3],
    /// `doTheLight`'s colour.
    pub light: [f32; 3],
    /// The base and blend tiles' terrain texture coordinates (`u1, v1`
    /// and `u2, v2`).
    pub base_uv: [f32; 2],
    pub blend_uv: [f32; 2],
    /// The blend tile's weight.
    pub alpha: f32,
    pub base_tile: u32,
    pub blend_tile: u32,
}

/// The size of [`Vertex`] on the GPU.
pub const VERTEX_BYTES: usize = 13 * 4;

impl Vertex {
    pub fn write(&self, out: &mut Vec<u8>) {
        for v in self
            .position
            .iter()
            .chain(&self.light)
            .chain(&self.base_uv)
            .chain(&self.blend_uv)
            .chain(std::iter::once(&self.alpha))
        {
            out.extend_from_slice(&v.to_le_bytes());
        }
        out.extend_from_slice(&self.base_tile.to_le_bytes());
        out.extend_from_slice(&self.blend_tile.to_le_bytes());
    }
}

/// The terrain's quads (4 vertices a cell, corners at (x, y), (x+1, y),
/// (x+1, y+1), (x, y+1)) and their triangles.
pub struct Mesh {
    pub vertices: Vec<Vertex>,
    pub indices: Vec<u32>,
    /// `renderExtraBlendTiles`' pass over the cells where three textures
    /// meet: each triangle's corners as position, atlas `(u, v)` and the
    /// static diffuse with the blend's alpha.
    pub extra_blend: Vec<ExtraBlendVertex>,
}

/// A corner of an extra blend tile's triangle.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ExtraBlendVertex {
    pub position: [f32; 3],
    pub uv: [f32; 2],
    pub colour: [f32; 4],
}

/// A tile's index for the shader: [`NO_TILE`] when it has no texture.
fn tile_id(ndx: i16, tiles: &Tiles) -> u32 {
    let base = (ndx >> 2) as usize;
    match tiles.tiles.get(base) {
        Some(Some(_)) => base as u32,
        _ => NO_TILE,
    }
}

/// `getUVForTileIndex`: the corners' `(U, V)` of tile quarter `tile_ndx`
/// on cell `ndx` (an index into the height data), and whether a cliff
/// stretched them. With `AdjustCliffTextures`, a cell with cliff info whose
/// tile shares its texture class takes the info's coordinates (and its
/// flip); else a cell steep enough has the old adjustment: a single low or
/// high corner pulled along v, or with two up and two down, each side
/// stretched by its slope's length.
fn uv_for_tile_index(
    map: &WorldHeightMap,
    tiles: &Tiles,
    ndx: usize,
    tile_ndx: i16,
) -> ([f32; 4], [f32; 4], bool) {
    const STRETCH_LIMIT: f32 = 1.5;
    const TILE_LIMIT: f32 = 4.0;
    const TALL_STRETCH_LIMIT: f32 = 2.0;
    const DIAMOND_STRETCH_LIMIT: f32 = 2.4;
    const HEIGHT_SCALE: f32 = MAP_HEIGHT_SCALE / MAP_XY_FACTOR;
    let [nu, nv, xu, xv] = tiles.uv_for_ndx(tile_ndx);
    let mut u = [nu, xu, xu, nu];
    let mut v = [xv, xv, nv, nv];
    if nu == 0.0 {
        return (u, v, false);
    }
    let info = map
        .cliff_info_ndxes
        .get(ndx)
        .copied()
        .filter(|c| *c != 0)
        .and_then(|c| map.cliff_info.get(c as usize));
    if let Some(info) = info {
        let class = tiles.class_of(i32::from(tile_ndx >> 2));
        let ndx2 = i32::from(info.tile_index >> 2);
        if let Some(class) =
            class.filter(|c| ndx2 >= c.first_tile && ndx2 < c.first_tile + c.num_tiles)
        {
            let height = tiles.texture_height as f32;
            let min_u = class.position[0] as f32 / TEXTURE_WIDTH as f32;
            let max_v = (class.position[1] + class.width * TILE as i32) as f32 / height;
            // `TEXTURE_WIDTH / m_terrainTexHeight`, in integers.
            let v_factor = (TEXTURE_WIDTH / tiles.texture_height.max(1)) as f32;
            for c in 0..4 {
                u[c] = info.uv[2 * c] + min_u;
                v[c] = info.uv[2 * c + 1] * v_factor + max_v;
            }
            return (u, v, info.flip);
        }
    }
    let width = map.width.max(0) as usize;
    if ndx + width + 1 >= map.data.len() {
        return (u, v, true);
    }
    let h = [
        i32::from(map.data[ndx]),
        i32::from(map.data[ndx + 1]),
        i32::from(map.data[ndx + width + 1]),
        i32::from(map.data[ndx + width]),
    ];
    let (min_h, max_h) = (*h.iter().min().unwrap(), *h.iter().max().unwrap());
    let delta_h = max_h - min_h;
    let below_limit = min_h + (2 * delta_h + 1) / 3;
    let above_limit = min_h + (delta_h + 1) / 3;
    let below = h.iter().filter(|z| **z < below_limit).count();
    let above = h.iter().filter(|z| **z > above_limit).count();
    let stretch = delta_h as f32 * HEIGHT_SCALE;
    if stretch < STRETCH_LIMIT {
        return (u, v, false);
    }
    let base = i32::from(tile_ndx >> 2);
    let Some(class) = tiles
        .classes
        .iter()
        .filter(|c| c.first_tile >= 0)
        .find(|c| base >= c.first_tile && base < c.first_tile + c.num_tiles)
    else {
        return (u, v, false);
    };
    let height = tiles.texture_height as f32;
    let nvb = class.position[1] as f32 / height;
    let xub = (class.position[0] + class.width * TILE as i32) as f32 / TEXTURE_WIDTH as f32;
    let xvb = (class.position[1] + class.width * TILE as i32) as f32 / height;
    let divisor = (TILE_LIMIT / stretch).clamp(1.0, TILE_LIMIT);
    let delta_v = xvb - nvb;
    if above != 1 && below != 1 && (above != 2 || below != 2) && stretch < DIAMOND_STRETCH_LIMIT {
        return (u, v, false);
    }
    let pull = |v: &mut [f32; 4], corner: usize| {
        v[corner] = if corner < 2 {
            nv + delta_v / divisor
        } else {
            xv - delta_v / divisor
        };
    };
    if below == 1 || above > below {
        // One low corner.
        if let Some(c) = h.iter().position(|z| *z == min_h) {
            pull(&mut v, c);
        }
    } else if above == 1 || below > above {
        // One high corner.
        if let Some(c) = h.iter().position(|z| *z == max_h) {
            pull(&mut v, c);
        }
    } else {
        // Two up and two down.
        if stretch < TALL_STRETCH_LIMIT {
            return (u, v, false);
        }
        let side = |dz: i32, extent: f32| {
            let d = dz as f32 * HEIGHT_SCALE;
            let mut d = (1.0 + d * d).sqrt();
            if d < STRETCH_LIMIT {
                d = 1.0;
            }
            d.min(TILE_LIMIT) * extent
        };
        let dx = side(h[3] - h[2], xu - nu);
        let dy = side(h[3] - h[0], xv - nv);
        u = [nu, nu + dx, nu + dx, nu];
        v = [nv + dy, nv + dy, nv, nv];
        let dx = side(h[1] - h[0], xu - nu);
        let dy = side(h[2] - h[1], xv - nv);
        u[1] = u[0] + dx;
        v[1] = v[3] + dy;
    }
    // Keep it within the class's texels.
    let adj_v = v.iter().fold(0.0f32, |a, v| a.max(nvb - v));
    for v in &mut v {
        *v += adj_v;
    }
    let adj_u = u.iter().fold(0.0f32, |a, u| a.max(u - xub));
    let adj_v = v.iter().fold(0.0f32, |a, v| a.max(v - xvb));
    for c in 0..4 {
        u[c] -= adj_u;
        v[c] -= adj_v;
    }
    (u, v, true)
}

/// A cell's `getUVData` and `getAlphaUVData`.
struct CellUv {
    u: [f32; 4],
    v: [f32; 4],
    blend_u: [f32; 4],
    blend_v: [f32; 4],
    alpha: [u8; 4],
    flip: bool,
}

/// `getUVData` and `getAlphaUVData` for the cell at map index `x`, `y`:
/// a blend's tile, corner alphas and flip; a cliff-stretched tile flips
/// to the cell's steeper diagonal instead.
fn cell_uv(map: &WorldHeightMap, tiles: &Tiles, x: i32, y: i32) -> CellUv {
    let ndx = (y * map.width + x) as usize;
    let tile_ndx = map.tile_ndxes.get(ndx).copied().unwrap_or(0);
    let (u, v, _) = uv_for_tile_index(map, tiles, ndx, tile_ndx);
    let blend = map
        .blend_tile_ndxes
        .get(ndx)
        .copied()
        .filter(|b| *b != 0)
        .and_then(|b| map.blended_tiles.get(b as usize));
    let (alpha, mut flip) = blend.map_or(([0; 4], false), blend_alphas);
    let blend_ndx = blend.map_or(tile_ndx, |b| b.blend_ndx as i16);
    let (blend_u, blend_v, stretched) = uv_for_tile_index(map, tiles, ndx, blend_ndx);
    if stretched {
        flip = height_flip(map, x, y);
    }
    CellUv {
        u,
        v,
        blend_u,
        blend_v,
        alpha,
        flip,
    }
}

/// Whether the cell at map index `x`, `y` runs its diagonal from corner 1
/// to 3 (`getFlipState`, from `getAlphaUVData`'s flip). Without the
/// tiles, every tile counts as present.
pub fn cell_flip(map: &WorldHeightMap, x: i32, y: i32) -> bool {
    if x < 0 || y < 0 || x >= map.width - 1 || y >= map.height - 1 {
        return false;
    }
    thread_local! {
        /// The last map's placement, keyed by its address and classes.
        static PLACED: std::cell::RefCell<Option<(usize, Vec<Class>, Tiles)>> =
            const { std::cell::RefCell::new(None) };
    }
    let key = std::ptr::from_ref(map) as usize;
    let classes: Vec<Class> = map
        .texture_classes
        .iter()
        .map(|c| Class {
            first_tile: c.first_tile,
            num_tiles: c.num_tiles,
            width: c.width,
            position: [0, 0],
        })
        .collect();
    PLACED.with(|placed| {
        let mut placed = placed.borrow_mut();
        let fresh = placed
            .as_ref()
            .is_some_and(|(k, c, _)| *k == key && *c == classes);
        if !fresh {
            let tiles = Tiles::placed(
                vec![Some(Vec::new()); usize::try_from(map.num_bitmap_tiles).unwrap_or(0)],
                classes.clone(),
            );
            *placed = Some((key, classes, tiles));
        }
        let (_, _, tiles) = placed.as_ref().unwrap();
        cell_uv(map, tiles, x, y).flip
    })
}

fn height_flip(map: &WorldHeightMap, x: i32, y: i32) -> bool {
    let corners = [(x, y), (x + 1, y), (x + 1, y + 1), (x, y + 1)];
    let z = |c: usize| i32::from(map.get_height(corners[c].0, corners[c].1));
    (z(0) - z(2)).abs() > (z(1) - z(3)).abs()
}

/// `getAlphaUVData`'s corner alphas and whether the blend flips the
/// cell's triangles.
pub fn blend_alphas(info: &oxide_hour_map::height_map::BlendTileInfo) -> ([u8; 4], bool) {
    let mut alpha = [0u8; 4];
    let mut flip = false;
    let inverted = info.inverted & INVERTED_MASK != 0;
    if info.horiz != 0 {
        flip = info.inverted & FLIPPED_MASK != 0;
        if inverted {
            alpha[0] = 255;
            alpha[3] = 255;
        } else {
            alpha[1] = 255;
            alpha[2] = 255;
        }
    }
    if info.vert != 0 {
        flip = info.inverted & FLIPPED_MASK != 0;
        if inverted {
            alpha[0] = 255;
            alpha[1] = 255;
        } else {
            alpha[2] = 255;
            alpha[3] = 255;
        }
    }
    if info.right_diagonal != 0 {
        if inverted {
            alpha[1] = 255;
            if info.long_diagonal != 0 {
                alpha[0] = 255;
                alpha[2] = 255;
            }
        } else {
            flip = true;
            alpha[2] = 255;
            if info.long_diagonal != 0 {
                alpha[1] = 255;
                alpha[3] = 255;
            }
        }
    }
    if info.left_diagonal != 0 {
        if inverted {
            flip = true;
            alpha[0] = 255;
            if info.long_diagonal != 0 {
                alpha[1] = 255;
                alpha[3] = 255;
            }
        } else {
            alpha[3] = 255;
            if info.long_diagonal != 0 {
                alpha[0] = 255;
                alpha[2] = 255;
            }
        }
    }
    if info.custom_blend_edge_class >= 0 {
        return ([0; 4], false);
    }
    (alpha, flip)
}

/// A direction's unit vector.
fn normalize(v: [f32; 3]) -> [f32; 3] {
    let length = (v[0] * v[0] + v[1] * v[1] + v[2] * v[2]).sqrt();
    if length == 0.0 {
        return [0.0, 0.0, 1.0];
    }
    v.map(|c| c / length)
}

/// `doTheLight` without the dynamic lights: the first terrain light's
/// ambient plus each light's diffuse times the normal's dot with its ray
/// (`-lightPos`, as stored: not normalized), that clamped to [0, 1]; the
/// sum clamped, then `REAL_TO_INT(shade * 255)` truncates it to a byte.
fn light(map: &WorldHeightMap, normal: [f32; 3]) -> [f32; 3] {
    let Some(lighting) = &map.lighting else {
        let shade = 0.35
            + 0.65
                * normalize([0.4, -0.3, 1.0])
                    .iter()
                    .zip(normal)
                    .map(|(a, b)| a * b)
                    .sum::<f32>()
                    .max(0.0);
        return [shade; 3];
    };
    let time = usize::try_from(lighting.time_of_day - 1)
        .unwrap_or(1)
        .min(3);
    let lights = &lighting.terrain_lighting[time];
    let mut colour = lights[0].ambient;
    for l in lights {
        let ray = l.light_pos.map(|c| -c);
        let shade = (ray[0] * normal[0] + ray[1] * normal[1] + ray[2] * normal[2]).clamp(0.0, 1.0);
        for (c, d) in colour.iter_mut().zip(l.diffuse) {
            *c += shade * d;
        }
    }
    colour.map(|c| (c.clamp(0.0, 1.0) * 255.0).trunc() / 255.0)
}

/// The world position of height-map sample `(x, y)`.
pub fn sample_position(map: &WorldHeightMap, x: i32, y: i32) -> [f32; 3] {
    [
        (x - map.border_size) as f32 * MAP_XY_FACTOR,
        (y - map.border_size) as f32 * MAP_XY_FACTOR,
        f32::from(map.get_height(x, y)) * MAP_HEIGHT_SCALE,
    ]
}

/// The normal at sample `(x, y)` from its neighbours' heights, as the
/// height map's `l2r` and `n2f` vectors make it.
fn sample_normal(map: &WorldHeightMap, x: i32, y: i32) -> [f32; 3] {
    let h = |x: i32, y: i32| {
        f32::from(map.get_height(x.clamp(0, map.width - 1), y.clamp(0, map.height - 1)))
    };
    let dx = MAP_HEIGHT_SCALE * (h(x + 1, y) - h(x - 1, y));
    let dy = MAP_HEIGHT_SCALE * (h(x, y + 1) - h(x, y - 1));
    let span = 2.0 * MAP_XY_FACTOR;
    // (span, 0, dx) x (0, span, dy).
    normalize([-dx * span, -dy * span, span * span])
}

/// Every cell's quad.
pub fn build_mesh(map: &WorldHeightMap, tiles: &Tiles) -> Mesh {
    let (w, h) = (map.width, map.height);
    let cells = usize::try_from((w - 1).max(0) * (h - 1).max(0)).unwrap_or(0);
    let mut vertices = Vec::with_capacity(cells * 4);
    let mut indices = Vec::with_capacity(cells * 6);
    let mut lights = vec![[0.0f32; 3]; usize::try_from(w * h).unwrap_or(0)];
    for y in 0..h {
        for x in 0..w {
            lights[(y * w + x) as usize] = light(map, sample_normal(map, x, y));
        }
    }
    for y in 0..h - 1 {
        for x in 0..w - 1 {
            let ndx = (y * w + x) as usize;
            let tile_ndx = map.tile_ndxes.get(ndx).copied().unwrap_or(0);
            let blend_ndx = map
                .blend_tile_ndxes
                .get(ndx)
                .copied()
                .filter(|b| *b != 0)
                .and_then(|b| map.blended_tiles.get(b as usize))
                .map_or(tile_ndx, |b| b.blend_ndx as i16);
            let cell = cell_uv(map, tiles, x, y);
            let corners = [(x, y), (x + 1, y), (x + 1, y + 1), (x, y + 1)];
            let first = vertices.len() as u32;
            for (c, &(cx, cy)) in corners.iter().enumerate() {
                vertices.push(Vertex {
                    position: sample_position(map, cx, cy),
                    light: lights[(cy * w + cx) as usize],
                    base_uv: [cell.u[c], cell.v[c]],
                    blend_uv: [cell.blend_u[c], cell.blend_v[c]],
                    alpha: f32::from(cell.alpha[c]) / 255.0,
                    base_tile: tile_id(tile_ndx, tiles),
                    blend_tile: tile_id(blend_ndx, tiles),
                });
            }
            // The index buffer's (0, 2, 3), (0, 1, 2); a flip rotates the
            // corners so the diagonal runs 1-3.
            let order: [u32; 6] = if cell.flip {
                [1, 3, 0, 1, 2, 3]
            } else {
                [0, 2, 3, 0, 1, 2]
            };
            indices.extend(order.iter().map(|i| first + i));
        }
    }
    let extra_blend = extra_blend_tiles(map, tiles, &lights);
    Mesh {
        vertices,
        indices,
        extra_blend,
    }
}

/// `renderExtraBlendTiles` over the whole map: each cell with an extra
/// blend (`getExtraAlphaUVData`) as two triangles of its third texture,
/// the corners' alphas from the blend, the diagonal flipped as the blend
/// asks or, on a cliff-stretched tile, when the 0-2 drop is the larger.
fn extra_blend_tiles(
    map: &WorldHeightMap,
    tiles: &Tiles,
    lights: &[[f32; 3]],
) -> Vec<ExtraBlendVertex> {
    let w = map.width;
    let mut out = Vec::new();
    for y in 0..map.height - 1 {
        for x in 0..w - 1 {
            let ndx = (y * w + x) as usize;
            let Some(blend) = map
                .extra_blend_tile_ndxes
                .get(ndx)
                .copied()
                .filter(|b| *b != 0)
                .and_then(|b| map.blended_tiles.get(b as usize))
            else {
                continue;
            };
            let (u, v, cliff) = uv_for_tile_index(map, tiles, ndx, blend.blend_ndx as i16);
            let (alpha, mut flip) = blend_alphas(blend);
            let corners = [(x, y), (x + 1, y), (x + 1, y + 1), (x, y + 1)];
            let z =
                |c: usize| f32::from(map.get_height(corners[c].0, corners[c].1)) * MAP_HEIGHT_SCALE;
            if cliff && (z(0) - z(2)).abs() > (z(1) - z(3)).abs() {
                flip = true;
            }
            let order: [usize; 6] = if flip {
                [1, 3, 0, 1, 2, 3]
            } else {
                [0, 2, 3, 0, 1, 2]
            };
            for c in order {
                let (cx, cy) = corners[c];
                let l = lights[(cy * w + cx) as usize];
                out.push(ExtraBlendVertex {
                    position: sample_position(map, cx, cy),
                    uv: [u[c], v[c]],
                    colour: [l[0], l[1], l[2], f32::from(alpha[c]) / 255.0],
                });
            }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use oxide_hour_map::height_map::BlendTileInfo;

    #[test]
    fn terrain_light_keeps_the_unnormalized_ray_and_truncates_to_a_byte() {
        use oxide_hour_map::height_map::{GlobalLighting, TerrainLighting};
        let off = TerrainLighting {
            ambient: [0.0; 3],
            diffuse: [0.0; 3],
            light_pos: [0.0, 0.0, -1.0],
        };
        let mut lights = [off; 3];
        lights[0] = TerrainLighting {
            ambient: [0.1, 0.2, 0.3],
            diffuse: [1.0, 0.5, 0.2],
            light_pos: [0.0, 0.0, -0.5],
        };
        // A second light's ray longer than one is clamped to one.
        lights[1] = TerrainLighting {
            ambient: [0.9; 3],
            diffuse: [0.1, 0.1, 0.1],
            light_pos: [0.0, 0.0, -3.0],
        };
        let map = WorldHeightMap {
            lighting: Some(GlobalLighting {
                time_of_day: 2,
                terrain_lighting: [[off; 3], lights, [off; 3], [off; 3]],
                terrain_objects_lighting: [[off; 3]; 4],
                shadow_color: None,
            }),
            ..WorldHeightMap::default()
        };
        let c = light(&map, [0.0, 0.0, 1.0]);
        // Red: 0.1 + 0.5 + 0.1 = 0.7, 178.5 truncated to 178.
        let byte = |v: f32| (v * 255.0).trunc() / 255.0;
        assert_eq!(c[0], byte(0.1 + 0.5 * 1.0 + 0.1));
        assert_eq!(c[0], 178.0 / 255.0);
        assert_eq!(c[1], byte(0.2 + 0.5 * 0.5 + 0.1));
        assert_eq!(c[2], byte(0.3 + 0.5 * 0.2 + 0.1));
        // Facing away adds nothing but the first ambient.
        assert_eq!(light(&map, [0.0, 0.0, -1.0])[2], byte(0.3));
    }

    #[test]
    fn an_extra_blend_tile_draws_its_third_texture_by_the_blends_alphas() {
        let class = Class {
            first_tile: 0,
            num_tiles: 1,
            width: 1,
            position: [0, 0],
        };
        let tiles = Tiles::placed(vec![Some(Vec::new())], vec![class]);
        let blend = BlendTileInfo {
            blend_ndx: 1,
            right_diagonal: 1,
            custom_blend_edge_class: -1,
            ..BlendTileInfo::default()
        };
        let map = WorldHeightMap {
            width: 3,
            height: 3,
            data: vec![0; 9],
            tile_ndxes: vec![0; 9],
            blend_tile_ndxes: vec![0; 9],
            extra_blend_tile_ndxes: vec![0, 0, 0, 0, 1, 0, 0, 0, 0],
            cliff_info_ndxes: vec![0; 9],
            blended_tiles: vec![BlendTileInfo::default(), blend],
            ..WorldHeightMap::default()
        };
        let lights = vec![[0.5; 3]; 9];
        let v = extra_blend_tiles(&map, &tiles, &lights);
        // Only the cell at (1, 1); an uninverted right diagonal flips and
        // keeps corner 2.
        assert_eq!(v.len(), 6);
        let corner = |p: [f32; 3]| v.iter().find(|c| c.position == p).unwrap();
        assert_eq!(v[0].position, [2.0 * MAP_XY_FACTOR, MAP_XY_FACTOR, 0.0]);
        assert_eq!(
            corner([2.0 * MAP_XY_FACTOR, 2.0 * MAP_XY_FACTOR, 0.0]).colour,
            [0.5, 0.5, 0.5, 1.0]
        );
        assert_eq!(corner([MAP_XY_FACTOR, MAP_XY_FACTOR, 0.0]).colour[3], 0.0);
    }

    #[test]
    fn count_tiles_takes_the_largest_square_of_whole_tiles() {
        assert_eq!(count_tiles(128, 128), 4);
        assert_eq!(count_tiles(256, 128), 4);
        assert_eq!(count_tiles(640, 640), 100);
        assert_eq!(count_tiles(704, 64), 0);
        assert_eq!(count_tiles(32, 32), 0);
    }

    #[test]
    fn classes_pack_widest_first_with_their_rows_upside_down() {
        let class = |first_tile, width| Class {
            first_tile,
            num_tiles: width * width,
            width,
            position: [0, 0],
        };
        let tiles = Tiles::placed(vec![Some(Vec::new()); 5], vec![class(0, 1), class(1, 2)]);
        // The 2-wide class goes first, at the corner; the 1-wide one next
        // to it.
        assert_eq!(tiles.classes[1].position, [4, 4]);
        assert_eq!(tiles.classes[0].position, [4 + 2 * 72, 4]);
        // Tile row 0 of the class is the lower one in the texture.
        assert_eq!(tiles.positions[1], [4, 4 + 64]);
        assert_eq!(tiles.positions[3], [4, 4]);
        assert_eq!(tiles.positions[4], [68, 4]);
        assert_eq!(tiles.texture_height, 256);
        // Quarter 3 of tile 1: its right, upper (low-v) half.
        let [nu, nv, xu, xv] = tiles.uv_for_ndx((1 << 2) | 3);
        assert_eq!(
            [nu * 2048.0, nv * 256.0, xu * 2048.0, xv * 256.0],
            [36.0, 68.0, 68.0, 100.0]
        );
        assert_eq!(tiles.uv_for_ndx(9 << 2), [0.0; 4]);
    }

    #[test]
    fn blend_alphas_follow_get_alpha_uv_data() {
        let base = BlendTileInfo {
            blend_ndx: 0,
            horiz: 0,
            vert: 0,
            right_diagonal: 0,
            left_diagonal: 0,
            inverted: 0,
            long_diagonal: 0,
            custom_blend_edge_class: -1,
        };
        let horiz = BlendTileInfo { horiz: 1, ..base };
        assert_eq!(blend_alphas(&horiz), ([0, 255, 255, 0], false));
        let inverted = BlendTileInfo {
            horiz: 1,
            inverted: INVERTED_MASK | FLIPPED_MASK,
            ..base
        };
        assert_eq!(blend_alphas(&inverted), ([255, 0, 0, 255], true));
        let right = BlendTileInfo {
            right_diagonal: 1,
            long_diagonal: 1,
            ..base
        };
        assert_eq!(blend_alphas(&right), ([0, 255, 255, 255], true));
        let custom = BlendTileInfo {
            horiz: 1,
            custom_blend_edge_class: 2,
            ..base
        };
        assert_eq!(blend_alphas(&custom), ([0; 4], false));
    }

    #[test]
    fn the_atlas_is_5_bit_with_wrapped_borders_and_three_levels() {
        let mut tile = [200u8, 100, 50, 255].repeat(TILE * TILE);
        // The tile's last row (its high-y edge) is black.
        for p in tile[(TILE - 1) * TILE * 4..].chunks_mut(4) {
            p.copy_from_slice(&[0, 0, 0, 255]);
        }
        let tiles = Tiles::placed(
            vec![Some(tile)],
            vec![Class {
                first_tile: 0,
                num_tiles: 1,
                width: 1,
                position: [0, 0],
            }],
        );
        let atlas = tiles.atlas();
        assert_eq!(atlas.levels.len(), MIP_LEVELS - TEXTURE_REDUCTION);
        let (w, _, top) = &atlas.levels[0];
        let at = |x: usize, y: usize| &top[(y * w + x) * 4..][..4];
        // 200 >> 3 = 25, back to 206; 100 to 99; 50 to 49.
        assert_eq!(at(4, 5), &[206, 99, 49, 255]);
        // The high-y row is the texture's first; the border above wraps
        // from the class's far (low-y) side, the one below from its first.
        assert_eq!(at(4, 4), &[0, 0, 0, 255]);
        assert_eq!(at(4, 3), &[206, 99, 49, 255]);
        assert_eq!(at(4, 4 + 64), &[0, 0, 0, 255]);
        assert_eq!(at(0, 5), &[206, 99, 49, 255]);
    }
}
