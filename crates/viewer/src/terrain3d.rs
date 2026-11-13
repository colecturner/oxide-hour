//! The 3D terrain's CPU side: the map's tiles cut from its terrain
//! textures into an atlas, and one quad per height-map cell with its base
//! tile, its blend tile and the blend's corner alphas, the way
//! `WorldHeightMap` and `HeightMapRenderObjClass` build them.
//!
//! Ported: `readTexClass` / `countTiles` / `readTiles` (each texture class's
//! Targa cut into 64-pixel tiles in file row order), `getUVForNdx`'s tile
//! quadrants, `getAlphaUVData`'s blend tile and corner alphas with its
//! triangle flip, the vertex positions (`ADJUST_FROM_INDEX_TO_REAL`, the
//! display height times `MAP_HEIGHT_SCALE`), the per-vertex normal from the
//! neighbouring heights and `doTheLight`'s ambient plus diffuse lighting
//! from the map's terrain lights. Simplified: the atlas is a plain grid of
//! tiles (one per source tile, with box-filtered mips) rather than
//! `updateTileTexturePositions`' packed classes with 4-pixel borders; the
//! extra (three-way) blend layer, custom blend edges and the cliff texture
//! remapping (`m_cliffInfo`) are not drawn.

use iron_dunes_formats::texture::decode_tga;
use iron_dunes_formats::vfs::FileSystem;
use iron_dunes_map::height_map::{WorldHeightMap, FLIPPED_MASK, MAP_HEIGHT_SCALE};
use iron_dunes_viewer::MAP_XY_FACTOR;

/// `TILE_PIXEL_EXTENT`.
pub const TILE: usize = 64;
/// Tiles across the atlas.
pub const ATLAS_COLUMNS: usize = 32;
/// `INVERTED_MASK`.
const INVERTED_MASK: u8 = 0x1;
/// `TERRAIN_TGA_DIR_PATH`.
const TERRAIN_DIR: &[u8] = b"Art\\Terrain\\";
/// A missing tile's index.
pub const NO_TILE: u32 = u32::MAX;

/// The map's source tiles, `TILE * TILE` RGBA8 each, row 0 the first file
/// row read (the world's low-y edge of the tile).
pub struct Tiles {
    pub tiles: Vec<Option<Vec<u8>>>,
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
    /// the class's `numTiles`.
    pub fn load(
        map: &WorldHeightMap,
        types: Option<&iron_dunes_data::terrain::TerrainTypes>,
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
                continue;
            }
            let Ok(image) = decode_tga(&bytes) else {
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
        Self { tiles }
    }

    /// The atlas: `ATLAS_COLUMNS` tiles across, its levels box-filtered
    /// per tile down to one pixel a tile. A missing tile is mid grey.
    pub fn atlas(&self) -> Atlas {
        let rows = self.tiles.len().div_ceil(ATLAS_COLUMNS).max(1);
        let mut levels = Vec::new();
        let mut size = TILE;
        let mut per_tile: Vec<Vec<u8>> = self
            .tiles
            .iter()
            .map(|t| {
                t.clone()
                    .unwrap_or_else(|| [128, 128, 128, 255].repeat(TILE * TILE))
            })
            .collect();
        loop {
            let (width, height) = (ATLAS_COLUMNS * size, rows * size);
            let mut pixels = vec![0u8; width * height * 4];
            for (i, tile) in per_tile.iter().enumerate() {
                let (cx, cy) = (i % ATLAS_COLUMNS, i / ATLAS_COLUMNS);
                for y in 0..size {
                    let dst = ((cy * size + y) * width + cx * size) * 4;
                    pixels[dst..dst + size * 4].copy_from_slice(&tile[y * size * 4..][..size * 4]);
                }
            }
            levels.push((width, height, pixels));
            if size == 1 {
                break;
            }
            let half = size / 2;
            per_tile = per_tile
                .iter()
                .map(|tile| {
                    let mut out = vec![0u8; half * half * 4];
                    for y in 0..half {
                        for x in 0..half {
                            for c in 0..4 {
                                let at = |dx: usize, dy: usize| {
                                    u32::from(tile[((2 * y + dy) * size + 2 * x + dx) * 4 + c])
                                };
                                out[(y * half + x) * 4 + c] =
                                    ((at(0, 0) + at(1, 0) + at(0, 1) + at(1, 1) + 2) / 4) as u8;
                            }
                        }
                    }
                    out
                })
                .collect();
            size = half;
        }
        Atlas { rows, levels }
    }
}

/// The atlas's mip levels, each `(width, height, RGBA8)`.
pub struct Atlas {
    pub rows: usize,
    pub levels: Vec<(usize, usize, Vec<u8>)>,
}

/// One terrain vertex.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Vertex {
    pub position: [f32; 3],
    /// `doTheLight`'s colour.
    pub light: [f32; 3],
    /// The base and blend tiles' coordinates within their tile.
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
}

/// `getUVForNdx` for a quarter tile: tile `ndx >> 2`, its right half when
/// bit 0 is set and its upper (high-y) half when bit 1 is; corner `c`'s
/// coordinates within the tile. A tile with no texture is [`NO_TILE`].
pub fn tile_uv(ndx: i16, corner: usize, tiles: &Tiles) -> (u32, [f32; 2]) {
    let base = (ndx >> 2) as usize;
    let tile = match tiles.tiles.get(base) {
        Some(Some(_)) => base as u32,
        _ => NO_TILE,
    };
    let (qx, qy) = (f32::from(ndx & 1), f32::from((ndx >> 1) & 1));
    let (dx, dy) = CORNERS[corner];
    (tile, [(qx + dx) * 0.5, (qy + dy) * 0.5])
}

/// Whether the cell at map index `x`, `y` runs its diagonal from corner 1
/// to 3: its blend's flip, else the steeper of its diagonals
/// (`getFlipState` as the mesh builds it).
pub fn cell_flip(map: &WorldHeightMap, x: i32, y: i32) -> bool {
    if x < 0 || y < 0 || x >= map.width - 1 || y >= map.height - 1 {
        return false;
    }
    let ndx = (y * map.width + x) as usize;
    let blend = map
        .blend_tile_ndxes
        .get(ndx)
        .copied()
        .filter(|b| *b > 0)
        .and_then(|b| map.blended_tiles.get(b as usize));
    match blend {
        Some(b) => blend_alphas(b).1,
        None => height_flip(map, x, y),
    }
}

fn height_flip(map: &WorldHeightMap, x: i32, y: i32) -> bool {
    let corners = [(x, y), (x + 1, y), (x + 1, y + 1), (x, y + 1)];
    let z = |c: usize| i32::from(map.get_height(corners[c].0, corners[c].1));
    (z(0) - z(2)).abs() > (z(1) - z(3)).abs()
}

/// The corners' offsets in cell units.
const CORNERS: [(f32, f32); 4] = [(0.0, 0.0), (1.0, 0.0), (1.0, 1.0), (0.0, 1.0)];

/// `getAlphaUVData`'s corner alphas and whether the blend flips the
/// cell's triangles.
pub fn blend_alphas(info: &iron_dunes_map::height_map::BlendTileInfo) -> ([u8; 4], bool) {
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
            let blend = map
                .blend_tile_ndxes
                .get(ndx)
                .copied()
                .filter(|b| *b > 0)
                .and_then(|b| map.blended_tiles.get(b as usize));
            let (alpha, blend_flip) = blend.map_or(([0; 4], false), blend_alphas);
            let blend_ndx = blend.map_or(tile_ndx, |b| b.blend_ndx as i16);
            let corners = [(x, y), (x + 1, y), (x + 1, y + 1), (x, y + 1)];
            let flip = if blend.is_some() {
                blend_flip
            } else {
                height_flip(map, x, y)
            };
            let first = vertices.len() as u32;
            for (c, &(cx, cy)) in corners.iter().enumerate() {
                let (base_tile, base_uv) = tile_uv(tile_ndx, c, tiles);
                let (blend_tile, blend_uv) = tile_uv(blend_ndx, c, tiles);
                vertices.push(Vertex {
                    position: sample_position(map, cx, cy),
                    light: lights[(cy * w + cx) as usize],
                    base_uv,
                    blend_uv,
                    alpha: f32::from(alpha[c]) / 255.0,
                    base_tile,
                    blend_tile,
                });
            }
            // The index buffer's (0, 2, 3), (0, 1, 2); a flip rotates the
            // corners so the diagonal runs 1-3.
            let order: [u32; 6] = if flip {
                [1, 3, 0, 1, 2, 3]
            } else {
                [0, 2, 3, 0, 1, 2]
            };
            indices.extend(order.iter().map(|i| first + i));
        }
    }
    Mesh { vertices, indices }
}

#[cfg(test)]
mod tests {
    use super::*;
    use iron_dunes_map::height_map::BlendTileInfo;

    #[test]
    fn terrain_light_keeps_the_unnormalized_ray_and_truncates_to_a_byte() {
        use iron_dunes_map::height_map::{GlobalLighting, TerrainLighting};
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
    fn count_tiles_takes_the_largest_square_of_whole_tiles() {
        assert_eq!(count_tiles(128, 128), 4);
        assert_eq!(count_tiles(256, 128), 4);
        assert_eq!(count_tiles(640, 640), 100);
        assert_eq!(count_tiles(704, 64), 0);
        assert_eq!(count_tiles(32, 32), 0);
    }

    #[test]
    fn a_quarter_tile_picks_its_half_in_x_and_y() {
        let tiles = Tiles {
            tiles: vec![None, Some(vec![0; TILE * TILE * 4])],
        };
        // Tile 1, quadrant 3: the right, upper quarter.
        let (tile, uv) = tile_uv((1 << 2) | 3, 0, &tiles);
        assert_eq!((tile, uv), (1, [0.5, 0.5]));
        assert_eq!(tile_uv((1 << 2) | 3, 2, &tiles).1, [1.0, 1.0]);
        // Quadrant 0's far corner is the tile's middle.
        assert_eq!(tile_uv(1 << 2, 2, &tiles).1, [0.5, 0.5]);
        assert_eq!(tile_uv(0, 0, &tiles).0, NO_TILE);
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
    fn the_atlas_halves_each_tile_down_to_a_pixel() {
        let tiles = Tiles {
            tiles: vec![Some([200, 100, 50, 255].repeat(TILE * TILE)), None],
        };
        let atlas = tiles.atlas();
        assert_eq!(atlas.levels.len(), 7);
        let (w, h, last) = atlas.levels.last().unwrap();
        assert_eq!((*w, *h), (ATLAS_COLUMNS, 1));
        assert_eq!(&last[0..4], &[200, 100, 50, 255]);
        assert_eq!(&last[4..8], &[128, 128, 128, 255]);
    }
}
