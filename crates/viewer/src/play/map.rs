//! What the window needs once per game: the map's terrain mesh and atlas,
//! water, lights, camera limits, radar picture, roads and weather
//! ([`PlayMap`]), built by [`build_map`] on the logic thread as the game
//! starts.

use super::*;

/// What the window needs once.
pub(super) struct PlayMap {
    pub(super) mesh: Mesh,
    pub(super) atlas: Atlas,
    pub(super) water: Vec<[f32; 3]>,
    /// The water's textured corners, texture and shoreline alpha limit.
    pub(super) standing_water: crate::watch3d::StandingWater,
    pub(super) lights: ObjectLights,
    /// Pitch, yaw (degrees), minimum and maximum camera height and
    /// `CameraHeight`.
    pub(super) camera: [f32; 5],
    /// The human's command centre, or the map's middle.
    pub(super) start: [f32; 2],
    pub(super) ground: f32,
    pub(super) grid: HeightGrid,
    /// The playable area in world units.
    pub(super) extent: [f32; 2],
    pub(super) radar: HudTexture,
    pub(super) shake: crate::view_fx::ShakeSettings,
    /// The map's roads, a decal per road type in drawing order.
    pub(super) roads: Vec<crate::render3d::Decal>,
    /// The map's snow or rain, if it has any.
    pub(super) snow: Option<crate::snow::Snow>,
}

/// `Water.ini`'s `WaterTransparency` `RadarWaterColor` (0 to 1), or the
/// constructor's unscaled (140, 140, 255) without one.
pub(super) fn radar_water_colour(fs: &mut FileSystem) -> [f32; 3] {
    let mut data = oxide_hour_data::GameData::default();
    for name in [
        &b"Data\\INI\\Default\\Water.ini"[..],
        b"Data\\INI\\Water.ini",
    ] {
        let mut bytes = Vec::new();
        if matches!(fs.copy(name, &mut bytes), Ok(Some(_))) {
            let _ = data.load_ini(&bytes, oxide_hour_formats::ini::LoadType::Overwrite, None);
        }
    }
    let t = data
        .water
        .transparency
        .or(data.water.transparency_base)
        .unwrap_or_default();
    let c = t.radar_color;
    [c.red, c.green, c.blue]
}

/// The playable area's size in world units (`m_mapExtent`).
pub(super) fn play_extent(map: &oxide_hour_map::height_map::WorldHeightMap) -> [f32; 2] {
    let (cells_x, cells_y) = map.boundaries.first().copied().unwrap_or((
        map.width - 2 * map.border_size,
        map.height - 2 * map.border_size,
    ));
    [
        cells_x.max(1) as f32 * MAP_XY_FACTOR,
        cells_y.max(1) as f32 * MAP_XY_FACTOR,
    ]
}

pub(super) fn build_map(
    frame: &LiveFrame<'_, '_>,
    fs: &mut FileSystem,
    library: &mut ModelLibrary,
    camera: [f32; 5],
) -> PlayMap {
    let (map, ctx, list) = (frame.height_map, &*frame.ctx, &*frame.list);
    let tiles = Tiles::load(map, ctx.terrain.and_then(|t| t.terrain_types), fs);
    let mesh = build_mesh(map, &tiles);
    let atlas = tiles.atlas();
    let water = play_water(map, ctx);
    let standing_water = play_standing_water(map, ctx, &water, fs, library);
    let command_center = kind_bit("COMMANDCENTER");
    let start = list
        .registered
        .iter()
        .map(|&i| &list.objects[i])
        .find(|o| {
            ctx.things.templates[o.template].kind_of & command_center != 0
                && owner(ctx, o) == frame.human
        })
        .map(|o| [o.position[0], o.position[1]]);
    let (cells_x, cells_y) = map.boundaries.first().copied().unwrap_or((
        map.width - 2 * map.border_size,
        map.height - 2 * map.border_size,
    ));
    let middle = [
        cells_x as f32 * MAP_XY_FACTOR / 2.0,
        cells_y as f32 * MAP_XY_FACTOR / 2.0,
    ];
    let mut start = start.unwrap_or(middle);
    // A debugging look at the shore: the water corner nearest the middle.
    if oxide_hour_core::env::var_os("OXIDE_HOUR_DEBUG_LOOK_AT_WATER").is_some() {
        let d = |p: &[f32; 3]| (p[0] - middle[0]).powi(2) + (p[1] - middle[1]).powi(2);
        if let Some(p) = water.iter().min_by(|a, b| d(a).total_cmp(&d(b))) {
            start = [p[0], p[1]];
        }
    }
    let cells = [cells_x.max(1) as usize, cells_y.max(1) as usize];
    let extent = [
        cells[0] as f32 * MAP_XY_FACTOR,
        cells[1] as f32 * MAP_XY_FACTOR,
    ];
    let ground = |x: f32, y: f32| ctx.terrain.map_or(0.0, |t| t.ground_height(x, y));
    let underwater = |x: f32, y: f32| {
        let t = ctx.terrain?;
        if t.is_underwater(x, y).ok()? {
            t.surface_height(x, y).ok()
        } else {
            None
        }
    };
    // `TerrainLogic::findBridgeAt` (the newest bridge first) and whether
    // its object stands, not rubble.
    let bridge = |x: f32, y: f32| {
        let b = list
            .bridges
            .iter()
            .rev()
            .find(|b| b.is_point_on_bridge(x, y))?;
        let o = &list.objects[list.find(b.object?)?];
        let rubble = match o.body.map(|m| &o.modules[m].state) {
            Some(ModuleState::ActiveBody(body)) => {
                body.damage_state == oxide_hour_logic::body::BODY_RUBBLE
            }
            _ => false,
        };
        if rubble {
            return None;
        }
        let colour = ctx
            .terrain
            .and_then(|t| t.roads)
            .and_then(|r| r.find_bridge(&b.template))
            .map_or([1.0; 3], |t| {
                [t.radar_color.red, t.radar_color.green, t.radar_color.blue]
            });
        let i = &b.info;
        let z = (i.from_left[2] + i.from_right[2] + i.to_left[2] + i.to_right[2]) / 4.0;
        Some((colour, z))
    };
    let radar = radar::RadarTerrain {
        map,
        tiles: &tiles,
        extent,
        water_colour: radar_water_colour(fs),
        ground: &ground,
        water: &underwater,
        bridge: &bridge,
    }
    .texture();
    let road_points = ctx
        .art
        .map(|art| art.borrow().road_points.clone())
        .unwrap_or_default();
    let roads = crate::roads::road_decals(
        &road_points,
        ctx.terrain.and_then(|t| t.roads),
        map,
        &mesh,
        fs,
        library,
    );
    PlayMap {
        roads,
        shake: crate::view_fx::ShakeSettings::load(fs),
        extent: [
            cells[0] as f32 * MAP_XY_FACTOR,
            cells[1] as f32 * MAP_XY_FACTOR,
        ],
        radar,
        mesh,
        atlas,
        water,
        standing_water,
        lights: play_lights(map, fs),
        snow: {
            let (base, weather) = crate::snow::load_settings(fs, Some(frame.map_name));
            crate::snow::Snow::new(&base, &weather).map(|mut snow| {
                snow.texture = library.texture(fs, snow.texture_name());
                snow
            })
        },
        camera,
        start,
        ground: ctx
            .terrain
            .and_then(|t| t.surface_height(start[0], start[1]).ok())
            .unwrap_or(0.0),
        grid: HeightGrid::from_map(map),
    }
}

/// `MultiplayerSettings`' colours (`Multiplayer.ini`), in their order.
pub(super) fn multiplayer_colours(fs: &mut FileSystem) -> Vec<u32> {
    let mut data = oxide_hour_data::GameData::default();
    let mut bytes = Vec::new();
    if matches!(
        fs.copy(b"Data\\INI\\Multiplayer.ini", &mut bytes),
        Ok(Some(_))
    ) {
        let _ = data.load_ini(&bytes, oxide_hour_formats::ini::LoadType::Overwrite, None);
    }
    data.multiplayer.colors.iter().map(|c| c.color).collect()
}
