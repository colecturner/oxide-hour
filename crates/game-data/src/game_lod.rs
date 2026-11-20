// Based on EA's GameLOD.cpp and .h; see reference/game_data.json.
// Copyright 2025 Electronic Arts Inc.; original (c) 2001-2003 Electronic Arts Inc.
// Modified Rust implementation, 2026. GPL v3 or later with additional terms.
// See LICENSE.md.
//! `StaticGameLOD`, `DynamicGameLOD`, `LODPreset`, `BenchProfile` and
//! `ReallyLowMHz` blocks, which `GameLODManager::init` reads from
//! `GameLOD.ini` and `GameLODPresets.ini`. Choosing a level (from the
//! user's options or a hardware benchmark) is not ported.
use oxide_hour_formats::ini::{FieldParser, Ini, IniErrorKind, IniResult, SEPS};

/// `StaticGameLODNames`; `Custom` is the user's own settings.
pub const STATIC_GAME_LOD_NAMES: [&str; 4] = ["Low", "Medium", "High", "Custom"];
/// `DynamicGameLODNames`.
pub const DYNAMIC_GAME_LOD_NAMES: [&str; 4] = ["Low", "Medium", "High", "VeryHigh"];
/// `CPUNames`; index 0 is unknown.
pub const CPU_NAMES: [&str; 4] = ["XX", "P3", "P4", "K7"];
/// `VideoNames`; index 0 is `DC_UNKNOWN`.
pub const VIDEO_NAMES: [&str; 16] = [
    "XX", "V2", "V3", "V4", "V5", "TNT", "TNT2", "GF2", "R100", "PS11", "GF3", "GF4", "PS14",
    "R200", "PS20", "R300",
];
/// `ParticlePriorityNames`; index 0 is `PARTICLE_PRIORITY_LOWEST`'s `NONE`.
pub const PARTICLE_PRIORITY_NAMES: [&str; 14] = [
    "NONE",
    "WEAPON_EXPLOSION",
    "SCORCHMARK",
    "DUST_TRAIL",
    "BUILDUP",
    "DEBRIS_TRAIL",
    "UNIT_DAMAGE_FX",
    "DEATH_EXPLOSION",
    "SEMI_CONSTANT",
    "CONSTANT",
    "WEAPON_TRAIL",
    "AREA_EFFECT",
    "CRITICAL",
    "ALWAYS_RENDER",
];
/// `MAX_LOD_PRESETS_PER_LEVEL`: further presets for a level are ignored.
pub const MAX_LOD_PRESETS_PER_LEVEL: usize = 32;
/// `MAX_BENCH_PROFILES`: further profiles are ignored.
pub const MAX_BENCH_PROFILES: usize = 16;

/// `StaticGameLODInfo`.
#[derive(Debug, Clone, PartialEq)]
pub struct StaticGameLodInfo {
    pub min_fps: i32,
    pub min_processor_fps: i32,
    pub sample_count_2d: i32,
    pub sample_count_3d: i32,
    pub stream_count: i32,
    pub max_particle_count: i32,
    pub use_shadow_volumes: bool,
    pub use_shadow_decals: bool,
    pub use_cloud_map: bool,
    pub use_light_map: bool,
    pub show_soft_water_edge: bool,
    pub max_tank_track_edges: i32,
    pub max_tank_track_opaque_edges: i32,
    pub max_tank_track_fade_delay: i32,
    pub use_buildup_scaffolds: bool,
    pub use_tree_sway: bool,
    pub use_emissive_night_materials: bool,
    pub use_heat_effects: bool,
    pub texture_reduction: i32,
    /// Not read from INI; the custom level takes them from `GameData`.
    pub use_fps_limit: bool,
    pub enable_dynamic_lod: bool,
    pub use_trees: bool,
}

impl Default for StaticGameLodInfo {
    fn default() -> Self {
        Self {
            min_fps: 0,
            min_processor_fps: 0,
            sample_count_2d: 6,
            sample_count_3d: 24,
            stream_count: 2,
            max_particle_count: 2500,
            use_shadow_volumes: true,
            use_shadow_decals: true,
            use_cloud_map: true,
            use_light_map: true,
            show_soft_water_edge: true,
            max_tank_track_edges: 100,
            max_tank_track_opaque_edges: 25,
            max_tank_track_fade_delay: 300_000,
            use_buildup_scaffolds: true,
            use_tree_sway: true,
            use_emissive_night_materials: true,
            use_heat_effects: true,
            texture_reduction: 0,
            use_fps_limit: true,
            enable_dynamic_lod: true,
            use_trees: true,
        }
    }
}

/// `DynamicGameLODInfo`. Priorities index [`PARTICLE_PRIORITY_NAMES`].
#[derive(Debug, Clone, PartialEq)]
pub struct DynamicGameLodInfo {
    pub min_fps: i32,
    pub dynamic_particle_skip_mask: i32,
    pub dynamic_debris_skip_mask: i32,
    pub slow_death_scale: f32,
    pub min_dynamic_particle_priority: usize,
    pub min_dynamic_particle_skip_priority: usize,
}

impl Default for DynamicGameLodInfo {
    fn default() -> Self {
        Self {
            min_fps: 0,
            dynamic_particle_skip_mask: 0,
            dynamic_debris_skip_mask: 0,
            slow_death_scale: 1.0,
            min_dynamic_particle_priority: 0,
            min_dynamic_particle_skip_priority: 0,
        }
    }
}

/// `LODPresetInfo`: a hardware configuration a level suits. The types
/// index [`CPU_NAMES`] and [`VIDEO_NAMES`].
#[derive(Debug, Clone, PartialEq)]
pub struct LodPresetInfo {
    pub cpu_type: usize,
    pub mhz: i32,
    /// Not read from INI.
    pub cpu_perf_index: f32,
    pub video_type: usize,
    pub memory: i32,
}

/// `BenchProfile`.
#[derive(Debug, Clone, PartialEq)]
pub struct BenchProfile {
    pub cpu_type: usize,
    pub mhz: i32,
    pub int_bench_index: f32,
    pub float_bench_index: f32,
    pub mem_bench_index: f32,
}

/// The `GameLODManager` data the blocks fill.
#[derive(Debug, Clone, PartialEq)]
pub struct GameLod {
    pub static_info: [StaticGameLodInfo; 4],
    pub dynamic_info: [DynamicGameLodInfo; 4],
    /// For the levels below `Custom`.
    pub presets: [Vec<LodPresetInfo>; 3],
    pub bench_profiles: Vec<BenchProfile>,
    pub really_low_mhz: i32,
}

impl Default for GameLod {
    fn default() -> Self {
        Self {
            static_info: Default::default(),
            dynamic_info: Default::default(),
            presets: Default::default(),
            bench_profiles: Vec::new(),
            really_low_mhz: 400,
        }
    }
}

fn level(names: &[&str], name: &[u8]) -> Option<usize> {
    names
        .iter()
        .position(|n| n.as_bytes().eq_ignore_ascii_case(name))
}

macro_rules! fields {
    ($ty:ty, $(($name:literal, $field:ident, $parse:expr)),* $(,)?) => {
        &[$(($name, {
            fn parse(ini: &mut Ini<'_>, target: &mut $ty) -> IniResult<()> {
                target.$field = $parse(ini)?;
                Ok(())
            }
            parse
        })),*]
    };
}

fn int(ini: &mut Ini<'_>) -> IniResult<i32> {
    ini.parse_int()
}

fn real(ini: &mut Ini<'_>) -> IniResult<f32> {
    ini.parse_real()
}

fn boolean(ini: &mut Ini<'_>) -> IniResult<bool> {
    ini.parse_bool()
}

fn priority(ini: &mut Ini<'_>) -> IniResult<usize> {
    ini.parse_index_list(&PARTICLE_PRIORITY_NAMES)
}

/// `INI::parseStaticGameLODDefinition`: `StaticGameLOD <level>`, the
/// level matched without case. An unknown level reads nothing, leaving
/// the block's lines to be read as blocks. The original's field table has
/// no end marker, so an unknown field reads past it; here it is an
/// unknown field.
pub fn parse_static_definition(ini: &mut Ini<'_>, lod: &mut GameLod) -> IniResult<()> {
    let name = ini.token(SEPS)?.to_vec();
    let Some(index) = level(&STATIC_GAME_LOD_NAMES, &name) else {
        return Ok(());
    };
    let fields: &[(&[u8], FieldParser<StaticGameLodInfo>)] = fields!(
        StaticGameLodInfo,
        (b"MinimumFPS", min_fps, int),
        (b"MinimumProcessorFps", min_processor_fps, int),
        (b"SampleCount2D", sample_count_2d, int),
        (b"SampleCount3D", sample_count_3d, int),
        (b"StreamCount", stream_count, int),
        (b"MaxParticleCount", max_particle_count, int),
        (b"UseShadowVolumes", use_shadow_volumes, boolean),
        (b"UseShadowDecals", use_shadow_decals, boolean),
        (b"UseCloudMap", use_cloud_map, boolean),
        (b"UseLightMap", use_light_map, boolean),
        (b"ShowSoftWaterEdge", show_soft_water_edge, boolean),
        (b"MaxTankTrackEdges", max_tank_track_edges, int),
        (b"MaxTankTrackOpaqueEdges", max_tank_track_opaque_edges, int),
        (b"MaxTankTrackFadeDelay", max_tank_track_fade_delay, int),
        (b"UseBuildupScaffolds", use_buildup_scaffolds, boolean),
        (b"UseTreeSway", use_tree_sway, boolean),
        (
            b"UseEmissiveNightMaterials",
            use_emissive_night_materials,
            boolean
        ),
        (b"UseHeatEffects", use_heat_effects, boolean),
        (b"TextureReductionFactor", texture_reduction, int),
    );
    ini.init_from_ini(&mut lod.static_info[index], fields)
}

/// `INI::parseDynamicGameLODDefinition`, as the static one.
pub fn parse_dynamic_definition(ini: &mut Ini<'_>, lod: &mut GameLod) -> IniResult<()> {
    let name = ini.token(SEPS)?.to_vec();
    let Some(index) = level(&DYNAMIC_GAME_LOD_NAMES, &name) else {
        return Ok(());
    };
    let fields: &[(&[u8], FieldParser<DynamicGameLodInfo>)] = fields!(
        DynamicGameLodInfo,
        (b"MinimumFPS", min_fps, int),
        (b"ParticleSkipMask", dynamic_particle_skip_mask, int),
        (b"DebrisSkipMask", dynamic_debris_skip_mask, int),
        (b"SlowDeathScale", slow_death_scale, real),
        (
            b"MinParticlePriority",
            min_dynamic_particle_priority,
            priority
        ),
        (
            b"MinParticleSkipPriority",
            min_dynamic_particle_skip_priority,
            priority
        ),
    );
    ini.init_from_ini(&mut lod.dynamic_info[index], fields)
}

/// `INI::parseLODPreset`: `LODPreset <level> <cpu> <mhz> <video> <memory>`
/// on one line. An unknown level, or a level already holding
/// [`MAX_LOD_PRESETS_PER_LEVEL`] presets, reads nothing more. `Custom`
/// indexes past the original's arrays; it is invalid data here.
pub fn parse_lod_preset(ini: &mut Ini<'_>, lod: &mut GameLod) -> IniResult<()> {
    let name = ini.token(SEPS)?.to_vec();
    let Some(index) = level(&STATIC_GAME_LOD_NAMES, &name) else {
        return Ok(());
    };
    let Some(presets) = lod.presets.get_mut(index) else {
        let detail = "a Custom preset, past the original's arrays";
        return Err(ini.error(IniErrorKind::InvalidData, detail));
    };
    if presets.len() == MAX_LOD_PRESETS_PER_LEVEL {
        return Ok(());
    }
    let cpu_type = ini.parse_index_list(&CPU_NAMES)?;
    let mhz = ini.parse_int()?;
    let video_type = ini.parse_index_list(&VIDEO_NAMES)?;
    let memory = ini.parse_int()?;
    presets.push(LodPresetInfo {
        cpu_type,
        mhz,
        cpu_perf_index: 1.0,
        video_type,
        memory,
    });
    Ok(())
}

/// `INI::parseBenchProfile`: `BenchProfile <cpu> <mhz> <int> <float>
/// <memory>` on one line; profiles past [`MAX_BENCH_PROFILES`] are
/// ignored.
pub fn parse_bench_profile(ini: &mut Ini<'_>, lod: &mut GameLod) -> IniResult<()> {
    if lod.bench_profiles.len() == MAX_BENCH_PROFILES {
        return Ok(());
    }
    let profile = BenchProfile {
        cpu_type: ini.parse_index_list(&CPU_NAMES)?,
        mhz: ini.parse_int()?,
        int_bench_index: ini.parse_real()?,
        float_bench_index: ini.parse_real()?,
        mem_bench_index: ini.parse_real()?,
    };
    lod.bench_profiles.push(profile);
    Ok(())
}

/// `parseReallyLowMHz`: `ReallyLowMHz <mhz>`.
pub fn parse_really_low_mhz(ini: &mut Ini<'_>, lod: &mut GameLod) -> IniResult<()> {
    lod.really_low_mhz = ini.parse_int()?;
    Ok(())
}
