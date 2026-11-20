//! The client's camera settings from `GameData` and the camera a replay
//! starts with (`GameLogic::startNewGame`'s `W3DView` setup at the recorder's
//! start position), shared with `play`.

use super::*;

/// The camera's settings from `GameData`, in degrees and world units.
#[derive(Debug, Clone, Copy)]
pub(crate) struct CameraDefaults {
    pub(crate) pitch: f32,
    pub(super) yaw: f32,
    pub(super) min_height: f32,
    pub(crate) max_height: f32,
    /// `CameraHeight`: the height `W3DView` measures its zoom against.
    pub(super) height: f32,
}

/// What the client reads from `GameData` besides the camera.
#[derive(Debug, Clone)]
pub(crate) struct ClientData {
    /// `ClearAlpha`, `FogAlpha` and `ShroudAlpha`.
    pub(super) shroud_levels: [u8; 3],
    pub(crate) particle_scale: f32,
    /// `SelectionFlashSaturationFactor` and `SelectionFlashHouseColor`.
    pub(super) selection_flash: (f32, bool),
    /// The automatic body fire and smoke systems.
    pub(crate) body_auto: crate::effects::BodyAutoSystems,
    /// `InfantryLight<time>Scale`, by time of day (index 0 unused).
    pub(super) infantry_light_scale: [f32; 5],
}

/// `GameData`'s camera fields from `Data\INI\Default\GameData.ini` and
/// `Data\INI\GameData.ini`; the retail values if they cannot be read.
pub(crate) fn camera_defaults(fs: &mut FileSystem) -> (CameraDefaults, ClientData) {
    let mut data = oxide_hour_data::GameData::default();
    let mut loaded = false;
    for name in [
        &b"Data\\INI\\Default\\GameData.ini"[..],
        b"Data\\INI\\GameData.ini",
    ] {
        let mut bytes = Vec::new();
        if matches!(fs.copy(name, &mut bytes), Ok(Some(_)))
            && data.load_ini(&bytes, LoadType::Overwrite, None).is_ok()
        {
            loaded = true;
        }
    }
    let g = &data.global_data;
    let client = ClientData {
        shroud_levels: [g.clear_alpha, g.fog_alpha, g.shroud_alpha],
        particle_scale: g.particle_scale,
        selection_flash: (
            g.selection_flash_saturation_factor,
            g.selection_flash_house_color,
        ),
        body_auto: crate::effects::BodyAutoSystems::of(g),
        infantry_light_scale: g.infantry_light_scale,
    };
    if !loaded || g.camera_pitch <= 0.0 || g.max_camera_height <= 0.0 {
        let camera = CameraDefaults {
            pitch: 37.5,
            yaw: 0.0,
            min_height: 120.0,
            max_height: 310.0,
            height: 232.0,
        };
        let client = ClientData {
            shroud_levels: [255, 127, 0],
            particle_scale: 1.0,
            selection_flash: (0.5, false),
            body_auto: crate::effects::BodyAutoSystems::of(g),
            infantry_light_scale: [0.0, 1.5, 1.5, 1.5, 1.5],
        };
        return (camera, client);
    }
    let camera = CameraDefaults {
        pitch: g.camera_pitch,
        yaw: g.camera_yaw,
        min_height: g.min_camera_height,
        max_height: g.max_camera_height,
        height: g.camera_height,
    };
    (camera, client)
}

/// The camera `GameLogic::startNewGame` sets up for a replay, as
/// `W3DView` builds it: `lookAt` the recorder's `Player_<n>_Start`
/// waypoint, then `initHeightForMap` (the ground level there, at most 120,
/// and `m_cameraOffset` from `CameraHeight` and the default pitch), and
/// the default zoom, whose height is the highest of five terrain samples
/// 40 apart (`getHeightAroundPos`) plus `MaxCameraHeight`.
/// `buildCameraTransform` scales the offset by `1 - groundLevel / z`, so
/// the eye stands that height minus the ground level above the ground
/// level, behind the target by it over the pitch's tangent.
pub(crate) struct RetailView {
    pub(crate) target: [f32; 2],
    pub(crate) ground: f32,
    pub(crate) height: f32,
}

pub(crate) fn retail_start_view(
    list: &ObjectList,
    ctx: &NewObjectContext<'_>,
    local_slot: i32,
    camera: CameraDefaults,
    look_at: Option<[f32; 2]>,
) -> Option<RetailView> {
    let terrain = ctx.terrain?;
    // `startNewGame` looks at the recorder's slot's `Player_<n>_Start`,
    // where its buildings were placed (the slot's start position is
    // resolved by then).
    let player = slot_player(ctx, local_slot);
    let command_center = kind_bit("COMMANDCENTER");
    let building = player.and_then(|player| {
        list.registered.iter().map(|&i| &list.objects[i]).find(|o| {
            ctx.things.templates[o.template].kind_of & command_center != 0 && {
                let team = &ctx.teams.teams[o.team];
                ctx.teams.prototypes[team.prototype].owner == player
            }
        })
    });
    let start = |name: &[u8]| {
        terrain
            .waypoints
            .iter()
            .find(|w| w.name.eq_ignore_ascii_case(name))
            .map(|w| [w.location[0], w.location[1]])
    };
    let [x, y] = match building {
        Some(building) => {
            let at = building.position;
            let distance = |w: &oxide_hour_map::terrain_logic::Waypoint| {
                (w.location[0] - at[0]).powi(2) + (w.location[1] - at[1]).powi(2)
            };
            let waypoint = terrain
                .waypoints
                .iter()
                .filter(|w| w.name.starts_with(b"Player_") && w.name.ends_with(b"_Start"))
                .min_by(|a, b| distance(a).total_cmp(&distance(b)))?;
            [waypoint.location[0], waypoint.location[1]]
        }
        // A recorder with no base is an observer. `populateRandomStartPosition`
        // gives an observer slot a random taken start position (the
        // player's `multiplayerStartIndex`), and `startNewGame` looks at
        // its `Player_<n>_Start`, else "just looks somewhere", (50, 50).
        None => player
            .map(|p| ctx.players.players[p].mp_start_index)
            .and_then(|i| start(format!("Player_{}_Start", i + 1).as_bytes()))
            .unwrap_or([50.0, 50.0]),
    };
    // `initHeightForMap` keeps the start's ground level.
    let ground_level = terrain.ground_height(x, y).min(120.0);
    // `setZoomToDefault` sets the zoom over the start: the eye stands
    // `getHeightAroundPos` plus the maximum height above ground.
    const TERRAIN_SAMPLE_SIZE: f32 = 40.0;
    let mut highest = terrain.ground_height(x, y);
    for (dx, dy) in [(1.0, -1.0), (-1.0, -1.0), (1.0, 1.0), (-1.0, 1.0)] {
        highest = highest
            .max(terrain.ground_height(x + dx * TERRAIN_SAMPLE_SIZE, y + dy * TERRAIN_SAMPLE_SIZE));
    }
    // A later `lookAt` (a radar click) moves only the target. In a replay
    // with UseCameraInReplays (on unless Options.ini says no),
    // `W3DView::update` takes the current height above ground as the
    // desired one each frame, so the zoom never resettles there.
    let [x, y] = look_at.unwrap_or([x, y]);
    Some(RetailView {
        target: [x, y],
        ground: ground_level,
        height: highest + camera.max_height - ground_level,
    })
}

/// The eye's height above the pivot of `--retail-view`. With the
/// screenshot oracle's logged pivot (`--at X,Y,Z`), its camera's: the
/// oracle is a GeneralsGameCode build whose `getCameraOffsetZ` is
/// `m_pos.z + MaxCameraHeight` and whose `setZoomToDefault` zooms to `getMaxZoom`,
/// `(m_pos.z + m_maxHeightAboveGround)` over that offset, so the eye
/// stands `MaxCameraHeight` above the pivot it re-grounds on
/// `getHeightAroundPos`. Without one, retail 1.04's (`view.height`): the
/// pivot stays at the start's ground level (at most 120) and the eye at
/// the highest nearby sample plus `MaxCameraHeight`. The two differ only
/// where that level is capped (ShockWave's Urban maps start at 156.25).
pub(super) fn oracle_view_height(
    pivot: Option<f32>,
    view: &RetailView,
    camera: CameraDefaults,
) -> f32 {
    match pivot {
        Some(_) => camera.max_height,
        None => view.height,
    }
}

/// `GameData`'s camera pitch and yaw (degrees) and minimum and maximum
/// heights.
pub(crate) fn play_camera_defaults(fs: &mut FileSystem) -> [f32; 5] {
    let (c, _) = camera_defaults(fs);
    [c.pitch, c.yaw, c.min_height, c.max_height, c.height]
}

/// `GameData`'s `SelectionFlashSaturationFactor` and
/// `SelectionFlashHouseColor`.
pub(crate) fn play_selection_flash(fs: &mut FileSystem) -> (f32, bool) {
    camera_defaults(fs).1.selection_flash
}
