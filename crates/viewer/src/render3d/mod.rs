//! The 3D view's GPU side (wgpu), under a camera looking down at
//! `CameraPitch` with a 50 degree horizontal field of view, as `W3DView`
//! sets it up.
//!
//! [`Renderer`] owns the device, the window's surface and every GPU
//! resource. Callers (the play window, the watch and model viewers) hand
//! it each frame's state through setters (`set_models`, `set_sprites`,
//! `set_decals`, `set_shroud` and the rest), which only record or upload
//! what changed, then call [`Renderer::draw`] once.
//!
//! - [`setup`]: [`Renderer::new`] builds the pipelines from [`shaders`].
//! - [`terrain`]: the map's ground, water, roads and shroud.
//! - [`models`]: W3D models, their textures and the placeholder boxes.
//! - [`decals`]: particles, ground decals, tracks, ribbons and shadows.
//! - [`frame`]: encoding and presenting one frame.
//! - [`types`] and [`math`]: the values callers pass in and the matrix
//!   helpers.

use crate::models::{
    Blend, House, Mapping, Model, ModelInstance, Rows, StageMapper, TextureData, TextureFilter,
    Tread, MODEL_VERTEX_FLOATS,
};
use crate::particles::{Shader as ParticleShader, Sprite};
use crate::terrain3d::{Atlas, Mesh, NoiseTexture, NO_TILE, VERTEX_BYTES};
use std::io;
use std::sync::Arc;
use std::time::{Duration, Instant};
use winit::window::Window;

mod decals;
mod frame;
mod math;
mod models;
mod setup;
mod shaders;
mod terrain;
mod types;

use frame::*;
use math::*;
use models::*;
use setup::*;
use shaders::*;
use terrain::*;
use types::*;

pub use math::{eye_of, look_at, mul, perspective};
pub use types::{
    BoxInstance, Decal, DecalBlend, DecalVertex, GameTextures, ObjectLights, Overlay, Shroud,
    Streak,
};

/// One particle as a camera-facing (or ground-aligned) square.
const SPRITE_BYTES: u64 = 14 * 4;

const INSTANCE_BYTES: u64 = 10 * 4;
const GLOBALS_BYTES: u64 = 128;
/// With a stencil, which counts the volume shadows over each pixel.
const DEPTH: wgpu::TextureFormat = wgpu::TextureFormat::Depth24PlusStencil8;

/// A decal corner: position, UV and colour.
const DECAL_VERTEX_BYTES: u64 = 9 * 4;

const SPRITE_GLOBALS_BYTES: u64 = 128;

/// A bone index base, the house colour, the opacity, the heat vision, the
/// tint, the tread offsets and the infantry light scale.
const MODEL_INSTANCE_BYTES: u64 = 13 * 4;
/// Three rows of four floats.
const BONE_BYTES: u64 = 3 * 16;
const MODEL_GLOBALS_BYTES: u64 = 256;
const PART_PARAMS_BYTES: u64 = 80;
/// Where a part's texture matrices start in its params: stage 0's scale
/// and offset, then stage 1's.
const PART_UV_OFFSET: u64 = 48;
/// `TheW3DFrameLengthInMsec`: `W3DDisplay::draw` moves the sync time on
/// by this each frame it draws, one a logic frame.
const SYNC_MS_PER_FRAME: f64 = 33.0;

fn other(error: impl std::fmt::Display) -> io::Error {
    io::Error::other(error.to_string())
}

pub struct Renderer {
    surface: wgpu::Surface<'static>,
    device: wgpu::Device,
    queue: wgpu::Queue,
    config: wgpu::SurfaceConfiguration,
    srgb: bool,
    depth: wgpu::TextureView,
    globals: wgpu::Buffer,
    layout: wgpu::BindGroupLayout,
    sampler: wgpu::Sampler,
    cloud_sampler: wgpu::Sampler,
    light_map_sampler: wgpu::Sampler,
    /// `TerrainShader2Stage::updateNoise1`'s `m_xOffset`, `m_yOffset`.
    /// The logic frame drawn, which times the terrain's cloud scroll.
    logic_frame: u32,
    /// The parts with a linear offset mapper, by model and part.
    scrolling: Vec<(u32, usize)>,
    terrain_pipeline: wgpu::RenderPipeline,
    box_pipeline: wgpu::RenderPipeline,
    /// [`Renderer::set_boxes_with_top`]'s second part.
    box_top_pipeline: wgpu::RenderPipeline,
    water_pipeline: wgpu::RenderPipeline,
    cube: wgpu::Buffer,
    instances: wgpu::Buffer,
    instance_capacity: u64,
    instance_count: u32,
    /// The first box drawn on top of the scene.
    top_start: u32,
    map: Option<MapBuffers>,
    model_globals: wgpu::Buffer,
    model_globals_layout: wgpu::BindGroupLayout,
    model_globals_group: wgpu::BindGroup,
    /// The frame's bone palette and how many bones it holds.
    bones: wgpu::Buffer,
    bone_capacity: u64,
    part_layout: wgpu::BindGroupLayout,
    model_sampler: wgpu::Sampler,
    /// The models' samplers for textures a texture info filters.
    model_samplers: std::collections::HashMap<TextureFilter, wgpu::Sampler>,
    white: wgpu::TextureView,
    /// Opaque and alpha-tested, alpha-blended, additive.
    /// Culled, then two-sided.
    model_pipelines: [[wgpu::RenderPipeline; 8]; 2],
    textures: GameTextures<wgpu::TextureView, wgpu::BindGroup>,
    models: Vec<Option<Vec<GpuPart>>>,
    model_instances: wgpu::Buffer,
    model_instance_capacity: u64,
    /// Each model drawn this frame and its instances' range.
    model_draws: Vec<(u32, std::ops::Range<u32>)>,
    /// The same for the drawables drawn translucent.
    translucent_draws: Vec<(u32, std::ops::Range<u32>)>,
    /// The drawables with a heat vision pass over their meshes, and those
    /// drawn with it alone.
    heat_draws: Vec<(u32, std::ops::Range<u32>)>,
    heat_only_draws: Vec<(u32, std::ops::Range<u32>)>,
    object_lights: ObjectLights,
    /// The shroud's texture (white until a shroud is set), its size, and
    /// the shaders' parameters for it.
    shroud_texture: Option<wgpu::Texture>,
    shroud_view: wgpu::TextureView,
    shroud_sampler: wgpu::Sampler,
    shroud_params: [f32; 4],
    sprite_globals: wgpu::Buffer,
    sprite_globals_layout: wgpu::BindGroupLayout,
    sprite_globals_group: wgpu::BindGroup,
    sprite_texture_layout: wgpu::BindGroupLayout,
    sprite_sampler: wgpu::Sampler,
    /// A projected decal's: its texture's top level alone
    /// (`FILTER_TYPE_NONE` mip mapping), clamped.
    top_mip_sampler: wgpu::Sampler,
    /// Alpha-tested, alpha-blended, multiplied, additive.
    sprite_pipelines: [wgpu::RenderPipeline; 4],
    sprites: wgpu::Buffer,
    sprite_capacity: u64,
    /// Each run of sprites with one pipeline and texture.
    sprite_draws: Vec<(usize, Option<u32>, std::ops::Range<u32>)>,
    /// The camera's right and up directions, for the sprites.
    axes: ([f32; 3], [f32; 3]),
    /// Multiplied, alpha-blended and additive decals and streaks.
    decal_pipelines: [wgpu::RenderPipeline; 3],
    /// The roads (`W3DRoadBuffer`): their pipeline, repeating sampler,
    /// triangles and each road type's texture and run of them.
    road_pipeline: wgpu::RenderPipeline,
    road_sampler: wgpu::Sampler,
    road_buffer: Option<wgpu::Buffer>,
    road_draws: Vec<(wgpu::BindGroup, std::ops::Range<u32>)>,
    /// The textured standing water, when set: its pipeline, a repeating
    /// sampler, its corners, their count and texture, and its texture's
    /// bind group once the texture is up.
    standing_water_pipeline: wgpu::RenderPipeline,
    water_sampler: wgpu::Sampler,
    standing_water: Option<(wgpu::Buffer, u32, Option<u32>)>,
    water_group: Option<wgpu::BindGroup>,
    /// `m_trapezoidWaterPixelShader`'s pipeline, its sparkle and noise
    /// textures when set, and their bind groups once both are up.
    sparkle_water_pipeline: wgpu::RenderPipeline,
    water_sparkles: Option<[u32; 2]>,
    sparkle_groups: Option<[wgpu::BindGroup; 2]>,
    /// `WaterRenderObjClass::m_riverVOrigin`.
    river_origin: f32,
    /// The standing water's destination alpha ceiling (`initDestAlphaLUT`).
    water_alpha_limit: f32,
    decal_buffer: wgpu::Buffer,
    decal_capacity: u64,
    /// The ground's decals and the streaks, made into triangles at each
    /// draw (the streaks face the camera).
    ground_decals: Vec<Decal>,
    streaks: Vec<Streak>,
    /// The streak particle systems' ribbons, made into triangles facing
    /// the eye at each draw.
    ribbons: Vec<crate::streak_line::Ribbon>,
    /// Each run of decal vertices with one pipeline and texture: the
    /// ground's (before the models), then the streaks' (after them).
    decal_draws: Vec<DecalDraw>,
    late_decal_draws: Vec<DecalDraw>,
    /// The shoreline waves (`WaterTracksRenderSystem::flush`), drawn
    /// after the water.
    water_track_decals: Vec<Decal>,
    water_track_draws: Vec<DecalDraw>,
    /// The shadow volumes' passes: the faces toward the camera counting
    /// up, then those away counting down; then the fill.
    volume_pipelines: [wgpu::RenderPipeline; 2],
    fill_pipeline: wgpu::RenderPipeline,
    /// The volumes' world-space triangles and their vertex count.
    volumes: wgpu::Buffer,
    volume_capacity: u64,
    volume_count: u32,
    /// `play`'s HUD hook: drawn over each frame.
    overlay: Option<Box<dyn Overlay>>,
    /// The view's screen filter, between the scene and the HUD.
    filter: crate::screen_filter::FilterPass,
    /// `OXIDE_HOUR_FRAME_STATS`: the frame times, reported now and then.
    stats: Option<FrameStats>,
}

impl Renderer {
    pub fn resize(&mut self, width: u32, height: u32) {
        if width == 0 || height == 0 {
            return;
        }
        self.config.width = width;
        self.config.height = height;
        self.surface.configure(&self.device, &self.config);
        self.depth = depth_view(&self.device, width, height);
    }

    pub fn size(&self) -> (u32, u32) {
        (self.config.width, self.config.height)
    }

    /// `play`'s HUD hook: the device, queue and target format to build an
    /// overlay with, and the overlay to draw.
    pub fn gpu(&self) -> (&wgpu::Device, &wgpu::Queue, wgpu::TextureFormat) {
        (&self.device, &self.queue, self.config.format)
    }

    /// The view's screen filter for the frames from now; with
    /// `skip_scene` the filtered scene stays the last one drawn.
    pub fn set_screen_filter(
        &mut self,
        filter: crate::screen_filter::ScreenFilter,
        skip_scene: bool,
    ) {
        self.filter.filter = filter;
        self.filter.skip_scene = skip_scene;
    }

    pub fn set_overlay(&mut self, overlay: Box<dyn Overlay>) {
        self.overlay = Some(overlay);
    }

    fn buffer(&self, label: &str, bytes: &[u8], usage: wgpu::BufferUsages) -> wgpu::Buffer {
        let buffer = self.device.create_buffer(&wgpu::BufferDescriptor {
            label: Some(label),
            size: (bytes.len() as u64).max(4).next_multiple_of(4),
            usage: usage | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let mut padded = bytes.to_vec();
        padded.resize(padded.len().next_multiple_of(4), 0);
        self.queue.write_buffer(&buffer, 0, &padded);
        buffer
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_second_game_draws_its_own_textures_under_the_first_games_numbers() {
        // Two games in one process, as a restart or a new skirmish from the
        // shell plays them: each game's model library numbers its textures
        // in the order the game first needs them. The first map blows
        // something up before its trees cast shadows; the second has trees
        // in view from the start. The renderer outlives both, as the
        // window's does.
        use crate::models::ModelLibrary;
        let dir = std::env::temp_dir().join(format!("oxide-hour-two-games-{}", std::process::id()));
        let textures_dir = dir.join("Art").join("Textures");
        std::fs::create_dir_all(&textures_dir).unwrap();
        // One pixel each, BGRA: the explosion white, the shadow grey.
        let tga = |bgra: [u8; 4]| {
            let mut bytes = vec![0, 0, 2, 0, 0, 0, 0, 0, 0, 0, 0, 0, 1, 0, 1, 0, 32, 0x28];
            bytes.extend(bgra);
            bytes
        };
        const EXPLOSION: [u8; 4] = [255, 255, 255, 255];
        const SHADOW: [u8; 4] = [128, 128, 128, 255];
        std::fs::write(textures_dir.join("exfire.tga"), tga(EXPLOSION)).unwrap();
        std::fs::write(textures_dir.join("shadow.tga"), tga(SHADOW)).unwrap();
        let mut fs = oxide_hour_formats::vfs::FileSystem::open(&dir, None).unwrap();

        // The window's table, its views each texture's first pixel and its
        // groups the view they were made from.
        let mut table: GameTextures<[u8; 4], [u8; 4]> = GameTextures::default();
        let upload = |table: &mut GameTextures<[u8; 4], [u8; 4]>, library: &mut ModelLibrary| {
            for (id, data) in library.new_textures.drain(..) {
                table.set(id, data.levels[0][..4].try_into().unwrap());
            }
        };
        let draw = |table: &mut GameTextures<[u8; 4], [u8; 4]>, id: Option<u32>| {
            table.group(id, false, |view| *view.unwrap()).copied()
        };

        let mut first = ModelLibrary::new();
        let fire = first.texture(&mut fs, b"exfire.tga");
        let shadow = first.texture(&mut fs, b"shadow.tga");
        upload(&mut table, &mut first);
        assert_eq!(draw(&mut table, fire), Some([255; 4]));
        assert_eq!(draw(&mut table, shadow), Some([128, 128, 128, 255]));

        // The second game, after the window forgot the first's.
        table.clear();
        let mut second = ModelLibrary::new();
        let shadow = second.texture(&mut fs, b"shadow.tga");
        let fire = second.texture(&mut fs, b"exfire.tga");
        assert_eq!(shadow, Some(0), "the first game's explosion number");
        // Until the uploads arrive, nothing draws with the first game's.
        assert_eq!(draw(&mut table, shadow), None);
        upload(&mut table, &mut second);
        assert_eq!(draw(&mut table, shadow), Some([128, 128, 128, 255]));
        assert_eq!(draw(&mut table, fire), Some([255; 4]));

        // Without the forgetting, a number's new texture still drops the
        // group made for its old one.
        let mut third = ModelLibrary::new();
        let fire = third.texture(&mut fs, b"exfire.tga");
        upload(&mut table, &mut third);
        assert_eq!(draw(&mut table, fire), Some([255; 4]));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_projected_decal_samples_its_textures_top_level_through_its_own_group() {
        // `W3DProjectedShadowManager` turns mip mapping off on its
        // textures, so a decal shadow keeps a group of its own beside the
        // particles' (all levels) for the same texture, and both go when a
        // new texture arrives under the number.
        let mut table: GameTextures<u8, (u8, bool)> = GameTextures::default();
        table.set(3, 7);
        assert_eq!(
            table
                .group(Some(3), false, |v| (*v.unwrap(), false))
                .copied(),
            Some((7, false))
        );
        assert_eq!(
            table.group(Some(3), true, |v| (*v.unwrap(), true)).copied(),
            Some((7, true))
        );
        assert_eq!(table.made(Some(3), true), Some(&(7, true)));
        assert_eq!(table.made(Some(3), false), Some(&(7, false)));
        table.set(3, 9);
        assert_eq!(table.made(Some(3), true), None);
        assert_eq!(table.made(Some(3), false), None);
    }

    #[test]
    fn the_window_presents_opaque_whenever_the_driver_offers_it() {
        use wgpu::CompositeAlphaMode as A;
        assert_eq!(
            surface_alpha_mode(&[A::PreMultiplied, A::Opaque]),
            A::Opaque
        );
        assert_eq!(surface_alpha_mode(&[A::Inherit]), A::Inherit);
        assert_eq!(surface_alpha_mode(&[]), A::Auto);
    }

    #[test]
    fn the_eye_comes_back_out_of_a_view_projection() {
        let eye = [120.0, -40.0, 300.0];
        let m = mul(
            &perspective(50f32.to_radians(), 1.6, 1.0, 5000.0),
            &look_at(eye, [400.0, 500.0, 0.0], [0.0, 0.0, 1.0]),
        );
        let got = eye_of(&m);
        for i in 0..3 {
            assert!((got[i] - eye[i]).abs() < 0.05, "{got:?}");
        }
    }

    fn apply(m: &[f32; 16], p: [f32; 3]) -> [f32; 3] {
        let v = [p[0], p[1], p[2], 1.0];
        let o: Vec<f32> = (0..4)
            .map(|r| (0..4).map(|k| m[k * 4 + r] * v[k]).sum())
            .collect();
        [o[0] / o[3], o[1] / o[3], o[2] / o[3]]
    }

    #[test]
    fn the_camera_puts_its_target_in_the_middle_of_the_screen() {
        let view = look_at([0.0, -100.0, 100.0], [0.0, 0.0, 0.0], [0.0, 0.0, 1.0]);
        let proj = perspective(50f32.to_radians(), 1.5, 1.0, 1000.0);
        let m = mul(&proj, &view);
        let centre = apply(&m, [0.0, 0.0, 0.0]);
        assert!(centre[0].abs() < 1e-5 && centre[1].abs() < 1e-5);
        assert!(centre[2] > 0.0 && centre[2] < 1.0);
        // +x is right of the screen, and farther +y is higher up it.
        assert!(apply(&m, [10.0, 0.0, 0.0])[0] > 0.0);
        assert!(apply(&m, [0.0, 10.0, 0.0])[1] > 0.0);
    }
}
