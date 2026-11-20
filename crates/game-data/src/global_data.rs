// Based on EA's GlobalData.cpp and .h, GameType.cpp, TerrainVisual.h, Money.cpp
// and Weapon.cpp; see reference/game_data.json.
// Copyright 2025 Electronic Arts Inc.; original (c) 2001-2003 Electronic Arts Inc.
// Modified Rust implementation, 2026. GPL v3 or later with additional terms.
// See LICENSE.md.
//! `GlobalData`: the `GameData` block's settings, as the retail build reads
//! them.
use crate::color::{parse_color_int, parse_rgb_color, Color, RgbColor};
use crate::fields::{
    parse_acceleration_real, parse_angle_real, parse_ascii_string_vector_append, parse_coord2d,
    parse_coord3d, parse_duration_unsigned_int, Coord2D, Coord3D, LOGICFRAMES_PER_SECOND,
};
use crate::roads::BODY_DAMAGE_TYPE_NAMES;
use crate::weapon::{parse_weapon_bonus_set, WeaponBonusSet, NEW_WEAPON_BONUS_SET};
use oxide_hour_formats::ini::{
    scan_int, FieldParser, Ini, IniErrorKind, IniResult, LoadType, SEPS,
};

/// `TerrainLODNames`.
pub const TERRAIN_LOD_NAMES: [&str; 10] = [
    "NONE",
    "MIN",
    "STRETCH_NO_CLOUDS",
    "HALF_CLOUDS",
    "NO_CLOUDS",
    "STRETCH_CLOUDS",
    "NO_WATER",
    "MAX",
    "AUTOMATIC",
    "DISABLE",
];
/// `TimeOfDayNames`; index 0 is `TIME_OF_DAY_INVALID`.
pub const TIME_OF_DAY_NAMES: [&str; 5] = ["NONE", "MORNING", "AFTERNOON", "EVENING", "NIGHT"];
/// `WeatherNames`.
pub const WEATHER_NAMES: [&str; 2] = ["NORMAL", "SNOWY"];
/// `MAX_WATER_GRID_SETTINGS`.
pub const MAX_WATER_GRID_SETTINGS: usize = 4;
/// `MAX_GLOBAL_LIGHTS`.
pub const MAX_GLOBAL_LIGHTS: usize = 3;

/// One `VertexWater...N` group.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct VertexWater {
    pub available_maps: Vec<u8>,
    pub height_clamp_low: f32,
    pub height_clamp_hi: f32,
    /// Radians.
    pub angle: f32,
    pub x_position: f32,
    pub y_position: f32,
    pub z_position: f32,
    pub x_grid_cells: i32,
    pub y_grid_cells: i32,
    pub grid_size: f32,
    pub attenuation_a: f32,
    pub attenuation_b: f32,
    pub attenuation_c: f32,
    pub attenuation_range: f32,
}

/// `TerrainLighting`. A new one is black and points down.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct TerrainLighting {
    pub ambient: RgbColor,
    pub diffuse: RgbColor,
    pub light_pos: Coord3D,
}

impl Default for TerrainLighting {
    fn default() -> Self {
        Self {
            ambient: RgbColor::default(),
            diffuse: RgbColor::default(),
            light_pos: Coord3D {
                x: 0.0,
                y: 0.0,
                z: -1.0,
            },
        }
    }
}

/// `GlobalData`: the fields the retail `GameData` table reads, with the
/// constructor's defaults. Fields only debug and internal builds read, and
/// the surrender fields (`ALLOW_SURRENDER` is never defined), are not in
/// the table, so they are unknown fields here as in retail. Index lists are
/// indexes into their name lists.
#[derive(Debug, Clone, PartialEq)]
pub struct GlobalData {
    /// `Windowed`.
    pub windowed: bool,
    /// `XResolution`.
    pub x_resolution: i32,
    /// `YResolution`.
    pub y_resolution: i32,
    /// `MapName`.
    pub map_name: Vec<u8>,
    /// `MoveHintName`.
    pub move_hint_name: Vec<u8>,
    /// `UseTrees`.
    pub use_trees: bool,
    /// `UseFPSLimit`.
    pub use_fps_limit: bool,
    /// `DumpAssetUsage`.
    pub dump_asset_usage: bool,
    /// `FramesPerSecondLimit`.
    pub frames_per_second_limit: i32,
    /// `ChipsetType`.
    pub chip_set_type: i32,
    /// `MaxShellScreens`.
    pub max_shell_screens: i32,
    /// `UseCloudMap`.
    pub use_cloud_map: bool,
    /// `UseLightMap`.
    pub use_light_map: bool,
    /// `BilinearTerrainTex`.
    pub bilinear_terrain_tex: bool,
    /// `TrilinearTerrainTex`.
    pub trilinear_terrain_tex: bool,
    /// `MultiPassTerrain`.
    pub multi_pass_terrain: bool,
    /// `AdjustCliffTextures`.
    pub adjust_cliff_textures: bool,
    /// `Use3WayTerrainBlends`.
    pub use_3way_terrain_blends: i32,
    /// `StretchTerrain`.
    pub stretch_terrain: bool,
    /// `UseHalfHeightMap`.
    pub use_half_height_map: bool,
    /// `DrawEntireTerrain`.
    pub draw_entire_terrain: bool,
    /// `TerrainLOD`.
    pub terrain_lod: usize,
    /// `TerrainLODTargetTimeMS`.
    pub terrain_lod_target_time_ms: i32,
    /// `RightMouseAlwaysScrolls`.
    pub right_mouse_always_scrolls: bool,
    /// `UseWaterPlane`.
    pub use_water_plane: bool,
    /// `UseCloudPlane`.
    pub use_cloud_plane: bool,
    /// `DownwindAngle`.
    pub downwind_angle: f32,
    /// `UseShadowVolumes`.
    pub use_shadow_volumes: bool,
    /// `UseShadowDecals`.
    pub use_shadow_decals: bool,
    /// `TextureReductionFactor`.
    pub texture_reduction_factor: i32,
    /// `UseBehindBuildingMarker`.
    pub enable_behind_building_markers: bool,
    /// `WaterPositionX`.
    pub water_position_x: f32,
    /// `WaterPositionY`.
    pub water_position_y: f32,
    /// `WaterPositionZ`.
    pub water_position_z: f32,
    /// `WaterExtentX`.
    pub water_extent_x: f32,
    /// `WaterExtentY`.
    pub water_extent_y: f32,
    /// `WaterType`.
    pub water_type: i32,
    /// `FeatherWater`.
    pub feather_water: i32,
    /// `ShowSoftWaterEdge`.
    pub show_soft_water_edge: bool,
    /// `SkyBoxPositionZ`.
    pub sky_box_position_z: f32,
    /// `SkyBoxScale`.
    pub sky_box_scale: f32,
    /// `DrawSkyBox`.
    pub draw_sky_box: bool,
    /// `CameraPitch`.
    pub camera_pitch: f32,
    /// `CameraYaw`.
    pub camera_yaw: f32,
    /// `CameraHeight`.
    pub camera_height: f32,
    /// `MaxCameraHeight`.
    pub max_camera_height: f32,
    /// `MinCameraHeight`.
    pub min_camera_height: f32,
    /// `TerrainHeightAtEdgeOfMap`.
    pub terrain_height_at_edge_of_map: f32,
    /// `UnitDamagedThreshold`.
    pub unit_damaged_thresh: f32,
    /// `UnitReallyDamagedThreshold`.
    pub unit_really_damaged_thresh: f32,
    /// `GroundStiffness`.
    pub ground_stiffness: f32,
    /// `StructureStiffness`.
    pub structure_stiffness: f32,
    /// `Gravity`.
    pub gravity: f32,
    /// `StealthFriendlyOpacity`.
    pub stealth_friendly_opacity: f32,
    /// `DefaultOcclusionDelay`.
    pub default_occlusion_delay: u32,
    /// `PartitionCellSize`.
    pub partition_cell_size: f32,
    /// `AmmoPipScaleFactor`.
    pub ammo_pip_scale_factor: f32,
    /// `ContainerPipScaleFactor`.
    pub container_pip_scale_factor: f32,
    /// `AmmoPipWorldOffset`.
    pub ammo_pip_world_offset: Coord3D,
    /// `ContainerPipWorldOffset`.
    pub container_pip_world_offset: Coord3D,
    /// `AmmoPipScreenOffset`.
    pub ammo_pip_screen_offset: Coord2D,
    /// `ContainerPipScreenOffset`.
    pub container_pip_screen_offset: Coord2D,
    /// `HistoricDamageLimit`.
    pub historic_damage_limit: u32,
    /// `MaxTerrainTracks`.
    pub max_terrain_tracks: i32,
    /// `TimeOfDay`.
    pub time_of_day: usize,
    /// `Weather`.
    pub weather: usize,
    /// `MakeTrackMarks`.
    pub make_track_marks: bool,
    /// `HideGarrisonFlags`.
    pub hide_garrison_flags: bool,
    /// `ForceModelsToFollowTimeOfDay`.
    pub force_models_to_follow_time_of_day: bool,
    /// `ForceModelsToFollowWeather`.
    pub force_models_to_follow_weather: bool,
    /// `LevelGainAnimationName`.
    pub level_gain_animation_name: Vec<u8>,
    /// `LevelGainAnimationTime`.
    pub level_gain_animation_display_time_in_seconds: f32,
    /// `LevelGainAnimationZRise`.
    pub level_gain_animation_z_rise_per_second: f32,
    /// `GetHealedAnimationName`.
    pub get_healed_animation_name: Vec<u8>,
    /// `GetHealedAnimationTime`.
    pub get_healed_animation_display_time_in_seconds: f32,
    /// `GetHealedAnimationZRise`.
    pub get_healed_animation_z_rise_per_second: f32,
    /// `NumberGlobalLights`.
    pub num_global_lights: i32,
    /// `MaxTranslucentObjects`.
    pub max_visible_translucent_objects: i32,
    /// `OccludedColorLuminanceScale`.
    pub occluded_luminance_scale: f32,
    /// `MaxRoadSegments`.
    pub max_road_segments: i32,
    /// `MaxRoadVertex`.
    pub max_road_vertex: i32,
    /// `MaxRoadIndex`.
    pub max_road_index: i32,
    /// `MaxRoadTypes`.
    pub max_road_types: i32,
    /// `ValuePerSupplyBox`.
    pub base_value_per_supply_box: i32,
    /// `AudioOn`.
    pub audio_on: bool,
    /// `MusicOn`.
    pub music_on: bool,
    /// `SoundsOn`.
    pub sounds_on: bool,
    /// `Sounds3DOn`.
    pub sounds_3d_on: bool,
    /// `SpeechOn`.
    pub speech_on: bool,
    /// `VideoOn`.
    pub video_on: bool,
    /// `DisableCameraMovements`.
    pub disable_camera_movement: bool,
    /// `DebugAI`.
    pub debug_ai: bool,
    /// `DebugAIObstacles`.
    pub debug_ai_obstacles: bool,
    /// `ShowClientPhysics`.
    pub show_client_physics: bool,
    /// `ShowTerrainNormals`.
    pub show_terrain_normals: bool,
    /// `ShowObjectHealth`.
    pub show_object_health: bool,
    /// `ParticleScale`.
    pub particle_scale: f32,
    /// `AutoFireParticleSmallPrefix`.
    pub auto_fire_particle_small_prefix: Vec<u8>,
    /// `AutoFireParticleSmallSystem`.
    pub auto_fire_particle_small_system: Vec<u8>,
    /// `AutoFireParticleSmallMax`.
    pub auto_fire_particle_small_max: i32,
    /// `AutoFireParticleMediumPrefix`.
    pub auto_fire_particle_medium_prefix: Vec<u8>,
    /// `AutoFireParticleMediumSystem`.
    pub auto_fire_particle_medium_system: Vec<u8>,
    /// `AutoFireParticleMediumMax`.
    pub auto_fire_particle_medium_max: i32,
    /// `AutoFireParticleLargePrefix`.
    pub auto_fire_particle_large_prefix: Vec<u8>,
    /// `AutoFireParticleLargeSystem`.
    pub auto_fire_particle_large_system: Vec<u8>,
    /// `AutoFireParticleLargeMax`.
    pub auto_fire_particle_large_max: i32,
    /// `AutoSmokeParticleSmallPrefix`.
    pub auto_smoke_particle_small_prefix: Vec<u8>,
    /// `AutoSmokeParticleSmallSystem`.
    pub auto_smoke_particle_small_system: Vec<u8>,
    /// `AutoSmokeParticleSmallMax`.
    pub auto_smoke_particle_small_max: i32,
    /// `AutoSmokeParticleMediumPrefix`.
    pub auto_smoke_particle_medium_prefix: Vec<u8>,
    /// `AutoSmokeParticleMediumSystem`.
    pub auto_smoke_particle_medium_system: Vec<u8>,
    /// `AutoSmokeParticleMediumMax`.
    pub auto_smoke_particle_medium_max: i32,
    /// `AutoSmokeParticleLargePrefix`.
    pub auto_smoke_particle_large_prefix: Vec<u8>,
    /// `AutoSmokeParticleLargeSystem`.
    pub auto_smoke_particle_large_system: Vec<u8>,
    /// `AutoSmokeParticleLargeMax`.
    pub auto_smoke_particle_large_max: i32,
    /// `AutoAflameParticlePrefix`.
    pub auto_aflame_particle_prefix: Vec<u8>,
    /// `AutoAflameParticleSystem`.
    pub auto_aflame_particle_system: Vec<u8>,
    /// `AutoAflameParticleMax`.
    pub auto_aflame_particle_max: i32,
    /// `BuildSpeed`.
    pub build_speed: f32,
    /// `MinDistFromEdgeOfMapForBuild`.
    pub min_dist_from_edge_of_map_for_build: f32,
    /// `SupplyBuildBorder`.
    pub supply_build_border: f32,
    /// `AllowedHeightVariationForBuilding`.
    pub allowed_height_variation_for_building: f32,
    /// `MinLowEnergyProductionSpeed`.
    pub min_low_energy_production_speed: f32,
    /// `MaxLowEnergyProductionSpeed`.
    pub max_low_energy_production_speed: f32,
    /// `LowEnergyPenaltyModifier`.
    pub low_energy_penalty_modifier: f32,
    /// `MultipleFactory`.
    pub multiple_factory: f32,
    /// `RefundPercent`.
    pub refund_percent: f32,
    /// `CommandCenterHealRange`.
    pub command_center_heal_range: f32,
    /// `CommandCenterHealAmount`.
    pub command_center_heal_amount: f32,
    /// `StandardMinefieldDensity`.
    pub standard_minefield_density: f32,
    /// `StandardMinefieldDistance`.
    pub standard_minefield_distance: f32,
    /// `MaxLineBuildObjects`.
    pub max_line_build_objects: i32,
    /// `MaxTunnelCapacity`.
    pub max_tunnel_capacity: i32,
    /// `MaxParticleCount`.
    pub max_particle_count: i32,
    /// `MaxFieldParticleCount`.
    pub max_field_particle_count: i32,
    /// `HorizontalScrollSpeedFactor`.
    pub horizontal_scroll_speed_factor: f32,
    /// `VerticalScrollSpeedFactor`.
    pub vertical_scroll_speed_factor: f32,
    /// `ScrollAmountCutoff`.
    pub scroll_amount_cutoff: f32,
    /// `CameraAdjustSpeed`.
    pub camera_adjust_speed: f32,
    /// `EnforceMaxCameraHeight`.
    pub enforce_max_camera_height: bool,
    /// `KeyboardScrollSpeedFactor`.
    pub keyboard_scroll_factor: f32,
    /// `KeyboardDefaultScrollSpeedFactor`.
    pub keyboard_default_scroll_factor: f32,
    /// `MovementPenaltyDamageState`.
    pub movement_penalty_damage_state: usize,
    /// `DefaultStructureRubbleHeight`.
    pub default_structure_rubble_height: f32,
    /// `FixedSeed`.
    pub fixed_seed: i32,
    /// `ShellMapName`.
    pub shell_map_name: Vec<u8>,
    /// `ShellMapOn`.
    pub shell_map_on: bool,
    /// `PlayIntro`.
    pub play_intro: bool,
    /// `FirewallBehavior`.
    pub firewall_behavior: i32,
    /// `FirewallPortOverride`.
    pub firewall_port_override: i32,
    /// `FirewallPortAllocationDelta`.
    pub firewall_port_allocation_delta: i32,
    /// `GroupSelectMinSelectSize`.
    pub group_select_min_select_size: i32,
    /// `GroupSelectVolumeBase`.
    pub group_select_volume_base: f32,
    /// `GroupSelectVolumeIncrement`.
    pub group_select_volume_increment: f32,
    /// `MaxUnitSelectSounds`.
    pub max_unit_select_sounds: i32,
    /// `SelectionFlashSaturationFactor`.
    pub selection_flash_saturation_factor: f32,
    /// `SelectionFlashHouseColor`.
    pub selection_flash_house_color: bool,
    /// `CameraAudibleRadius`.
    pub camera_audible_radius: f32,
    /// `GroupMoveClickToGatherAreaFactor`.
    pub group_move_click_to_gather_factor: f32,
    /// `ShakeSubtleIntensity`.
    pub shake_subtle_intensity: f32,
    /// `ShakeNormalIntensity`.
    pub shake_normal_intensity: f32,
    /// `ShakeStrongIntensity`.
    pub shake_strong_intensity: f32,
    /// `ShakeSevereIntensity`.
    pub shake_severe_intensity: f32,
    /// `ShakeCineExtremeIntensity`.
    pub shake_cine_extreme_intensity: f32,
    /// `ShakeCineInsaneIntensity`.
    pub shake_cine_insane_intensity: f32,
    /// `MaxShakeIntensity`.
    pub max_shake_intensity: f32,
    /// `MaxShakeRange`.
    pub max_shake_range: f32,
    /// `SellPercentage`.
    pub sell_percentage: f32,
    /// `BaseRegenHealthPercentPerSecond`.
    pub base_regen_health_percent_per_second: f32,
    /// `BaseRegenDelay`.
    pub base_regen_delay: u32,
    /// `SpecialPowerViewObject`.
    pub special_power_view_object_name: Vec<u8>,
    /// `ShowMetrics`.
    pub show_metrics: bool,
    /// `DefaultStartingCash`.
    pub default_starting_cash: u32,
    /// `ShroudColor`.
    pub shroud_color: RgbColor,
    /// `ClearAlpha`.
    pub clear_alpha: u8,
    /// `FogAlpha`.
    pub fog_alpha: u8,
    /// `ShroudAlpha`.
    pub shroud_alpha: u8,
    /// `HotKeyTextColor`.
    pub hot_key_text_color: Color,
    /// `PowerBarBase`.
    pub power_bar_base: i32,
    /// `PowerBarIntervals`.
    pub power_bar_intervals: f32,
    /// `PowerBarYellowRange`.
    pub power_bar_yellow_range: i32,
    /// `UnlookPersistDuration`.
    pub unlook_persist_duration: u32,
    /// `NetworkFPSHistoryLength`.
    pub network_fps_history_length: i32,
    /// `NetworkLatencyHistoryLength`.
    pub network_latency_history_length: i32,
    /// `NetworkRunAheadMetricsTime`.
    pub network_run_ahead_metrics_time: i32,
    /// `NetworkCushionHistoryLength`.
    pub network_cushion_history_length: i32,
    /// `NetworkRunAheadSlack`.
    pub network_run_ahead_slack: i32,
    /// `NetworkKeepAliveDelay`.
    pub network_keep_alive_delay: i32,
    /// `NetworkDisconnectTime`.
    pub network_disconnect_time: i32,
    /// `NetworkPlayerTimeoutTime`.
    pub network_player_timeout_time: i32,
    /// `NetworkDisconnectScreenNotifyTime`.
    pub network_disconnect_screen_notify_time: i32,
    /// `KeyboardCameraRotateSpeed`.
    pub keyboard_camera_rotate_speed: f32,
    /// `PlayStats`.
    pub play_stats: i32,
    /// `VertexWater...1` to `4`.
    pub vertex_water: [VertexWater; MAX_WATER_GRID_SETTINGS],
    /// `TerrainLighting<time>...`, by [`TIME_OF_DAY_NAMES`] index, then light.
    pub terrain_lighting: [[TerrainLighting; MAX_GLOBAL_LIGHTS]; 5],
    /// `TerrainObjectsLighting<time>...`.
    pub terrain_objects_lighting: [[TerrainLighting; MAX_GLOBAL_LIGHTS]; 5],
    /// `InfantryLight<time>Scale`, by time of day. Index 0, which the
    /// constructor leaves unset, is 0 here.
    pub infantry_light_scale: [f32; 5],
    /// `HealthBonus_<level>`, by veterancy level (regular stays 100%).
    pub health_bonus: [f32; 4],
    /// `<Human|AI>SoloPlayerHealthBonus_<difficulty>`, by player type then
    /// difficulty.
    pub solo_player_health_bonus_for_difficulty: [[f32; 3]; 2],
    /// `WeaponBonus` lines.
    pub weapon_bonus_set: WeaponBonusSet,
    /// `StandardPublicBone` lines, appended.
    pub standard_public_bones: Vec<Vec<u8>>,
}

impl Default for GlobalData {
    fn default() -> Self {
        Self {
            windowed: false,
            x_resolution: 800,
            y_resolution: 600,
            map_name: Vec::new(),
            move_hint_name: Vec::new(),
            use_trees: false,
            use_fps_limit: false,
            dump_asset_usage: false,
            frames_per_second_limit: 0,
            chip_set_type: 0,
            max_shell_screens: 0,
            use_cloud_map: false,
            use_light_map: false,
            bilinear_terrain_tex: false,
            trilinear_terrain_tex: false,
            multi_pass_terrain: false,
            adjust_cliff_textures: false,
            use_3way_terrain_blends: 1,
            stretch_terrain: false,
            use_half_height_map: false,
            draw_entire_terrain: false,
            terrain_lod: 8,
            terrain_lod_target_time_ms: 0,
            right_mouse_always_scrolls: false,
            use_water_plane: false,
            use_cloud_plane: false,
            downwind_angle: -0.785,
            use_shadow_volumes: false,
            use_shadow_decals: false,
            texture_reduction_factor: -1,
            enable_behind_building_markers: true,
            water_position_x: 0.0,
            water_position_y: 0.0,
            water_position_z: 0.0,
            water_extent_x: 0.0,
            water_extent_y: 0.0,
            water_type: 0,
            feather_water: 0,
            show_soft_water_edge: true,
            sky_box_position_z: 0.0,
            sky_box_scale: 4.5,
            draw_sky_box: false,
            camera_pitch: 0.0,
            camera_yaw: 0.0,
            camera_height: 0.0,
            max_camera_height: 300.0,
            min_camera_height: 100.0,
            terrain_height_at_edge_of_map: 0.0,
            unit_damaged_thresh: 0.5,
            unit_really_damaged_thresh: 0.1,
            ground_stiffness: 0.5,
            structure_stiffness: 0.5,
            gravity: -1.0,
            stealth_friendly_opacity: 0.5,
            default_occlusion_delay: LOGICFRAMES_PER_SECOND * 3,
            partition_cell_size: 0.0,
            ammo_pip_scale_factor: 1.0,
            container_pip_scale_factor: 1.0,
            ammo_pip_world_offset: Coord3D::default(),
            container_pip_world_offset: Coord3D::default(),
            ammo_pip_screen_offset: Coord2D::default(),
            container_pip_screen_offset: Coord2D::default(),
            historic_damage_limit: 0,
            max_terrain_tracks: 0,
            time_of_day: 2,
            weather: 0,
            make_track_marks: false,
            hide_garrison_flags: false,
            force_models_to_follow_time_of_day: true,
            force_models_to_follow_weather: true,
            level_gain_animation_name: Vec::new(),
            level_gain_animation_display_time_in_seconds: 0.0,
            level_gain_animation_z_rise_per_second: 0.0,
            get_healed_animation_name: Vec::new(),
            get_healed_animation_display_time_in_seconds: 0.0,
            get_healed_animation_z_rise_per_second: 0.0,
            num_global_lights: 3,
            max_visible_translucent_objects: 512,
            occluded_luminance_scale: 0.5,
            max_road_segments: 0,
            max_road_vertex: 0,
            max_road_index: 0,
            max_road_types: 0,
            base_value_per_supply_box: 100,
            audio_on: true,
            music_on: true,
            sounds_on: true,
            sounds_3d_on: true,
            speech_on: true,
            video_on: true,
            disable_camera_movement: false,
            debug_ai: false,
            debug_ai_obstacles: false,
            show_client_physics: true,
            show_terrain_normals: false,
            show_object_health: false,
            particle_scale: 1.0,
            auto_fire_particle_small_prefix: Vec::new(),
            auto_fire_particle_small_system: Vec::new(),
            auto_fire_particle_small_max: 0,
            auto_fire_particle_medium_prefix: Vec::new(),
            auto_fire_particle_medium_system: Vec::new(),
            auto_fire_particle_medium_max: 0,
            auto_fire_particle_large_prefix: Vec::new(),
            auto_fire_particle_large_system: Vec::new(),
            auto_fire_particle_large_max: 0,
            auto_smoke_particle_small_prefix: Vec::new(),
            auto_smoke_particle_small_system: Vec::new(),
            auto_smoke_particle_small_max: 0,
            auto_smoke_particle_medium_prefix: Vec::new(),
            auto_smoke_particle_medium_system: Vec::new(),
            auto_smoke_particle_medium_max: 0,
            auto_smoke_particle_large_prefix: Vec::new(),
            auto_smoke_particle_large_system: Vec::new(),
            auto_smoke_particle_large_max: 0,
            auto_aflame_particle_prefix: Vec::new(),
            auto_aflame_particle_system: Vec::new(),
            auto_aflame_particle_max: 0,
            build_speed: 0.0,
            min_dist_from_edge_of_map_for_build: 0.0,
            supply_build_border: 0.0,
            allowed_height_variation_for_building: 0.0,
            min_low_energy_production_speed: 0.0,
            max_low_energy_production_speed: 0.0,
            low_energy_penalty_modifier: 0.0,
            multiple_factory: 0.0,
            refund_percent: 0.0,
            command_center_heal_range: 0.0,
            command_center_heal_amount: 0.0,
            standard_minefield_density: 0.01,
            standard_minefield_distance: 40.0,
            max_line_build_objects: 0,
            max_tunnel_capacity: 0,
            max_particle_count: 0,
            max_field_particle_count: 30,
            horizontal_scroll_speed_factor: 1.0,
            vertical_scroll_speed_factor: 1.0,
            scroll_amount_cutoff: 10.0,
            camera_adjust_speed: 0.1,
            enforce_max_camera_height: true,
            keyboard_scroll_factor: 0.5,
            keyboard_default_scroll_factor: 0.5,
            movement_penalty_damage_state: 2,
            default_structure_rubble_height: 1.0,
            fixed_seed: -1,
            shell_map_name: b"Maps\\ShellMap1\\ShellMap1.map".to_vec(),
            shell_map_on: true,
            play_intro: true,
            firewall_behavior: 0,
            firewall_port_override: 0,
            firewall_port_allocation_delta: 0,
            group_select_min_select_size: 5,
            group_select_volume_base: 0.5,
            group_select_volume_increment: 0.02,
            max_unit_select_sounds: 8,
            selection_flash_saturation_factor: 0.5,
            selection_flash_house_color: false,
            camera_audible_radius: 500.0,
            group_move_click_to_gather_factor: 1.0,
            shake_subtle_intensity: 0.5,
            shake_normal_intensity: 1.0,
            shake_strong_intensity: 2.5,
            shake_severe_intensity: 5.0,
            shake_cine_extreme_intensity: 8.0,
            shake_cine_insane_intensity: 12.0,
            max_shake_intensity: 10.0,
            max_shake_range: 150.0,
            sell_percentage: 1.0,
            base_regen_health_percent_per_second: 0.0,
            base_regen_delay: 0,
            special_power_view_object_name: Vec::new(),
            show_metrics: false,
            default_starting_cash: 0,
            shroud_color: RgbColor::from_int(0x00FF_FFFF),
            clear_alpha: 255,
            fog_alpha: 127,
            shroud_alpha: 0,
            hot_key_text_color: 0xFFFF_FF00,
            power_bar_base: 7,
            power_bar_intervals: 3.0,
            power_bar_yellow_range: 5,
            unlook_persist_duration: 30,
            network_fps_history_length: 30,
            network_latency_history_length: 200,
            network_run_ahead_metrics_time: 500,
            network_cushion_history_length: 10,
            network_run_ahead_slack: 10,
            network_keep_alive_delay: 20,
            network_disconnect_time: 5000,
            network_player_timeout_time: 60000,
            network_disconnect_screen_notify_time: 15000,
            keyboard_camera_rotate_speed: 0.1,
            play_stats: -1,
            vertex_water: Default::default(),
            terrain_lighting: Default::default(),
            terrain_objects_lighting: Default::default(),
            infantry_light_scale: [0.0, 1.5, 1.5, 1.5, 1.5],
            health_bonus: [1.0; 4],
            solo_player_health_bonus_for_difficulty: [[1.0; 3]; 2],
            weapon_bonus_set: NEW_WEAPON_BONUS_SET,
            standard_public_bones: Vec::new(),
        }
    }
}

/// `INI::parseUnsignedByte`: an int from 0 to 255; others throw.
fn parse_unsigned_byte(ini: &mut Ini<'_>) -> IniResult<u8> {
    let value = ini.scan_token(scan_int, SEPS)?;
    u8::try_from(value).map_err(|_| ini.error(IniErrorKind::InvalidData, format!("byte {value}")))
}

fn windowed(ini: &mut Ini<'_>, data: &mut GlobalData) -> IniResult<()> {
    data.windowed = ini.parse_bool()?;
    Ok(())
}

fn x_resolution(ini: &mut Ini<'_>, data: &mut GlobalData) -> IniResult<()> {
    data.x_resolution = ini.parse_int()?;
    Ok(())
}

fn y_resolution(ini: &mut Ini<'_>, data: &mut GlobalData) -> IniResult<()> {
    data.y_resolution = ini.parse_int()?;
    Ok(())
}

fn map_name(ini: &mut Ini<'_>, data: &mut GlobalData) -> IniResult<()> {
    data.map_name = ini.ascii_string();
    Ok(())
}

fn move_hint_name(ini: &mut Ini<'_>, data: &mut GlobalData) -> IniResult<()> {
    data.move_hint_name = ini.ascii_string();
    Ok(())
}

fn use_trees(ini: &mut Ini<'_>, data: &mut GlobalData) -> IniResult<()> {
    data.use_trees = ini.parse_bool()?;
    Ok(())
}

fn use_fps_limit(ini: &mut Ini<'_>, data: &mut GlobalData) -> IniResult<()> {
    data.use_fps_limit = ini.parse_bool()?;
    Ok(())
}

fn dump_asset_usage(ini: &mut Ini<'_>, data: &mut GlobalData) -> IniResult<()> {
    data.dump_asset_usage = ini.parse_bool()?;
    Ok(())
}

fn frames_per_second_limit(ini: &mut Ini<'_>, data: &mut GlobalData) -> IniResult<()> {
    data.frames_per_second_limit = ini.parse_int()?;
    Ok(())
}

fn chipset_type(ini: &mut Ini<'_>, data: &mut GlobalData) -> IniResult<()> {
    data.chip_set_type = ini.parse_int()?;
    Ok(())
}

fn max_shell_screens(ini: &mut Ini<'_>, data: &mut GlobalData) -> IniResult<()> {
    data.max_shell_screens = ini.parse_int()?;
    Ok(())
}

fn use_cloud_map(ini: &mut Ini<'_>, data: &mut GlobalData) -> IniResult<()> {
    data.use_cloud_map = ini.parse_bool()?;
    Ok(())
}

fn use_light_map(ini: &mut Ini<'_>, data: &mut GlobalData) -> IniResult<()> {
    data.use_light_map = ini.parse_bool()?;
    Ok(())
}

fn bilinear_terrain_tex(ini: &mut Ini<'_>, data: &mut GlobalData) -> IniResult<()> {
    data.bilinear_terrain_tex = ini.parse_bool()?;
    Ok(())
}

fn trilinear_terrain_tex(ini: &mut Ini<'_>, data: &mut GlobalData) -> IniResult<()> {
    data.trilinear_terrain_tex = ini.parse_bool()?;
    Ok(())
}

fn multi_pass_terrain(ini: &mut Ini<'_>, data: &mut GlobalData) -> IniResult<()> {
    data.multi_pass_terrain = ini.parse_bool()?;
    Ok(())
}

fn adjust_cliff_textures(ini: &mut Ini<'_>, data: &mut GlobalData) -> IniResult<()> {
    data.adjust_cliff_textures = ini.parse_bool()?;
    Ok(())
}

fn use_3way_terrain_blends(ini: &mut Ini<'_>, data: &mut GlobalData) -> IniResult<()> {
    data.use_3way_terrain_blends = ini.parse_int()?;
    Ok(())
}

fn stretch_terrain(ini: &mut Ini<'_>, data: &mut GlobalData) -> IniResult<()> {
    data.stretch_terrain = ini.parse_bool()?;
    Ok(())
}

fn use_half_height_map(ini: &mut Ini<'_>, data: &mut GlobalData) -> IniResult<()> {
    data.use_half_height_map = ini.parse_bool()?;
    Ok(())
}

fn draw_entire_terrain(ini: &mut Ini<'_>, data: &mut GlobalData) -> IniResult<()> {
    data.draw_entire_terrain = ini.parse_bool()?;
    Ok(())
}

fn terrain_lod(ini: &mut Ini<'_>, data: &mut GlobalData) -> IniResult<()> {
    data.terrain_lod = ini.parse_index_list(&TERRAIN_LOD_NAMES)?;
    Ok(())
}

fn terrain_lod_target_time_ms(ini: &mut Ini<'_>, data: &mut GlobalData) -> IniResult<()> {
    data.terrain_lod_target_time_ms = ini.parse_int()?;
    Ok(())
}

fn right_mouse_always_scrolls(ini: &mut Ini<'_>, data: &mut GlobalData) -> IniResult<()> {
    data.right_mouse_always_scrolls = ini.parse_bool()?;
    Ok(())
}

fn use_water_plane(ini: &mut Ini<'_>, data: &mut GlobalData) -> IniResult<()> {
    data.use_water_plane = ini.parse_bool()?;
    Ok(())
}

fn use_cloud_plane(ini: &mut Ini<'_>, data: &mut GlobalData) -> IniResult<()> {
    data.use_cloud_plane = ini.parse_bool()?;
    Ok(())
}

fn downwind_angle(ini: &mut Ini<'_>, data: &mut GlobalData) -> IniResult<()> {
    data.downwind_angle = ini.parse_real()?;
    Ok(())
}

fn use_shadow_volumes(ini: &mut Ini<'_>, data: &mut GlobalData) -> IniResult<()> {
    data.use_shadow_volumes = ini.parse_bool()?;
    Ok(())
}

fn use_shadow_decals(ini: &mut Ini<'_>, data: &mut GlobalData) -> IniResult<()> {
    data.use_shadow_decals = ini.parse_bool()?;
    Ok(())
}

fn texture_reduction_factor(ini: &mut Ini<'_>, data: &mut GlobalData) -> IniResult<()> {
    data.texture_reduction_factor = ini.parse_int()?;
    Ok(())
}

fn use_behind_building_marker(ini: &mut Ini<'_>, data: &mut GlobalData) -> IniResult<()> {
    data.enable_behind_building_markers = ini.parse_bool()?;
    Ok(())
}

fn water_position_x(ini: &mut Ini<'_>, data: &mut GlobalData) -> IniResult<()> {
    data.water_position_x = ini.parse_real()?;
    Ok(())
}

fn water_position_y(ini: &mut Ini<'_>, data: &mut GlobalData) -> IniResult<()> {
    data.water_position_y = ini.parse_real()?;
    Ok(())
}

fn water_position_z(ini: &mut Ini<'_>, data: &mut GlobalData) -> IniResult<()> {
    data.water_position_z = ini.parse_real()?;
    Ok(())
}

fn water_extent_x(ini: &mut Ini<'_>, data: &mut GlobalData) -> IniResult<()> {
    data.water_extent_x = ini.parse_real()?;
    Ok(())
}

fn water_extent_y(ini: &mut Ini<'_>, data: &mut GlobalData) -> IniResult<()> {
    data.water_extent_y = ini.parse_real()?;
    Ok(())
}

fn water_type(ini: &mut Ini<'_>, data: &mut GlobalData) -> IniResult<()> {
    data.water_type = ini.parse_int()?;
    Ok(())
}

fn feather_water(ini: &mut Ini<'_>, data: &mut GlobalData) -> IniResult<()> {
    data.feather_water = ini.parse_int()?;
    Ok(())
}

fn show_soft_water_edge(ini: &mut Ini<'_>, data: &mut GlobalData) -> IniResult<()> {
    data.show_soft_water_edge = ini.parse_bool()?;
    Ok(())
}

fn vertex_water_available_maps1(ini: &mut Ini<'_>, data: &mut GlobalData) -> IniResult<()> {
    data.vertex_water[0].available_maps = ini.ascii_string();
    Ok(())
}

fn vertex_water_height_clamp_low1(ini: &mut Ini<'_>, data: &mut GlobalData) -> IniResult<()> {
    data.vertex_water[0].height_clamp_low = ini.parse_real()?;
    Ok(())
}

fn vertex_water_height_clamp_hi1(ini: &mut Ini<'_>, data: &mut GlobalData) -> IniResult<()> {
    data.vertex_water[0].height_clamp_hi = ini.parse_real()?;
    Ok(())
}

fn vertex_water_angle1(ini: &mut Ini<'_>, data: &mut GlobalData) -> IniResult<()> {
    data.vertex_water[0].angle = parse_angle_real(ini)?;
    Ok(())
}

fn vertex_water_x_position1(ini: &mut Ini<'_>, data: &mut GlobalData) -> IniResult<()> {
    data.vertex_water[0].x_position = ini.parse_real()?;
    Ok(())
}

fn vertex_water_y_position1(ini: &mut Ini<'_>, data: &mut GlobalData) -> IniResult<()> {
    data.vertex_water[0].y_position = ini.parse_real()?;
    Ok(())
}

fn vertex_water_z_position1(ini: &mut Ini<'_>, data: &mut GlobalData) -> IniResult<()> {
    data.vertex_water[0].z_position = ini.parse_real()?;
    Ok(())
}

fn vertex_water_x_grid_cells1(ini: &mut Ini<'_>, data: &mut GlobalData) -> IniResult<()> {
    data.vertex_water[0].x_grid_cells = ini.parse_int()?;
    Ok(())
}

fn vertex_water_y_grid_cells1(ini: &mut Ini<'_>, data: &mut GlobalData) -> IniResult<()> {
    data.vertex_water[0].y_grid_cells = ini.parse_int()?;
    Ok(())
}

fn vertex_water_grid_size1(ini: &mut Ini<'_>, data: &mut GlobalData) -> IniResult<()> {
    data.vertex_water[0].grid_size = ini.parse_real()?;
    Ok(())
}

fn vertex_water_attenuation_a1(ini: &mut Ini<'_>, data: &mut GlobalData) -> IniResult<()> {
    data.vertex_water[0].attenuation_a = ini.parse_real()?;
    Ok(())
}

fn vertex_water_attenuation_b1(ini: &mut Ini<'_>, data: &mut GlobalData) -> IniResult<()> {
    data.vertex_water[0].attenuation_b = ini.parse_real()?;
    Ok(())
}

fn vertex_water_attenuation_c1(ini: &mut Ini<'_>, data: &mut GlobalData) -> IniResult<()> {
    data.vertex_water[0].attenuation_c = ini.parse_real()?;
    Ok(())
}

fn vertex_water_attenuation_range1(ini: &mut Ini<'_>, data: &mut GlobalData) -> IniResult<()> {
    data.vertex_water[0].attenuation_range = ini.parse_real()?;
    Ok(())
}

fn vertex_water_available_maps2(ini: &mut Ini<'_>, data: &mut GlobalData) -> IniResult<()> {
    data.vertex_water[1].available_maps = ini.ascii_string();
    Ok(())
}

fn vertex_water_height_clamp_low2(ini: &mut Ini<'_>, data: &mut GlobalData) -> IniResult<()> {
    data.vertex_water[1].height_clamp_low = ini.parse_real()?;
    Ok(())
}

fn vertex_water_height_clamp_hi2(ini: &mut Ini<'_>, data: &mut GlobalData) -> IniResult<()> {
    data.vertex_water[1].height_clamp_hi = ini.parse_real()?;
    Ok(())
}

fn vertex_water_angle2(ini: &mut Ini<'_>, data: &mut GlobalData) -> IniResult<()> {
    data.vertex_water[1].angle = parse_angle_real(ini)?;
    Ok(())
}

fn vertex_water_x_position2(ini: &mut Ini<'_>, data: &mut GlobalData) -> IniResult<()> {
    data.vertex_water[1].x_position = ini.parse_real()?;
    Ok(())
}

fn vertex_water_y_position2(ini: &mut Ini<'_>, data: &mut GlobalData) -> IniResult<()> {
    data.vertex_water[1].y_position = ini.parse_real()?;
    Ok(())
}

fn vertex_water_z_position2(ini: &mut Ini<'_>, data: &mut GlobalData) -> IniResult<()> {
    data.vertex_water[1].z_position = ini.parse_real()?;
    Ok(())
}

fn vertex_water_x_grid_cells2(ini: &mut Ini<'_>, data: &mut GlobalData) -> IniResult<()> {
    data.vertex_water[1].x_grid_cells = ini.parse_int()?;
    Ok(())
}

fn vertex_water_y_grid_cells2(ini: &mut Ini<'_>, data: &mut GlobalData) -> IniResult<()> {
    data.vertex_water[1].y_grid_cells = ini.parse_int()?;
    Ok(())
}

fn vertex_water_grid_size2(ini: &mut Ini<'_>, data: &mut GlobalData) -> IniResult<()> {
    data.vertex_water[1].grid_size = ini.parse_real()?;
    Ok(())
}

fn vertex_water_attenuation_a2(ini: &mut Ini<'_>, data: &mut GlobalData) -> IniResult<()> {
    data.vertex_water[1].attenuation_a = ini.parse_real()?;
    Ok(())
}

fn vertex_water_attenuation_b2(ini: &mut Ini<'_>, data: &mut GlobalData) -> IniResult<()> {
    data.vertex_water[1].attenuation_b = ini.parse_real()?;
    Ok(())
}

fn vertex_water_attenuation_c2(ini: &mut Ini<'_>, data: &mut GlobalData) -> IniResult<()> {
    data.vertex_water[1].attenuation_c = ini.parse_real()?;
    Ok(())
}

fn vertex_water_attenuation_range2(ini: &mut Ini<'_>, data: &mut GlobalData) -> IniResult<()> {
    data.vertex_water[1].attenuation_range = ini.parse_real()?;
    Ok(())
}

fn vertex_water_available_maps3(ini: &mut Ini<'_>, data: &mut GlobalData) -> IniResult<()> {
    data.vertex_water[2].available_maps = ini.ascii_string();
    Ok(())
}

fn vertex_water_height_clamp_low3(ini: &mut Ini<'_>, data: &mut GlobalData) -> IniResult<()> {
    data.vertex_water[2].height_clamp_low = ini.parse_real()?;
    Ok(())
}

fn vertex_water_height_clamp_hi3(ini: &mut Ini<'_>, data: &mut GlobalData) -> IniResult<()> {
    data.vertex_water[2].height_clamp_hi = ini.parse_real()?;
    Ok(())
}

fn vertex_water_angle3(ini: &mut Ini<'_>, data: &mut GlobalData) -> IniResult<()> {
    data.vertex_water[2].angle = parse_angle_real(ini)?;
    Ok(())
}

fn vertex_water_x_position3(ini: &mut Ini<'_>, data: &mut GlobalData) -> IniResult<()> {
    data.vertex_water[2].x_position = ini.parse_real()?;
    Ok(())
}

fn vertex_water_y_position3(ini: &mut Ini<'_>, data: &mut GlobalData) -> IniResult<()> {
    data.vertex_water[2].y_position = ini.parse_real()?;
    Ok(())
}

fn vertex_water_z_position3(ini: &mut Ini<'_>, data: &mut GlobalData) -> IniResult<()> {
    data.vertex_water[2].z_position = ini.parse_real()?;
    Ok(())
}

fn vertex_water_x_grid_cells3(ini: &mut Ini<'_>, data: &mut GlobalData) -> IniResult<()> {
    data.vertex_water[2].x_grid_cells = ini.parse_int()?;
    Ok(())
}

fn vertex_water_y_grid_cells3(ini: &mut Ini<'_>, data: &mut GlobalData) -> IniResult<()> {
    data.vertex_water[2].y_grid_cells = ini.parse_int()?;
    Ok(())
}

fn vertex_water_grid_size3(ini: &mut Ini<'_>, data: &mut GlobalData) -> IniResult<()> {
    data.vertex_water[2].grid_size = ini.parse_real()?;
    Ok(())
}

fn vertex_water_attenuation_a3(ini: &mut Ini<'_>, data: &mut GlobalData) -> IniResult<()> {
    data.vertex_water[2].attenuation_a = ini.parse_real()?;
    Ok(())
}

fn vertex_water_attenuation_b3(ini: &mut Ini<'_>, data: &mut GlobalData) -> IniResult<()> {
    data.vertex_water[2].attenuation_b = ini.parse_real()?;
    Ok(())
}

fn vertex_water_attenuation_c3(ini: &mut Ini<'_>, data: &mut GlobalData) -> IniResult<()> {
    data.vertex_water[2].attenuation_c = ini.parse_real()?;
    Ok(())
}

fn vertex_water_attenuation_range3(ini: &mut Ini<'_>, data: &mut GlobalData) -> IniResult<()> {
    data.vertex_water[2].attenuation_range = ini.parse_real()?;
    Ok(())
}

fn vertex_water_available_maps4(ini: &mut Ini<'_>, data: &mut GlobalData) -> IniResult<()> {
    data.vertex_water[3].available_maps = ini.ascii_string();
    Ok(())
}

fn vertex_water_height_clamp_low4(ini: &mut Ini<'_>, data: &mut GlobalData) -> IniResult<()> {
    data.vertex_water[3].height_clamp_low = ini.parse_real()?;
    Ok(())
}

fn vertex_water_height_clamp_hi4(ini: &mut Ini<'_>, data: &mut GlobalData) -> IniResult<()> {
    data.vertex_water[3].height_clamp_hi = ini.parse_real()?;
    Ok(())
}

fn vertex_water_angle4(ini: &mut Ini<'_>, data: &mut GlobalData) -> IniResult<()> {
    data.vertex_water[3].angle = parse_angle_real(ini)?;
    Ok(())
}

fn vertex_water_x_position4(ini: &mut Ini<'_>, data: &mut GlobalData) -> IniResult<()> {
    data.vertex_water[3].x_position = ini.parse_real()?;
    Ok(())
}

fn vertex_water_y_position4(ini: &mut Ini<'_>, data: &mut GlobalData) -> IniResult<()> {
    data.vertex_water[3].y_position = ini.parse_real()?;
    Ok(())
}

fn vertex_water_z_position4(ini: &mut Ini<'_>, data: &mut GlobalData) -> IniResult<()> {
    data.vertex_water[3].z_position = ini.parse_real()?;
    Ok(())
}

fn vertex_water_x_grid_cells4(ini: &mut Ini<'_>, data: &mut GlobalData) -> IniResult<()> {
    data.vertex_water[3].x_grid_cells = ini.parse_int()?;
    Ok(())
}

fn vertex_water_y_grid_cells4(ini: &mut Ini<'_>, data: &mut GlobalData) -> IniResult<()> {
    data.vertex_water[3].y_grid_cells = ini.parse_int()?;
    Ok(())
}

fn vertex_water_grid_size4(ini: &mut Ini<'_>, data: &mut GlobalData) -> IniResult<()> {
    data.vertex_water[3].grid_size = ini.parse_real()?;
    Ok(())
}

fn vertex_water_attenuation_a4(ini: &mut Ini<'_>, data: &mut GlobalData) -> IniResult<()> {
    data.vertex_water[3].attenuation_a = ini.parse_real()?;
    Ok(())
}

fn vertex_water_attenuation_b4(ini: &mut Ini<'_>, data: &mut GlobalData) -> IniResult<()> {
    data.vertex_water[3].attenuation_b = ini.parse_real()?;
    Ok(())
}

fn vertex_water_attenuation_c4(ini: &mut Ini<'_>, data: &mut GlobalData) -> IniResult<()> {
    data.vertex_water[3].attenuation_c = ini.parse_real()?;
    Ok(())
}

fn vertex_water_attenuation_range4(ini: &mut Ini<'_>, data: &mut GlobalData) -> IniResult<()> {
    data.vertex_water[3].attenuation_range = ini.parse_real()?;
    Ok(())
}

fn sky_box_position_z(ini: &mut Ini<'_>, data: &mut GlobalData) -> IniResult<()> {
    data.sky_box_position_z = ini.parse_real()?;
    Ok(())
}

fn sky_box_scale(ini: &mut Ini<'_>, data: &mut GlobalData) -> IniResult<()> {
    data.sky_box_scale = ini.parse_real()?;
    Ok(())
}

fn draw_sky_box(ini: &mut Ini<'_>, data: &mut GlobalData) -> IniResult<()> {
    data.draw_sky_box = ini.parse_bool()?;
    Ok(())
}

fn camera_pitch(ini: &mut Ini<'_>, data: &mut GlobalData) -> IniResult<()> {
    data.camera_pitch = ini.parse_real()?;
    Ok(())
}

fn camera_yaw(ini: &mut Ini<'_>, data: &mut GlobalData) -> IniResult<()> {
    data.camera_yaw = ini.parse_real()?;
    Ok(())
}

fn camera_height(ini: &mut Ini<'_>, data: &mut GlobalData) -> IniResult<()> {
    data.camera_height = ini.parse_real()?;
    Ok(())
}

fn max_camera_height(ini: &mut Ini<'_>, data: &mut GlobalData) -> IniResult<()> {
    data.max_camera_height = ini.parse_real()?;
    Ok(())
}

fn min_camera_height(ini: &mut Ini<'_>, data: &mut GlobalData) -> IniResult<()> {
    data.min_camera_height = ini.parse_real()?;
    Ok(())
}

fn terrain_height_at_edge_of_map(ini: &mut Ini<'_>, data: &mut GlobalData) -> IniResult<()> {
    data.terrain_height_at_edge_of_map = ini.parse_real()?;
    Ok(())
}

fn unit_damaged_threshold(ini: &mut Ini<'_>, data: &mut GlobalData) -> IniResult<()> {
    data.unit_damaged_thresh = ini.parse_real()?;
    Ok(())
}

fn unit_really_damaged_threshold(ini: &mut Ini<'_>, data: &mut GlobalData) -> IniResult<()> {
    data.unit_really_damaged_thresh = ini.parse_real()?;
    Ok(())
}

fn ground_stiffness(ini: &mut Ini<'_>, data: &mut GlobalData) -> IniResult<()> {
    data.ground_stiffness = ini.parse_real()?;
    Ok(())
}

fn structure_stiffness(ini: &mut Ini<'_>, data: &mut GlobalData) -> IniResult<()> {
    data.structure_stiffness = ini.parse_real()?;
    Ok(())
}

fn gravity(ini: &mut Ini<'_>, data: &mut GlobalData) -> IniResult<()> {
    data.gravity = parse_acceleration_real(ini)?;
    Ok(())
}

fn stealth_friendly_opacity(ini: &mut Ini<'_>, data: &mut GlobalData) -> IniResult<()> {
    data.stealth_friendly_opacity = ini.parse_percent_to_real()?;
    Ok(())
}

fn default_occlusion_delay(ini: &mut Ini<'_>, data: &mut GlobalData) -> IniResult<()> {
    data.default_occlusion_delay = parse_duration_unsigned_int(ini)?;
    Ok(())
}

fn partition_cell_size(ini: &mut Ini<'_>, data: &mut GlobalData) -> IniResult<()> {
    data.partition_cell_size = ini.parse_real()?;
    Ok(())
}

fn ammo_pip_scale_factor(ini: &mut Ini<'_>, data: &mut GlobalData) -> IniResult<()> {
    data.ammo_pip_scale_factor = ini.parse_real()?;
    Ok(())
}

fn container_pip_scale_factor(ini: &mut Ini<'_>, data: &mut GlobalData) -> IniResult<()> {
    data.container_pip_scale_factor = ini.parse_real()?;
    Ok(())
}

fn ammo_pip_world_offset(ini: &mut Ini<'_>, data: &mut GlobalData) -> IniResult<()> {
    data.ammo_pip_world_offset = parse_coord3d(ini)?;
    Ok(())
}

fn container_pip_world_offset(ini: &mut Ini<'_>, data: &mut GlobalData) -> IniResult<()> {
    data.container_pip_world_offset = parse_coord3d(ini)?;
    Ok(())
}

fn ammo_pip_screen_offset(ini: &mut Ini<'_>, data: &mut GlobalData) -> IniResult<()> {
    data.ammo_pip_screen_offset = parse_coord2d(ini)?;
    Ok(())
}

fn container_pip_screen_offset(ini: &mut Ini<'_>, data: &mut GlobalData) -> IniResult<()> {
    data.container_pip_screen_offset = parse_coord2d(ini)?;
    Ok(())
}

fn historic_damage_limit(ini: &mut Ini<'_>, data: &mut GlobalData) -> IniResult<()> {
    data.historic_damage_limit = parse_duration_unsigned_int(ini)?;
    Ok(())
}

fn max_terrain_tracks(ini: &mut Ini<'_>, data: &mut GlobalData) -> IniResult<()> {
    data.max_terrain_tracks = ini.parse_int()?;
    Ok(())
}

fn time_of_day(ini: &mut Ini<'_>, data: &mut GlobalData) -> IniResult<()> {
    data.time_of_day = ini.parse_index_list(&TIME_OF_DAY_NAMES)?;
    Ok(())
}

fn weather(ini: &mut Ini<'_>, data: &mut GlobalData) -> IniResult<()> {
    data.weather = ini.parse_index_list(&WEATHER_NAMES)?;
    Ok(())
}

fn make_track_marks(ini: &mut Ini<'_>, data: &mut GlobalData) -> IniResult<()> {
    data.make_track_marks = ini.parse_bool()?;
    Ok(())
}

fn hide_garrison_flags(ini: &mut Ini<'_>, data: &mut GlobalData) -> IniResult<()> {
    data.hide_garrison_flags = ini.parse_bool()?;
    Ok(())
}

fn force_models_to_follow_time_of_day(ini: &mut Ini<'_>, data: &mut GlobalData) -> IniResult<()> {
    data.force_models_to_follow_time_of_day = ini.parse_bool()?;
    Ok(())
}

fn force_models_to_follow_weather(ini: &mut Ini<'_>, data: &mut GlobalData) -> IniResult<()> {
    data.force_models_to_follow_weather = ini.parse_bool()?;
    Ok(())
}

fn level_gain_animation_name(ini: &mut Ini<'_>, data: &mut GlobalData) -> IniResult<()> {
    data.level_gain_animation_name = ini.ascii_string();
    Ok(())
}

fn level_gain_animation_time(ini: &mut Ini<'_>, data: &mut GlobalData) -> IniResult<()> {
    data.level_gain_animation_display_time_in_seconds = ini.parse_real()?;
    Ok(())
}

fn level_gain_animation_z_rise(ini: &mut Ini<'_>, data: &mut GlobalData) -> IniResult<()> {
    data.level_gain_animation_z_rise_per_second = ini.parse_real()?;
    Ok(())
}

fn get_healed_animation_name(ini: &mut Ini<'_>, data: &mut GlobalData) -> IniResult<()> {
    data.get_healed_animation_name = ini.ascii_string();
    Ok(())
}

fn get_healed_animation_time(ini: &mut Ini<'_>, data: &mut GlobalData) -> IniResult<()> {
    data.get_healed_animation_display_time_in_seconds = ini.parse_real()?;
    Ok(())
}

fn get_healed_animation_z_rise(ini: &mut Ini<'_>, data: &mut GlobalData) -> IniResult<()> {
    data.get_healed_animation_z_rise_per_second = ini.parse_real()?;
    Ok(())
}

fn terrain_lighting_morning_ambient(ini: &mut Ini<'_>, data: &mut GlobalData) -> IniResult<()> {
    data.terrain_lighting[1][0].ambient = parse_rgb_color(ini)?;
    Ok(())
}

fn terrain_lighting_morning_diffuse(ini: &mut Ini<'_>, data: &mut GlobalData) -> IniResult<()> {
    data.terrain_lighting[1][0].diffuse = parse_rgb_color(ini)?;
    Ok(())
}

fn terrain_lighting_morning_light_pos(ini: &mut Ini<'_>, data: &mut GlobalData) -> IniResult<()> {
    data.terrain_lighting[1][0].light_pos = parse_coord3d(ini)?;
    Ok(())
}

fn terrain_lighting_afternoon_ambient(ini: &mut Ini<'_>, data: &mut GlobalData) -> IniResult<()> {
    data.terrain_lighting[2][0].ambient = parse_rgb_color(ini)?;
    Ok(())
}

fn terrain_lighting_afternoon_diffuse(ini: &mut Ini<'_>, data: &mut GlobalData) -> IniResult<()> {
    data.terrain_lighting[2][0].diffuse = parse_rgb_color(ini)?;
    Ok(())
}

fn terrain_lighting_afternoon_light_pos(ini: &mut Ini<'_>, data: &mut GlobalData) -> IniResult<()> {
    data.terrain_lighting[2][0].light_pos = parse_coord3d(ini)?;
    Ok(())
}

fn terrain_lighting_evening_ambient(ini: &mut Ini<'_>, data: &mut GlobalData) -> IniResult<()> {
    data.terrain_lighting[3][0].ambient = parse_rgb_color(ini)?;
    Ok(())
}

fn terrain_lighting_evening_diffuse(ini: &mut Ini<'_>, data: &mut GlobalData) -> IniResult<()> {
    data.terrain_lighting[3][0].diffuse = parse_rgb_color(ini)?;
    Ok(())
}

fn terrain_lighting_evening_light_pos(ini: &mut Ini<'_>, data: &mut GlobalData) -> IniResult<()> {
    data.terrain_lighting[3][0].light_pos = parse_coord3d(ini)?;
    Ok(())
}

fn terrain_lighting_night_ambient(ini: &mut Ini<'_>, data: &mut GlobalData) -> IniResult<()> {
    data.terrain_lighting[4][0].ambient = parse_rgb_color(ini)?;
    Ok(())
}

fn terrain_lighting_night_diffuse(ini: &mut Ini<'_>, data: &mut GlobalData) -> IniResult<()> {
    data.terrain_lighting[4][0].diffuse = parse_rgb_color(ini)?;
    Ok(())
}

fn terrain_lighting_night_light_pos(ini: &mut Ini<'_>, data: &mut GlobalData) -> IniResult<()> {
    data.terrain_lighting[4][0].light_pos = parse_coord3d(ini)?;
    Ok(())
}

fn terrain_objects_lighting_morning_ambient(
    ini: &mut Ini<'_>,
    data: &mut GlobalData,
) -> IniResult<()> {
    data.terrain_objects_lighting[1][0].ambient = parse_rgb_color(ini)?;
    Ok(())
}

fn terrain_objects_lighting_morning_diffuse(
    ini: &mut Ini<'_>,
    data: &mut GlobalData,
) -> IniResult<()> {
    data.terrain_objects_lighting[1][0].diffuse = parse_rgb_color(ini)?;
    Ok(())
}

fn terrain_objects_lighting_morning_light_pos(
    ini: &mut Ini<'_>,
    data: &mut GlobalData,
) -> IniResult<()> {
    data.terrain_objects_lighting[1][0].light_pos = parse_coord3d(ini)?;
    Ok(())
}

fn terrain_objects_lighting_afternoon_ambient(
    ini: &mut Ini<'_>,
    data: &mut GlobalData,
) -> IniResult<()> {
    data.terrain_objects_lighting[2][0].ambient = parse_rgb_color(ini)?;
    Ok(())
}

fn terrain_objects_lighting_afternoon_diffuse(
    ini: &mut Ini<'_>,
    data: &mut GlobalData,
) -> IniResult<()> {
    data.terrain_objects_lighting[2][0].diffuse = parse_rgb_color(ini)?;
    Ok(())
}

fn terrain_objects_lighting_afternoon_light_pos(
    ini: &mut Ini<'_>,
    data: &mut GlobalData,
) -> IniResult<()> {
    data.terrain_objects_lighting[2][0].light_pos = parse_coord3d(ini)?;
    Ok(())
}

fn terrain_objects_lighting_evening_ambient(
    ini: &mut Ini<'_>,
    data: &mut GlobalData,
) -> IniResult<()> {
    data.terrain_objects_lighting[3][0].ambient = parse_rgb_color(ini)?;
    Ok(())
}

fn terrain_objects_lighting_evening_diffuse(
    ini: &mut Ini<'_>,
    data: &mut GlobalData,
) -> IniResult<()> {
    data.terrain_objects_lighting[3][0].diffuse = parse_rgb_color(ini)?;
    Ok(())
}

fn terrain_objects_lighting_evening_light_pos(
    ini: &mut Ini<'_>,
    data: &mut GlobalData,
) -> IniResult<()> {
    data.terrain_objects_lighting[3][0].light_pos = parse_coord3d(ini)?;
    Ok(())
}

fn terrain_objects_lighting_night_ambient(
    ini: &mut Ini<'_>,
    data: &mut GlobalData,
) -> IniResult<()> {
    data.terrain_objects_lighting[4][0].ambient = parse_rgb_color(ini)?;
    Ok(())
}

fn terrain_objects_lighting_night_diffuse(
    ini: &mut Ini<'_>,
    data: &mut GlobalData,
) -> IniResult<()> {
    data.terrain_objects_lighting[4][0].diffuse = parse_rgb_color(ini)?;
    Ok(())
}

fn terrain_objects_lighting_night_light_pos(
    ini: &mut Ini<'_>,
    data: &mut GlobalData,
) -> IniResult<()> {
    data.terrain_objects_lighting[4][0].light_pos = parse_coord3d(ini)?;
    Ok(())
}

fn terrain_lighting_morning_ambient2(ini: &mut Ini<'_>, data: &mut GlobalData) -> IniResult<()> {
    data.terrain_lighting[1][1].ambient = parse_rgb_color(ini)?;
    Ok(())
}

fn terrain_lighting_morning_diffuse2(ini: &mut Ini<'_>, data: &mut GlobalData) -> IniResult<()> {
    data.terrain_lighting[1][1].diffuse = parse_rgb_color(ini)?;
    Ok(())
}

fn terrain_lighting_morning_light_pos2(ini: &mut Ini<'_>, data: &mut GlobalData) -> IniResult<()> {
    data.terrain_lighting[1][1].light_pos = parse_coord3d(ini)?;
    Ok(())
}

fn terrain_lighting_afternoon_ambient2(ini: &mut Ini<'_>, data: &mut GlobalData) -> IniResult<()> {
    data.terrain_lighting[2][1].ambient = parse_rgb_color(ini)?;
    Ok(())
}

fn terrain_lighting_afternoon_diffuse2(ini: &mut Ini<'_>, data: &mut GlobalData) -> IniResult<()> {
    data.terrain_lighting[2][1].diffuse = parse_rgb_color(ini)?;
    Ok(())
}

fn terrain_lighting_afternoon_light_pos2(
    ini: &mut Ini<'_>,
    data: &mut GlobalData,
) -> IniResult<()> {
    data.terrain_lighting[2][1].light_pos = parse_coord3d(ini)?;
    Ok(())
}

fn terrain_lighting_evening_ambient2(ini: &mut Ini<'_>, data: &mut GlobalData) -> IniResult<()> {
    data.terrain_lighting[3][1].ambient = parse_rgb_color(ini)?;
    Ok(())
}

fn terrain_lighting_evening_diffuse2(ini: &mut Ini<'_>, data: &mut GlobalData) -> IniResult<()> {
    data.terrain_lighting[3][1].diffuse = parse_rgb_color(ini)?;
    Ok(())
}

fn terrain_lighting_evening_light_pos2(ini: &mut Ini<'_>, data: &mut GlobalData) -> IniResult<()> {
    data.terrain_lighting[3][1].light_pos = parse_coord3d(ini)?;
    Ok(())
}

fn terrain_lighting_night_ambient2(ini: &mut Ini<'_>, data: &mut GlobalData) -> IniResult<()> {
    data.terrain_lighting[4][1].ambient = parse_rgb_color(ini)?;
    Ok(())
}

fn terrain_lighting_night_diffuse2(ini: &mut Ini<'_>, data: &mut GlobalData) -> IniResult<()> {
    data.terrain_lighting[4][1].diffuse = parse_rgb_color(ini)?;
    Ok(())
}

fn terrain_lighting_night_light_pos2(ini: &mut Ini<'_>, data: &mut GlobalData) -> IniResult<()> {
    data.terrain_lighting[4][1].light_pos = parse_coord3d(ini)?;
    Ok(())
}

fn terrain_objects_lighting_morning_ambient2(
    ini: &mut Ini<'_>,
    data: &mut GlobalData,
) -> IniResult<()> {
    data.terrain_objects_lighting[1][1].ambient = parse_rgb_color(ini)?;
    Ok(())
}

fn terrain_objects_lighting_morning_diffuse2(
    ini: &mut Ini<'_>,
    data: &mut GlobalData,
) -> IniResult<()> {
    data.terrain_objects_lighting[1][1].diffuse = parse_rgb_color(ini)?;
    Ok(())
}

fn terrain_objects_lighting_morning_light_pos2(
    ini: &mut Ini<'_>,
    data: &mut GlobalData,
) -> IniResult<()> {
    data.terrain_objects_lighting[1][1].light_pos = parse_coord3d(ini)?;
    Ok(())
}

fn terrain_objects_lighting_afternoon_ambient2(
    ini: &mut Ini<'_>,
    data: &mut GlobalData,
) -> IniResult<()> {
    data.terrain_objects_lighting[2][1].ambient = parse_rgb_color(ini)?;
    Ok(())
}

fn terrain_objects_lighting_afternoon_diffuse2(
    ini: &mut Ini<'_>,
    data: &mut GlobalData,
) -> IniResult<()> {
    data.terrain_objects_lighting[2][1].diffuse = parse_rgb_color(ini)?;
    Ok(())
}

fn terrain_objects_lighting_afternoon_light_pos2(
    ini: &mut Ini<'_>,
    data: &mut GlobalData,
) -> IniResult<()> {
    data.terrain_objects_lighting[2][1].light_pos = parse_coord3d(ini)?;
    Ok(())
}

fn terrain_objects_lighting_evening_ambient2(
    ini: &mut Ini<'_>,
    data: &mut GlobalData,
) -> IniResult<()> {
    data.terrain_objects_lighting[3][1].ambient = parse_rgb_color(ini)?;
    Ok(())
}

fn terrain_objects_lighting_evening_diffuse2(
    ini: &mut Ini<'_>,
    data: &mut GlobalData,
) -> IniResult<()> {
    data.terrain_objects_lighting[3][1].diffuse = parse_rgb_color(ini)?;
    Ok(())
}

fn terrain_objects_lighting_evening_light_pos2(
    ini: &mut Ini<'_>,
    data: &mut GlobalData,
) -> IniResult<()> {
    data.terrain_objects_lighting[3][1].light_pos = parse_coord3d(ini)?;
    Ok(())
}

fn terrain_objects_lighting_night_ambient2(
    ini: &mut Ini<'_>,
    data: &mut GlobalData,
) -> IniResult<()> {
    data.terrain_objects_lighting[4][1].ambient = parse_rgb_color(ini)?;
    Ok(())
}

fn terrain_objects_lighting_night_diffuse2(
    ini: &mut Ini<'_>,
    data: &mut GlobalData,
) -> IniResult<()> {
    data.terrain_objects_lighting[4][1].diffuse = parse_rgb_color(ini)?;
    Ok(())
}

fn terrain_objects_lighting_night_light_pos2(
    ini: &mut Ini<'_>,
    data: &mut GlobalData,
) -> IniResult<()> {
    data.terrain_objects_lighting[4][1].light_pos = parse_coord3d(ini)?;
    Ok(())
}

fn terrain_lighting_morning_ambient3(ini: &mut Ini<'_>, data: &mut GlobalData) -> IniResult<()> {
    data.terrain_lighting[1][2].ambient = parse_rgb_color(ini)?;
    Ok(())
}

fn terrain_lighting_morning_diffuse3(ini: &mut Ini<'_>, data: &mut GlobalData) -> IniResult<()> {
    data.terrain_lighting[1][2].diffuse = parse_rgb_color(ini)?;
    Ok(())
}

fn terrain_lighting_morning_light_pos3(ini: &mut Ini<'_>, data: &mut GlobalData) -> IniResult<()> {
    data.terrain_lighting[1][2].light_pos = parse_coord3d(ini)?;
    Ok(())
}

fn terrain_lighting_afternoon_ambient3(ini: &mut Ini<'_>, data: &mut GlobalData) -> IniResult<()> {
    data.terrain_lighting[2][2].ambient = parse_rgb_color(ini)?;
    Ok(())
}

fn terrain_lighting_afternoon_diffuse3(ini: &mut Ini<'_>, data: &mut GlobalData) -> IniResult<()> {
    data.terrain_lighting[2][2].diffuse = parse_rgb_color(ini)?;
    Ok(())
}

fn terrain_lighting_afternoon_light_pos3(
    ini: &mut Ini<'_>,
    data: &mut GlobalData,
) -> IniResult<()> {
    data.terrain_lighting[2][2].light_pos = parse_coord3d(ini)?;
    Ok(())
}

fn terrain_lighting_evening_ambient3(ini: &mut Ini<'_>, data: &mut GlobalData) -> IniResult<()> {
    data.terrain_lighting[3][2].ambient = parse_rgb_color(ini)?;
    Ok(())
}

fn terrain_lighting_evening_diffuse3(ini: &mut Ini<'_>, data: &mut GlobalData) -> IniResult<()> {
    data.terrain_lighting[3][2].diffuse = parse_rgb_color(ini)?;
    Ok(())
}

fn terrain_lighting_evening_light_pos3(ini: &mut Ini<'_>, data: &mut GlobalData) -> IniResult<()> {
    data.terrain_lighting[3][2].light_pos = parse_coord3d(ini)?;
    Ok(())
}

fn terrain_lighting_night_ambient3(ini: &mut Ini<'_>, data: &mut GlobalData) -> IniResult<()> {
    data.terrain_lighting[4][2].ambient = parse_rgb_color(ini)?;
    Ok(())
}

fn terrain_lighting_night_diffuse3(ini: &mut Ini<'_>, data: &mut GlobalData) -> IniResult<()> {
    data.terrain_lighting[4][2].diffuse = parse_rgb_color(ini)?;
    Ok(())
}

fn terrain_lighting_night_light_pos3(ini: &mut Ini<'_>, data: &mut GlobalData) -> IniResult<()> {
    data.terrain_lighting[4][2].light_pos = parse_coord3d(ini)?;
    Ok(())
}

fn terrain_objects_lighting_morning_ambient3(
    ini: &mut Ini<'_>,
    data: &mut GlobalData,
) -> IniResult<()> {
    data.terrain_objects_lighting[1][2].ambient = parse_rgb_color(ini)?;
    Ok(())
}

fn terrain_objects_lighting_morning_diffuse3(
    ini: &mut Ini<'_>,
    data: &mut GlobalData,
) -> IniResult<()> {
    data.terrain_objects_lighting[1][2].diffuse = parse_rgb_color(ini)?;
    Ok(())
}

fn terrain_objects_lighting_morning_light_pos3(
    ini: &mut Ini<'_>,
    data: &mut GlobalData,
) -> IniResult<()> {
    data.terrain_objects_lighting[1][2].light_pos = parse_coord3d(ini)?;
    Ok(())
}

fn terrain_objects_lighting_afternoon_ambient3(
    ini: &mut Ini<'_>,
    data: &mut GlobalData,
) -> IniResult<()> {
    data.terrain_objects_lighting[2][2].ambient = parse_rgb_color(ini)?;
    Ok(())
}

fn terrain_objects_lighting_afternoon_diffuse3(
    ini: &mut Ini<'_>,
    data: &mut GlobalData,
) -> IniResult<()> {
    data.terrain_objects_lighting[2][2].diffuse = parse_rgb_color(ini)?;
    Ok(())
}

fn terrain_objects_lighting_afternoon_light_pos3(
    ini: &mut Ini<'_>,
    data: &mut GlobalData,
) -> IniResult<()> {
    data.terrain_objects_lighting[2][2].light_pos = parse_coord3d(ini)?;
    Ok(())
}

fn terrain_objects_lighting_evening_ambient3(
    ini: &mut Ini<'_>,
    data: &mut GlobalData,
) -> IniResult<()> {
    data.terrain_objects_lighting[3][2].ambient = parse_rgb_color(ini)?;
    Ok(())
}

fn terrain_objects_lighting_evening_diffuse3(
    ini: &mut Ini<'_>,
    data: &mut GlobalData,
) -> IniResult<()> {
    data.terrain_objects_lighting[3][2].diffuse = parse_rgb_color(ini)?;
    Ok(())
}

fn terrain_objects_lighting_evening_light_pos3(
    ini: &mut Ini<'_>,
    data: &mut GlobalData,
) -> IniResult<()> {
    data.terrain_objects_lighting[3][2].light_pos = parse_coord3d(ini)?;
    Ok(())
}

fn terrain_objects_lighting_night_ambient3(
    ini: &mut Ini<'_>,
    data: &mut GlobalData,
) -> IniResult<()> {
    data.terrain_objects_lighting[4][2].ambient = parse_rgb_color(ini)?;
    Ok(())
}

fn terrain_objects_lighting_night_diffuse3(
    ini: &mut Ini<'_>,
    data: &mut GlobalData,
) -> IniResult<()> {
    data.terrain_objects_lighting[4][2].diffuse = parse_rgb_color(ini)?;
    Ok(())
}

fn terrain_objects_lighting_night_light_pos3(
    ini: &mut Ini<'_>,
    data: &mut GlobalData,
) -> IniResult<()> {
    data.terrain_objects_lighting[4][2].light_pos = parse_coord3d(ini)?;
    Ok(())
}

fn number_global_lights(ini: &mut Ini<'_>, data: &mut GlobalData) -> IniResult<()> {
    data.num_global_lights = ini.parse_int()?;
    Ok(())
}

fn infantry_light_morning_scale(ini: &mut Ini<'_>, data: &mut GlobalData) -> IniResult<()> {
    data.infantry_light_scale[1] = ini.parse_real()?;
    Ok(())
}

fn infantry_light_afternoon_scale(ini: &mut Ini<'_>, data: &mut GlobalData) -> IniResult<()> {
    data.infantry_light_scale[2] = ini.parse_real()?;
    Ok(())
}

fn infantry_light_evening_scale(ini: &mut Ini<'_>, data: &mut GlobalData) -> IniResult<()> {
    data.infantry_light_scale[3] = ini.parse_real()?;
    Ok(())
}

fn infantry_light_night_scale(ini: &mut Ini<'_>, data: &mut GlobalData) -> IniResult<()> {
    data.infantry_light_scale[4] = ini.parse_real()?;
    Ok(())
}

fn max_translucent_objects(ini: &mut Ini<'_>, data: &mut GlobalData) -> IniResult<()> {
    data.max_visible_translucent_objects = ini.parse_int()?;
    Ok(())
}

fn occluded_color_luminance_scale(ini: &mut Ini<'_>, data: &mut GlobalData) -> IniResult<()> {
    data.occluded_luminance_scale = ini.parse_real()?;
    Ok(())
}

fn max_road_segments(ini: &mut Ini<'_>, data: &mut GlobalData) -> IniResult<()> {
    data.max_road_segments = ini.parse_int()?;
    Ok(())
}

fn max_road_vertex(ini: &mut Ini<'_>, data: &mut GlobalData) -> IniResult<()> {
    data.max_road_vertex = ini.parse_int()?;
    Ok(())
}

fn max_road_index(ini: &mut Ini<'_>, data: &mut GlobalData) -> IniResult<()> {
    data.max_road_index = ini.parse_int()?;
    Ok(())
}

fn max_road_types(ini: &mut Ini<'_>, data: &mut GlobalData) -> IniResult<()> {
    data.max_road_types = ini.parse_int()?;
    Ok(())
}

fn value_per_supply_box(ini: &mut Ini<'_>, data: &mut GlobalData) -> IniResult<()> {
    data.base_value_per_supply_box = ini.parse_int()?;
    Ok(())
}

fn audio_on(ini: &mut Ini<'_>, data: &mut GlobalData) -> IniResult<()> {
    data.audio_on = ini.parse_bool()?;
    Ok(())
}

fn music_on(ini: &mut Ini<'_>, data: &mut GlobalData) -> IniResult<()> {
    data.music_on = ini.parse_bool()?;
    Ok(())
}

fn sounds_on(ini: &mut Ini<'_>, data: &mut GlobalData) -> IniResult<()> {
    data.sounds_on = ini.parse_bool()?;
    Ok(())
}

fn sounds_3d_on(ini: &mut Ini<'_>, data: &mut GlobalData) -> IniResult<()> {
    data.sounds_3d_on = ini.parse_bool()?;
    Ok(())
}

fn speech_on(ini: &mut Ini<'_>, data: &mut GlobalData) -> IniResult<()> {
    data.speech_on = ini.parse_bool()?;
    Ok(())
}

fn video_on(ini: &mut Ini<'_>, data: &mut GlobalData) -> IniResult<()> {
    data.video_on = ini.parse_bool()?;
    Ok(())
}

fn disable_camera_movements(ini: &mut Ini<'_>, data: &mut GlobalData) -> IniResult<()> {
    data.disable_camera_movement = ini.parse_bool()?;
    Ok(())
}

fn debug_ai(ini: &mut Ini<'_>, data: &mut GlobalData) -> IniResult<()> {
    data.debug_ai = ini.parse_bool()?;
    Ok(())
}

fn debug_ai_obstacles(ini: &mut Ini<'_>, data: &mut GlobalData) -> IniResult<()> {
    data.debug_ai_obstacles = ini.parse_bool()?;
    Ok(())
}

fn show_client_physics(ini: &mut Ini<'_>, data: &mut GlobalData) -> IniResult<()> {
    data.show_client_physics = ini.parse_bool()?;
    Ok(())
}

fn show_terrain_normals(ini: &mut Ini<'_>, data: &mut GlobalData) -> IniResult<()> {
    data.show_terrain_normals = ini.parse_bool()?;
    Ok(())
}

fn show_object_health(ini: &mut Ini<'_>, data: &mut GlobalData) -> IniResult<()> {
    data.show_object_health = ini.parse_bool()?;
    Ok(())
}

fn particle_scale(ini: &mut Ini<'_>, data: &mut GlobalData) -> IniResult<()> {
    data.particle_scale = ini.parse_real()?;
    Ok(())
}

fn auto_fire_particle_small_prefix(ini: &mut Ini<'_>, data: &mut GlobalData) -> IniResult<()> {
    data.auto_fire_particle_small_prefix = ini.ascii_string();
    Ok(())
}

fn auto_fire_particle_small_system(ini: &mut Ini<'_>, data: &mut GlobalData) -> IniResult<()> {
    data.auto_fire_particle_small_system = ini.ascii_string();
    Ok(())
}

fn auto_fire_particle_small_max(ini: &mut Ini<'_>, data: &mut GlobalData) -> IniResult<()> {
    data.auto_fire_particle_small_max = ini.parse_int()?;
    Ok(())
}

fn auto_fire_particle_medium_prefix(ini: &mut Ini<'_>, data: &mut GlobalData) -> IniResult<()> {
    data.auto_fire_particle_medium_prefix = ini.ascii_string();
    Ok(())
}

fn auto_fire_particle_medium_system(ini: &mut Ini<'_>, data: &mut GlobalData) -> IniResult<()> {
    data.auto_fire_particle_medium_system = ini.ascii_string();
    Ok(())
}

fn auto_fire_particle_medium_max(ini: &mut Ini<'_>, data: &mut GlobalData) -> IniResult<()> {
    data.auto_fire_particle_medium_max = ini.parse_int()?;
    Ok(())
}

fn auto_fire_particle_large_prefix(ini: &mut Ini<'_>, data: &mut GlobalData) -> IniResult<()> {
    data.auto_fire_particle_large_prefix = ini.ascii_string();
    Ok(())
}

fn auto_fire_particle_large_system(ini: &mut Ini<'_>, data: &mut GlobalData) -> IniResult<()> {
    data.auto_fire_particle_large_system = ini.ascii_string();
    Ok(())
}

fn auto_fire_particle_large_max(ini: &mut Ini<'_>, data: &mut GlobalData) -> IniResult<()> {
    data.auto_fire_particle_large_max = ini.parse_int()?;
    Ok(())
}

fn auto_smoke_particle_small_prefix(ini: &mut Ini<'_>, data: &mut GlobalData) -> IniResult<()> {
    data.auto_smoke_particle_small_prefix = ini.ascii_string();
    Ok(())
}

fn auto_smoke_particle_small_system(ini: &mut Ini<'_>, data: &mut GlobalData) -> IniResult<()> {
    data.auto_smoke_particle_small_system = ini.ascii_string();
    Ok(())
}

fn auto_smoke_particle_small_max(ini: &mut Ini<'_>, data: &mut GlobalData) -> IniResult<()> {
    data.auto_smoke_particle_small_max = ini.parse_int()?;
    Ok(())
}

fn auto_smoke_particle_medium_prefix(ini: &mut Ini<'_>, data: &mut GlobalData) -> IniResult<()> {
    data.auto_smoke_particle_medium_prefix = ini.ascii_string();
    Ok(())
}

fn auto_smoke_particle_medium_system(ini: &mut Ini<'_>, data: &mut GlobalData) -> IniResult<()> {
    data.auto_smoke_particle_medium_system = ini.ascii_string();
    Ok(())
}

fn auto_smoke_particle_medium_max(ini: &mut Ini<'_>, data: &mut GlobalData) -> IniResult<()> {
    data.auto_smoke_particle_medium_max = ini.parse_int()?;
    Ok(())
}

fn auto_smoke_particle_large_prefix(ini: &mut Ini<'_>, data: &mut GlobalData) -> IniResult<()> {
    data.auto_smoke_particle_large_prefix = ini.ascii_string();
    Ok(())
}

fn auto_smoke_particle_large_system(ini: &mut Ini<'_>, data: &mut GlobalData) -> IniResult<()> {
    data.auto_smoke_particle_large_system = ini.ascii_string();
    Ok(())
}

fn auto_smoke_particle_large_max(ini: &mut Ini<'_>, data: &mut GlobalData) -> IniResult<()> {
    data.auto_smoke_particle_large_max = ini.parse_int()?;
    Ok(())
}

fn auto_aflame_particle_prefix(ini: &mut Ini<'_>, data: &mut GlobalData) -> IniResult<()> {
    data.auto_aflame_particle_prefix = ini.ascii_string();
    Ok(())
}

fn auto_aflame_particle_system(ini: &mut Ini<'_>, data: &mut GlobalData) -> IniResult<()> {
    data.auto_aflame_particle_system = ini.ascii_string();
    Ok(())
}

fn auto_aflame_particle_max(ini: &mut Ini<'_>, data: &mut GlobalData) -> IniResult<()> {
    data.auto_aflame_particle_max = ini.parse_int()?;
    Ok(())
}

fn build_speed(ini: &mut Ini<'_>, data: &mut GlobalData) -> IniResult<()> {
    data.build_speed = ini.parse_real()?;
    Ok(())
}

fn min_dist_from_edge_of_map_for_build(ini: &mut Ini<'_>, data: &mut GlobalData) -> IniResult<()> {
    data.min_dist_from_edge_of_map_for_build = ini.parse_real()?;
    Ok(())
}

fn supply_build_border(ini: &mut Ini<'_>, data: &mut GlobalData) -> IniResult<()> {
    data.supply_build_border = ini.parse_real()?;
    Ok(())
}

fn allowed_height_variation_for_building(
    ini: &mut Ini<'_>,
    data: &mut GlobalData,
) -> IniResult<()> {
    data.allowed_height_variation_for_building = ini.parse_real()?;
    Ok(())
}

fn min_low_energy_production_speed(ini: &mut Ini<'_>, data: &mut GlobalData) -> IniResult<()> {
    data.min_low_energy_production_speed = ini.parse_real()?;
    Ok(())
}

fn max_low_energy_production_speed(ini: &mut Ini<'_>, data: &mut GlobalData) -> IniResult<()> {
    data.max_low_energy_production_speed = ini.parse_real()?;
    Ok(())
}

fn low_energy_penalty_modifier(ini: &mut Ini<'_>, data: &mut GlobalData) -> IniResult<()> {
    data.low_energy_penalty_modifier = ini.parse_real()?;
    Ok(())
}

fn multiple_factory(ini: &mut Ini<'_>, data: &mut GlobalData) -> IniResult<()> {
    data.multiple_factory = ini.parse_real()?;
    Ok(())
}

fn refund_percent(ini: &mut Ini<'_>, data: &mut GlobalData) -> IniResult<()> {
    data.refund_percent = ini.parse_percent_to_real()?;
    Ok(())
}

fn command_center_heal_range(ini: &mut Ini<'_>, data: &mut GlobalData) -> IniResult<()> {
    data.command_center_heal_range = ini.parse_real()?;
    Ok(())
}

fn command_center_heal_amount(ini: &mut Ini<'_>, data: &mut GlobalData) -> IniResult<()> {
    data.command_center_heal_amount = ini.parse_real()?;
    Ok(())
}

fn standard_minefield_density(ini: &mut Ini<'_>, data: &mut GlobalData) -> IniResult<()> {
    data.standard_minefield_density = ini.parse_real()?;
    Ok(())
}

fn standard_minefield_distance(ini: &mut Ini<'_>, data: &mut GlobalData) -> IniResult<()> {
    data.standard_minefield_distance = ini.parse_real()?;
    Ok(())
}

fn max_line_build_objects(ini: &mut Ini<'_>, data: &mut GlobalData) -> IniResult<()> {
    data.max_line_build_objects = ini.parse_int()?;
    Ok(())
}

fn max_tunnel_capacity(ini: &mut Ini<'_>, data: &mut GlobalData) -> IniResult<()> {
    data.max_tunnel_capacity = ini.parse_int()?;
    Ok(())
}

fn max_particle_count(ini: &mut Ini<'_>, data: &mut GlobalData) -> IniResult<()> {
    data.max_particle_count = ini.parse_int()?;
    Ok(())
}

fn max_field_particle_count(ini: &mut Ini<'_>, data: &mut GlobalData) -> IniResult<()> {
    data.max_field_particle_count = ini.parse_int()?;
    Ok(())
}

fn horizontal_scroll_speed_factor(ini: &mut Ini<'_>, data: &mut GlobalData) -> IniResult<()> {
    data.horizontal_scroll_speed_factor = ini.parse_real()?;
    Ok(())
}

fn vertical_scroll_speed_factor(ini: &mut Ini<'_>, data: &mut GlobalData) -> IniResult<()> {
    data.vertical_scroll_speed_factor = ini.parse_real()?;
    Ok(())
}

fn scroll_amount_cutoff(ini: &mut Ini<'_>, data: &mut GlobalData) -> IniResult<()> {
    data.scroll_amount_cutoff = ini.parse_real()?;
    Ok(())
}

fn camera_adjust_speed(ini: &mut Ini<'_>, data: &mut GlobalData) -> IniResult<()> {
    data.camera_adjust_speed = ini.parse_real()?;
    Ok(())
}

fn enforce_max_camera_height(ini: &mut Ini<'_>, data: &mut GlobalData) -> IniResult<()> {
    data.enforce_max_camera_height = ini.parse_bool()?;
    Ok(())
}

fn keyboard_scroll_speed_factor(ini: &mut Ini<'_>, data: &mut GlobalData) -> IniResult<()> {
    data.keyboard_scroll_factor = ini.parse_real()?;
    Ok(())
}

fn keyboard_default_scroll_speed_factor(ini: &mut Ini<'_>, data: &mut GlobalData) -> IniResult<()> {
    data.keyboard_default_scroll_factor = ini.parse_real()?;
    Ok(())
}

fn movement_penalty_damage_state(ini: &mut Ini<'_>, data: &mut GlobalData) -> IniResult<()> {
    data.movement_penalty_damage_state = ini.parse_index_list(&BODY_DAMAGE_TYPE_NAMES)?;
    Ok(())
}

fn health_bonus_veteran(ini: &mut Ini<'_>, data: &mut GlobalData) -> IniResult<()> {
    data.health_bonus[1] = ini.parse_percent_to_real()?;
    Ok(())
}

fn health_bonus_elite(ini: &mut Ini<'_>, data: &mut GlobalData) -> IniResult<()> {
    data.health_bonus[2] = ini.parse_percent_to_real()?;
    Ok(())
}

fn health_bonus_heroic(ini: &mut Ini<'_>, data: &mut GlobalData) -> IniResult<()> {
    data.health_bonus[3] = ini.parse_percent_to_real()?;
    Ok(())
}

fn human_solo_player_health_bonus_easy(ini: &mut Ini<'_>, data: &mut GlobalData) -> IniResult<()> {
    data.solo_player_health_bonus_for_difficulty[0][0] = ini.parse_percent_to_real()?;
    Ok(())
}

fn human_solo_player_health_bonus_normal(
    ini: &mut Ini<'_>,
    data: &mut GlobalData,
) -> IniResult<()> {
    data.solo_player_health_bonus_for_difficulty[0][1] = ini.parse_percent_to_real()?;
    Ok(())
}

fn human_solo_player_health_bonus_hard(ini: &mut Ini<'_>, data: &mut GlobalData) -> IniResult<()> {
    data.solo_player_health_bonus_for_difficulty[0][2] = ini.parse_percent_to_real()?;
    Ok(())
}

fn ai_solo_player_health_bonus_easy(ini: &mut Ini<'_>, data: &mut GlobalData) -> IniResult<()> {
    data.solo_player_health_bonus_for_difficulty[1][0] = ini.parse_percent_to_real()?;
    Ok(())
}

fn ai_solo_player_health_bonus_normal(ini: &mut Ini<'_>, data: &mut GlobalData) -> IniResult<()> {
    data.solo_player_health_bonus_for_difficulty[1][1] = ini.parse_percent_to_real()?;
    Ok(())
}

fn ai_solo_player_health_bonus_hard(ini: &mut Ini<'_>, data: &mut GlobalData) -> IniResult<()> {
    data.solo_player_health_bonus_for_difficulty[1][2] = ini.parse_percent_to_real()?;
    Ok(())
}

fn weapon_bonus(ini: &mut Ini<'_>, data: &mut GlobalData) -> IniResult<()> {
    parse_weapon_bonus_set(ini, &mut data.weapon_bonus_set)
}

fn default_structure_rubble_height(ini: &mut Ini<'_>, data: &mut GlobalData) -> IniResult<()> {
    data.default_structure_rubble_height = ini.parse_real()?;
    Ok(())
}

fn fixed_seed(ini: &mut Ini<'_>, data: &mut GlobalData) -> IniResult<()> {
    data.fixed_seed = ini.parse_int()?;
    Ok(())
}

fn shell_map_name(ini: &mut Ini<'_>, data: &mut GlobalData) -> IniResult<()> {
    data.shell_map_name = ini.ascii_string();
    Ok(())
}

fn shell_map_on(ini: &mut Ini<'_>, data: &mut GlobalData) -> IniResult<()> {
    data.shell_map_on = ini.parse_bool()?;
    Ok(())
}

fn play_intro(ini: &mut Ini<'_>, data: &mut GlobalData) -> IniResult<()> {
    data.play_intro = ini.parse_bool()?;
    Ok(())
}

fn firewall_behavior(ini: &mut Ini<'_>, data: &mut GlobalData) -> IniResult<()> {
    data.firewall_behavior = ini.parse_int()?;
    Ok(())
}

fn firewall_port_override(ini: &mut Ini<'_>, data: &mut GlobalData) -> IniResult<()> {
    data.firewall_port_override = ini.parse_int()?;
    Ok(())
}

fn firewall_port_allocation_delta(ini: &mut Ini<'_>, data: &mut GlobalData) -> IniResult<()> {
    data.firewall_port_allocation_delta = ini.parse_int()?;
    Ok(())
}

fn group_select_min_select_size(ini: &mut Ini<'_>, data: &mut GlobalData) -> IniResult<()> {
    data.group_select_min_select_size = ini.parse_int()?;
    Ok(())
}

fn group_select_volume_base(ini: &mut Ini<'_>, data: &mut GlobalData) -> IniResult<()> {
    data.group_select_volume_base = ini.parse_real()?;
    Ok(())
}

fn group_select_volume_increment(ini: &mut Ini<'_>, data: &mut GlobalData) -> IniResult<()> {
    data.group_select_volume_increment = ini.parse_real()?;
    Ok(())
}

fn max_unit_select_sounds(ini: &mut Ini<'_>, data: &mut GlobalData) -> IniResult<()> {
    data.max_unit_select_sounds = ini.parse_int()?;
    Ok(())
}

fn selection_flash_saturation_factor(ini: &mut Ini<'_>, data: &mut GlobalData) -> IniResult<()> {
    data.selection_flash_saturation_factor = ini.parse_real()?;
    Ok(())
}

fn selection_flash_house_color(ini: &mut Ini<'_>, data: &mut GlobalData) -> IniResult<()> {
    data.selection_flash_house_color = ini.parse_bool()?;
    Ok(())
}

fn camera_audible_radius(ini: &mut Ini<'_>, data: &mut GlobalData) -> IniResult<()> {
    data.camera_audible_radius = ini.parse_real()?;
    Ok(())
}

fn group_move_click_to_gather_area_factor(
    ini: &mut Ini<'_>,
    data: &mut GlobalData,
) -> IniResult<()> {
    data.group_move_click_to_gather_factor = ini.parse_real()?;
    Ok(())
}

fn shake_subtle_intensity(ini: &mut Ini<'_>, data: &mut GlobalData) -> IniResult<()> {
    data.shake_subtle_intensity = ini.parse_real()?;
    Ok(())
}

fn shake_normal_intensity(ini: &mut Ini<'_>, data: &mut GlobalData) -> IniResult<()> {
    data.shake_normal_intensity = ini.parse_real()?;
    Ok(())
}

fn shake_strong_intensity(ini: &mut Ini<'_>, data: &mut GlobalData) -> IniResult<()> {
    data.shake_strong_intensity = ini.parse_real()?;
    Ok(())
}

fn shake_severe_intensity(ini: &mut Ini<'_>, data: &mut GlobalData) -> IniResult<()> {
    data.shake_severe_intensity = ini.parse_real()?;
    Ok(())
}

fn shake_cine_extreme_intensity(ini: &mut Ini<'_>, data: &mut GlobalData) -> IniResult<()> {
    data.shake_cine_extreme_intensity = ini.parse_real()?;
    Ok(())
}

fn shake_cine_insane_intensity(ini: &mut Ini<'_>, data: &mut GlobalData) -> IniResult<()> {
    data.shake_cine_insane_intensity = ini.parse_real()?;
    Ok(())
}

fn max_shake_intensity(ini: &mut Ini<'_>, data: &mut GlobalData) -> IniResult<()> {
    data.max_shake_intensity = ini.parse_real()?;
    Ok(())
}

fn max_shake_range(ini: &mut Ini<'_>, data: &mut GlobalData) -> IniResult<()> {
    data.max_shake_range = ini.parse_real()?;
    Ok(())
}

fn sell_percentage(ini: &mut Ini<'_>, data: &mut GlobalData) -> IniResult<()> {
    data.sell_percentage = ini.parse_percent_to_real()?;
    Ok(())
}

fn base_regen_health_percent_per_second(ini: &mut Ini<'_>, data: &mut GlobalData) -> IniResult<()> {
    data.base_regen_health_percent_per_second = ini.parse_percent_to_real()?;
    Ok(())
}

fn base_regen_delay(ini: &mut Ini<'_>, data: &mut GlobalData) -> IniResult<()> {
    data.base_regen_delay = parse_duration_unsigned_int(ini)?;
    Ok(())
}

fn special_power_view_object(ini: &mut Ini<'_>, data: &mut GlobalData) -> IniResult<()> {
    data.special_power_view_object_name = ini.ascii_string();
    Ok(())
}

fn standard_public_bone(ini: &mut Ini<'_>, data: &mut GlobalData) -> IniResult<()> {
    parse_ascii_string_vector_append(ini, &mut data.standard_public_bones);
    Ok(())
}

fn show_metrics(ini: &mut Ini<'_>, data: &mut GlobalData) -> IniResult<()> {
    data.show_metrics = ini.parse_bool()?;
    Ok(())
}

fn default_starting_cash(ini: &mut Ini<'_>, data: &mut GlobalData) -> IniResult<()> {
    data.default_starting_cash = ini.parse_unsigned_int()?;
    Ok(())
}

fn shroud_color(ini: &mut Ini<'_>, data: &mut GlobalData) -> IniResult<()> {
    data.shroud_color = parse_rgb_color(ini)?;
    Ok(())
}

fn clear_alpha(ini: &mut Ini<'_>, data: &mut GlobalData) -> IniResult<()> {
    data.clear_alpha = parse_unsigned_byte(ini)?;
    Ok(())
}

fn fog_alpha(ini: &mut Ini<'_>, data: &mut GlobalData) -> IniResult<()> {
    data.fog_alpha = parse_unsigned_byte(ini)?;
    Ok(())
}

fn shroud_alpha(ini: &mut Ini<'_>, data: &mut GlobalData) -> IniResult<()> {
    data.shroud_alpha = parse_unsigned_byte(ini)?;
    Ok(())
}

fn hot_key_text_color(ini: &mut Ini<'_>, data: &mut GlobalData) -> IniResult<()> {
    data.hot_key_text_color = parse_color_int(ini)?;
    Ok(())
}

fn power_bar_base(ini: &mut Ini<'_>, data: &mut GlobalData) -> IniResult<()> {
    data.power_bar_base = ini.parse_int()?;
    Ok(())
}

fn power_bar_intervals(ini: &mut Ini<'_>, data: &mut GlobalData) -> IniResult<()> {
    data.power_bar_intervals = ini.parse_real()?;
    Ok(())
}

fn power_bar_yellow_range(ini: &mut Ini<'_>, data: &mut GlobalData) -> IniResult<()> {
    data.power_bar_yellow_range = ini.parse_int()?;
    Ok(())
}

fn unlook_persist_duration(ini: &mut Ini<'_>, data: &mut GlobalData) -> IniResult<()> {
    data.unlook_persist_duration = parse_duration_unsigned_int(ini)?;
    Ok(())
}

fn network_fps_history_length(ini: &mut Ini<'_>, data: &mut GlobalData) -> IniResult<()> {
    data.network_fps_history_length = ini.parse_int()?;
    Ok(())
}

fn network_latency_history_length(ini: &mut Ini<'_>, data: &mut GlobalData) -> IniResult<()> {
    data.network_latency_history_length = ini.parse_int()?;
    Ok(())
}

fn network_run_ahead_metrics_time(ini: &mut Ini<'_>, data: &mut GlobalData) -> IniResult<()> {
    data.network_run_ahead_metrics_time = ini.parse_int()?;
    Ok(())
}

fn network_cushion_history_length(ini: &mut Ini<'_>, data: &mut GlobalData) -> IniResult<()> {
    data.network_cushion_history_length = ini.parse_int()?;
    Ok(())
}

fn network_run_ahead_slack(ini: &mut Ini<'_>, data: &mut GlobalData) -> IniResult<()> {
    data.network_run_ahead_slack = ini.parse_int()?;
    Ok(())
}

fn network_keep_alive_delay(ini: &mut Ini<'_>, data: &mut GlobalData) -> IniResult<()> {
    data.network_keep_alive_delay = ini.parse_int()?;
    Ok(())
}

fn network_disconnect_time(ini: &mut Ini<'_>, data: &mut GlobalData) -> IniResult<()> {
    data.network_disconnect_time = ini.parse_int()?;
    Ok(())
}

fn network_player_timeout_time(ini: &mut Ini<'_>, data: &mut GlobalData) -> IniResult<()> {
    data.network_player_timeout_time = ini.parse_int()?;
    Ok(())
}

fn network_disconnect_screen_notify_time(
    ini: &mut Ini<'_>,
    data: &mut GlobalData,
) -> IniResult<()> {
    data.network_disconnect_screen_notify_time = ini.parse_int()?;
    Ok(())
}

fn keyboard_camera_rotate_speed(ini: &mut Ini<'_>, data: &mut GlobalData) -> IniResult<()> {
    data.keyboard_camera_rotate_speed = ini.parse_real()?;
    Ok(())
}

fn play_stats(ini: &mut Ini<'_>, data: &mut GlobalData) -> IniResult<()> {
    data.play_stats = ini.parse_int()?;
    Ok(())
}

/// `GlobalData::parseGameDataDefinition`: every `GameData` block reads into
/// the one instance (multi-file loads too). Override loads, which layer a
/// copy, are not ported, nor are the user's `Options.ini` preferences the
/// original applies after each block (mouse, scrolling, network, gamma and
/// resolution settings).
pub fn parse_definition(ini: &mut Ini<'_>, data: &mut GlobalData) -> IniResult<()> {
    if ini.load_type() == LoadType::CreateOverrides {
        return Err(ini.error(IniErrorKind::NotPorted, "game data overrides"));
    }
    let fields: &[(&[u8], FieldParser<GlobalData>)] = &[
        (b"Windowed", windowed),
        (b"XResolution", x_resolution),
        (b"YResolution", y_resolution),
        (b"MapName", map_name),
        (b"MoveHintName", move_hint_name),
        (b"UseTrees", use_trees),
        (b"UseFPSLimit", use_fps_limit),
        (b"DumpAssetUsage", dump_asset_usage),
        (b"FramesPerSecondLimit", frames_per_second_limit),
        (b"ChipsetType", chipset_type),
        (b"MaxShellScreens", max_shell_screens),
        (b"UseCloudMap", use_cloud_map),
        (b"UseLightMap", use_light_map),
        (b"BilinearTerrainTex", bilinear_terrain_tex),
        (b"TrilinearTerrainTex", trilinear_terrain_tex),
        (b"MultiPassTerrain", multi_pass_terrain),
        (b"AdjustCliffTextures", adjust_cliff_textures),
        (b"Use3WayTerrainBlends", use_3way_terrain_blends),
        (b"StretchTerrain", stretch_terrain),
        (b"UseHalfHeightMap", use_half_height_map),
        (b"DrawEntireTerrain", draw_entire_terrain),
        (b"TerrainLOD", terrain_lod),
        (b"TerrainLODTargetTimeMS", terrain_lod_target_time_ms),
        (b"RightMouseAlwaysScrolls", right_mouse_always_scrolls),
        (b"UseWaterPlane", use_water_plane),
        (b"UseCloudPlane", use_cloud_plane),
        (b"DownwindAngle", downwind_angle),
        (b"UseShadowVolumes", use_shadow_volumes),
        (b"UseShadowDecals", use_shadow_decals),
        (b"TextureReductionFactor", texture_reduction_factor),
        (b"UseBehindBuildingMarker", use_behind_building_marker),
        (b"WaterPositionX", water_position_x),
        (b"WaterPositionY", water_position_y),
        (b"WaterPositionZ", water_position_z),
        (b"WaterExtentX", water_extent_x),
        (b"WaterExtentY", water_extent_y),
        (b"WaterType", water_type),
        (b"FeatherWater", feather_water),
        (b"ShowSoftWaterEdge", show_soft_water_edge),
        (b"VertexWaterAvailableMaps1", vertex_water_available_maps1),
        (
            b"VertexWaterHeightClampLow1",
            vertex_water_height_clamp_low1,
        ),
        (b"VertexWaterHeightClampHi1", vertex_water_height_clamp_hi1),
        (b"VertexWaterAngle1", vertex_water_angle1),
        (b"VertexWaterXPosition1", vertex_water_x_position1),
        (b"VertexWaterYPosition1", vertex_water_y_position1),
        (b"VertexWaterZPosition1", vertex_water_z_position1),
        (b"VertexWaterXGridCells1", vertex_water_x_grid_cells1),
        (b"VertexWaterYGridCells1", vertex_water_y_grid_cells1),
        (b"VertexWaterGridSize1", vertex_water_grid_size1),
        (b"VertexWaterAttenuationA1", vertex_water_attenuation_a1),
        (b"VertexWaterAttenuationB1", vertex_water_attenuation_b1),
        (b"VertexWaterAttenuationC1", vertex_water_attenuation_c1),
        (
            b"VertexWaterAttenuationRange1",
            vertex_water_attenuation_range1,
        ),
        (b"VertexWaterAvailableMaps2", vertex_water_available_maps2),
        (
            b"VertexWaterHeightClampLow2",
            vertex_water_height_clamp_low2,
        ),
        (b"VertexWaterHeightClampHi2", vertex_water_height_clamp_hi2),
        (b"VertexWaterAngle2", vertex_water_angle2),
        (b"VertexWaterXPosition2", vertex_water_x_position2),
        (b"VertexWaterYPosition2", vertex_water_y_position2),
        (b"VertexWaterZPosition2", vertex_water_z_position2),
        (b"VertexWaterXGridCells2", vertex_water_x_grid_cells2),
        (b"VertexWaterYGridCells2", vertex_water_y_grid_cells2),
        (b"VertexWaterGridSize2", vertex_water_grid_size2),
        (b"VertexWaterAttenuationA2", vertex_water_attenuation_a2),
        (b"VertexWaterAttenuationB2", vertex_water_attenuation_b2),
        (b"VertexWaterAttenuationC2", vertex_water_attenuation_c2),
        (
            b"VertexWaterAttenuationRange2",
            vertex_water_attenuation_range2,
        ),
        (b"VertexWaterAvailableMaps3", vertex_water_available_maps3),
        (
            b"VertexWaterHeightClampLow3",
            vertex_water_height_clamp_low3,
        ),
        (b"VertexWaterHeightClampHi3", vertex_water_height_clamp_hi3),
        (b"VertexWaterAngle3", vertex_water_angle3),
        (b"VertexWaterXPosition3", vertex_water_x_position3),
        (b"VertexWaterYPosition3", vertex_water_y_position3),
        (b"VertexWaterZPosition3", vertex_water_z_position3),
        (b"VertexWaterXGridCells3", vertex_water_x_grid_cells3),
        (b"VertexWaterYGridCells3", vertex_water_y_grid_cells3),
        (b"VertexWaterGridSize3", vertex_water_grid_size3),
        (b"VertexWaterAttenuationA3", vertex_water_attenuation_a3),
        (b"VertexWaterAttenuationB3", vertex_water_attenuation_b3),
        (b"VertexWaterAttenuationC3", vertex_water_attenuation_c3),
        (
            b"VertexWaterAttenuationRange3",
            vertex_water_attenuation_range3,
        ),
        (b"VertexWaterAvailableMaps4", vertex_water_available_maps4),
        (
            b"VertexWaterHeightClampLow4",
            vertex_water_height_clamp_low4,
        ),
        (b"VertexWaterHeightClampHi4", vertex_water_height_clamp_hi4),
        (b"VertexWaterAngle4", vertex_water_angle4),
        (b"VertexWaterXPosition4", vertex_water_x_position4),
        (b"VertexWaterYPosition4", vertex_water_y_position4),
        (b"VertexWaterZPosition4", vertex_water_z_position4),
        (b"VertexWaterXGridCells4", vertex_water_x_grid_cells4),
        (b"VertexWaterYGridCells4", vertex_water_y_grid_cells4),
        (b"VertexWaterGridSize4", vertex_water_grid_size4),
        (b"VertexWaterAttenuationA4", vertex_water_attenuation_a4),
        (b"VertexWaterAttenuationB4", vertex_water_attenuation_b4),
        (b"VertexWaterAttenuationC4", vertex_water_attenuation_c4),
        (
            b"VertexWaterAttenuationRange4",
            vertex_water_attenuation_range4,
        ),
        (b"SkyBoxPositionZ", sky_box_position_z),
        (b"SkyBoxScale", sky_box_scale),
        (b"DrawSkyBox", draw_sky_box),
        (b"CameraPitch", camera_pitch),
        (b"CameraYaw", camera_yaw),
        (b"CameraHeight", camera_height),
        (b"MaxCameraHeight", max_camera_height),
        (b"MinCameraHeight", min_camera_height),
        (b"TerrainHeightAtEdgeOfMap", terrain_height_at_edge_of_map),
        (b"UnitDamagedThreshold", unit_damaged_threshold),
        (b"UnitReallyDamagedThreshold", unit_really_damaged_threshold),
        (b"GroundStiffness", ground_stiffness),
        (b"StructureStiffness", structure_stiffness),
        (b"Gravity", gravity),
        (b"StealthFriendlyOpacity", stealth_friendly_opacity),
        (b"DefaultOcclusionDelay", default_occlusion_delay),
        (b"PartitionCellSize", partition_cell_size),
        (b"AmmoPipScaleFactor", ammo_pip_scale_factor),
        (b"ContainerPipScaleFactor", container_pip_scale_factor),
        (b"AmmoPipWorldOffset", ammo_pip_world_offset),
        (b"ContainerPipWorldOffset", container_pip_world_offset),
        (b"AmmoPipScreenOffset", ammo_pip_screen_offset),
        (b"ContainerPipScreenOffset", container_pip_screen_offset),
        (b"HistoricDamageLimit", historic_damage_limit),
        (b"MaxTerrainTracks", max_terrain_tracks),
        (b"TimeOfDay", time_of_day),
        (b"Weather", weather),
        (b"MakeTrackMarks", make_track_marks),
        (b"HideGarrisonFlags", hide_garrison_flags),
        (
            b"ForceModelsToFollowTimeOfDay",
            force_models_to_follow_time_of_day,
        ),
        (
            b"ForceModelsToFollowWeather",
            force_models_to_follow_weather,
        ),
        (b"LevelGainAnimationName", level_gain_animation_name),
        (b"LevelGainAnimationTime", level_gain_animation_time),
        (b"LevelGainAnimationZRise", level_gain_animation_z_rise),
        (b"GetHealedAnimationName", get_healed_animation_name),
        (b"GetHealedAnimationTime", get_healed_animation_time),
        (b"GetHealedAnimationZRise", get_healed_animation_z_rise),
        (
            b"TerrainLightingMorningAmbient",
            terrain_lighting_morning_ambient,
        ),
        (
            b"TerrainLightingMorningDiffuse",
            terrain_lighting_morning_diffuse,
        ),
        (
            b"TerrainLightingMorningLightPos",
            terrain_lighting_morning_light_pos,
        ),
        (
            b"TerrainLightingAfternoonAmbient",
            terrain_lighting_afternoon_ambient,
        ),
        (
            b"TerrainLightingAfternoonDiffuse",
            terrain_lighting_afternoon_diffuse,
        ),
        (
            b"TerrainLightingAfternoonLightPos",
            terrain_lighting_afternoon_light_pos,
        ),
        (
            b"TerrainLightingEveningAmbient",
            terrain_lighting_evening_ambient,
        ),
        (
            b"TerrainLightingEveningDiffuse",
            terrain_lighting_evening_diffuse,
        ),
        (
            b"TerrainLightingEveningLightPos",
            terrain_lighting_evening_light_pos,
        ),
        (
            b"TerrainLightingNightAmbient",
            terrain_lighting_night_ambient,
        ),
        (
            b"TerrainLightingNightDiffuse",
            terrain_lighting_night_diffuse,
        ),
        (
            b"TerrainLightingNightLightPos",
            terrain_lighting_night_light_pos,
        ),
        (
            b"TerrainObjectsLightingMorningAmbient",
            terrain_objects_lighting_morning_ambient,
        ),
        (
            b"TerrainObjectsLightingMorningDiffuse",
            terrain_objects_lighting_morning_diffuse,
        ),
        (
            b"TerrainObjectsLightingMorningLightPos",
            terrain_objects_lighting_morning_light_pos,
        ),
        (
            b"TerrainObjectsLightingAfternoonAmbient",
            terrain_objects_lighting_afternoon_ambient,
        ),
        (
            b"TerrainObjectsLightingAfternoonDiffuse",
            terrain_objects_lighting_afternoon_diffuse,
        ),
        (
            b"TerrainObjectsLightingAfternoonLightPos",
            terrain_objects_lighting_afternoon_light_pos,
        ),
        (
            b"TerrainObjectsLightingEveningAmbient",
            terrain_objects_lighting_evening_ambient,
        ),
        (
            b"TerrainObjectsLightingEveningDiffuse",
            terrain_objects_lighting_evening_diffuse,
        ),
        (
            b"TerrainObjectsLightingEveningLightPos",
            terrain_objects_lighting_evening_light_pos,
        ),
        (
            b"TerrainObjectsLightingNightAmbient",
            terrain_objects_lighting_night_ambient,
        ),
        (
            b"TerrainObjectsLightingNightDiffuse",
            terrain_objects_lighting_night_diffuse,
        ),
        (
            b"TerrainObjectsLightingNightLightPos",
            terrain_objects_lighting_night_light_pos,
        ),
        (
            b"TerrainLightingMorningAmbient2",
            terrain_lighting_morning_ambient2,
        ),
        (
            b"TerrainLightingMorningDiffuse2",
            terrain_lighting_morning_diffuse2,
        ),
        (
            b"TerrainLightingMorningLightPos2",
            terrain_lighting_morning_light_pos2,
        ),
        (
            b"TerrainLightingAfternoonAmbient2",
            terrain_lighting_afternoon_ambient2,
        ),
        (
            b"TerrainLightingAfternoonDiffuse2",
            terrain_lighting_afternoon_diffuse2,
        ),
        (
            b"TerrainLightingAfternoonLightPos2",
            terrain_lighting_afternoon_light_pos2,
        ),
        (
            b"TerrainLightingEveningAmbient2",
            terrain_lighting_evening_ambient2,
        ),
        (
            b"TerrainLightingEveningDiffuse2",
            terrain_lighting_evening_diffuse2,
        ),
        (
            b"TerrainLightingEveningLightPos2",
            terrain_lighting_evening_light_pos2,
        ),
        (
            b"TerrainLightingNightAmbient2",
            terrain_lighting_night_ambient2,
        ),
        (
            b"TerrainLightingNightDiffuse2",
            terrain_lighting_night_diffuse2,
        ),
        (
            b"TerrainLightingNightLightPos2",
            terrain_lighting_night_light_pos2,
        ),
        (
            b"TerrainObjectsLightingMorningAmbient2",
            terrain_objects_lighting_morning_ambient2,
        ),
        (
            b"TerrainObjectsLightingMorningDiffuse2",
            terrain_objects_lighting_morning_diffuse2,
        ),
        (
            b"TerrainObjectsLightingMorningLightPos2",
            terrain_objects_lighting_morning_light_pos2,
        ),
        (
            b"TerrainObjectsLightingAfternoonAmbient2",
            terrain_objects_lighting_afternoon_ambient2,
        ),
        (
            b"TerrainObjectsLightingAfternoonDiffuse2",
            terrain_objects_lighting_afternoon_diffuse2,
        ),
        (
            b"TerrainObjectsLightingAfternoonLightPos2",
            terrain_objects_lighting_afternoon_light_pos2,
        ),
        (
            b"TerrainObjectsLightingEveningAmbient2",
            terrain_objects_lighting_evening_ambient2,
        ),
        (
            b"TerrainObjectsLightingEveningDiffuse2",
            terrain_objects_lighting_evening_diffuse2,
        ),
        (
            b"TerrainObjectsLightingEveningLightPos2",
            terrain_objects_lighting_evening_light_pos2,
        ),
        (
            b"TerrainObjectsLightingNightAmbient2",
            terrain_objects_lighting_night_ambient2,
        ),
        (
            b"TerrainObjectsLightingNightDiffuse2",
            terrain_objects_lighting_night_diffuse2,
        ),
        (
            b"TerrainObjectsLightingNightLightPos2",
            terrain_objects_lighting_night_light_pos2,
        ),
        (
            b"TerrainLightingMorningAmbient3",
            terrain_lighting_morning_ambient3,
        ),
        (
            b"TerrainLightingMorningDiffuse3",
            terrain_lighting_morning_diffuse3,
        ),
        (
            b"TerrainLightingMorningLightPos3",
            terrain_lighting_morning_light_pos3,
        ),
        (
            b"TerrainLightingAfternoonAmbient3",
            terrain_lighting_afternoon_ambient3,
        ),
        (
            b"TerrainLightingAfternoonDiffuse3",
            terrain_lighting_afternoon_diffuse3,
        ),
        (
            b"TerrainLightingAfternoonLightPos3",
            terrain_lighting_afternoon_light_pos3,
        ),
        (
            b"TerrainLightingEveningAmbient3",
            terrain_lighting_evening_ambient3,
        ),
        (
            b"TerrainLightingEveningDiffuse3",
            terrain_lighting_evening_diffuse3,
        ),
        (
            b"TerrainLightingEveningLightPos3",
            terrain_lighting_evening_light_pos3,
        ),
        (
            b"TerrainLightingNightAmbient3",
            terrain_lighting_night_ambient3,
        ),
        (
            b"TerrainLightingNightDiffuse3",
            terrain_lighting_night_diffuse3,
        ),
        (
            b"TerrainLightingNightLightPos3",
            terrain_lighting_night_light_pos3,
        ),
        (
            b"TerrainObjectsLightingMorningAmbient3",
            terrain_objects_lighting_morning_ambient3,
        ),
        (
            b"TerrainObjectsLightingMorningDiffuse3",
            terrain_objects_lighting_morning_diffuse3,
        ),
        (
            b"TerrainObjectsLightingMorningLightPos3",
            terrain_objects_lighting_morning_light_pos3,
        ),
        (
            b"TerrainObjectsLightingAfternoonAmbient3",
            terrain_objects_lighting_afternoon_ambient3,
        ),
        (
            b"TerrainObjectsLightingAfternoonDiffuse3",
            terrain_objects_lighting_afternoon_diffuse3,
        ),
        (
            b"TerrainObjectsLightingAfternoonLightPos3",
            terrain_objects_lighting_afternoon_light_pos3,
        ),
        (
            b"TerrainObjectsLightingEveningAmbient3",
            terrain_objects_lighting_evening_ambient3,
        ),
        (
            b"TerrainObjectsLightingEveningDiffuse3",
            terrain_objects_lighting_evening_diffuse3,
        ),
        (
            b"TerrainObjectsLightingEveningLightPos3",
            terrain_objects_lighting_evening_light_pos3,
        ),
        (
            b"TerrainObjectsLightingNightAmbient3",
            terrain_objects_lighting_night_ambient3,
        ),
        (
            b"TerrainObjectsLightingNightDiffuse3",
            terrain_objects_lighting_night_diffuse3,
        ),
        (
            b"TerrainObjectsLightingNightLightPos3",
            terrain_objects_lighting_night_light_pos3,
        ),
        (b"NumberGlobalLights", number_global_lights),
        (b"InfantryLightMorningScale", infantry_light_morning_scale),
        (
            b"InfantryLightAfternoonScale",
            infantry_light_afternoon_scale,
        ),
        (b"InfantryLightEveningScale", infantry_light_evening_scale),
        (b"InfantryLightNightScale", infantry_light_night_scale),
        (b"MaxTranslucentObjects", max_translucent_objects),
        (
            b"OccludedColorLuminanceScale",
            occluded_color_luminance_scale,
        ),
        (b"MaxRoadSegments", max_road_segments),
        (b"MaxRoadVertex", max_road_vertex),
        (b"MaxRoadIndex", max_road_index),
        (b"MaxRoadTypes", max_road_types),
        (b"ValuePerSupplyBox", value_per_supply_box),
        (b"AudioOn", audio_on),
        (b"MusicOn", music_on),
        (b"SoundsOn", sounds_on),
        (b"Sounds3DOn", sounds_3d_on),
        (b"SpeechOn", speech_on),
        (b"VideoOn", video_on),
        (b"DisableCameraMovements", disable_camera_movements),
        (b"DebugAI", debug_ai),
        (b"DebugAIObstacles", debug_ai_obstacles),
        (b"ShowClientPhysics", show_client_physics),
        (b"ShowTerrainNormals", show_terrain_normals),
        (b"ShowObjectHealth", show_object_health),
        (b"ParticleScale", particle_scale),
        (
            b"AutoFireParticleSmallPrefix",
            auto_fire_particle_small_prefix,
        ),
        (
            b"AutoFireParticleSmallSystem",
            auto_fire_particle_small_system,
        ),
        (b"AutoFireParticleSmallMax", auto_fire_particle_small_max),
        (
            b"AutoFireParticleMediumPrefix",
            auto_fire_particle_medium_prefix,
        ),
        (
            b"AutoFireParticleMediumSystem",
            auto_fire_particle_medium_system,
        ),
        (b"AutoFireParticleMediumMax", auto_fire_particle_medium_max),
        (
            b"AutoFireParticleLargePrefix",
            auto_fire_particle_large_prefix,
        ),
        (
            b"AutoFireParticleLargeSystem",
            auto_fire_particle_large_system,
        ),
        (b"AutoFireParticleLargeMax", auto_fire_particle_large_max),
        (
            b"AutoSmokeParticleSmallPrefix",
            auto_smoke_particle_small_prefix,
        ),
        (
            b"AutoSmokeParticleSmallSystem",
            auto_smoke_particle_small_system,
        ),
        (b"AutoSmokeParticleSmallMax", auto_smoke_particle_small_max),
        (
            b"AutoSmokeParticleMediumPrefix",
            auto_smoke_particle_medium_prefix,
        ),
        (
            b"AutoSmokeParticleMediumSystem",
            auto_smoke_particle_medium_system,
        ),
        (
            b"AutoSmokeParticleMediumMax",
            auto_smoke_particle_medium_max,
        ),
        (
            b"AutoSmokeParticleLargePrefix",
            auto_smoke_particle_large_prefix,
        ),
        (
            b"AutoSmokeParticleLargeSystem",
            auto_smoke_particle_large_system,
        ),
        (b"AutoSmokeParticleLargeMax", auto_smoke_particle_large_max),
        (b"AutoAflameParticlePrefix", auto_aflame_particle_prefix),
        (b"AutoAflameParticleSystem", auto_aflame_particle_system),
        (b"AutoAflameParticleMax", auto_aflame_particle_max),
        (b"BuildSpeed", build_speed),
        (
            b"MinDistFromEdgeOfMapForBuild",
            min_dist_from_edge_of_map_for_build,
        ),
        (b"SupplyBuildBorder", supply_build_border),
        (
            b"AllowedHeightVariationForBuilding",
            allowed_height_variation_for_building,
        ),
        (
            b"MinLowEnergyProductionSpeed",
            min_low_energy_production_speed,
        ),
        (
            b"MaxLowEnergyProductionSpeed",
            max_low_energy_production_speed,
        ),
        (b"LowEnergyPenaltyModifier", low_energy_penalty_modifier),
        (b"MultipleFactory", multiple_factory),
        (b"RefundPercent", refund_percent),
        (b"CommandCenterHealRange", command_center_heal_range),
        (b"CommandCenterHealAmount", command_center_heal_amount),
        (b"StandardMinefieldDensity", standard_minefield_density),
        (b"StandardMinefieldDistance", standard_minefield_distance),
        (b"MaxLineBuildObjects", max_line_build_objects),
        (b"MaxTunnelCapacity", max_tunnel_capacity),
        (b"MaxParticleCount", max_particle_count),
        (b"MaxFieldParticleCount", max_field_particle_count),
        (
            b"HorizontalScrollSpeedFactor",
            horizontal_scroll_speed_factor,
        ),
        (b"VerticalScrollSpeedFactor", vertical_scroll_speed_factor),
        (b"ScrollAmountCutoff", scroll_amount_cutoff),
        (b"CameraAdjustSpeed", camera_adjust_speed),
        (b"EnforceMaxCameraHeight", enforce_max_camera_height),
        (b"KeyboardScrollSpeedFactor", keyboard_scroll_speed_factor),
        (
            b"KeyboardDefaultScrollSpeedFactor",
            keyboard_default_scroll_speed_factor,
        ),
        (b"MovementPenaltyDamageState", movement_penalty_damage_state),
        (b"HealthBonus_Veteran", health_bonus_veteran),
        (b"HealthBonus_Elite", health_bonus_elite),
        (b"HealthBonus_Heroic", health_bonus_heroic),
        (
            b"HumanSoloPlayerHealthBonus_Easy",
            human_solo_player_health_bonus_easy,
        ),
        (
            b"HumanSoloPlayerHealthBonus_Normal",
            human_solo_player_health_bonus_normal,
        ),
        (
            b"HumanSoloPlayerHealthBonus_Hard",
            human_solo_player_health_bonus_hard,
        ),
        (
            b"AISoloPlayerHealthBonus_Easy",
            ai_solo_player_health_bonus_easy,
        ),
        (
            b"AISoloPlayerHealthBonus_Normal",
            ai_solo_player_health_bonus_normal,
        ),
        (
            b"AISoloPlayerHealthBonus_Hard",
            ai_solo_player_health_bonus_hard,
        ),
        (b"WeaponBonus", weapon_bonus),
        (
            b"DefaultStructureRubbleHeight",
            default_structure_rubble_height,
        ),
        (b"FixedSeed", fixed_seed),
        (b"ShellMapName", shell_map_name),
        (b"ShellMapOn", shell_map_on),
        (b"PlayIntro", play_intro),
        (b"FirewallBehavior", firewall_behavior),
        (b"FirewallPortOverride", firewall_port_override),
        (
            b"FirewallPortAllocationDelta",
            firewall_port_allocation_delta,
        ),
        (b"GroupSelectMinSelectSize", group_select_min_select_size),
        (b"GroupSelectVolumeBase", group_select_volume_base),
        (b"GroupSelectVolumeIncrement", group_select_volume_increment),
        (b"MaxUnitSelectSounds", max_unit_select_sounds),
        (
            b"SelectionFlashSaturationFactor",
            selection_flash_saturation_factor,
        ),
        (b"SelectionFlashHouseColor", selection_flash_house_color),
        (b"CameraAudibleRadius", camera_audible_radius),
        (
            b"GroupMoveClickToGatherAreaFactor",
            group_move_click_to_gather_area_factor,
        ),
        (b"ShakeSubtleIntensity", shake_subtle_intensity),
        (b"ShakeNormalIntensity", shake_normal_intensity),
        (b"ShakeStrongIntensity", shake_strong_intensity),
        (b"ShakeSevereIntensity", shake_severe_intensity),
        (b"ShakeCineExtremeIntensity", shake_cine_extreme_intensity),
        (b"ShakeCineInsaneIntensity", shake_cine_insane_intensity),
        (b"MaxShakeIntensity", max_shake_intensity),
        (b"MaxShakeRange", max_shake_range),
        (b"SellPercentage", sell_percentage),
        (
            b"BaseRegenHealthPercentPerSecond",
            base_regen_health_percent_per_second,
        ),
        (b"BaseRegenDelay", base_regen_delay),
        (b"SpecialPowerViewObject", special_power_view_object),
        (b"StandardPublicBone", standard_public_bone),
        (b"ShowMetrics", show_metrics),
        (b"DefaultStartingCash", default_starting_cash),
        (b"ShroudColor", shroud_color),
        (b"ClearAlpha", clear_alpha),
        (b"FogAlpha", fog_alpha),
        (b"ShroudAlpha", shroud_alpha),
        (b"HotKeyTextColor", hot_key_text_color),
        (b"PowerBarBase", power_bar_base),
        (b"PowerBarIntervals", power_bar_intervals),
        (b"PowerBarYellowRange", power_bar_yellow_range),
        (b"UnlookPersistDuration", unlook_persist_duration),
        (b"NetworkFPSHistoryLength", network_fps_history_length),
        (
            b"NetworkLatencyHistoryLength",
            network_latency_history_length,
        ),
        (
            b"NetworkRunAheadMetricsTime",
            network_run_ahead_metrics_time,
        ),
        (
            b"NetworkCushionHistoryLength",
            network_cushion_history_length,
        ),
        (b"NetworkRunAheadSlack", network_run_ahead_slack),
        (b"NetworkKeepAliveDelay", network_keep_alive_delay),
        (b"NetworkDisconnectTime", network_disconnect_time),
        (b"NetworkPlayerTimeoutTime", network_player_timeout_time),
        (
            b"NetworkDisconnectScreenNotifyTime",
            network_disconnect_screen_notify_time,
        ),
        (b"KeyboardCameraRotateSpeed", keyboard_camera_rotate_speed),
        (b"PlayStats", play_stats),
    ];
    ini.init_from_ini(data, fields)
}
