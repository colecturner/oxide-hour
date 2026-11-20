//! The map's water for drawing: the water triangles, standing water areas
//! with their sparkle textures, and the water tracks (`WaterTracks.ini`).

use super::*;

/// The water sheet: two triangles over each cell whose centre is
/// underwater, at the water's height there.
pub(super) fn water_triangles(map: &WorldHeightMap, ctx: &NewObjectContext<'_>) -> Vec<[f32; 3]> {
    let Some(terrain) = ctx.terrain else {
        return Vec::new();
    };
    let mut out = Vec::new();
    for y in 0..map.height - 1 {
        for x in 0..map.width - 1 {
            let wx = (x - map.border_size) as f32 * MAP_XY_FACTOR;
            let wy = (y - map.border_size) as f32 * MAP_XY_FACTOR;
            let (x1, y1) = (wx + MAP_XY_FACTOR, wy + MAP_XY_FACTOR);
            // A cell with any point underwater gets the sheet at that
            // water's height; the depth test against the terrain then
            // draws the shoreline where they cross, as the water plane
            // does in the original.
            let samples = [
                (wx, wy),
                (x1, wy),
                (x1, y1),
                (wx, y1),
                (wx + MAP_XY_FACTOR / 2.0, wy + MAP_XY_FACTOR / 2.0),
            ];
            let Some(z) = samples
                .iter()
                .filter(|(px, py)| terrain.is_underwater(*px, *py).unwrap_or(false))
                .filter_map(|(px, py)| terrain.surface_height(*px, *py).ok())
                .reduce(f32::max)
            else {
                continue;
            };
            out.extend_from_slice(&[
                [wx, wy, z],
                [x1, wy, z],
                [x1, y1, z],
                [wx, wy, z],
                [x1, y1, z],
                [wx, y1, z],
            ]);
        }
    }
    out
}

pub(crate) fn play_water(map: &WorldHeightMap, ctx: &NewObjectContext<'_>) -> Vec<[f32; 3]> {
    water_triangles(map, ctx)
}

/// The standing water's textured corners and texture, from `Water.ini`'s
/// `WaterTransparency` and time-of-day `WaterSet`s.
pub(crate) fn play_standing_water(
    map: &WorldHeightMap,
    ctx: &NewObjectContext<'_>,
    water: &[[f32; 3]],
    fs: &mut FileSystem,
    library: &mut ModelLibrary,
) -> StandingWater {
    let mut data = oxide_hour_data::GameData::default();
    for name in [
        &b"Data\\INI\\Default\\Water.ini"[..],
        b"Data\\INI\\Water.ini",
    ] {
        let mut bytes = Vec::new();
        if matches!(fs.copy(name, &mut bytes), Ok(Some(_))) {
            let _ = data.load_ini(&bytes, LoadType::Overwrite, None);
        }
    }
    let mut look = crate::decals::WaterLook::default();
    if let Some(t) = data
        .water
        .transparency
        .as_ref()
        .or(data.water.transparency_base.as_ref())
    {
        look.transparent_depth = t.transparent_water_depth;
        look.min_opacity = t.min_water_opacity;
        let c = &t.standing_water_color;
        look.standing_colour = [c.red, c.green, c.blue];
        look.additive = t.additive_blend;
        if !t.standing_water_texture.is_empty() {
            look.texture_name = t.standing_water_texture.clone();
        }
    }
    for (packed, s) in look.diffuse.iter_mut().zip(&data.water.settings) {
        let c = &s.water_diffuse_color;
        *packed = ((c.alpha as u32 & 0xff) << 24)
            | ((c.red as u32 & 0xff) << 16)
            | ((c.green as u32 & 0xff) << 8)
            | (c.blue as u32 & 0xff);
    }
    let shade = crate::decals::water_shade(&look, map);
    let ground = |x: f32, y: f32| ctx.terrain.map_or(0.0, |t| t.ground_height(x, y));
    let vertices = crate::decals::water_vertices(water, &look, shade, &ground);
    (
        vertices,
        library.texture(fs, &look.texture_name),
        crate::decals::water_alpha_limit(&look),
        water_sparkle_textures(fs, library),
    )
}

/// `WaterRenderObjClass::init`'s `m_waterSparklesTexture` and
/// `m_waterNoiseTexture`, the extra stages of
/// `m_trapezoidWaterPixelShader`; `None` unless both load.
pub(crate) fn water_sparkle_textures(
    fs: &mut FileSystem,
    library: &mut ModelLibrary,
) -> Option<[u32; 2]> {
    let sparkles = library.texture(fs, b"WaterSurfaceBubbles.tga");
    let noise = library.texture(fs, b"Noise0000.tga");
    sparkles.zip(noise).map(|(s, n)| [s, n])
}

/// The standing water's corners, texture, alpha ceiling, and sparkle and
/// noise textures ([`play_standing_water`]).
pub(crate) type StandingWater = (
    Vec<crate::render3d::DecalVertex>,
    Option<u32>,
    f32,
    Option<[u32; 2]>,
);

/// `WaterRenderObjClass::load` (`WaterTracksRenderSystem::loadTracks`):
/// the shoreline waves of the map's `.wak` file, none when `Water.ini`'s
/// `TransparentWaterDepth` is 0 (`flush` draws nothing then).
pub(crate) fn load_water_tracks(
    fs: &mut FileSystem,
    library: &mut ModelLibrary,
    real_map: Option<&[u8]>,
) -> crate::water_tracks::WaterTracks {
    let mut data = oxide_hour_data::GameData::default();
    for name in [
        &b"Data\\INI\\Default\\Water.ini"[..],
        b"Data\\INI\\Water.ini",
    ] {
        let mut bytes = Vec::new();
        if matches!(fs.copy(name, &mut bytes), Ok(Some(_))) {
            let _ = data.load_ini(&bytes, LoadType::Overwrite, None);
        }
    }
    let depth = data
        .water
        .transparency
        .as_ref()
        .or(data.water.transparency_base.as_ref())
        .map_or(crate::decals::WaterLook::default().transparent_depth, |t| {
            t.transparent_water_depth
        });
    let Some(path) = real_map.and_then(crate::water_tracks::wak_path) else {
        return Default::default();
    };
    let mut bytes = Vec::new();
    if depth == 0.0 || !matches!(fs.copy(&path, &mut bytes), Ok(Some(_))) {
        return Default::default();
    }
    let texture = library.texture(fs, crate::water_tracks::WAVE_TEXTURE);
    crate::water_tracks::WaterTracks::load(&bytes, texture)
}

/// The waves' quads at the water's height under each.
pub(super) fn water_track_quads(
    tracks: &mut crate::water_tracks::WaterTracks,
    ctx: &NewObjectContext<'_>,
) -> Vec<Decal> {
    tracks
        .draw(|x, y| {
            ctx.terrain
                .and_then(|t| t.water_height(x, y).ok().flatten())
        })
        .into_iter()
        .collect()
}
