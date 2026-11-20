//! The 3D view's GPU side (wgpu): the textured terrain, a translucent water
//! sheet and the objects as lit, coloured boxes, under a camera looking
//! down at `CameraPitch` with a 50 degree horizontal field of view, as
//! `W3DView` sets it up.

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

/// One object's box: centre, half extents, angle about z, colour.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct BoxInstance {
    pub center: [f32; 3],
    pub half: [f32; 3],
    pub angle: f32,
    pub colour: [f32; 3],
}

/// A player's view of the partition cells (`W3DShroud`): each cell's
/// level, `ClearAlpha` where it sees, `FogAlpha` where it has seen and
/// `ShroudAlpha` where it never has. Cell `(x, y)` is at `y * width + x`.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Shroud {
    pub width: u32,
    pub height: u32,
    pub cell_size: f32,
    pub levels: Vec<u8>,
}

/// One particle as a camera-facing (or ground-aligned) square.
const SPRITE_BYTES: u64 = 14 * 4;

const INSTANCE_BYTES: u64 = 10 * 4;
const GLOBALS_BYTES: u64 = 128;
/// With a stencil, which counts the volume shadows over each pixel.
const DEPTH: wgpu::TextureFormat = wgpu::TextureFormat::Depth24PlusStencil8;

/// How a decal blends: `SHADOW_DECAL`'s multiplicative shader,
/// `SHADOW_ALPHA_DECAL`'s alpha and `SHADOW_ADDITIVE_DECAL`'s additive.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum DecalBlend {
    /// Alpha-blended with the terrain, under the shadows: scorch marks and
    /// tracks.
    Ground,
    Multiply,
    Alpha,
    Additive,
}

/// A game's textures on the GPU by the number its model library gave each
/// (`ModelLibrary::texture`), and the bind groups made for sprites' and
/// decals' (`None`: untextured). Each game's library numbers its textures
/// from 0 again, so a number names another picture from one game to the
/// next: a group holds the texture it was made for and goes when its
/// number gets another ([`Self::set`]), and a new game starts the table
/// afresh ([`Self::clear`]).
#[derive(Debug)]
pub struct GameTextures<V, G> {
    views: Vec<Option<V>>,
    /// By texture and whether it samples only its top level (a
    /// projected decal's, [`Decal::top_mip`]).
    groups: std::collections::HashMap<(Option<u32>, bool), G>,
}

impl<V, G> Default for GameTextures<V, G> {
    fn default() -> Self {
        Self {
            views: Vec::new(),
            groups: std::collections::HashMap::new(),
        }
    }
}

impl<V, G> GameTextures<V, G> {
    /// Texture `id`, if it has arrived.
    pub fn view(&self, id: u32) -> Option<&V> {
        self.views.get(id as usize).and_then(Option::as_ref)
    }

    /// Texture `id` is `view` from now on; a group made for the texture it
    /// replaces is made again when next drawn.
    pub fn set(&mut self, id: u32, view: V) {
        self.groups.remove(&(Some(id), false));
        self.groups.remove(&(Some(id), true));
        let id = id as usize;
        if self.views.len() <= id {
            self.views.resize_with(id + 1, || None);
        }
        self.views[id] = Some(view);
    }

    /// The group for `texture` sampled with all its levels or (`top_mip`)
    /// its top one alone, made by `make` from its view (`None`:
    /// untextured) the first time; none for a texture still on its way.
    pub fn group(
        &mut self,
        texture: Option<u32>,
        top_mip: bool,
        make: impl FnOnce(Option<&V>) -> G,
    ) -> Option<&G> {
        let key = (texture, top_mip);
        if !self.groups.contains_key(&key) {
            let view = texture.and_then(|t| self.view(t));
            if texture.is_some() && view.is_none() {
                return None;
            }
            let group = make(view);
            self.groups.insert(key, group);
        }
        self.groups.get(&key)
    }

    /// The group made for `texture` and `top_mip`, if any.
    pub fn made(&self, texture: Option<u32>, top_mip: bool) -> Option<&G> {
        self.groups.get(&(texture, top_mip))
    }

    /// Forgets every texture and group: the next game's arrive afresh.
    pub fn clear(&mut self) {
        self.views.clear();
        self.groups.clear();
    }
}

/// One corner of a decal's triangles.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct DecalVertex {
    pub pos: [f32; 3],
    pub uv: [f32; 2],
    pub colour: [f32; 4],
}

/// Triangles laid on the ground (a decal shadow), three corners each.
#[derive(Debug, Clone, PartialEq)]
pub struct Decal {
    pub texture: Option<u32>,
    pub blend: DecalBlend,
    /// Sampled from its texture's top level alone: a
    /// `W3DProjectedShadowManager` decal (an object's or tree's decal
    /// shadow, a radius cursor), whose texture `Set_Mip_Mapping(
    /// FILTER_TYPE_NONE)` leaves without mip mapping. The coarser levels of
    /// `shadow.dds` have grey edges, so sampling them darkens a far
    /// shadow's whole square.
    pub top_mip: bool,
    pub vertices: Vec<DecalVertex>,
}

/// A batch of decal triangles: the pipeline (by blend), texture, whether
/// it samples the top level alone, and the vertices.
type DecalDraw = (usize, Option<u32>, bool, std::ops::Range<u32>);

/// A line drawn as a band facing the camera (`Line3DClass`, a stream's
/// segment): from `a` to `b`, `width` wide; the texture runs along it
/// from `v[0]` to `v[1]`.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Streak {
    pub a: [f32; 3],
    pub b: [f32; 3],
    pub width: f32,
    pub colour: [f32; 4],
    pub texture: Option<u32>,
    pub blend: DecalBlend,
    pub v: [f32; 2],
}

/// A decal corner: position, UV and colour.
const DECAL_VERTEX_BYTES: u64 = 9 * 4;

/// The camera's position from a perspective `view_proj` (column-major):
/// the point the clip x, y and w rows all take to zero.
pub fn eye_of(m: &[f32; 16]) -> [f32; 3] {
    let at = |row: usize, col: usize| m[col * 4 + row];
    let rows = [0, 1, 3];
    let a: [[f32; 3]; 3] = rows.map(|r| [at(r, 0), at(r, 1), at(r, 2)]);
    let b: [f32; 3] = rows.map(|r| -at(r, 3));
    let det = |m: &[[f32; 3]; 3]| {
        m[0][0] * (m[1][1] * m[2][2] - m[1][2] * m[2][1])
            - m[0][1] * (m[1][0] * m[2][2] - m[1][2] * m[2][0])
            + m[0][2] * (m[1][0] * m[2][1] - m[1][1] * m[2][0])
    };
    let d = det(&a);
    if d.abs() < 1e-12 {
        return [0.0; 3];
    }
    std::array::from_fn(|c| {
        let mut m = a;
        for (row, value) in m.iter_mut().zip(b) {
            row[c] = value;
        }
        det(&m) / d
    })
}

/// The shroud's lookup, shared by every shader: the level at a world
/// point, the shroud texture's texels centred on the partition cells.
const SHROUD_WGSL: &str = r"
fn shroud_at(world: vec3<f32>, params: vec4<f32>) -> f32 {
    let level = textureSampleLevel(shroud_texture, shroud_sampler, world.xy * params.xy, 0.0).r;
    return select(1.0, level, params.z > 0.5);
}
";

const SHADER: &str = r"
struct Globals {
    view_proj: mat4x4<f32>,
    // terrain texture width and height, unused, 1 when the target is sRGB.
    atlas: vec4<f32>,
    // the sun's direction (towards it), unused.
    sun: vec4<f32>,
    // 1 / (cell size * cells) in x and y, 1 when the shroud is drawn.
    shroud: vec4<f32>,
    // the cloud texture's slide in u and v, unused.
    noise: vec4<f32>,
};
@group(0) @binding(0) var<uniform> g: Globals;
@group(0) @binding(1) var atlas_texture: texture_2d<f32>;
@group(0) @binding(2) var atlas_sampler: sampler;
@group(0) @binding(3) var shroud_texture: texture_2d<f32>;
@group(0) @binding(4) var shroud_sampler: sampler;
@group(0) @binding(5) var cloud_texture: texture_2d<f32>;
@group(0) @binding(6) var cloud_sampler: sampler;
@group(0) @binding(7) var light_map_texture: texture_2d<f32>;
@group(0) @binding(8) var light_map_sampler: sampler;

fn to_target(c: vec3<f32>) -> vec3<f32> {
    // The original drew in gamma space; an sRGB target would encode again.
    if (g.atlas.w > 0.5) {
        return pow(c, vec3<f32>(2.2));
    }
    return c;
}

struct TerrainOut {
    @builtin(position) clip: vec4<f32>,
    @location(0) light: vec3<f32>,
    @location(1) base_uv: vec2<f32>,
    @location(2) blend_uv: vec2<f32>,
    @location(3) alpha: f32,
    @location(4) @interpolate(flat) base_tile: u32,
    @location(5) @interpolate(flat) blend_tile: u32,
    @location(6) world: vec3<f32>,
};

@vertex
fn terrain_vs(
    @location(0) position: vec3<f32>,
    @location(1) light: vec3<f32>,
    @location(2) base_uv: vec2<f32>,
    @location(3) blend_uv: vec2<f32>,
    @location(4) alpha: f32,
    @location(5) base_tile: u32,
    @location(6) blend_tile: u32,
) -> TerrainOut {
    var out: TerrainOut;
    out.clip = g.view_proj * vec4<f32>(position, 1.0);
    out.light = light;
    out.base_uv = base_uv;
    out.blend_uv = blend_uv;
    out.alpha = alpha;
    out.base_tile = base_tile;
    out.blend_tile = blend_tile;
    out.world = position;
    return out;
}

// `STRETCH_FACTOR`: the cloud and light map textures cover 31.5 cells.
const STRETCH_FACTOR: f32 = 1.0 / (63.0 * 10.0 / 2.0);

// `terrainnoise2.pso`: the blend texture over the base by the vertex
// alpha (the texels' alpha is always one), from the terrain texture's own
// coordinates, times the vertex diffuse, the sliding cloud texture and the
// light map, both mapped from the world's x and y.
@fragment
fn terrain_fs(v: TerrainOut) -> @location(0) vec4<f32> {
    let grey = vec3<f32>(0.5);
    let base_sample = textureSample(atlas_texture, atlas_sampler, v.base_uv).rgb;
    let blend_sample = textureSample(atlas_texture, atlas_sampler, v.blend_uv).rgb;
    let base = select(base_sample, grey, v.base_tile == 0xffffffffu);
    let blend = select(blend_sample, base, v.blend_tile == 0xffffffffu);
    let noise_uv = v.world.xy * STRETCH_FACTOR;
    let cloud = textureSample(cloud_texture, cloud_sampler, noise_uv + g.noise.xy).rgb;
    let light_map = textureSample(light_map_texture, light_map_sampler, noise_uv).rgb;
    let colour = mix(base, blend, v.alpha) * v.light * cloud * light_map
        * shroud_at(v.world, g.shroud);
    return vec4<f32>(to_target(colour), 1.0);
}

@group(1) @binding(0) var road_texture: texture_2d<f32>;
@group(1) @binding(1) var road_sampler: sampler;

struct RoadOut {
    @builtin(position) clip: vec4<f32>,
    @location(0) uv: vec2<f32>,
    @location(1) colour: vec4<f32>,
    @location(2) world: vec3<f32>,
};

@vertex
fn road_vs(
    @location(0) position: vec3<f32>,
    @location(1) uv: vec2<f32>,
    @location(2) colour: vec4<f32>,
) -> RoadOut {
    var out: RoadOut;
    out.clip = g.view_proj * vec4<f32>(position, 1.0);
    out.uv = uv;
    out.colour = colour;
    out.world = position;
    return out;
}

// `roadnoise2.pso` (`ST_ROAD_BASE_NOISE12`): the road texture times the
// cloud texture, the light map and the vertex diffuse, colour and alpha
// alike (the cloud and light map are opaque), mapped as the terrain maps
// them; alpha blended over the terrain.
@fragment
fn road_fs(v: RoadOut) -> @location(0) vec4<f32> {
    let t = textureSample(road_texture, road_sampler, v.uv);
    let noise_uv = v.world.xy * STRETCH_FACTOR;
    let cloud = textureSample(cloud_texture, cloud_sampler, noise_uv + g.noise.xy);
    let light_map = textureSample(light_map_texture, light_map_sampler, noise_uv);
    let c = t * cloud * light_map * v.colour;
    return vec4<f32>(to_target(c.rgb * shroud_at(v.world, g.shroud)), c.a);
}

struct BoxOut {
    @builtin(position) clip: vec4<f32>,
    @location(0) colour: vec3<f32>,
    @location(1) world: vec3<f32>,
};

@vertex
fn box_vs(
    @location(0) corner: vec3<f32>,
    @location(1) normal: vec3<f32>,
    @location(2) center: vec3<f32>,
    @location(3) half: vec3<f32>,
    @location(4) angle: f32,
    @location(5) colour: vec3<f32>,
) -> BoxOut {
    let c = cos(angle);
    let s = sin(angle);
    let local = corner * half;
    let world = center + vec3<f32>(c * local.x - s * local.y, s * local.x + c * local.y, local.z);
    let n = vec3<f32>(c * normal.x - s * normal.y, s * normal.x + c * normal.y, normal.z);
    var out: BoxOut;
    out.clip = g.view_proj * vec4<f32>(world, 1.0);
    let shade = 0.45 + 0.55 * max(dot(n, g.sun.xyz), 0.0);
    out.colour = colour * shade;
    out.world = world;
    return out;
}

@fragment
fn box_fs(v: BoxOut) -> @location(0) vec4<f32> {
    return vec4<f32>(to_target(v.colour * shroud_at(v.world, g.shroud)), 1.0);
}

struct WaterOut {
    @builtin(position) clip: vec4<f32>,
    @location(0) world: vec3<f32>,
};

@vertex
fn water_vs(@location(0) position: vec3<f32>) -> WaterOut {
    var out: WaterOut;
    out.clip = g.view_proj * vec4<f32>(position, 1.0);
    out.world = position;
    return out;
}

@fragment
fn water_fs(v: WaterOut) -> @location(0) vec4<f32> {
    let c = vec3<f32>(0.18, 0.33, 0.52) * shroud_at(v.world, g.shroud);
    return vec4<f32>(to_target(c), 0.62);
}
";

/// The objects' W3D models: one instance per object (its transform's rows
/// and house colour), one draw per part with the part's texture.
const MODEL_SHADER: &str = r"
struct ModelGlobals {
    view_proj: mat4x4<f32>,
    // 1 when the target is sRGB, unused x3.
    flags: vec4<f32>,
    ambient: vec4<f32>,
    // Towards each light, then its diffuse colour.
    dirs: array<vec4<f32>, 3>,
    colours: array<vec4<f32>, 3>,
    shroud: vec4<f32>,
    // The camera's position, right and up directions (camera space).
    eye: vec4<f32>,
    right: vec4<f32>,
    up: vec4<f32>,
};
struct PartParams {
    // alpha test (1), house mode (0 none, 1 material, 2 texture alpha),
    // stage 0 mapping (0 uv, 1 environment, 2 cheap environment, 3 edge,
    // 4 edge with UseReflect), decal
    // (1: the texture alone, GRADIENT_DISABLE).
    mode: vec4<f32>,
    // The emissive colour, then 1 for an additive part.
    emissive: vec4<f32>,
    // The second stage's `DETAILCOLOR_*` and `DETAILALPHA_*` (0: none),
    // then its mapping (as mode.z), then the tread it is (0 none, 1 left,
    // 2 right, 3 middle).
    detail: vec4<f32>,
    // Each stage's texture matrix (a linear offset mapper's): the
    // coordinates' scale, then their offset.
    uv0: vec4<f32>,
    uv1: vec4<f32>,
};
@group(0) @binding(0) var<uniform> g: ModelGlobals;
// Every drawn bone's bone-to-world rows, three vec4s each.
@group(0) @binding(1) var<storage, read> bones: array<vec4<f32>>;
@group(0) @binding(2) var shroud_texture: texture_2d<f32>;
@group(0) @binding(3) var shroud_sampler: sampler;
@group(1) @binding(0) var part_texture: texture_2d<f32>;
@group(1) @binding(1) var part_sampler: sampler;
@group(1) @binding(2) var<uniform> part: PartParams;
@group(1) @binding(3) var detail_texture: texture_2d<f32>;
@group(1) @binding(4) var detail_sampler: sampler;

struct ModelOut {
    @builtin(position) clip: vec4<f32>,
    @location(0) uv: vec2<f32>,
    @location(1) colour: vec4<f32>,
    @location(2) normal: vec3<f32>,
    @location(3) house: vec3<f32>,
    @location(4) world: vec3<f32>,
    @location(5) opacity: f32,
    @location(6) heat: f32,
    @location(7) detail_uv: vec2<f32>,
    @location(8) ambient: vec3<f32>,
    @location(9) @interpolate(flat) sources: u32,
    @location(10) @interpolate(flat) tint: vec3<f32>,
    @location(11) @interpolate(flat) light_scale: f32,
};

// A stage's coordinates: the mesh's through the stage's texture matrix
// (`m`: scale, then offset), or the mapper's camera space vector, the
// reflection vector (D3DTSS_TCI_CAMERASPACEREFLECTIONVECTOR: environment,
// edge with UseReflect) or the normal (D3DTSS_TCI_CAMERASPACENORMAL).
// The environment mappers take its x and y scaled by a half and moved by
// a half; the edge mapper its z (towards the eye) the same way, with v
// its running offset.
fn stage_uv(kind: f32, uv: vec2<f32>, m: vec4<f32>, normal: vec3<f32>, world: vec3<f32>) -> vec2<f32> {
    if (kind < 0.5) {
        return uv * m.xy + m.zw;
    }
    let n = normalize(normal);
    var d = n;
    if (kind < 1.5 || kind > 3.5) {
        d = reflect(normalize(world - g.eye.xyz), n);
    }
    if (kind < 2.5) {
        return vec2<f32>(dot(d, g.right.xyz), dot(d, g.up.xyz)) * 0.5 + vec2<f32>(0.5);
    }
    let back = cross(g.right.xyz, g.up.xyz);
    return vec2<f32>(dot(d, back) * m.x + m.z, m.w);
}

@vertex
fn model_vs(
    @location(0) position: vec3<f32>,
    @location(1) normal: vec3<f32>,
    @location(2) uv: vec2<f32>,
    @location(3) colour: vec4<f32>,
    @location(4) bone: f32,
    @location(5) bone_base: u32,
    @location(6) house: vec3<f32>,
    @location(7) opacity: f32,
    @location(8) heat: f32,
    @location(9) detail_uv: vec2<f32>,
    @location(10) ambient: vec3<f32>,
    @location(11) sources: f32,
    @location(12) tint: vec3<f32>,
    @location(13) treads: vec3<f32>,
    @location(14) light_scale: f32,
) -> ModelOut {
    let b = (bone_base + u32(bone + 0.5)) * 3u;
    let r0 = bones[b];
    let r1 = bones[b + 1u];
    let r2 = bones[b + 2u];
    let p = vec4<f32>(position, 1.0);
    let world = vec3<f32>(dot(r0, p), dot(r1, p), dot(r2, p));
    var out: ModelOut;
    out.clip = g.view_proj * vec4<f32>(world, 1.0);
    out.colour = colour;
    out.normal = vec3<f32>(dot(r0.xyz, normal), dot(r1.xyz, normal), dot(r2.xyz, normal));
    // A tank draw's tread offset (negative: none) in place of the stage 0
    // mapper's.
    var uv0 = part.uv0;
    let tread = u32(part.detail.w + 0.5);
    if (tread > 0u) {
        let o = treads[tread - 1u];
        if (o >= 0.0) {
            uv0 = vec4<f32>(uv0.xy, o, 0.0);
        }
    }
    out.uv = stage_uv(part.mode.z, uv, uv0, out.normal, world);
    out.house = house;
    out.world = world;
    out.opacity = opacity;
    out.heat = heat;
    out.detail_uv = stage_uv(part.detail.z, detail_uv, part.uv1, out.normal, world);
    out.ambient = ambient;
    out.sources = u32(sources + 0.5);
    out.tint = tint;
    out.light_scale = light_scale;
    return out;
}

// The heat vision pass (`RTS3DScene`'s `m_heatVisionMaterialPass`): no
// texture, lit with no ambient, diffuse (0.02, 0.01, 0) and emissive
// (0.5, 0.2, 0) scaled by the drawable's second material pass opacity
// (`materialPassEmissiveOverride`), added on.
@fragment
fn heat_fs(v: ModelOut) -> @location(0) vec4<f32> {
    let n = normalize(v.normal);
    var light = vec3<f32>(0.0);
    for (var i = 0; i < 3; i++) {
        light += g.colours[i].rgb * max(dot(n, g.dirs[i].xyz), 0.0);
    }
    var rgb = vec3<f32>(0.02, 0.01, 0.0) * light + vec3<f32>(0.5, 0.2, 0.0) * v.heat;
    rgb = min(rgb, vec3<f32>(1.0)) * shroud_at(v.world, g.shroud);
    if (g.flags.x > 0.5) {
        rgb = pow(rgb, vec3<f32>(2.2));
    }
    return vec4<f32>(rgb, 1.0);
}

// `ShaderClass::Apply`'s stage 1 colour operation on what stage 0 left
// (`c`) and the detail texture (`d`).
fn detail_colour(f: f32, c: vec4<f32>, d: vec4<f32>) -> vec3<f32> {
    let k = i32(f + 0.5);
    switch k {
        case 1: { return d.rgb; }
        case 2: { return d.rgb * c.rgb; }
        case 3: { return d.rgb + c.rgb - d.rgb * c.rgb; }
        case 4: { return d.rgb + c.rgb; }
        case 5: { return d.rgb - c.rgb; }
        case 6: { return c.rgb - d.rgb; }
        case 7: { return mix(c.rgb, d.rgb, d.a); }
        case 8: { return mix(c.rgb, d.rgb, c.a); }
        case 9: { return d.rgb + c.rgb - vec3<f32>(0.5); }
        case 10: { return (d.rgb + c.rgb - vec3<f32>(0.5)) * 2.0; }
        case 11: { return d.rgb * c.rgb * 2.0; }
        case 12: { return c.rgb + c.a * d.rgb; }
        default: { return c.rgb; }
    }
}

// Its alpha operation.
fn detail_alpha(f: f32, c: f32, d: f32) -> f32 {
    let k = i32(f + 0.5);
    switch k {
        case 1: { return d; }
        case 2: { return d * c; }
        case 3: { return d + c - d * c; }
        default: { return c; }
    }
}

@fragment
fn model_fs(v: ModelOut) -> @location(0) vec4<f32> {
    var t = textureSample(part_texture, part_sampler, v.uv);
    let d = textureSample(detail_texture, detail_sampler, v.detail_uv);
    // The diffuse and ambient colours (`D3DRS_*MATERIALSOURCE`): a
    // house colour mesh's recoloured materials give the house colour
    // (`Recolor_Vertex_Material`) where the material is the source.
    var c = v.colour;
    var amb = v.ambient;
    if (part.mode.y > 0.5 && part.mode.y < 1.5) {
        if ((v.sources & 1u) != 0u) {
            c = vec4<f32>(v.house, c.a);
        }
        if ((v.sources & 2u) != 0u) {
            amb = v.house;
        }
    } else if (part.mode.y > 1.5) {
        // remapAlphaTexture32Bit: towards the colour by 1 - alpha, opaque.
        t = vec4<f32>(mix(t.rgb, v.house, 1.0 - t.a), 1.0);
    }
    // D3D's vertex lighting: the emissive colour, the ambient colour by
    // the scene's ambient light and the diffuse colour by each light,
    // clamped, then modulated by the texture.
    var lit = c.rgb;
    if ((v.sources & 4u) != 0u) {
        let n = normalize(v.normal);
        var diffuse = vec3<f32>(0.0);
        for (var i = 0; i < 3; i++) {
            // Infantry's lights (`m_infantryLight`): each diffuse times
            // the scale, `Cap_Absolute_To` (1, 1, 1); 0 for any other
            // drawable, lit by the global lights as they are.
            var colour = g.colours[i].rgb;
            if (v.light_scale > 0.0) {
                colour = clamp(colour * v.light_scale, vec3<f32>(-1.0), vec3<f32>(1.0));
            }
            diffuse += (colour + v.tint) * max(dot(n, g.dirs[i].xyz), 0.0);
        }
        // `W3DScene`'s drawable tint and selection flash: added to every
        // light's diffuse colour and to the equivalent ambient.
        lit = part.emissive.rgb + amb * (g.ambient.rgb + v.tint) + c.rgb * diffuse;
    }
    var base = t * vec4<f32>(clamp(lit, vec3<f32>(0.0), vec3<f32>(1.0)), c.a);
    if (part.mode.w > 0.5) {
        base = t;
    }
    var rgb = base.rgb;
    var alpha = base.a;
    if (part.detail.x > 0.5 || part.detail.y > 0.5) {
        let current = vec4<f32>(clamp(rgb, vec3<f32>(0.0), vec3<f32>(1.0)), alpha);
        rgb = clamp(detail_colour(part.detail.x, current, d), vec3<f32>(0.0), vec3<f32>(1.0));
        alpha = clamp(detail_alpha(part.detail.y, alpha, d.a), 0.0, 1.0);
    }
    if (part.mode.x > 0.5 && alpha < 0.375) {
        discard;
    }
    rgb = min(rgb, vec3<f32>(1.0)) * shroud_at(v.world, g.shroud);
    // The drawable's opacity (`RenderInfoClass::alphaOverride`): the
    // material's opacity, or an additive part's diffuse, scaled by it.
    if (part.emissive.w > 0.5) {
        rgb *= v.opacity;
    }
    if (g.flags.x > 0.5) {
        rgb = pow(rgb, vec3<f32>(2.2));
    }
    return vec4<f32>(rgb, alpha * v.opacity);
}

// A shadow volume's side (`W3DVolumetricShadow::constructVolume`), in
// world space, counted into the stencil only.
@vertex
fn volume_vs(@location(0) position: vec3<f32>) -> @builtin(position) vec4<f32> {
    return g.view_proj * vec4<f32>(position, 1.0);
}

@fragment
fn volume_fs() -> @location(0) vec4<f32> {
    return vec4<f32>(0.0);
}

// `renderStencilShadows`: one triangle over the screen, multiplying it by
// the shadow colour where the volumes left the stencil at 1 or more.
@vertex
fn fill_vs(@builtin(vertex_index) i: u32) -> @builtin(position) vec4<f32> {
    let x = f32(i32(i & 1u) * 4 - 1);
    let y = f32(i32(i >> 1u) * 4 - 1);
    return vec4<f32>(x, y, 0.0, 1.0);
}

@fragment
fn fill_fs() -> @location(0) vec4<f32> {
    var c = g.flags.yzw;
    if (g.flags.x > 0.5) {
        c = pow(c, vec3<f32>(2.2));
    }
    return vec4<f32>(c, 1.0);
}
";

/// Particles as `W3DParticleSystemManager` draws them through a point
/// group: a square of the particle's size about its position, facing the
/// camera (or flat on the ground), turned by its angle, its texture times
/// its colour and alpha, with the shader's sprite blend.
const SPRITE_SHADER: &str = r"
struct SpriteGlobals {
    view_proj: mat4x4<f32>,
    // The camera's right and up directions.
    right: vec4<f32>,
    up: vec4<f32>,
    // 1 when the target is sRGB, the standing water's alpha ceiling,
    // unused x2.
    flags: vec4<f32>,
    shroud: vec4<f32>,
};
@group(0) @binding(0) var<uniform> g: SpriteGlobals;
@group(0) @binding(1) var shroud_texture: texture_2d<f32>;
@group(0) @binding(2) var shroud_sampler: sampler;
@group(1) @binding(0) var sprite_texture: texture_2d<f32>;
@group(1) @binding(1) var sprite_sampler: sampler;

struct SpriteOut {
    @builtin(position) clip: vec4<f32>,
    @location(0) uv: vec2<f32>,
    @location(1) colour: vec4<f32>,
    @location(2) world: vec3<f32>,
};

@vertex
fn sprite_vs(
    @builtin(vertex_index) corner: u32,
    @location(0) position: vec3<f32>,
    @location(1) size: f32,
    @location(2) colour: vec4<f32>,
    @location(3) angle: f32,
    @location(4) ground: f32,
    @location(5) cell: vec4<f32>,
) -> SpriteOut {
    var corners = array<vec2<f32>, 6>(
        vec2<f32>(-0.5, -0.5), vec2<f32>(0.5, -0.5), vec2<f32>(0.5, 0.5),
        vec2<f32>(-0.5, -0.5), vec2<f32>(0.5, 0.5), vec2<f32>(-0.5, 0.5),
    );
    let c = corners[corner];
    let s = sin(angle);
    let k = cos(angle);
    // `PointGroupClass::Update_Arrays`: a billboard's corners are its
    // orientation table's (+-0.5 times the size); a ground-aligned one's are
    // the point plus or minus the turned X and Y axes times the whole size,
    // twice as wide, with the quad's UVs in its corner order (+X+Y first).
    let ground_aligned = ground > 0.5;
    let reach = select(1.0, 2.0, ground_aligned);
    let r = vec2<f32>(c.x * k - c.y * s, c.x * s + c.y * k) * size * reach;
    let right = select(g.right.xyz, vec3<f32>(1.0, 0.0, 0.0), ground_aligned);
    let up = select(g.up.xyz, vec3<f32>(0.0, 1.0, 0.0), ground_aligned);
    let world = position + right * r.x + up * r.y;
    var out: SpriteOut;
    out.clip = g.view_proj * vec4<f32>(world, 1.0);
    let u = select(c.x + 0.5, 0.5 - c.x, ground_aligned);
    out.uv = cell.xy + vec2<f32>(u, 0.5 - c.y) * cell.zw;
    out.colour = colour;
    out.world = world;
    return out;
}

// A decal's or streak's corner, already in the world.
@vertex
fn decal_vs(
    @location(0) position: vec3<f32>,
    @location(1) uv: vec2<f32>,
    @location(2) colour: vec4<f32>,
) -> SpriteOut {
    var out: SpriteOut;
    out.clip = g.view_proj * vec4<f32>(position, 1.0);
    out.uv = uv;
    out.colour = colour;
    out.world = position;
    return out;
}

// Standing water (`drawTrapezoidWater`): a decal corner whose uv ripples
// with the water's river origin, `g.right.w`.
@vertex
fn standing_water_vs(
    @location(0) position: vec3<f32>,
    @location(1) uv: vec2<f32>,
    @location(2) colour: vec4<f32>,
) -> SpriteOut {
    let r = g.right.w;
    let d = 3.14159265 / 40.0;
    var out: SpriteOut;
    out.clip = g.view_proj * vec4<f32>(position, 1.0);
    out.uv = vec2<f32>(
        uv.x + 0.02 * cos(11.0 * r) * sin(25.0 * r + position.x * d),
        uv.y + 0.02 * cos(5.0 * r) * sin(25.0 * r + position.y * d),
    );
    out.colour = colour;
    out.world = position;
    return out;
}

fn gamma(rgb: vec3<f32>) -> vec3<f32> {
    return select(rgb, pow(rgb, vec3<f32>(2.2)), g.flags.x > 0.5);
}

// The additive sprite shader: texture times colour, added.
@fragment
fn sprite_add_fs(v: SpriteOut) -> @location(0) vec4<f32> {
    let t = textureSample(sprite_texture, sprite_sampler, v.uv);
    let rgb = t.rgb * v.colour.rgb * shroud_at(v.world, g.shroud);
    return vec4<f32>(gamma(rgb), 1.0);
}

// The alpha sprite shader: blended by texture alpha times the particle's.
@fragment
fn sprite_alpha_fs(v: SpriteOut) -> @location(0) vec4<f32> {
    let t = textureSample(sprite_texture, sprite_sampler, v.uv);
    let rgb = t.rgb * v.colour.rgb * shroud_at(v.world, g.shroud);
    return vec4<f32>(gamma(rgb), t.a * v.colour.a);
}

// Standing water: its texture times its colour, blended by the
// shoreline's destination alpha: the corners' coordinates into
// `initDestAlphaLUT`'s table, interpolated over the triangle, then looked
// up per pixel (clamped to the table, held to the minimum opacity).
@fragment
fn standing_water_fs(v: SpriteOut) -> @location(0) vec4<f32> {
    let t = textureSample(sprite_texture, sprite_sampler, v.uv);
    let rgb = t.rgb * v.colour.rgb * shroud_at(v.world, g.shroud);
    return vec4<f32>(gamma(rgb), min(clamp(v.colour.a, 0.0, 1.0), g.flags.y));
}

// `m_trapezoidWaterPixelShader`'s extra stages: `WaterSurfaceBubbles`
// (stage 1, on the water's own coordinates) and `Noise0000` (stage 2, on
// the camera-space position taken back to the world, scaled by
// `NOISE_REPEAT_FACTOR` and moved by the river origin).
@group(2) @binding(0) var sparkle_texture: texture_2d<f32>;
@group(2) @binding(1) var sparkle_sampler: sampler;
@group(3) @binding(0) var noise_texture: texture_2d<f32>;
@group(3) @binding(1) var noise_sampler: sampler;

// Standing water through `m_trapezoidWaterPixelShader`:
// `mul r0, v0, t0`, `mad r0.rgb, t1, t2, r0` (the sparkles times the
// noise added), `mul r0.rgb, r0, t3` (the shroud); each ps.1.1 result
// saturates. Blended as `standing_water_fs`.
@fragment
fn standing_water_sparkle_fs(v: SpriteOut) -> @location(0) vec4<f32> {
    let t = textureSample(sprite_texture, sprite_sampler, v.uv);
    let s = textureSample(sparkle_texture, sparkle_sampler, v.uv);
    let n = textureSample(
        noise_texture,
        noise_sampler,
        v.world.xy * (1.0 / 16.0) + vec2<f32>(g.right.w, g.right.w),
    );
    let base = clamp(t.rgb * v.colour.rgb, vec3<f32>(0.0), vec3<f32>(1.0));
    let lit = clamp(s.rgb * n.rgb + base, vec3<f32>(0.0), vec3<f32>(1.0));
    let rgb = lit * shroud_at(v.world, g.shroud);
    return vec4<f32>(gamma(rgb), min(clamp(v.colour.a, 0.0, 1.0), g.flags.y));
}

// The alpha-test sprite shader.
@fragment
fn sprite_test_fs(v: SpriteOut) -> @location(0) vec4<f32> {
    let t = textureSample(sprite_texture, sprite_sampler, v.uv);
    let a = t.a * v.colour.a;
    if (a < 0.375) {
        discard;
    }
    let rgb = t.rgb * v.colour.rgb * shroud_at(v.world, g.shroud);
    return vec4<f32>(gamma(rgb), a);
}

// The multiplicative sprite shader: the screen times texture and colour.
@fragment
fn sprite_mul_fs(v: SpriteOut) -> @location(0) vec4<f32> {
    let t = textureSample(sprite_texture, sprite_sampler, v.uv);
    return vec4<f32>(gamma(t.rgb * v.colour.rgb), 1.0);
}
";

const SPRITE_GLOBALS_BYTES: u64 = 128;

/// The window's composite alpha: opaque, as a D3D8 swap chain presents,
/// whenever the driver offers it. The frame's alpha channel is not kept at
/// one (passes write their own alpha or blend it `OVER`), so a compositor
/// that honoured it could show the desktop or black through those pixels,
/// and which mode a driver lists first differs between drivers.
fn surface_alpha_mode(modes: &[wgpu::CompositeAlphaMode]) -> wgpu::CompositeAlphaMode {
    if modes.contains(&wgpu::CompositeAlphaMode::Opaque) {
        wgpu::CompositeAlphaMode::Opaque
    } else {
        modes
            .first()
            .copied()
            .unwrap_or(wgpu::CompositeAlphaMode::Auto)
    }
}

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

/// The lights a map shines on its objects: ambient, then each light's
/// direction towards it and diffuse colour.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ObjectLights {
    pub ambient: [f32; 3],
    pub lights: [([f32; 3], [f32; 3]); 3],
    /// `W3DShadowManager`'s shadow colour (the map's, else `0x7fa0a0a0`):
    /// what a volume shadow multiplies the ground by.
    pub shadow: [f32; 3],
    /// `InfantryLight<time>Scale` at the map's time of day:
    /// `RTS3DScene::updateFixedLightEnvironments` lights infantry with
    /// each light's diffuse times it, capped at 1 (`m_infantryLight`).
    pub infantry_scale: f32,
}

impl Default for ObjectLights {
    fn default() -> Self {
        let s = unit([0.45, -0.35, 0.82]);
        Self {
            ambient: [0.35; 3],
            lights: [
                (s, [0.7; 3]),
                ([0.0, 0.0, 1.0], [0.0; 3]),
                ([0.0, 0.0, 1.0], [0.0; 3]),
            ],
            shadow: [160.0 / 255.0; 3],
            infantry_scale: 1.5,
        }
    }
}

struct GpuPart {
    /// Its `PartParams`, whose texture matrices a scrolling part
    /// rewrites each draw.
    params: wgpu::Buffer,
    scroll: [Option<StageMapper>; 2],
    vertices: wgpu::Buffer,
    indices: wgpu::Buffer,
    index_count: u32,
    bind_group: wgpu::BindGroup,
    blend: Blend,
    /// Of its mesh's first material pass.
    first_pass: bool,
    /// Drawn without backface culling (`W3D_MESH_FLAG_TWO_SIDED`).
    two_sided: bool,
}

/// The unit cube's 36 corners (-1..1 in x and y, 0..2 in z, so a box
/// stands on its centre's ground point), each with its face normal.
fn cube() -> Vec<u8> {
    let faces: [([f32; 3], [[f32; 3]; 4]); 6] = [
        (
            [0.0, 0.0, 1.0],
            [[-1., -1., 2.], [1., -1., 2.], [1., 1., 2.], [-1., 1., 2.]],
        ),
        (
            [0.0, 0.0, -1.0],
            [[-1., 1., 0.], [1., 1., 0.], [1., -1., 0.], [-1., -1., 0.]],
        ),
        (
            [1.0, 0.0, 0.0],
            [[1., -1., 0.], [1., 1., 0.], [1., 1., 2.], [1., -1., 2.]],
        ),
        (
            [-1.0, 0.0, 0.0],
            [[-1., 1., 0.], [-1., -1., 0.], [-1., -1., 2.], [-1., 1., 2.]],
        ),
        (
            [0.0, 1.0, 0.0],
            [[1., 1., 0.], [-1., 1., 0.], [-1., 1., 2.], [1., 1., 2.]],
        ),
        (
            [0.0, -1.0, 0.0],
            [[-1., -1., 0.], [1., -1., 0.], [1., -1., 2.], [-1., -1., 2.]],
        ),
    ];
    let mut out = Vec::new();
    for (normal, quad) in faces {
        for i in [0, 1, 2, 0, 2, 3] {
            for v in quad[i].iter().chain(&normal) {
                out.extend_from_slice(&v.to_le_bytes());
            }
        }
    }
    out
}

fn other(error: impl std::fmt::Display) -> io::Error {
    io::Error::other(error.to_string())
}

/// What the GPU holds for one map.
struct MapBuffers {
    terrain_vertices: wgpu::Buffer,
    terrain_indices: wgpu::Buffer,
    terrain_index_count: u32,
    water_vertices: wgpu::Buffer,
    water_vertex_count: u32,
    bind_group: wgpu::BindGroup,
    atlas: wgpu::TextureView,
    atlas_size: [f32; 2],
    cloud: wgpu::TextureView,
    light_map: wgpu::TextureView,
    /// `renderExtraBlendTiles`' triangles and the atlas bound as their
    /// texture.
    extra_blend: Option<(wgpu::Buffer, u32)>,
    extra_blend_group: wgpu::BindGroup,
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
    /// `IRON_DUNES_FRAME_STATS`: the frame times, reported now and then.
    stats: Option<FrameStats>,
}

/// `IRON_DUNES_FRAME_STATS=1` draws without waiting for the display's
/// refresh and prints, every few seconds, the frames drawn a second and
/// where a frame's time went on the drawing thread: the frame's uploads
/// (`set_models`, `set_sprites` and the other per-frame setters), encoding
/// the passes, and submitting and presenting them. `=gpu` also waits for
/// the GPU after each frame, so the submit time includes its work (and the
/// frame rate loses the overlap of the two).
struct FrameStats {
    wait_gpu: bool,
    since: Instant,
    last_frame: Option<Instant>,
    intervals: Vec<f32>,
    uploads: Duration,
    encode: Duration,
    submit: Duration,
    /// The uploads since the last frame.
    pending_uploads: Duration,
}

impl FrameStats {
    fn from_env() -> Option<Self> {
        let value = std::env::var("IRON_DUNES_FRAME_STATS").ok()?;
        Some(Self {
            wait_gpu: value == "gpu",
            since: Instant::now(),
            last_frame: None,
            intervals: Vec::new(),
            uploads: Duration::ZERO,
            encode: Duration::ZERO,
            submit: Duration::ZERO,
            pending_uploads: Duration::ZERO,
        })
    }

    fn frame(&mut self, uploads: Duration, encode: Duration, submit: Duration, counts: [usize; 3]) {
        let now = Instant::now();
        if let Some(last) = self.last_frame {
            self.intervals.push((now - last).as_secs_f32() * 1000.0);
        }
        self.last_frame = Some(now);
        self.uploads += uploads;
        self.encode += encode;
        self.submit += submit;
        let elapsed = now - self.since;
        if elapsed < Duration::from_secs(3) || self.intervals.is_empty() {
            return;
        }
        let n = self.intervals.len();
        let ms = |d: Duration| d.as_secs_f32() * 1000.0 / n as f32;
        let mut sorted = self.intervals.clone();
        sorted.sort_by(f32::total_cmp);
        let mean = sorted.iter().sum::<f32>() / n as f32;
        eprintln!(
            "frame stats: {:.1} fps, frame ms mean {mean:.2} p95 {:.2} max {:.2}; \
             uploads {:.2} encode {:.2} submit{} {:.2}; {} model draws {} sprites {} shadow triangles",
            n as f32 / elapsed.as_secs_f32(),
            sorted[(n * 95 / 100).min(n - 1)],
            sorted[n - 1],
            ms(self.uploads),
            ms(self.encode),
            if self.wait_gpu { "+gpu" } else { "" },
            ms(self.submit),
            counts[0],
            counts[1],
            counts[2],
        );
        self.since = now;
        self.intervals.clear();
        self.uploads = Duration::ZERO;
        self.encode = Duration::ZERO;
        self.submit = Duration::ZERO;
    }
}

/// A hook for `play`'s HUD (crates/viewer/src/hud.rs): encoded after the
/// scene into each frame's target (the window's and a screenshot's).
pub trait Overlay {
    fn encode(&self, encoder: &mut wgpu::CommandEncoder, target: &wgpu::TextureView);
}

fn model_globals_group(
    device: &wgpu::Device,
    layout: &wgpu::BindGroupLayout,
    globals: &wgpu::Buffer,
    bones: &wgpu::Buffer,
    shroud: (&wgpu::TextureView, &wgpu::Sampler),
) -> wgpu::BindGroup {
    device.create_bind_group(&wgpu::BindGroupDescriptor {
        label: Some("model globals"),
        layout,
        entries: &[
            wgpu::BindGroupEntry {
                binding: 0,
                resource: globals.as_entire_binding(),
            },
            wgpu::BindGroupEntry {
                binding: 1,
                resource: bones.as_entire_binding(),
            },
            wgpu::BindGroupEntry {
                binding: 2,
                resource: wgpu::BindingResource::TextureView(shroud.0),
            },
            wgpu::BindGroupEntry {
                binding: 3,
                resource: wgpu::BindingResource::Sampler(shroud.1),
            },
        ],
    })
}

fn sprite_globals_group(
    device: &wgpu::Device,
    layout: &wgpu::BindGroupLayout,
    globals: &wgpu::Buffer,
    shroud: (&wgpu::TextureView, &wgpu::Sampler),
) -> wgpu::BindGroup {
    device.create_bind_group(&wgpu::BindGroupDescriptor {
        label: Some("sprite globals"),
        layout,
        entries: &[
            wgpu::BindGroupEntry {
                binding: 0,
                resource: globals.as_entire_binding(),
            },
            wgpu::BindGroupEntry {
                binding: 1,
                resource: wgpu::BindingResource::TextureView(shroud.0),
            },
            wgpu::BindGroupEntry {
                binding: 2,
                resource: wgpu::BindingResource::Sampler(shroud.1),
            },
        ],
    })
}

/// A texture binding and a filtering sampler binding for the fragment
/// stage.
fn texture_entries(binding: u32) -> [wgpu::BindGroupLayoutEntry; 2] {
    [
        wgpu::BindGroupLayoutEntry {
            binding,
            visibility: wgpu::ShaderStages::FRAGMENT,
            ty: wgpu::BindingType::Texture {
                sample_type: wgpu::TextureSampleType::Float { filterable: true },
                view_dimension: wgpu::TextureViewDimension::D2,
                multisampled: false,
            },
            count: None,
        },
        wgpu::BindGroupLayoutEntry {
            binding: binding + 1,
            visibility: wgpu::ShaderStages::FRAGMENT,
            ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering),
            count: None,
        },
    ]
}

fn single_texel(device: &wgpu::Device, queue: &wgpu::Queue, rgba: [u8; 4]) -> wgpu::TextureView {
    let texture = device.create_texture(&wgpu::TextureDescriptor {
        label: Some("texel"),
        size: wgpu::Extent3d {
            width: 1,
            height: 1,
            depth_or_array_layers: 1,
        },
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format: wgpu::TextureFormat::Rgba8Unorm,
        usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
        view_formats: &[],
    });
    queue.write_texture(
        texture.as_image_copy(),
        &rgba,
        wgpu::TexelCopyBufferLayout {
            offset: 0,
            bytes_per_row: Some(4),
            rows_per_image: Some(1),
        },
        wgpu::Extent3d {
            width: 1,
            height: 1,
            depth_or_array_layers: 1,
        },
    );
    texture.create_view(&wgpu::TextureViewDescriptor::default())
}

fn depth_view(device: &wgpu::Device, width: u32, height: u32) -> wgpu::TextureView {
    device
        .create_texture(&wgpu::TextureDescriptor {
            label: Some("depth"),
            size: wgpu::Extent3d {
                width,
                height,
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: DEPTH,
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT,
            view_formats: &[],
        })
        .create_view(&wgpu::TextureViewDescriptor::default())
}

impl Renderer {
    pub fn new(window: Arc<Window>) -> io::Result<Self> {
        let size = window.inner_size();
        let instance = wgpu::Instance::new(&wgpu::InstanceDescriptor::default());
        let surface = instance.create_surface(window).map_err(other)?;
        let adapter = pollster::block_on(instance.request_adapter(&wgpu::RequestAdapterOptions {
            power_preference: wgpu::PowerPreference::HighPerformance,
            compatible_surface: Some(&surface),
            force_fallback_adapter: false,
        }))
        .map_err(other)?;
        let info = adapter.get_info();
        eprintln!("GPU: {} ({:?})", info.name, info.backend);
        let (device, queue) =
            pollster::block_on(adapter.request_device(&wgpu::DeviceDescriptor::default()))
                .map_err(other)?;
        let caps = surface.get_capabilities(&adapter);
        let format = caps
            .formats
            .iter()
            .copied()
            .find(|f| !f.is_srgb())
            .unwrap_or(caps.formats[0]);
        let config = wgpu::SurfaceConfiguration {
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT,
            format,
            width: size.width.max(1),
            height: size.height.max(1),
            present_mode: if std::env::var_os("IRON_DUNES_FRAME_STATS").is_some() {
                if caps.present_modes.contains(&wgpu::PresentMode::Immediate) {
                    wgpu::PresentMode::Immediate
                } else {
                    wgpu::PresentMode::AutoNoVsync
                }
            } else {
                wgpu::PresentMode::AutoVsync
            },
            desired_maximum_frame_latency: 2,
            alpha_mode: surface_alpha_mode(&caps.alpha_modes),
            view_formats: vec![],
        };
        surface.configure(&device, &config);
        let depth = depth_view(&device, config.width, config.height);
        let shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("viewer"),
            source: wgpu::ShaderSource::Wgsl(format!("{SHADER}{SHROUD_WGSL}").into()),
        });
        let globals = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("globals"),
            size: GLOBALS_BYTES,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("globals"),
            entries: &[
                wgpu::BindGroupLayoutEntry {
                    binding: 0,
                    visibility: wgpu::ShaderStages::VERTEX_FRAGMENT,
                    ty: wgpu::BindingType::Buffer {
                        ty: wgpu::BufferBindingType::Uniform,
                        has_dynamic_offset: false,
                        min_binding_size: None,
                    },
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 1,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Texture {
                        sample_type: wgpu::TextureSampleType::Float { filterable: true },
                        view_dimension: wgpu::TextureViewDimension::D2,
                        multisampled: false,
                    },
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 2,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering),
                    count: None,
                },
                texture_entries(3)[0],
                texture_entries(3)[1],
                texture_entries(5)[0],
                texture_entries(5)[1],
                texture_entries(7)[0],
                texture_entries(7)[1],
            ],
        });
        // `CloudMapTerrainTextureClass` (linear, its mips `FILTER_TYPE_FAST`)
        // and `LightMapTerrainTextureClass` (the pixel shader's point
        // minification, linear magnification), both repeating.
        let cloud_sampler = device.create_sampler(&wgpu::SamplerDescriptor {
            label: Some("cloud"),
            address_mode_u: wgpu::AddressMode::Repeat,
            address_mode_v: wgpu::AddressMode::Repeat,
            mag_filter: wgpu::FilterMode::Linear,
            min_filter: wgpu::FilterMode::Linear,
            mipmap_filter: wgpu::FilterMode::Nearest,
            ..Default::default()
        });
        let light_map_sampler = device.create_sampler(&wgpu::SamplerDescriptor {
            label: Some("light map"),
            address_mode_u: wgpu::AddressMode::Repeat,
            address_mode_v: wgpu::AddressMode::Repeat,
            mag_filter: wgpu::FilterMode::Linear,
            min_filter: wgpu::FilterMode::Nearest,
            mipmap_filter: wgpu::FilterMode::Linear,
            ..Default::default()
        });
        // `TerrainShader2Stage::set` with `BilinearTerrainTex` and
        // `TrilinearTerrainTex`: linear filters and mips, clamped, no
        // anisotropy.
        let sampler = device.create_sampler(&wgpu::SamplerDescriptor {
            label: Some("atlas"),
            mag_filter: wgpu::FilterMode::Linear,
            min_filter: wgpu::FilterMode::Linear,
            mipmap_filter: wgpu::FilterMode::Linear,
            ..Default::default()
        });
        let pipeline_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("viewer"),
            bind_group_layouts: &[&layout],
            push_constant_ranges: &[],
        });
        let depth_state = |write: bool| wgpu::DepthStencilState {
            format: DEPTH,
            depth_write_enabled: write,
            depth_compare: wgpu::CompareFunction::LessEqual,
            stencil: wgpu::StencilState::default(),
            bias: wgpu::DepthBiasState::default(),
        };
        let pipeline = |label: &str,
                        vs: &str,
                        fs: &str,
                        buffers: &[wgpu::VertexBufferLayout<'_>],
                        blend: Option<wgpu::BlendState>,
                        write_depth: bool| {
            device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
                label: Some(label),
                layout: Some(&pipeline_layout),
                vertex: wgpu::VertexState {
                    module: &shader,
                    entry_point: Some(vs),
                    compilation_options: Default::default(),
                    buffers,
                },
                fragment: Some(wgpu::FragmentState {
                    module: &shader,
                    entry_point: Some(fs),
                    compilation_options: Default::default(),
                    targets: &[Some(wgpu::ColorTargetState {
                        format,
                        blend,
                        write_mask: wgpu::ColorWrites::ALL,
                    })],
                }),
                primitive: wgpu::PrimitiveState::default(),
                depth_stencil: Some(depth_state(write_depth)),
                multisample: wgpu::MultisampleState::default(),
                multiview: None,
                cache: None,
            })
        };
        let terrain_attributes = wgpu::vertex_attr_array![
            0 => Float32x3, 1 => Float32x3, 2 => Float32x2, 3 => Float32x2,
            4 => Float32, 5 => Uint32, 6 => Uint32
        ];
        let terrain_pipeline = pipeline(
            "terrain",
            "terrain_vs",
            "terrain_fs",
            &[wgpu::VertexBufferLayout {
                array_stride: VERTEX_BYTES as u64,
                step_mode: wgpu::VertexStepMode::Vertex,
                attributes: &terrain_attributes,
            }],
            None,
            true,
        );
        let cube_attributes = wgpu::vertex_attr_array![0 => Float32x3, 1 => Float32x3];
        let instance_attributes = wgpu::vertex_attr_array![
            2 => Float32x3, 3 => Float32x3, 4 => Float32, 5 => Float32x3
        ];
        let box_pipeline = pipeline(
            "boxes",
            "box_vs",
            "box_fs",
            &[
                wgpu::VertexBufferLayout {
                    array_stride: 24,
                    step_mode: wgpu::VertexStepMode::Vertex,
                    attributes: &cube_attributes,
                },
                wgpu::VertexBufferLayout {
                    array_stride: INSTANCE_BYTES,
                    step_mode: wgpu::VertexStepMode::Instance,
                    attributes: &instance_attributes,
                },
            ],
            None,
            true,
        );
        // `W3DWaypointBuffer`'s line: `_PresetAdditiveShader` with
        // `PASS_ALWAYS`, over everything already drawn. Back faces are
        // culled so that a flat box adds its colour once.
        let box_top_pipeline = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("boxes on top"),
            layout: Some(&pipeline_layout),
            vertex: wgpu::VertexState {
                module: &shader,
                entry_point: Some("box_vs"),
                compilation_options: Default::default(),
                buffers: &[
                    wgpu::VertexBufferLayout {
                        array_stride: 24,
                        step_mode: wgpu::VertexStepMode::Vertex,
                        attributes: &cube_attributes,
                    },
                    wgpu::VertexBufferLayout {
                        array_stride: INSTANCE_BYTES,
                        step_mode: wgpu::VertexStepMode::Instance,
                        attributes: &instance_attributes,
                    },
                ],
            },
            fragment: Some(wgpu::FragmentState {
                module: &shader,
                entry_point: Some("box_fs"),
                compilation_options: Default::default(),
                targets: &[Some(wgpu::ColorTargetState {
                    format,
                    blend: Some(wgpu::BlendState {
                        color: wgpu::BlendComponent {
                            src_factor: wgpu::BlendFactor::One,
                            dst_factor: wgpu::BlendFactor::One,
                            operation: wgpu::BlendOperation::Add,
                        },
                        alpha: wgpu::BlendComponent::OVER,
                    }),
                    write_mask: wgpu::ColorWrites::ALL,
                })],
            }),
            primitive: wgpu::PrimitiveState {
                cull_mode: Some(wgpu::Face::Back),
                ..Default::default()
            },
            depth_stencil: Some(wgpu::DepthStencilState {
                depth_write_enabled: false,
                depth_compare: wgpu::CompareFunction::Always,
                ..depth_state(false)
            }),
            multisample: wgpu::MultisampleState::default(),
            multiview: None,
            cache: None,
        });
        let water_attributes = wgpu::vertex_attr_array![0 => Float32x3];
        let water_pipeline = pipeline(
            "water",
            "water_vs",
            "water_fs",
            &[wgpu::VertexBufferLayout {
                array_stride: 12,
                step_mode: wgpu::VertexStepMode::Vertex,
                attributes: &water_attributes,
            }],
            Some(wgpu::BlendState::ALPHA_BLENDING),
            false,
        );
        let cube_bytes = cube();
        let cube = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("cube"),
            size: cube_bytes.len() as u64,
            usage: wgpu::BufferUsages::VERTEX | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        queue.write_buffer(&cube, 0, &cube_bytes);
        let instance_capacity = 1024;
        let instances = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("instances"),
            size: instance_capacity * INSTANCE_BYTES,
            usage: wgpu::BufferUsages::VERTEX | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        // The models' pipelines.
        let model_shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("models"),
            source: wgpu::ShaderSource::Wgsl(format!("{MODEL_SHADER}{SHROUD_WGSL}").into()),
        });
        let uniform_entry = |binding, visibility| wgpu::BindGroupLayoutEntry {
            binding,
            visibility,
            ty: wgpu::BindingType::Buffer {
                ty: wgpu::BufferBindingType::Uniform,
                has_dynamic_offset: false,
                min_binding_size: None,
            },
            count: None,
        };
        let model_globals_layout =
            device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
                label: Some("model globals"),
                entries: &[
                    uniform_entry(0, wgpu::ShaderStages::VERTEX_FRAGMENT),
                    wgpu::BindGroupLayoutEntry {
                        binding: 1,
                        visibility: wgpu::ShaderStages::VERTEX,
                        ty: wgpu::BindingType::Buffer {
                            ty: wgpu::BufferBindingType::Storage { read_only: true },
                            has_dynamic_offset: false,
                            min_binding_size: None,
                        },
                        count: None,
                    },
                    texture_entries(2)[0],
                    texture_entries(2)[1],
                ],
            });
        let part_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("model part"),
            entries: &[
                wgpu::BindGroupLayoutEntry {
                    binding: 0,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Texture {
                        sample_type: wgpu::TextureSampleType::Float { filterable: true },
                        view_dimension: wgpu::TextureViewDimension::D2,
                        multisampled: false,
                    },
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 1,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering),
                    count: None,
                },
                uniform_entry(2, wgpu::ShaderStages::VERTEX_FRAGMENT),
                wgpu::BindGroupLayoutEntry {
                    binding: 3,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Texture {
                        sample_type: wgpu::TextureSampleType::Float { filterable: true },
                        view_dimension: wgpu::TextureViewDimension::D2,
                        multisampled: false,
                    },
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 4,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering),
                    count: None,
                },
            ],
        });
        let model_globals = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("model globals"),
            size: MODEL_GLOBALS_BYTES,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let bone_capacity = 16 * 1024;
        let bones = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("bones"),
            size: bone_capacity * BONE_BYTES,
            usage: wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let shroud_view = single_texel(&device, &queue, [255; 4]);
        let shroud_sampler = device.create_sampler(&wgpu::SamplerDescriptor {
            label: Some("shroud"),
            mag_filter: wgpu::FilterMode::Linear,
            min_filter: wgpu::FilterMode::Linear,
            ..Default::default()
        });
        let model_globals_group = model_globals_group(
            &device,
            &model_globals_layout,
            &model_globals,
            &bones,
            (&shroud_view, &shroud_sampler),
        );
        let model_sampler = device.create_sampler(&wgpu::SamplerDescriptor {
            label: Some("models"),
            address_mode_u: wgpu::AddressMode::Repeat,
            address_mode_v: wgpu::AddressMode::Repeat,
            mag_filter: wgpu::FilterMode::Linear,
            min_filter: wgpu::FilterMode::Linear,
            mipmap_filter: wgpu::FilterMode::Linear,
            anisotropy_clamp: 8,
            ..Default::default()
        });
        let model_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("models"),
            bind_group_layouts: &[&model_globals_layout, &part_layout],
            push_constant_ranges: &[],
        });
        let model_vertex_attributes = wgpu::vertex_attr_array![
            0 => Float32x3, 1 => Float32x3, 2 => Float32x2, 3 => Float32x4, 4 => Float32,
            9 => Float32x2, 10 => Float32x3, 11 => Float32
        ];
        let model_instance_attributes = wgpu::vertex_attr_array![
            5 => Uint32, 6 => Float32x3, 7 => Float32, 8 => Float32, 12 => Float32x3,
            13 => Float32x3, 14 => Float32
        ];
        let additive = wgpu::BlendState {
            color: wgpu::BlendComponent {
                src_factor: wgpu::BlendFactor::One,
                dst_factor: wgpu::BlendFactor::One,
                operation: wgpu::BlendOperation::Add,
            },
            alpha: wgpu::BlendComponent::OVER,
        };
        let screen = wgpu::BlendState {
            color: wgpu::BlendComponent {
                src_factor: wgpu::BlendFactor::One,
                dst_factor: wgpu::BlendFactor::OneMinusSrc,
                operation: wgpu::BlendOperation::Add,
            },
            alpha: wgpu::BlendComponent::OVER,
        };
        let multiply = wgpu::BlendState {
            color: wgpu::BlendComponent {
                src_factor: wgpu::BlendFactor::Zero,
                dst_factor: wgpu::BlendFactor::Src,
                operation: wgpu::BlendOperation::Add,
            },
            alpha: wgpu::BlendComponent::OVER,
        };
        let model_pipeline_with = |label: &str,
                                   fs: &str,
                                   blend: Option<wgpu::BlendState>,
                                   write: bool,
                                   compare: wgpu::CompareFunction,
                                   cull: Option<wgpu::Face>| {
            device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
                label: Some(label),
                layout: Some(&model_layout),
                vertex: wgpu::VertexState {
                    module: &model_shader,
                    entry_point: Some("model_vs"),
                    compilation_options: Default::default(),
                    buffers: &[
                        wgpu::VertexBufferLayout {
                            array_stride: (MODEL_VERTEX_FLOATS * 4) as u64,
                            step_mode: wgpu::VertexStepMode::Vertex,
                            attributes: &model_vertex_attributes,
                        },
                        wgpu::VertexBufferLayout {
                            array_stride: MODEL_INSTANCE_BYTES,
                            step_mode: wgpu::VertexStepMode::Instance,
                            attributes: &model_instance_attributes,
                        },
                    ],
                },
                fragment: Some(wgpu::FragmentState {
                    module: &model_shader,
                    entry_point: Some(fs),
                    compilation_options: Default::default(),
                    targets: &[Some(wgpu::ColorTargetState {
                        format,
                        blend,
                        write_mask: wgpu::ColorWrites::ALL,
                    })],
                }),
                // `ShaderClass::Apply`'s `D3DRS_CULLMODE`: the back
                // faces culled, but for a two-sided mesh's.
                primitive: wgpu::PrimitiveState {
                    cull_mode: cull,
                    ..Default::default()
                },
                depth_stencil: Some(wgpu::DepthStencilState {
                    depth_compare: compare,
                    ..depth_state(write)
                }),
                multisample: wgpu::MultisampleState::default(),
                multiview: None,
                cache: None,
            })
        };
        let model_pipelines = [Some(wgpu::Face::Back), None].map(|cull| {
            let model_pipeline = |label: &str, blend: Option<wgpu::BlendState>, write: bool| {
                model_pipeline_with(
                    label,
                    "model_fs",
                    blend,
                    write,
                    wgpu::CompareFunction::LessEqual,
                    cull,
                )
            };
            [
                model_pipeline("models opaque", None, true),
                model_pipeline(
                    "models alpha",
                    Some(wgpu::BlendState::ALPHA_BLENDING),
                    false,
                ),
                model_pipeline("models additive", Some(additive), false),
                // `flushTranslucentObjects`: the alpha shader keeps writing depth.
                model_pipeline(
                    "models translucent",
                    Some(wgpu::BlendState::ALPHA_BLENDING),
                    true,
                ),
                model_pipeline("models screen", Some(screen), false),
                model_pipeline("models multiply", Some(multiply), false),
                // The heat vision: `_PresetAdditiveSolidShader` at
                // `PASS_EQUAL` over the drawn mesh, or at `PASS_LEQUAL` with no
                // depth writes alone.
                model_pipeline_with(
                    "models heat",
                    "heat_fs",
                    Some(additive),
                    false,
                    wgpu::CompareFunction::Equal,
                    cull,
                ),
                model_pipeline_with(
                    "models heat only",
                    "heat_fs",
                    Some(additive),
                    false,
                    wgpu::CompareFunction::LessEqual,
                    cull,
                ),
            ]
        });
        let white = single_texel(&device, &queue, [255; 4]);
        // The particles' pipelines.
        let sprite_shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("sprites"),
            source: wgpu::ShaderSource::Wgsl(format!("{SPRITE_SHADER}{SHROUD_WGSL}").into()),
        });
        let [shroud_entry, shroud_sampler_entry] = texture_entries(1);
        let sprite_globals_layout =
            device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
                label: Some("sprite globals"),
                entries: &[
                    uniform_entry(0, wgpu::ShaderStages::VERTEX_FRAGMENT),
                    shroud_entry,
                    shroud_sampler_entry,
                ],
            });
        let sprite_texture_layout =
            device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
                label: Some("sprite texture"),
                entries: &texture_entries(0),
            });
        let sprite_globals = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("sprite globals"),
            size: SPRITE_GLOBALS_BYTES,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let sprite_globals_group = sprite_globals_group(
            &device,
            &sprite_globals_layout,
            &sprite_globals,
            (&shroud_view, &shroud_sampler),
        );
        let sprite_sampler = device.create_sampler(&wgpu::SamplerDescriptor {
            label: Some("sprites"),
            mag_filter: wgpu::FilterMode::Linear,
            min_filter: wgpu::FilterMode::Linear,
            mipmap_filter: wgpu::FilterMode::Linear,
            ..Default::default()
        });
        let top_mip_sampler = device.create_sampler(&wgpu::SamplerDescriptor {
            label: Some("projected decals"),
            mag_filter: wgpu::FilterMode::Linear,
            min_filter: wgpu::FilterMode::Linear,
            mipmap_filter: wgpu::FilterMode::Nearest,
            lod_max_clamp: 0.0,
            ..Default::default()
        });
        let sprite_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("sprites"),
            bind_group_layouts: &[&sprite_globals_layout, &sprite_texture_layout],
            push_constant_ranges: &[],
        });
        let sprite_attributes = wgpu::vertex_attr_array![
            0 => Float32x3, 1 => Float32, 2 => Float32x4, 3 => Float32, 4 => Float32,
            5 => Float32x4
        ];
        let multiply_blend = wgpu::BlendState {
            color: wgpu::BlendComponent {
                src_factor: wgpu::BlendFactor::Zero,
                dst_factor: wgpu::BlendFactor::Src,
                operation: wgpu::BlendOperation::Add,
            },
            alpha: wgpu::BlendComponent::OVER,
        };
        let sprite_pipeline = |label: &str, fs: &str, blend: wgpu::BlendState| {
            device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
                label: Some(label),
                layout: Some(&sprite_layout),
                vertex: wgpu::VertexState {
                    module: &sprite_shader,
                    entry_point: Some("sprite_vs"),
                    compilation_options: Default::default(),
                    buffers: &[wgpu::VertexBufferLayout {
                        array_stride: SPRITE_BYTES,
                        step_mode: wgpu::VertexStepMode::Instance,
                        attributes: &sprite_attributes,
                    }],
                },
                fragment: Some(wgpu::FragmentState {
                    module: &sprite_shader,
                    entry_point: Some(fs),
                    compilation_options: Default::default(),
                    targets: &[Some(wgpu::ColorTargetState {
                        format,
                        blend: Some(blend),
                        write_mask: wgpu::ColorWrites::ALL,
                    })],
                }),
                primitive: wgpu::PrimitiveState::default(),
                depth_stencil: Some(depth_state(false)),
                multisample: wgpu::MultisampleState::default(),
                multiview: None,
                cache: None,
            })
        };
        let sprite_pipelines = [
            sprite_pipeline(
                "sprites alpha test",
                "sprite_test_fs",
                wgpu::BlendState::ALPHA_BLENDING,
            ),
            sprite_pipeline(
                "sprites alpha",
                "sprite_alpha_fs",
                wgpu::BlendState::ALPHA_BLENDING,
            ),
            sprite_pipeline("sprites multiply", "sprite_mul_fs", multiply_blend),
            sprite_pipeline("sprites additive", "sprite_add_fs", additive),
        ];
        let decal_attributes = wgpu::vertex_attr_array![
            0 => Float32x3, 1 => Float32x2, 2 => Float32x4
        ];
        let decal_pipeline_with = |label: &str, vs: &str, fs: &str, blend: wgpu::BlendState| {
            device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
                label: Some(label),
                layout: Some(&sprite_layout),
                vertex: wgpu::VertexState {
                    module: &sprite_shader,
                    entry_point: Some(vs),
                    compilation_options: Default::default(),
                    buffers: &[wgpu::VertexBufferLayout {
                        array_stride: DECAL_VERTEX_BYTES,
                        step_mode: wgpu::VertexStepMode::Vertex,
                        attributes: &decal_attributes,
                    }],
                },
                fragment: Some(wgpu::FragmentState {
                    module: &sprite_shader,
                    entry_point: Some(fs),
                    compilation_options: Default::default(),
                    targets: &[Some(wgpu::ColorTargetState {
                        format,
                        blend: Some(blend),
                        write_mask: wgpu::ColorWrites::ALL,
                    })],
                }),
                primitive: wgpu::PrimitiveState::default(),
                depth_stencil: Some(depth_state(false)),
                multisample: wgpu::MultisampleState::default(),
                multiview: None,
                cache: None,
            })
        };
        let decal_pipeline = |label: &str, fs: &str, blend: wgpu::BlendState| {
            decal_pipeline_with(label, "decal_vs", fs, blend)
        };
        let standing_water_pipeline = decal_pipeline_with(
            "standing water",
            "standing_water_vs",
            "standing_water_fs",
            wgpu::BlendState::ALPHA_BLENDING,
        );
        // The standing water with its sparkles and noise: the water's
        // texture, then the two extra stages, each its own group.
        let sparkle_water_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("standing water sparkles"),
            bind_group_layouts: &[
                &sprite_globals_layout,
                &sprite_texture_layout,
                &sprite_texture_layout,
                &sprite_texture_layout,
            ],
            push_constant_ranges: &[],
        });
        let sparkle_water_pipeline =
            device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
                label: Some("standing water sparkles"),
                layout: Some(&sparkle_water_layout),
                vertex: wgpu::VertexState {
                    module: &sprite_shader,
                    entry_point: Some("standing_water_vs"),
                    compilation_options: Default::default(),
                    buffers: &[wgpu::VertexBufferLayout {
                        array_stride: DECAL_VERTEX_BYTES,
                        step_mode: wgpu::VertexStepMode::Vertex,
                        attributes: &decal_attributes,
                    }],
                },
                fragment: Some(wgpu::FragmentState {
                    module: &sprite_shader,
                    entry_point: Some("standing_water_sparkle_fs"),
                    compilation_options: Default::default(),
                    targets: &[Some(wgpu::ColorTargetState {
                        format,
                        blend: Some(wgpu::BlendState::ALPHA_BLENDING),
                        write_mask: wgpu::ColorWrites::ALL,
                    })],
                }),
                primitive: wgpu::PrimitiveState::default(),
                depth_stencil: Some(depth_state(false)),
                multisample: wgpu::MultisampleState::default(),
                multiview: None,
                cache: None,
            });
        let decal_pipelines = [
            decal_pipeline("decals multiply", "sprite_mul_fs", multiply_blend),
            decal_pipeline(
                "decals alpha",
                "sprite_alpha_fs",
                wgpu::BlendState::ALPHA_BLENDING,
            ),
            decal_pipeline("decals additive", "sprite_add_fs", additive),
        ];
        // `RoadShaderPixelShader`: the terrain's globals, cloud and light
        // map, and the road type's texture; alpha blended over the terrain,
        // depth tested without writing.
        let road_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("roads"),
            bind_group_layouts: &[&layout, &sprite_texture_layout],
            push_constant_ranges: &[],
        });
        let road_pipeline = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("roads"),
            layout: Some(&road_layout),
            vertex: wgpu::VertexState {
                module: &shader,
                entry_point: Some("road_vs"),
                compilation_options: Default::default(),
                buffers: &[wgpu::VertexBufferLayout {
                    array_stride: DECAL_VERTEX_BYTES,
                    step_mode: wgpu::VertexStepMode::Vertex,
                    attributes: &decal_attributes,
                }],
            },
            fragment: Some(wgpu::FragmentState {
                module: &shader,
                entry_point: Some("road_fs"),
                compilation_options: Default::default(),
                targets: &[Some(wgpu::ColorTargetState {
                    format,
                    blend: Some(wgpu::BlendState::ALPHA_BLENDING),
                    write_mask: wgpu::ColorWrites::ALL,
                })],
            }),
            primitive: wgpu::PrimitiveState::default(),
            depth_stencil: Some(depth_state(false)),
            multisample: wgpu::MultisampleState::default(),
            multiview: None,
            cache: None,
        });
        let decal_capacity = 1024;
        let decal_buffer = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("decals"),
            size: decal_capacity * DECAL_VERTEX_BYTES,
            usage: wgpu::BufferUsages::VERTEX | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        // `W3DVolumetricShadowManager::renderShadows`: the volumes in
        // the stencil, colour writes off, tested against the scene's depth
        // without writing it; `D3DCULL_CW` with `D3DSTENCILOP_INCR`, then
        // `D3DCULL_CCW` with `D3DSTENCILOP_DECRSAT`.
        let volume_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("shadow volumes"),
            bind_group_layouts: &[&model_globals_layout],
            push_constant_ranges: &[],
        });
        let volume_pipeline = |label: &str, cull: wgpu::Face, op: wgpu::StencilOperation| {
            let face = wgpu::StencilFaceState {
                compare: wgpu::CompareFunction::Always,
                fail_op: wgpu::StencilOperation::Keep,
                depth_fail_op: wgpu::StencilOperation::Keep,
                pass_op: op,
            };
            device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
                label: Some(label),
                layout: Some(&volume_layout),
                vertex: wgpu::VertexState {
                    module: &model_shader,
                    entry_point: Some("volume_vs"),
                    compilation_options: Default::default(),
                    buffers: &[wgpu::VertexBufferLayout {
                        array_stride: 12,
                        step_mode: wgpu::VertexStepMode::Vertex,
                        attributes: &wgpu::vertex_attr_array![0 => Float32x3],
                    }],
                },
                fragment: Some(wgpu::FragmentState {
                    module: &model_shader,
                    entry_point: Some("volume_fs"),
                    compilation_options: Default::default(),
                    targets: &[Some(wgpu::ColorTargetState {
                        format,
                        blend: None,
                        write_mask: wgpu::ColorWrites::empty(),
                    })],
                }),
                primitive: wgpu::PrimitiveState {
                    cull_mode: Some(cull),
                    ..Default::default()
                },
                depth_stencil: Some(wgpu::DepthStencilState {
                    format: DEPTH,
                    depth_write_enabled: false,
                    depth_compare: wgpu::CompareFunction::LessEqual,
                    stencil: wgpu::StencilState {
                        front: face,
                        back: face,
                        read_mask: 0xff,
                        write_mask: 0xff,
                    },
                    bias: wgpu::DepthBiasState::default(),
                }),
                multisample: wgpu::MultisampleState::default(),
                multiview: None,
                cache: None,
            })
        };
        let volume_pipelines = [
            volume_pipeline(
                "shadow volumes in",
                wgpu::Face::Back,
                wgpu::StencilOperation::IncrementWrap,
            ),
            volume_pipeline(
                "shadow volumes out",
                wgpu::Face::Front,
                wgpu::StencilOperation::DecrementClamp,
            ),
        ];
        // `renderStencilShadows`: `D3DBLEND_DESTCOLOR` by `D3DBLEND_ZERO`,
        // depth `D3DCMP_ALWAYS`, where 1 is at most the stencil.
        let keep = wgpu::StencilFaceState {
            compare: wgpu::CompareFunction::LessEqual,
            fail_op: wgpu::StencilOperation::Keep,
            depth_fail_op: wgpu::StencilOperation::Keep,
            pass_op: wgpu::StencilOperation::Keep,
        };
        let fill_pipeline = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("shadow fill"),
            layout: Some(&volume_layout),
            vertex: wgpu::VertexState {
                module: &model_shader,
                entry_point: Some("fill_vs"),
                compilation_options: Default::default(),
                buffers: &[],
            },
            fragment: Some(wgpu::FragmentState {
                module: &model_shader,
                entry_point: Some("fill_fs"),
                compilation_options: Default::default(),
                targets: &[Some(wgpu::ColorTargetState {
                    format,
                    blend: Some(multiply_blend),
                    write_mask: wgpu::ColorWrites::COLOR,
                })],
            }),
            primitive: wgpu::PrimitiveState::default(),
            depth_stencil: Some(wgpu::DepthStencilState {
                format: DEPTH,
                depth_write_enabled: false,
                depth_compare: wgpu::CompareFunction::Always,
                stencil: wgpu::StencilState {
                    front: keep,
                    back: keep,
                    read_mask: 0xff,
                    write_mask: 0,
                },
                bias: wgpu::DepthBiasState::default(),
            }),
            multisample: wgpu::MultisampleState::default(),
            multiview: None,
            cache: None,
        });
        let volume_capacity = 4096;
        let volumes = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("shadow volumes"),
            size: volume_capacity * 12,
            usage: wgpu::BufferUsages::VERTEX | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let sprite_capacity = 1024;
        let sprites = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("sprites"),
            size: sprite_capacity * SPRITE_BYTES,
            usage: wgpu::BufferUsages::VERTEX | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let model_instance_capacity = 1024;
        let model_instances = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("model instances"),
            size: model_instance_capacity * MODEL_INSTANCE_BYTES,
            usage: wgpu::BufferUsages::VERTEX | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        Ok(Self {
            shroud_texture: None,
            shroud_view,
            shroud_sampler,
            shroud_params: [0.0; 4],
            sprite_globals,
            sprite_globals_layout,
            sprite_globals_group,
            sprite_texture_layout,
            sprite_sampler,
            top_mip_sampler,
            sprite_pipelines,
            sprites,
            sprite_capacity,
            sprite_draws: Vec::new(),
            axes: ([1.0, 0.0, 0.0], [0.0, 0.0, 1.0]),
            decal_pipelines,
            road_pipeline,
            road_sampler: device.create_sampler(&wgpu::SamplerDescriptor {
                label: Some("roads"),
                address_mode_u: wgpu::AddressMode::Repeat,
                address_mode_v: wgpu::AddressMode::Repeat,
                mag_filter: wgpu::FilterMode::Linear,
                min_filter: wgpu::FilterMode::Linear,
                mipmap_filter: wgpu::FilterMode::Linear,
                ..Default::default()
            }),
            road_buffer: None,
            road_draws: Vec::new(),
            standing_water_pipeline,
            water_sampler: device.create_sampler(&wgpu::SamplerDescriptor {
                label: Some("water"),
                address_mode_u: wgpu::AddressMode::Repeat,
                address_mode_v: wgpu::AddressMode::Repeat,
                mag_filter: wgpu::FilterMode::Linear,
                min_filter: wgpu::FilterMode::Linear,
                mipmap_filter: wgpu::FilterMode::Linear,
                ..Default::default()
            }),
            standing_water: None,
            water_group: None,
            sparkle_water_pipeline,
            water_sparkles: None,
            sparkle_groups: None,
            river_origin: 0.0,
            water_alpha_limit: 1.0,
            decal_buffer,
            decal_capacity,
            ground_decals: Vec::new(),
            streaks: Vec::new(),
            ribbons: Vec::new(),
            decal_draws: Vec::new(),
            late_decal_draws: Vec::new(),
            water_track_decals: Vec::new(),
            water_track_draws: Vec::new(),
            volume_pipelines,
            fill_pipeline,
            volumes,
            volume_capacity,
            volume_count: 0,
            model_globals,
            model_globals_layout,
            model_globals_group,
            bones,
            bone_capacity,
            part_layout,
            model_sampler,
            model_samplers: std::collections::HashMap::new(),
            white,
            model_pipelines,
            textures: GameTextures::default(),
            models: Vec::new(),
            model_instances,
            model_instance_capacity,
            model_draws: Vec::new(),
            translucent_draws: Vec::new(),
            heat_draws: Vec::new(),
            heat_only_draws: Vec::new(),
            object_lights: ObjectLights::default(),
            overlay: None,
            filter: crate::screen_filter::FilterPass::new(&device, format),
            stats: FrameStats::from_env(),
            surface,
            device,
            queue,
            srgb: format.is_srgb(),
            config,
            depth,
            globals,
            layout,
            sampler,
            cloud_sampler,
            light_map_sampler,
            logic_frame: 0,
            scrolling: Vec::new(),
            terrain_pipeline,
            box_pipeline,
            box_top_pipeline,
            water_pipeline,
            cube,
            instances,
            instance_capacity,
            instance_count: 0,
            top_start: 0,
            map: None,
        })
    }

    /// Whether `IRON_DUNES_FRAME_STATS` is on, which draws continuously.
    pub fn stats_on(&self) -> bool {
        self.stats.is_some()
    }

    fn sprite_count(&self) -> usize {
        self.sprite_draws.iter().map(|(_, _, r)| r.len()).sum()
    }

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

    /// Hands the GPU the map's terrain, atlas and water triangles.
    pub fn set_map(&mut self, mesh: &Mesh, atlas: &Atlas, water: &[[f32; 3]]) {
        self.standing_water = None;
        self.water_group = None;
        self.water_track_decals.clear();
        let mut vertex_bytes = Vec::with_capacity(mesh.vertices.len() * VERTEX_BYTES);
        for v in &mesh.vertices {
            v.write(&mut vertex_bytes);
        }
        let index_bytes: Vec<u8> = mesh.indices.iter().flat_map(|i| i.to_le_bytes()).collect();
        let water_bytes: Vec<u8> = water
            .iter()
            .flatten()
            .flat_map(|v| v.to_le_bytes())
            .collect();
        let (width, height, _) = atlas.levels[0];
        let texture = self.device.create_texture(&wgpu::TextureDescriptor {
            label: Some("atlas"),
            size: wgpu::Extent3d {
                width: width as u32,
                height: height as u32,
                depth_or_array_layers: 1,
            },
            mip_level_count: atlas.levels.len() as u32,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: wgpu::TextureFormat::Rgba8Unorm,
            usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
            view_formats: &[],
        });
        for (level, (w, h, pixels)) in atlas.levels.iter().enumerate() {
            self.queue.write_texture(
                wgpu::TexelCopyTextureInfo {
                    texture: &texture,
                    mip_level: level as u32,
                    origin: wgpu::Origin3d::ZERO,
                    aspect: wgpu::TextureAspect::All,
                },
                pixels,
                wgpu::TexelCopyBufferLayout {
                    offset: 0,
                    bytes_per_row: Some(*w as u32 * 4),
                    rows_per_image: Some(*h as u32),
                },
                wgpu::Extent3d {
                    width: *w as u32,
                    height: *h as u32,
                    depth_or_array_layers: 1,
                },
            );
        }
        let view = texture.create_view(&wgpu::TextureViewDescriptor::default());
        let cloud = self.noise_texture("cloud", atlas.cloud.as_ref());
        let light_map = self.noise_texture("light map", atlas.light_map.as_ref());
        let bind_group = self.map_group(&view, &cloud, &light_map);
        let mut extra_bytes =
            Vec::with_capacity(mesh.extra_blend.len() * DECAL_VERTEX_BYTES as usize);
        for v in &mesh.extra_blend {
            for f in v.position.iter().chain(&v.uv).chain(&v.colour) {
                extra_bytes.extend_from_slice(&f.to_le_bytes());
            }
        }
        let extra_blend = (!extra_bytes.is_empty()).then(|| {
            (
                self.buffer(
                    "extra blend tiles",
                    &extra_bytes,
                    wgpu::BufferUsages::VERTEX,
                ),
                mesh.extra_blend.len() as u32,
            )
        });
        let extra_blend_group = self.device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("extra blend tiles"),
            layout: &self.sprite_texture_layout,
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: wgpu::BindingResource::TextureView(&view),
                },
                wgpu::BindGroupEntry {
                    binding: 1,
                    resource: wgpu::BindingResource::Sampler(&self.sampler),
                },
            ],
        });
        self.map = Some(MapBuffers {
            terrain_vertices: self.buffer("terrain", &vertex_bytes, wgpu::BufferUsages::VERTEX),
            terrain_indices: self.buffer(
                "terrain indices",
                &index_bytes,
                wgpu::BufferUsages::INDEX,
            ),
            terrain_index_count: mesh.indices.len() as u32,
            water_vertices: self.buffer("water", &water_bytes, wgpu::BufferUsages::VERTEX),
            water_vertex_count: water.len() as u32,
            bind_group,
            atlas: view,
            atlas_size: [width as f32, height as f32],
            cloud,
            light_map,
            extra_blend,
            extra_blend_group,
        });
        let _ = NO_TILE;
    }

    /// A cloud or light map texture with its levels, or one white texel.
    fn noise_texture(&self, label: &str, noise: Option<&NoiseTexture>) -> wgpu::TextureView {
        let Some(noise) = noise.filter(|n| !n.levels.is_empty()) else {
            return single_texel(&self.device, &self.queue, [255; 4]);
        };
        let texture = self.device.create_texture(&wgpu::TextureDescriptor {
            label: Some(label),
            size: wgpu::Extent3d {
                width: noise.width as u32,
                height: noise.height as u32,
                depth_or_array_layers: 1,
            },
            mip_level_count: noise.levels.len() as u32,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: wgpu::TextureFormat::Rgba8Unorm,
            usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
            view_formats: &[],
        });
        for (level, pixels) in noise.levels.iter().enumerate() {
            let (w, h) = (
                (noise.width >> level).max(1),
                (noise.height >> level).max(1),
            );
            self.queue.write_texture(
                wgpu::TexelCopyTextureInfo {
                    texture: &texture,
                    mip_level: level as u32,
                    origin: wgpu::Origin3d::ZERO,
                    aspect: wgpu::TextureAspect::All,
                },
                pixels,
                wgpu::TexelCopyBufferLayout {
                    offset: 0,
                    bytes_per_row: Some(w as u32 * 4),
                    rows_per_image: Some(h as u32),
                },
                wgpu::Extent3d {
                    width: w as u32,
                    height: h as u32,
                    depth_or_array_layers: 1,
                },
            );
        }
        texture.create_view(&wgpu::TextureViewDescriptor::default())
    }

    /// The terrain's bind group: globals, atlas, shroud, cloud and light
    /// map.
    fn map_group(
        &self,
        atlas: &wgpu::TextureView,
        cloud: &wgpu::TextureView,
        light_map: &wgpu::TextureView,
    ) -> wgpu::BindGroup {
        self.device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("globals"),
            layout: &self.layout,
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: self.globals.as_entire_binding(),
                },
                wgpu::BindGroupEntry {
                    binding: 1,
                    resource: wgpu::BindingResource::TextureView(atlas),
                },
                wgpu::BindGroupEntry {
                    binding: 2,
                    resource: wgpu::BindingResource::Sampler(&self.sampler),
                },
                wgpu::BindGroupEntry {
                    binding: 3,
                    resource: wgpu::BindingResource::TextureView(&self.shroud_view),
                },
                wgpu::BindGroupEntry {
                    binding: 4,
                    resource: wgpu::BindingResource::Sampler(&self.shroud_sampler),
                },
                wgpu::BindGroupEntry {
                    binding: 5,
                    resource: wgpu::BindingResource::TextureView(cloud),
                },
                wgpu::BindGroupEntry {
                    binding: 6,
                    resource: wgpu::BindingResource::Sampler(&self.cloud_sampler),
                },
                wgpu::BindGroupEntry {
                    binding: 7,
                    resource: wgpu::BindingResource::TextureView(light_map),
                },
                wgpu::BindGroupEntry {
                    binding: 8,
                    resource: wgpu::BindingResource::Sampler(&self.light_map_sampler),
                },
            ],
        })
    }

    /// The shroud the next draws darken by, or none.
    pub fn set_shroud(&mut self, shroud: Option<&Shroud>) {
        let started = Instant::now();
        self.set_shroud_inner(shroud);
        if let Some(stats) = &mut self.stats {
            stats.pending_uploads += started.elapsed();
        }
    }

    fn set_shroud_inner(&mut self, shroud: Option<&Shroud>) {
        let Some(shroud) = shroud else {
            self.shroud_params[2] = 0.0;
            return;
        };
        let size = wgpu::Extent3d {
            width: shroud.width.max(1),
            height: shroud.height.max(1),
            depth_or_array_layers: 1,
        };
        let fits = self
            .shroud_texture
            .as_ref()
            .is_some_and(|t| t.size() == size);
        if !fits {
            let texture = self.device.create_texture(&wgpu::TextureDescriptor {
                label: Some("shroud"),
                size,
                mip_level_count: 1,
                sample_count: 1,
                dimension: wgpu::TextureDimension::D2,
                format: wgpu::TextureFormat::R8Unorm,
                usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
                view_formats: &[],
            });
            self.shroud_view = texture.create_view(&wgpu::TextureViewDescriptor::default());
            self.shroud_texture = Some(texture);
            if let Some(map) = &self.map {
                let group = self.map_group(&map.atlas, &map.cloud, &map.light_map);
                if let Some(map) = &mut self.map {
                    map.bind_group = group;
                }
            }
            self.model_globals_group = model_globals_group(
                &self.device,
                &self.model_globals_layout,
                &self.model_globals,
                &self.bones,
                (&self.shroud_view, &self.shroud_sampler),
            );
            self.sprite_globals_group = sprite_globals_group(
                &self.device,
                &self.sprite_globals_layout,
                &self.sprite_globals,
                (&self.shroud_view, &self.shroud_sampler),
            );
        }
        if shroud.levels.len() as u64 >= u64::from(size.width) * u64::from(size.height) {
            if let Some(texture) = &self.shroud_texture {
                self.queue.write_texture(
                    texture.as_image_copy(),
                    &shroud.levels,
                    wgpu::TexelCopyBufferLayout {
                        offset: 0,
                        bytes_per_row: Some(size.width),
                        rows_per_image: Some(size.height),
                    },
                    size,
                );
            }
        }
        self.shroud_params = [
            1.0 / (shroud.cell_size * size.width as f32),
            1.0 / (shroud.cell_size * size.height as f32),
            1.0,
            0.0,
        ];
    }

    /// The camera's right and up directions, which particles face.
    pub fn set_camera_axes(&mut self, right: [f32; 3], up: [f32; 3]) {
        self.axes = (right, up);
    }

    /// The particles for the next draws, grouped by blend and texture.
    pub fn set_sprites(&mut self, sprites: &[Sprite]) {
        let started = Instant::now();
        self.set_sprites_inner(sprites);
        if let Some(stats) = &mut self.stats {
            stats.pending_uploads += started.elapsed();
        }
    }

    fn set_sprites_inner(&mut self, sprites: &[Sprite]) {
        let pipeline = |s: &Sprite| match s.shader {
            ParticleShader::AlphaTest => 0,
            ParticleShader::Alpha => 1,
            ParticleShader::Multiply => 2,
            _ => 3,
        };
        let mut order: Vec<&Sprite> = sprites
            .iter()
            .filter(|s| s.shader != ParticleShader::Invalid)
            .collect();
        // Alpha-tested particles draw at once; every other blend goes
        // through `SortingRendererClass`, which draws the translucent
        // polygons of all systems together, farthest first, whatever their
        // shader (`Flush_Sorting_Pool` sorts by view-space depth). So
        // smoke drawn nearer than an explosion dims it.
        let (right, up) = self.axes;
        let forward = [
            up[1] * right[2] - up[2] * right[1],
            up[2] * right[0] - up[0] * right[2],
            up[0] * right[1] - up[1] * right[0],
        ];
        let depth =
            |s: &Sprite| s.pos[0] * forward[0] + s.pos[1] * forward[1] + s.pos[2] * forward[2];
        order.sort_by(|a, b| {
            let (pa, pb) = (pipeline(a) == 0, pipeline(b) == 0);
            pb.cmp(&pa).then_with(|| {
                if pa {
                    a.texture.cmp(&b.texture)
                } else {
                    depth(b).total_cmp(&depth(a))
                }
            })
        });
        let needed = order.len() as u64;
        if needed > self.sprite_capacity {
            self.sprite_capacity = needed.next_power_of_two();
            self.sprites = self.device.create_buffer(&wgpu::BufferDescriptor {
                label: Some("sprites"),
                size: self.sprite_capacity * SPRITE_BYTES,
                usage: wgpu::BufferUsages::VERTEX | wgpu::BufferUsages::COPY_DST,
                mapped_at_creation: false,
            });
        }
        let mut bytes = Vec::with_capacity(order.len() * SPRITE_BYTES as usize);
        self.sprite_draws.clear();
        for (n, s) in order.iter().enumerate() {
            let ground = if s.ground_aligned { 1.0 } else { 0.0 };
            for v in s
                .pos
                .iter()
                .chain(std::iter::once(&s.size))
                .chain(&s.colour)
                .chain([&s.angle, &ground])
                .chain(&s.uv)
            {
                bytes.extend_from_slice(&v.to_le_bytes());
            }
            let n = n as u32;
            let key = (pipeline(s), s.texture);
            match self.sprite_draws.last_mut() {
                Some((p, t, range)) if (*p, *t) == key => range.end = n + 1,
                _ => self.sprite_draws.push((key.0, key.1, n..n + 1)),
            }
        }
        if !bytes.is_empty() {
            self.queue.write_buffer(&self.sprites, 0, &bytes);
        }
        for &(_, texture, _) in &self.sprite_draws {
            let (device, layout) = (&self.device, &self.sprite_texture_layout);
            let (white, sampler) = (&self.white, &self.sprite_sampler);
            // A texture still on its way waits for a later frame.
            self.textures.group(texture, false, |view| {
                device.create_bind_group(&wgpu::BindGroupDescriptor {
                    label: Some("sprite texture"),
                    layout,
                    entries: &[
                        wgpu::BindGroupEntry {
                            binding: 0,
                            resource: wgpu::BindingResource::TextureView(view.unwrap_or(white)),
                        },
                        wgpu::BindGroupEntry {
                            binding: 1,
                            resource: wgpu::BindingResource::Sampler(sampler),
                        },
                    ],
                })
            });
        }
    }

    /// The objects' boxes for the next draws.
    pub fn set_boxes(&mut self, boxes: &[BoxInstance]) {
        self.set_boxes_with_top(boxes, &[]);
    }

    /// The objects' boxes for the next draws, and boxes drawn after the
    /// scene with additive colour and no depth test (the waypoint and
    /// rally lines, `W3DWaypointBuffer`'s).
    pub fn set_boxes_with_top(&mut self, boxes: &[BoxInstance], top: &[BoxInstance]) {
        let started = Instant::now();
        let all: Vec<BoxInstance>;
        let boxes = if top.is_empty() {
            boxes
        } else {
            all = boxes.iter().chain(top).copied().collect();
            &all
        };
        self.set_boxes_inner(boxes);
        self.top_start = self.instance_count - top.len() as u32;
        if let Some(stats) = &mut self.stats {
            stats.pending_uploads += started.elapsed();
        }
    }

    fn set_boxes_inner(&mut self, boxes: &[BoxInstance]) {
        let needed = boxes.len() as u64;
        if needed > self.instance_capacity {
            self.instance_capacity = needed.next_power_of_two();
            self.instances = self.device.create_buffer(&wgpu::BufferDescriptor {
                label: Some("instances"),
                size: self.instance_capacity * INSTANCE_BYTES,
                usage: wgpu::BufferUsages::VERTEX | wgpu::BufferUsages::COPY_DST,
                mapped_at_creation: false,
            });
        }
        let mut bytes = Vec::with_capacity(boxes.len() * INSTANCE_BYTES as usize);
        for b in boxes {
            for v in b
                .center
                .iter()
                .chain(&b.half)
                .chain(std::iter::once(&b.angle))
                .chain(&b.colour)
            {
                bytes.extend_from_slice(&v.to_le_bytes());
            }
        }
        if !bytes.is_empty() {
            self.queue.write_buffer(&self.instances, 0, &bytes);
        }
        self.instance_count = boxes.len() as u32;
    }

    /// Draws the water triangles textured as `vertices` say, with
    /// `texture`, in place of the plain water; their alphas clamp per
    /// pixel to [0, `alpha_limit`].
    pub fn set_water(&mut self, vertices: &[DecalVertex], texture: Option<u32>, alpha_limit: f32) {
        self.water_alpha_limit = alpha_limit;
        let mut bytes = Vec::with_capacity(vertices.len() * DECAL_VERTEX_BYTES as usize);
        for v in vertices {
            for f in v.pos.iter().chain(&v.uv).chain(&v.colour) {
                bytes.extend_from_slice(&f.to_le_bytes());
            }
        }
        self.water_group = None;
        self.standing_water = (!vertices.is_empty()).then(|| {
            (
                self.buffer("standing water", &bytes, wgpu::BufferUsages::VERTEX),
                vertices.len() as u32,
                texture,
            )
        });
    }

    /// The standing water's sparkle (`WaterSurfaceBubbles`) and noise
    /// (`Noise0000`) textures, for `m_trapezoidWaterPixelShader`; without
    /// both the water draws as the fixed-function path does.
    pub fn set_water_sparkles(&mut self, textures: Option<[u32; 2]>) {
        self.water_sparkles = textures;
        self.sparkle_groups = None;
    }

    /// `WaterRenderObjClass::update`'s step of the ripple, once a frame.
    pub fn step_water(&mut self) {
        self.river_origin += 0.002;
    }

    /// The ripple as `update` leaves it after `frame` drawn frames, one a
    /// logic frame (retail's 30 drawn frames a second), for a view that
    /// shows only some frames.
    pub fn set_water_frame(&mut self, frame: u32) {
        let mut origin = 0.0f32;
        for _ in 0..frame {
            origin += 0.002;
        }
        self.river_origin = origin;
    }

    /// The map's roads, one decal a road type in drawing order; their
    /// textures must already be added.
    pub fn set_roads(&mut self, roads: &[Decal]) {
        let mut bytes = Vec::new();
        let mut draws = Vec::new();
        let mut count = 0u32;
        for road in roads {
            let view = road.texture.and_then(|t| self.textures.view(t));
            let Some(view) = view else {
                continue;
            };
            let start = count;
            for v in &road.vertices {
                for f in v.pos.iter().chain(&v.uv).chain(&v.colour) {
                    bytes.extend_from_slice(&f.to_le_bytes());
                }
            }
            count += road.vertices.len() as u32;
            let group = self.device.create_bind_group(&wgpu::BindGroupDescriptor {
                label: Some("road texture"),
                layout: &self.sprite_texture_layout,
                entries: &[
                    wgpu::BindGroupEntry {
                        binding: 0,
                        resource: wgpu::BindingResource::TextureView(view),
                    },
                    wgpu::BindGroupEntry {
                        binding: 1,
                        resource: wgpu::BindingResource::Sampler(&self.road_sampler),
                    },
                ],
            });
            draws.push((group, start..count));
        }
        self.road_draws = draws;
        self.road_buffer = (!bytes.is_empty()).then(|| {
            let buffer = self.device.create_buffer(&wgpu::BufferDescriptor {
                label: Some("roads"),
                size: bytes.len() as u64,
                usage: wgpu::BufferUsages::VERTEX | wgpu::BufferUsages::COPY_DST,
                mapped_at_creation: false,
            });
            self.queue.write_buffer(&buffer, 0, &bytes);
            buffer
        });
    }

    /// The roads, after the terrain and before what lies on it.
    fn draw_roads(&self, pass: &mut wgpu::RenderPass<'_>, map_group: &wgpu::BindGroup) {
        let Some(buffer) = &self.road_buffer else {
            return;
        };
        pass.set_pipeline(&self.road_pipeline);
        pass.set_bind_group(0, map_group, &[]);
        pass.set_vertex_buffer(0, buffer.slice(..));
        for (group, range) in &self.road_draws {
            pass.set_bind_group(1, group, &[]);
            pass.draw(range.clone(), 0..1);
        }
    }

    /// The decals on the ground and the streaks for the next draws.
    pub fn set_decals(&mut self, ground: &[Decal], streaks: &[Streak]) {
        let started = Instant::now();
        self.set_decals_inner(ground, streaks);
        if let Some(stats) = &mut self.stats {
            stats.pending_uploads += started.elapsed();
        }
    }

    fn set_decals_inner(&mut self, ground: &[Decal], streaks: &[Streak]) {
        self.ground_decals = ground.to_vec();
        self.streaks = streaks.to_vec();
    }

    /// The shoreline waves' quads for the next draws
    /// ([`crate::water_tracks`]).
    pub fn set_water_tracks(&mut self, tracks: &[Decal]) {
        self.water_track_decals = tracks.to_vec();
    }

    /// The streak particle systems for the next draws
    /// ([`crate::streak_line`]).
    pub fn set_ribbons(&mut self, ribbons: &[crate::streak_line::Ribbon]) {
        self.ribbons = ribbons.to_vec();
    }

    /// The shadow volumes' world-space triangles for the next draws.
    /// Times the terrain's cloud scroll from the logic frame drawn.
    pub fn set_logic_frame(&mut self, frame: u32) {
        self.logic_frame = frame;
    }

    pub fn set_shadows(&mut self, triangles: &[[f32; 3]]) {
        let started = Instant::now();
        self.set_shadows_inner(triangles);
        if let Some(stats) = &mut self.stats {
            stats.pending_uploads += started.elapsed();
        }
    }

    fn set_shadows_inner(&mut self, triangles: &[[f32; 3]]) {
        let needed = triangles.len() as u64;
        if needed > self.volume_capacity {
            self.volume_capacity = needed.next_power_of_two();
            self.volumes = self.device.create_buffer(&wgpu::BufferDescriptor {
                label: Some("shadow volumes"),
                size: self.volume_capacity * 12,
                usage: wgpu::BufferUsages::VERTEX | wgpu::BufferUsages::COPY_DST,
                mapped_at_creation: false,
            });
        }
        let bytes: Vec<u8> = triangles
            .iter()
            .flatten()
            .flat_map(|c| c.to_le_bytes())
            .collect();
        if !bytes.is_empty() {
            self.queue.write_buffer(&self.volumes, 0, &bytes);
        }
        self.volume_count = triangles.len() as u32;
    }

    /// The decals' and streaks' triangles for this camera, batched by
    /// blend and texture, and the textures' bind groups.
    fn upload_decals(&mut self, eye: [f32; 3]) {
        let index = |b: DecalBlend| match b {
            DecalBlend::Multiply => 0,
            DecalBlend::Ground | DecalBlend::Alpha => 1,
            DecalBlend::Additive => 2,
        };
        let (right, up) = self.axes;
        // Towards the camera.
        let toward = unit(cross(right, up));
        let mut streak_decals = Vec::with_capacity(self.streaks.len());
        for s in &self.streaks {
            let along = sub(s.b, s.a);
            let side = cross(along, toward);
            let l = dot(side, side).sqrt();
            if l < 1e-4 {
                continue;
            }
            let h = side.map(|c| c / l * s.width / 2.0);
            let corner = |p: [f32; 3], sign: f32, v: f32| DecalVertex {
                pos: [p[0] + h[0] * sign, p[1] + h[1] * sign, p[2] + h[2] * sign],
                // `TILED_TEXTURE_MAP`: u along the line.
                uv: [v, if sign > 0.0 { 1.0 } else { 0.0 }],
                colour: s.colour,
            };
            let (a0, a1) = (corner(s.a, -1.0, s.v[0]), corner(s.a, 1.0, s.v[0]));
            let (b0, b1) = (corner(s.b, -1.0, s.v[1]), corner(s.b, 1.0, s.v[1]));
            streak_decals.push(Decal {
                texture: s.texture,
                blend: s.blend,
                top_mip: false,
                vertices: vec![a0, a1, b1, a0, b1, b0],
            });
        }
        for r in &self.ribbons {
            let vertices = crate::streak_line::triangles(r, eye);
            if !vertices.is_empty() {
                streak_decals.push(Decal {
                    texture: r.texture,
                    blend: r.blend,
                    top_mip: false,
                    vertices,
                });
            }
        }
        let mut bytes = Vec::new();
        let mut count = 0u32;
        let mut batch = |decals: &[Decal], draws: &mut Vec<DecalDraw>| {
            let mut order: Vec<&Decal> = decals.iter().collect();
            order.sort_by_key(|d| (d.blend, d.texture, d.top_mip));
            draws.clear();
            for d in order {
                let start = count;
                for v in &d.vertices {
                    for f in v.pos.iter().chain(&v.uv).chain(&v.colour) {
                        bytes.extend_from_slice(&f.to_le_bytes());
                    }
                }
                count += d.vertices.len() as u32;
                let key = (index(d.blend), d.texture, d.top_mip);
                match draws.last_mut() {
                    Some((p, t, top, range)) if (*p, *t, *top) == key && range.end == start => {
                        range.end = count;
                    }
                    _ => draws.push((key.0, key.1, key.2, start..count)),
                }
            }
        };
        let mut ground = std::mem::take(&mut self.decal_draws);
        let mut late = std::mem::take(&mut self.late_decal_draws);
        batch(&self.ground_decals, &mut ground);
        batch(&streak_decals, &mut late);
        let mut waves = std::mem::take(&mut self.water_track_draws);
        batch(&self.water_track_decals, &mut waves);
        self.decal_draws = ground;
        self.late_decal_draws = late;
        self.water_track_draws = waves;
        let needed = u64::from(count);
        if needed > self.decal_capacity {
            self.decal_capacity = needed.next_power_of_two();
            self.decal_buffer = self.device.create_buffer(&wgpu::BufferDescriptor {
                label: Some("decals"),
                size: self.decal_capacity * DECAL_VERTEX_BYTES,
                usage: wgpu::BufferUsages::VERTEX | wgpu::BufferUsages::COPY_DST,
                mapped_at_creation: false,
            });
        }
        if !bytes.is_empty() {
            self.queue.write_buffer(&self.decal_buffer, 0, &bytes);
        }
        let textures: Vec<(Option<u32>, bool)> = self
            .decal_draws
            .iter()
            .chain(&self.late_decal_draws)
            .chain(&self.water_track_draws)
            .map(|d| (d.1, d.2))
            .collect();
        for (texture, top_mip) in textures {
            let (device, layout) = (&self.device, &self.sprite_texture_layout);
            let white = &self.white;
            let sampler = if top_mip {
                &self.top_mip_sampler
            } else {
                &self.sprite_sampler
            };
            // A texture still on its way waits for a later frame.
            self.textures.group(texture, top_mip, |view| {
                device.create_bind_group(&wgpu::BindGroupDescriptor {
                    label: Some("decal texture"),
                    layout,
                    entries: &[
                        wgpu::BindGroupEntry {
                            binding: 0,
                            resource: wgpu::BindingResource::TextureView(view.unwrap_or(white)),
                        },
                        wgpu::BindGroupEntry {
                            binding: 1,
                            resource: wgpu::BindingResource::Sampler(sampler),
                        },
                    ],
                })
            });
        }
        if let (None, Some((_, _, Some(t)))) = (&self.water_group, &self.standing_water) {
            if let Some(view) = self.textures.view(*t) {
                self.water_group =
                    Some(self.device.create_bind_group(&wgpu::BindGroupDescriptor {
                        label: Some("water texture"),
                        layout: &self.sprite_texture_layout,
                        entries: &[
                            wgpu::BindGroupEntry {
                                binding: 0,
                                resource: wgpu::BindingResource::TextureView(view),
                            },
                            wgpu::BindGroupEntry {
                                binding: 1,
                                resource: wgpu::BindingResource::Sampler(&self.water_sampler),
                            },
                        ],
                    }));
            }
        }
        if let (None, Some(textures)) = (&self.sparkle_groups, self.water_sparkles) {
            let views = textures.map(|t| self.textures.view(t));
            if let [Some(sparkles), Some(noise)] = views {
                let group = |label: &str, view: &wgpu::TextureView| {
                    self.device.create_bind_group(&wgpu::BindGroupDescriptor {
                        label: Some(label),
                        layout: &self.sprite_texture_layout,
                        entries: &[
                            wgpu::BindGroupEntry {
                                binding: 0,
                                resource: wgpu::BindingResource::TextureView(view),
                            },
                            wgpu::BindGroupEntry {
                                binding: 1,
                                resource: wgpu::BindingResource::Sampler(&self.water_sampler),
                            },
                        ],
                    })
                };
                self.sparkle_groups = Some([
                    group("water sparkles", sparkles),
                    group("water noise", noise),
                ]);
            }
        }
    }

    fn draw_decals(&self, pass: &mut wgpu::RenderPass<'_>, draws: &[DecalDraw]) {
        if draws.is_empty() {
            return;
        }
        pass.set_bind_group(0, &self.sprite_globals_group, &[]);
        pass.set_vertex_buffer(0, self.decal_buffer.slice(..));
        for (pipeline, texture, top_mip, range) in draws {
            let Some(group) = self.textures.made(*texture, *top_mip) else {
                continue;
            };
            pass.set_pipeline(&self.decal_pipelines[*pipeline]);
            pass.set_bind_group(1, group, &[]);
            pass.draw(range.clone(), 0..1);
        }
    }

    /// The volume shadows (`renderShadows`): the volumes counted into the
    /// stencil, then the shadow colour multiplied in where they left it.
    fn draw_shadows(&self, pass: &mut wgpu::RenderPass<'_>) {
        if self.volume_count == 0 {
            return;
        }
        pass.set_bind_group(0, &self.model_globals_group, &[]);
        pass.set_vertex_buffer(0, self.volumes.slice(..));
        for pipeline in &self.volume_pipelines {
            pass.set_pipeline(pipeline);
            pass.draw(0..self.volume_count, 0..1);
        }
        pass.set_pipeline(&self.fill_pipeline);
        pass.set_stencil_reference(1);
        pass.draw(0..3, 0..1);
    }

    pub fn set_object_lights(&mut self, lights: ObjectLights) {
        self.object_lights = lights;
    }

    /// Uploads a decoded texture and its mips.
    pub fn add_texture(&mut self, id: u32, data: &TextureData) {
        let texture = self.device.create_texture(&wgpu::TextureDescriptor {
            label: Some("model texture"),
            size: wgpu::Extent3d {
                width: data.width,
                height: data.height,
                depth_or_array_layers: 1,
            },
            mip_level_count: data.levels.len() as u32,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: wgpu::TextureFormat::Rgba8Unorm,
            usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
            view_formats: &[],
        });
        let (mut w, mut h) = (data.width, data.height);
        for (level, pixels) in data.levels.iter().enumerate() {
            self.queue.write_texture(
                wgpu::TexelCopyTextureInfo {
                    texture: &texture,
                    mip_level: level as u32,
                    origin: wgpu::Origin3d::ZERO,
                    aspect: wgpu::TextureAspect::All,
                },
                pixels,
                wgpu::TexelCopyBufferLayout {
                    offset: 0,
                    bytes_per_row: Some(w * 4),
                    rows_per_image: Some(h),
                },
                wgpu::Extent3d {
                    width: w,
                    height: h,
                    depth_or_array_layers: 1,
                },
            );
            w = (w / 2).max(1);
            h = (h / 2).max(1);
        }
        self.set_texture_view(
            id,
            texture.create_view(&wgpu::TextureViewDescriptor::default()),
        );
    }

    /// The texture at `id` is `view` from now on. A bind group made for
    /// the texture that held `id` before (an earlier game's: each game's
    /// model library numbers its textures from 0 again) is dropped, so a
    /// sprite, decal or the standing water never samples the old one.
    fn set_texture_view(&mut self, id: u32, view: wgpu::TextureView) {
        if self
            .standing_water
            .as_ref()
            .is_some_and(|(_, _, t)| *t == Some(id))
        {
            self.water_group = None;
        }
        self.textures.set(id, view);
    }

    /// Forgets the textures and models a game uploaded: the next game's
    /// library numbers its own from 0, and until they arrive nothing may
    /// draw with the last game's under the same numbers.
    pub fn forget_game_assets(&mut self) {
        self.textures.clear();
        self.models.clear();
        self.scrolling.clear();
        self.water_group = None;
        self.sparkle_groups = None;
        self.water_sparkles = None;
    }

    /// The models' sampler for a texture's filter: repeating unless a
    /// texture info clamps it, and with `W3DTEXTURE_NO_LOD` only the top
    /// level (mip filter `FILTER_TYPE_NONE`).
    fn model_sampler(&mut self, filter: TextureFilter) -> wgpu::Sampler {
        if filter == TextureFilter::default() {
            return self.model_sampler.clone();
        }
        let device = &self.device;
        self.model_samplers
            .entry(filter)
            .or_insert_with(|| {
                let mode = |clamp| {
                    if clamp {
                        wgpu::AddressMode::ClampToEdge
                    } else {
                        wgpu::AddressMode::Repeat
                    }
                };
                device.create_sampler(&wgpu::SamplerDescriptor {
                    label: Some("models (texture info)"),
                    address_mode_u: mode(filter.clamp_u),
                    address_mode_v: mode(filter.clamp_v),
                    mag_filter: wgpu::FilterMode::Linear,
                    min_filter: wgpu::FilterMode::Linear,
                    // Anisotropy needs linear filters; the top level alone
                    // is a level of detail clamped to 0.
                    mipmap_filter: wgpu::FilterMode::Linear,
                    lod_max_clamp: if filter.mips { 32.0 } else { 0.0 },
                    anisotropy_clamp: 8,
                    ..Default::default()
                })
            })
            .clone()
    }

    /// Uploads a model's parts; its textures go first.
    pub fn add_model(&mut self, id: u32, model: &Model) {
        self.scrolling.retain(|&(m, _)| m != id);
        let mut parts = Vec::with_capacity(model.parts.len());
        for part in &model.parts {
            let vertex_bytes: Vec<u8> =
                part.vertices.iter().flat_map(|v| v.to_le_bytes()).collect();
            let index_bytes: Vec<u8> = part.indices.iter().flat_map(|i| i.to_le_bytes()).collect();
            let params: Vec<u8> = [
                f32::from(u8::from(part.blend == Blend::AlphaTest)),
                match part.house {
                    House::None => 0.0,
                    House::Material => 1.0,
                    House::TextureAlpha => 2.0,
                },
                mapping_code(part.mapping),
                f32::from(u8::from(part.decal)),
                part.emissive[0],
                part.emissive[1],
                part.emissive[2],
                f32::from(u8::from(part.blend == Blend::Additive)),
                part.detail.map_or(0.0, |d| f32::from(d.color)),
                part.detail.map_or(0.0, |d| f32::from(d.alpha)),
                mapping_code(part.detail_mapping),
                match part.tread {
                    Tread::None => 0.0,
                    Tread::Left => 1.0,
                    Tread::Right => 2.0,
                    Tread::Middle => 3.0,
                },
            ]
            .into_iter()
            .chain(uv_matrices(&part.scroll, 0.0))
            .flat_map(f32::to_le_bytes)
            .collect();
            debug_assert_eq!(params.len() as u64, PART_PARAMS_BYTES);
            let params = self.buffer(
                "part params",
                &params,
                wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            );
            let [main_sampler, detail_sampler] = part.filters.map(|f| self.model_sampler(f));
            let view = part
                .texture
                .and_then(|t| self.textures.view(t))
                .unwrap_or(&self.white);
            let detail_view = part
                .detail
                .and_then(|d| self.textures.view(d.texture))
                .unwrap_or(&self.white);
            let bind_group = self.device.create_bind_group(&wgpu::BindGroupDescriptor {
                label: Some("model part"),
                layout: &self.part_layout,
                entries: &[
                    wgpu::BindGroupEntry {
                        binding: 0,
                        resource: wgpu::BindingResource::TextureView(view),
                    },
                    wgpu::BindGroupEntry {
                        binding: 1,
                        resource: wgpu::BindingResource::Sampler(&main_sampler),
                    },
                    wgpu::BindGroupEntry {
                        binding: 2,
                        resource: params.as_entire_binding(),
                    },
                    wgpu::BindGroupEntry {
                        binding: 3,
                        resource: wgpu::BindingResource::TextureView(detail_view),
                    },
                    wgpu::BindGroupEntry {
                        binding: 4,
                        resource: wgpu::BindingResource::Sampler(&detail_sampler),
                    },
                ],
            });
            if part.scroll.iter().any(Option::is_some) {
                self.scrolling.push((id, parts.len()));
            }
            parts.push(GpuPart {
                params: params.clone(),
                scroll: part.scroll,
                vertices: self.buffer("model vertices", &vertex_bytes, wgpu::BufferUsages::VERTEX),
                indices: self.buffer("model indices", &index_bytes, wgpu::BufferUsages::INDEX),
                index_count: part.indices.len() as u32,
                bind_group,
                blend: part.blend,
                first_pass: part.first_pass,
                two_sided: part.two_sided,
            });
        }
        let id = id as usize;
        if self.models.len() <= id {
            self.models.resize_with(id + 1, || None);
        }
        self.models[id] = Some(parts);
    }

    /// The objects drawn with models for the next draws, and the bone
    /// palette their bone bases index.
    pub fn set_models(&mut self, instances: &[ModelInstance], palette: &[Rows]) {
        let started = Instant::now();
        self.set_models_inner(instances, palette);
        if let Some(stats) = &mut self.stats {
            stats.pending_uploads += started.elapsed();
        }
    }

    /// Replaces the bone palette of the models last set, which keep their
    /// instances (the draw-rate interpolation's blended poses). Returns
    /// false, uploading nothing, when the palette no longer fits.
    pub fn set_bones(&mut self, palette: &[Rows]) -> bool {
        if palette.is_empty() || palette.len() as u64 > self.bone_capacity {
            return false;
        }
        let started = Instant::now();
        let floats = palette.as_flattened().as_flattened();
        let mut bytes = Vec::with_capacity(floats.len() * 4);
        for v in floats {
            bytes.extend_from_slice(&v.to_le_bytes());
        }
        self.queue.write_buffer(&self.bones, 0, &bytes);
        if let Some(stats) = &mut self.stats {
            stats.pending_uploads += started.elapsed();
        }
        true
    }

    fn set_models_inner(&mut self, instances: &[ModelInstance], palette: &[Rows]) {
        let bones = palette.len().max(1) as u64;
        if bones > self.bone_capacity {
            self.bone_capacity = bones.next_power_of_two();
            self.bones = self.device.create_buffer(&wgpu::BufferDescriptor {
                label: Some("bones"),
                size: self.bone_capacity * BONE_BYTES,
                usage: wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_DST,
                mapped_at_creation: false,
            });
            self.model_globals_group = model_globals_group(
                &self.device,
                &self.model_globals_layout,
                &self.model_globals,
                &self.bones,
                (&self.shroud_view, &self.shroud_sampler),
            );
        }
        if !palette.is_empty() {
            let floats = palette.as_flattened().as_flattened();
            let mut bytes = Vec::with_capacity(floats.len() * 4);
            for v in floats {
                bytes.extend_from_slice(&v.to_le_bytes());
            }
            self.queue.write_buffer(&self.bones, 0, &bytes);
        }
        let mut sorted: Vec<&ModelInstance> = instances
            .iter()
            .filter(|i| {
                self.models
                    .get(i.model as usize)
                    .is_some_and(Option::is_some)
            })
            .collect();
        // The translucent drawables go after the rest
        // (`RTS3DScene::flushTranslucentObjects`), then those drawn with
        // the heat vision alone; then a copy of each other one with a heat
        // vision pass.
        let class = |i: &ModelInstance| match (i.heat_only, i.opacity != 1.0) {
            (true, _) => 2,
            (false, translucent) => u8::from(translucent),
        };
        sorted.sort_by_key(|i| (class(i), i.model));
        let mut heat: Vec<&ModelInstance> = sorted
            .iter()
            .copied()
            .filter(|i| i.heat != 0.0 && !i.heat_only)
            .collect();
        heat.sort_by_key(|i| i.model);
        let base = sorted.len();
        sorted.extend(heat);
        let needed = sorted.len() as u64;
        if needed > self.model_instance_capacity {
            self.model_instance_capacity = needed.next_power_of_two();
            self.model_instances = self.device.create_buffer(&wgpu::BufferDescriptor {
                label: Some("model instances"),
                size: self.model_instance_capacity * MODEL_INSTANCE_BYTES,
                usage: wgpu::BufferUsages::VERTEX | wgpu::BufferUsages::COPY_DST,
                mapped_at_creation: false,
            });
        }
        let mut bytes = Vec::with_capacity(sorted.len() * MODEL_INSTANCE_BYTES as usize);
        self.model_draws.clear();
        self.translucent_draws.clear();
        self.heat_draws.clear();
        self.heat_only_draws.clear();
        for (n, i) in sorted.iter().enumerate() {
            bytes.extend_from_slice(&i.bone_base.to_le_bytes());
            for v in &i.house {
                bytes.extend_from_slice(&v.to_le_bytes());
            }
            bytes.extend_from_slice(&i.opacity.to_le_bytes());
            bytes.extend_from_slice(&i.heat.to_le_bytes());
            for v in &i.tint {
                bytes.extend_from_slice(&v.to_le_bytes());
            }
            for v in &i.treads.unwrap_or([-1.0; 3]) {
                bytes.extend_from_slice(&v.to_le_bytes());
            }
            let light_scale = if i.infantry {
                self.object_lights.infantry_scale
            } else {
                0.0
            };
            bytes.extend_from_slice(&light_scale.to_le_bytes());
            let draws = if n >= base {
                &mut self.heat_draws
            } else if i.heat_only {
                &mut self.heat_only_draws
            } else if i.opacity != 1.0 {
                &mut self.translucent_draws
            } else {
                &mut self.model_draws
            };
            let n = n as u32;
            match draws.last_mut() {
                Some((model, range)) if *model == i.model => range.end = n + 1,
                _ => draws.push((i.model, n..n + 1)),
            }
        }
        if !bytes.is_empty() {
            self.queue.write_buffer(&self.model_instances, 0, &bytes);
        }
    }

    /// Draws the models' parts of the given blends.
    fn draw_models(&self, pass: &mut wgpu::RenderPass<'_>, blends: &[Blend]) {
        if self.model_draws.is_empty() {
            return;
        }
        let pipeline = match blends[0] {
            Blend::Opaque | Blend::AlphaTest => 0,
            Blend::Alpha => 1,
            Blend::Additive => 2,
            Blend::Screen => 4,
            Blend::Multiply => 5,
        };
        pass.set_bind_group(0, &self.model_globals_group, &[]);
        pass.set_vertex_buffer(1, self.model_instances.slice(..));
        for (model, range) in &self.model_draws {
            let Some(Some(parts)) = self.models.get(*model as usize) else {
                continue;
            };
            for part in parts.iter().filter(|p| blends.contains(&p.blend)) {
                pass.set_pipeline(&self.model_pipelines[usize::from(part.two_sided)][pipeline]);
                pass.set_bind_group(1, &part.bind_group, &[]);
                pass.set_vertex_buffer(0, part.vertices.slice(..));
                pass.set_index_buffer(part.indices.slice(..), wgpu::IndexFormat::Uint32);
                pass.draw_indexed(0..part.index_count, 0, range.clone());
            }
        }
    }

    /// `RTS3DScene::flushTranslucentObjects`: the drawables with an
    /// opacity, every part alpha blended at that opacity but the additive
    /// ones, which stay additive with their colour scaled.
    fn draw_translucent(&self, pass: &mut wgpu::RenderPass<'_>) {
        if self.translucent_draws.is_empty() {
            return;
        }
        pass.set_bind_group(0, &self.model_globals_group, &[]);
        pass.set_vertex_buffer(1, self.model_instances.slice(..));
        for (pipeline, additive) in [(3, false), (2, true)] {
            for (model, range) in &self.translucent_draws {
                let Some(Some(parts)) = self.models.get(*model as usize) else {
                    continue;
                };
                for part in parts
                    .iter()
                    .filter(|p| (p.blend == Blend::Additive) == additive)
                {
                    pass.set_pipeline(&self.model_pipelines[usize::from(part.two_sided)][pipeline]);
                    pass.set_bind_group(1, &part.bind_group, &[]);
                    pass.set_vertex_buffer(0, part.vertices.slice(..));
                    pass.set_index_buffer(part.indices.slice(..), wgpu::IndexFormat::Uint32);
                    pass.draw_indexed(0..part.index_count, 0, range.clone());
                }
            }
        }
    }

    /// The heat vision passes: over each first material pass of the
    /// drawables' meshes, then the drawables drawn with it alone.
    fn draw_heat(&self, pass: &mut wgpu::RenderPass<'_>) {
        if self.heat_draws.is_empty() && self.heat_only_draws.is_empty() {
            return;
        }
        pass.set_bind_group(0, &self.model_globals_group, &[]);
        pass.set_vertex_buffer(1, self.model_instances.slice(..));
        for (pipeline, draws) in [(6, &self.heat_draws), (7, &self.heat_only_draws)] {
            for (model, range) in draws {
                let Some(Some(parts)) = self.models.get(*model as usize) else {
                    continue;
                };
                for part in parts.iter().filter(|p| p.first_pass) {
                    pass.set_pipeline(&self.model_pipelines[usize::from(part.two_sided)][pipeline]);
                    pass.set_bind_group(1, &part.bind_group, &[]);
                    pass.set_vertex_buffer(0, part.vertices.slice(..));
                    pass.set_index_buffer(part.indices.slice(..), wgpu::IndexFormat::Uint32);
                    pass.draw_indexed(0..part.index_count, 0, range.clone());
                }
            }
        }
    }

    fn encode(&self, target: &wgpu::TextureView, view_proj: &[f32; 16]) -> wgpu::CommandBuffer {
        // `Calculate_Texture_Matrix` of each linear offset mapper at the
        // sync time of the logic frame drawn.
        let sync_ms = f64::from(self.logic_frame) * SYNC_MS_PER_FRAME;
        for &(model, index) in &self.scrolling {
            if let Some(Some(part)) = self
                .models
                .get(model as usize)
                .map(|m| m.as_ref().and_then(|p| p.get(index)))
            {
                let bytes: Vec<u8> = uv_matrices(&part.scroll, sync_ms)
                    .into_iter()
                    .flat_map(f32::to_le_bytes)
                    .collect();
                self.queue
                    .write_buffer(&part.params, PART_UV_OFFSET, &bytes);
            }
        }
        let mut model_globals = Vec::with_capacity(MODEL_GLOBALS_BYTES as usize);
        let l = &self.object_lights;
        let mut floats: Vec<f32> = view_proj.to_vec();
        floats.extend_from_slice(&[
            if self.srgb { 1.0 } else { 0.0 },
            l.shadow[0],
            l.shadow[1],
            l.shadow[2],
        ]);
        floats.extend_from_slice(&[l.ambient[0], l.ambient[1], l.ambient[2], 0.0]);
        for (dir, _) in &l.lights {
            floats.extend_from_slice(&[dir[0], dir[1], dir[2], 0.0]);
        }
        for (_, colour) in &l.lights {
            floats.extend_from_slice(&[colour[0], colour[1], colour[2], 0.0]);
        }
        floats.extend_from_slice(&self.shroud_params);
        let eye = eye_of(view_proj);
        let (right, up) = self.axes;
        floats.extend_from_slice(&[eye[0], eye[1], eye[2], 0.0]);
        floats.extend_from_slice(&[right[0], right[1], right[2], 0.0]);
        floats.extend_from_slice(&[up[0], up[1], up[2], 0.0]);
        for v in floats {
            model_globals.extend_from_slice(&v.to_le_bytes());
        }
        debug_assert_eq!(model_globals.len() as u64, MODEL_GLOBALS_BYTES);
        self.queue
            .write_buffer(&self.model_globals, 0, &model_globals);
        let (right, up) = self.axes;
        let mut sprite_globals: Vec<f32> = view_proj.to_vec();
        sprite_globals.extend_from_slice(&[right[0], right[1], right[2], self.river_origin]);
        sprite_globals.extend_from_slice(&[up[0], up[1], up[2], 0.0]);
        sprite_globals.extend_from_slice(&[
            if self.srgb { 1.0 } else { 0.0 },
            self.water_alpha_limit,
            0.0,
            0.0,
        ]);
        sprite_globals.extend_from_slice(&self.shroud_params);
        let sprite_bytes: Vec<u8> = sprite_globals
            .iter()
            .flat_map(|v| v.to_le_bytes())
            .collect();
        debug_assert_eq!(sprite_bytes.len() as u64, SPRITE_GLOBALS_BYTES);
        self.queue
            .write_buffer(&self.sprite_globals, 0, &sprite_bytes);
        // `updateNoise1`: the clouds slide (-0.02, -0.03) a second, the
        // offsets kept within (-1, 1). Retail steps them by GetTickCount
        // deltas from whenever the shader started, an absolute offset no
        // replay can reproduce; here the time is the logic frame's
        // (`LOGICFRAMES_PER_SECOND`), so a frame draws the same every run.
        let cloud_offset = cloud_offset(self.logic_frame);
        let mut globals = Vec::with_capacity(GLOBALS_BYTES as usize);
        let atlas_size = self.map.as_ref().map_or([1.0; 2], |m| m.atlas_size);
        let sun = {
            let s: [f32; 3] = [0.45, -0.35, 0.82];
            let l = (s[0] * s[0] + s[1] * s[1] + s[2] * s[2]).sqrt();
            s.map(|c| c / l)
        };
        for v in view_proj
            .iter()
            .chain(&[
                atlas_size[0],
                atlas_size[1],
                0.0,
                if self.srgb { 1.0 } else { 0.0 },
            ])
            .chain(&[sun[0], sun[1], sun[2], 0.0])
            .chain(&self.shroud_params)
            .chain(&[cloud_offset[0], cloud_offset[1], 0.0, 0.0])
        {
            globals.extend_from_slice(&v.to_le_bytes());
        }
        debug_assert_eq!(globals.len() as u64, GLOBALS_BYTES);
        self.queue.write_buffer(&self.globals, 0, &globals);
        let mut encoder = self
            .device
            .create_command_encoder(&wgpu::CommandEncoderDescriptor {
                label: Some("frame"),
            });
        // Through the screen filter, the scene goes to its texture (unless
        // it keeps the last), and the filter draws that to the target.
        let filtered = self.filter.scene_target();
        let scene = match filtered {
            Some((view, draw)) => draw.then_some(view),
            None => Some(target),
        };
        if let Some(scene) = scene {
            let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("frame"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: scene,
                    resolve_target: None,
                    ops: wgpu::Operations {
                        load: wgpu::LoadOp::Clear(wgpu::Color {
                            r: 0.05,
                            g: 0.06,
                            b: 0.08,
                            a: 1.0,
                        }),
                        store: wgpu::StoreOp::Store,
                    },
                })],
                depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment {
                    view: &self.depth,
                    depth_ops: Some(wgpu::Operations {
                        load: wgpu::LoadOp::Clear(1.0),
                        store: wgpu::StoreOp::Store,
                    }),
                    stencil_ops: Some(wgpu::Operations {
                        load: wgpu::LoadOp::Clear(0),
                        store: wgpu::StoreOp::Discard,
                    }),
                }),
                timestamp_writes: None,
                occlusion_query_set: None,
            });
            if let Some(map) = &self.map {
                pass.set_bind_group(0, &map.bind_group, &[]);
                pass.set_pipeline(&self.terrain_pipeline);
                pass.set_vertex_buffer(0, map.terrain_vertices.slice(..));
                pass.set_index_buffer(map.terrain_indices.slice(..), wgpu::IndexFormat::Uint32);
                pass.draw_indexed(0..map.terrain_index_count, 0, 0..1);
                // `renderExtraBlendTiles`: the third texture where three
                // meet, through the road shader, before the roads.
                if let Some((buffer, count)) = &map.extra_blend {
                    pass.set_pipeline(&self.road_pipeline);
                    pass.set_bind_group(1, &map.extra_blend_group, &[]);
                    pass.set_vertex_buffer(0, buffer.slice(..));
                    pass.draw(0..*count, 0..1);
                }
                self.draw_roads(&mut pass, &map.bind_group);
                if self.top_start > 0 {
                    // The roads leave the sprite globals bound.
                    pass.set_bind_group(0, &map.bind_group, &[]);
                    pass.set_pipeline(&self.box_pipeline);
                    pass.set_vertex_buffer(0, self.cube.slice(..));
                    pass.set_vertex_buffer(1, self.instances.slice(..));
                    pass.draw(0..36, 0..self.top_start);
                }
                // Decal shadows on the ground, under what stands on it
                // (`DoShadows(rinfo, false)`); the stencil shadows over the
                // opaque models and trees (`DoShadows(rinfo, true)`).
                self.draw_decals(&mut pass, &self.decal_draws);
                self.draw_models(&mut pass, &[Blend::Opaque, Blend::AlphaTest]);
                self.draw_shadows(&mut pass);
                if let (Some((buffer, count, _)), Some(group)) =
                    (&self.standing_water, &self.water_group)
                {
                    if let Some([sparkles, noise]) = &self.sparkle_groups {
                        pass.set_pipeline(&self.sparkle_water_pipeline);
                        pass.set_bind_group(2, sparkles, &[]);
                        pass.set_bind_group(3, noise, &[]);
                    } else {
                        pass.set_pipeline(&self.standing_water_pipeline);
                    }
                    pass.set_bind_group(0, &self.sprite_globals_group, &[]);
                    pass.set_bind_group(1, group, &[]);
                    pass.set_vertex_buffer(0, buffer.slice(..));
                    pass.draw(0..*count, 0..1);
                } else if map.water_vertex_count > 0 {
                    pass.set_pipeline(&self.water_pipeline);
                    pass.set_bind_group(0, &map.bind_group, &[]);
                    pass.set_vertex_buffer(0, map.water_vertices.slice(..));
                    pass.draw(0..map.water_vertex_count, 0..1);
                }
                // `WaterRenderObjClass::Render` flushes the water tracks
                // after the water.
                self.draw_decals(&mut pass, &self.water_track_draws);
                self.draw_models(&mut pass, &[Blend::Alpha]);
                self.draw_models(&mut pass, &[Blend::Additive]);
                self.draw_models(&mut pass, &[Blend::Screen]);
                self.draw_models(&mut pass, &[Blend::Multiply]);
                self.draw_translucent(&mut pass);
                self.draw_heat(&mut pass);
                self.draw_decals(&mut pass, &self.late_decal_draws);
                if !self.sprite_draws.is_empty() {
                    pass.set_bind_group(0, &self.sprite_globals_group, &[]);
                    pass.set_vertex_buffer(0, self.sprites.slice(..));
                    for (pipeline, texture, range) in &self.sprite_draws {
                        let Some(group) = self.textures.made(*texture, false) else {
                            continue;
                        };
                        pass.set_pipeline(&self.sprite_pipelines[*pipeline]);
                        pass.set_bind_group(1, group, &[]);
                        pass.draw(0..6, range.clone());
                    }
                }
                if self.instance_count > self.top_start {
                    pass.set_bind_group(0, &map.bind_group, &[]);
                    pass.set_pipeline(&self.box_top_pipeline);
                    pass.set_vertex_buffer(0, self.cube.slice(..));
                    pass.set_vertex_buffer(1, self.instances.slice(..));
                    pass.draw(0..36, self.top_start..self.instance_count);
                }
            }
        }
        if filtered.is_some() {
            self.filter.encode(&mut encoder, target);
        }
        if let Some(overlay) = &self.overlay {
            overlay.encode(&mut encoder, target);
        }
        encoder.finish()
    }

    /// Draws a frame to the window; with `capture`, also reads it back as
    /// RGB8 rows, top first.
    pub fn draw(
        &mut self,
        view_proj: &[f32; 16],
        capture: bool,
    ) -> io::Result<Option<(usize, usize, Vec<u8>)>> {
        let frame = match self.surface.get_current_texture() {
            Ok(frame) => frame,
            Err(wgpu::SurfaceError::Outdated | wgpu::SurfaceError::Lost) => {
                self.surface.configure(&self.device, &self.config);
                return Ok(None);
            }
            Err(wgpu::SurfaceError::Timeout) => return Ok(None),
            Err(error) => return Err(other(error)),
        };
        let view = frame
            .texture
            .create_view(&wgpu::TextureViewDescriptor::default());
        let started = Instant::now();
        self.upload_decals(eye_of(view_proj));
        self.filter.prepare(
            &self.device,
            &self.queue,
            (self.config.width, self.config.height),
            self.srgb,
        );
        let commands = self.encode(&view, view_proj);
        let encoded = Instant::now();
        let readback = capture.then(|| {
            let (w, h) = (self.config.width, self.config.height);
            // The surface may not allow copies: draw again to a texture.
            let offscreen = self.device.create_texture(&wgpu::TextureDescriptor {
                label: Some("screenshot"),
                size: wgpu::Extent3d {
                    width: w,
                    height: h,
                    depth_or_array_layers: 1,
                },
                mip_level_count: 1,
                sample_count: 1,
                dimension: wgpu::TextureDimension::D2,
                format: self.config.format,
                usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC,
                view_formats: &[],
            });
            let offscreen_commands = self.encode(
                &offscreen.create_view(&wgpu::TextureViewDescriptor::default()),
                view_proj,
            );
            let row = (w * 4).next_multiple_of(wgpu::COPY_BYTES_PER_ROW_ALIGNMENT);
            let buffer = self.device.create_buffer(&wgpu::BufferDescriptor {
                label: Some("screenshot"),
                size: u64::from(row * h),
                usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
                mapped_at_creation: false,
            });
            let mut encoder = self
                .device
                .create_command_encoder(&wgpu::CommandEncoderDescriptor {
                    label: Some("copy"),
                });
            encoder.copy_texture_to_buffer(
                offscreen.as_image_copy(),
                wgpu::TexelCopyBufferInfo {
                    buffer: &buffer,
                    layout: wgpu::TexelCopyBufferLayout {
                        offset: 0,
                        bytes_per_row: Some(row),
                        rows_per_image: Some(h),
                    },
                },
                wgpu::Extent3d {
                    width: w,
                    height: h,
                    depth_or_array_layers: 1,
                },
            );
            (buffer, row, w, h, offscreen_commands, encoder.finish())
        });
        match readback {
            None => {
                self.queue.submit([commands]);
                frame.present();
                if let Some(stats) = &mut self.stats {
                    if stats.wait_gpu {
                        self.device.poll(wgpu::PollType::Wait).map_err(other)?;
                    }
                    let uploads = std::mem::take(&mut stats.pending_uploads);
                    let shadow = (self.volume_count / 3) as usize;
                    let counts = [self.model_draws.len(), self.sprite_count(), shadow];
                    let stats = self.stats.as_mut().expect("stats");
                    stats.frame(uploads, encoded - started, encoded.elapsed(), counts);
                }
                Ok(None)
            }
            Some((buffer, row, w, h, offscreen_commands, copy)) => {
                self.queue.submit([commands, offscreen_commands, copy]);
                let slice = buffer.slice(..);
                slice.map_async(wgpu::MapMode::Read, |_| {});
                self.device.poll(wgpu::PollType::Wait).map_err(other)?;
                let data = slice.get_mapped_range();
                let bgra = matches!(
                    self.config.format,
                    wgpu::TextureFormat::Bgra8Unorm | wgpu::TextureFormat::Bgra8UnormSrgb
                );
                let mut rgb = Vec::with_capacity((w * h * 3) as usize);
                for y in 0..h {
                    let line = &data[(y * row) as usize..][..(w * 4) as usize];
                    for p in line.as_chunks::<4>().0 {
                        if bgra {
                            rgb.extend_from_slice(&[p[2], p[1], p[0]]);
                        } else {
                            rgb.extend_from_slice(&p[..3]);
                        }
                    }
                }
                drop(data);
                buffer.unmap();
                frame.present();
                Ok(Some((w as usize, h as usize, rgb)))
            }
        }
    }
}

/// A column-major 4x4 matrix product `a * b`.
pub fn mul(a: &[f32; 16], b: &[f32; 16]) -> [f32; 16] {
    let mut out = [0.0; 16];
    for c in 0..4 {
        for r in 0..4 {
            out[c * 4 + r] = (0..4).map(|k| a[k * 4 + r] * b[c * 4 + k]).sum();
        }
    }
    out
}

fn sub(a: [f32; 3], b: [f32; 3]) -> [f32; 3] {
    [a[0] - b[0], a[1] - b[1], a[2] - b[2]]
}

fn cross(a: [f32; 3], b: [f32; 3]) -> [f32; 3] {
    [
        a[1] * b[2] - a[2] * b[1],
        a[2] * b[0] - a[0] * b[2],
        a[0] * b[1] - a[1] * b[0],
    ]
}

fn dot(a: [f32; 3], b: [f32; 3]) -> f32 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}

fn unit(v: [f32; 3]) -> [f32; 3] {
    let l = dot(v, v).sqrt();
    v.map(|c| c / l)
}

/// A right-handed look-at view matrix.
pub fn look_at(eye: [f32; 3], target: [f32; 3], up: [f32; 3]) -> [f32; 16] {
    let f = unit(sub(target, eye));
    let s = unit(cross(f, up));
    let u = cross(s, f);
    [
        s[0],
        u[0],
        -f[0],
        0.0,
        s[1],
        u[1],
        -f[1],
        0.0,
        s[2],
        u[2],
        -f[2],
        0.0,
        -dot(s, eye),
        -dot(u, eye),
        dot(f, eye),
        1.0,
    ]
}

/// A right-handed perspective projection to wgpu's 0..1 depth, from the
/// horizontal field of view.
pub fn perspective(horizontal_fov: f32, aspect: f32, near: f32, far: f32) -> [f32; 16] {
    let tan_x = (horizontal_fov / 2.0).tan();
    let tan_y = tan_x / aspect;
    let (sx, sy) = (1.0 / tan_x, 1.0 / tan_y);
    let a = far / (near - far);
    [
        sx,
        0.0,
        0.0,
        0.0,
        0.0,
        sy,
        0.0,
        0.0,
        0.0,
        0.0,
        a,
        -1.0,
        0.0,
        0.0,
        a * near,
        0.0,
    ]
}

/// A part's two texture matrices (scale, then offset) at `ms` of sync
/// time: identity for a stage with no linear offset mapper.
/// The model shader's code for a stage's coordinate source.
fn mapping_code(mapping: Mapping) -> f32 {
    match mapping {
        Mapping::Uv => 0.0,
        Mapping::Environment => 1.0,
        Mapping::CheapEnvironment => 2.0,
        Mapping::Edge { reflect: false } => 3.0,
        Mapping::Edge { reflect: true } => 4.0,
    }
}

fn uv_matrices(scroll: &[Option<StageMapper>; 2], ms: f64) -> [f32; 8] {
    let [a, b] = scroll.map(|s| s.map_or([1.0, 1.0, 0.0, 0.0], |s| s.at(ms)));
    [a[0], a[1], a[2], a[3], b[0], b[1], b[2], b[3]]
}

/// TerrainShader's cloud offsets after `frame` logic frames: (-0.02, -0.03)
/// a second, wrapped into (-1, 1) as `updateNoise1` keeps them.
fn cloud_offset(frame: u32) -> [f32; 2] {
    let seconds = f64::from(frame) / 30.0;
    [-0.02f64, 1.5 * -0.02].map(|per_second| ((per_second * seconds) % 1.0) as f32)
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
        let dir = std::env::temp_dir().join(format!("iron-dunes-two-games-{}", std::process::id()));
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
        let mut fs = iron_dunes_formats::vfs::FileSystem::open(&dir, None).unwrap();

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
